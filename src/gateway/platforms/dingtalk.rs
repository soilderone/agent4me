use async_trait::async_trait;
use hmac::{Hmac, Mac};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;
use tracing::{debug, warn};

use crate::error::{AgentError, Result};
use crate::gateway::message::{ChatType, GatewayMessage, GatewayReply, OutboundMessage};
use crate::gateway::platforms::Platform;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone)]
pub struct DingTalkConfig {
    pub access_token: String,
    pub secret: String,
}

#[derive(Debug, Deserialize)]
struct DingTalkCallback {
    msg_id: Option<String>,
    conversation_id: Option<String>,
    conversation_type: Option<String>,
    conversation_title: Option<String>,
    sender_id: Option<String>,
    sender_nick: Option<String>,
    msgtype: Option<String>,
    text: Option<DingTalkText>,
    create_at: Option<String>,
    session_webhook: Option<String>,
    session_webhook_expired_time: Option<u64>,
    is_in_at_list: Option<bool>,
    #[serde(rename = "content")]
    raw_content: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct DingTalkText {
    content: Option<String>,
}

#[derive(Debug, Serialize)]
struct DingTalkSendBody {
    msgtype: String,
    text: DingTalkSendText,
    #[serde(skip_serializing_if = "Option::is_none")]
    markdown: Option<DingTalkSendMarkdown>,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<DingTalkAt>,
}

#[derive(Debug, Serialize)]
struct DingTalkSendText {
    content: String,
}

#[derive(Debug, Serialize)]
struct DingTalkSendMarkdown {
    title: String,
    text: String,
}

#[derive(Debug, Serialize)]
struct DingTalkAt {
    #[serde(rename = "atUserIds")]
    at_user_ids: Vec<String>,
    #[serde(rename = "isAtAll")]
    is_at_all: bool,
}

#[derive(Debug, Deserialize)]
struct DingTalkResponse {
    errcode: i64,
    errmsg: String,
}

pub struct DingTalkPlatform {
    config: DingTalkConfig,
    client: Client,
}

impl DingTalkPlatform {
    pub fn new(config: DingTalkConfig) -> Self {
        Self {
            config,
            client: Client::new(),
        }
    }

    pub fn from_env() -> Self {
        let access_token = std::env::var("AGENT_DINGTALK_TOKEN").unwrap_or_default();
        let secret = std::env::var("AGENT_DINGTALK_SECRET").unwrap_or_default();
        Self::new(DingTalkConfig {
            access_token,
            secret,
        })
    }

    fn sign_url(&self) -> String {
        if self.config.secret.is_empty() {
            return format!(
                "https://oapi.dingtalk.com/robot/send?access_token={}",
                self.config.access_token
            );
        }

        let timestamp = chrono::Utc::now().timestamp_millis();
        let string_to_sign = format!("{}\n{}", timestamp, self.config.secret);

        let mut mac = HmacSha256::new_from_slice(self.config.secret.as_bytes())
            .expect("HMAC key length valid");
        mac.update(string_to_sign.as_bytes());
        let result = mac.finalize();
        let sign = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, result.into_bytes());
        let sign_encoded = urlencoding::encode(&sign);

        format!(
            "https://oapi.dingtalk.com/robot/send?access_token={}&timestamp={}&sign={}",
            self.config.access_token, timestamp, sign_encoded
        )
    }

    pub fn verify_signature(&self, timestamp: &str, sign: &str) -> bool {
        if self.config.secret.is_empty() {
            return true;
        }

        let string_to_sign = format!("{}\n{}", timestamp, self.config.secret);
        let mut mac = HmacSha256::new_from_slice(self.config.secret.as_bytes())
            .expect("HMAC key length valid");
        mac.update(string_to_sign.as_bytes());
        let result = mac.finalize();
        let expected = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, result.into_bytes());
        let decoded_sign = urlencoding::decode(sign).unwrap_or_else(|_| sign.into());

        expected == decoded_sign
    }

    async fn send_via_session_webhook(&self, webhook_url: &str, text: &str, msg_type: &str) -> Result<()> {
        let body = match msg_type {
            "markdown" => DingTalkSendBody {
                msgtype: "markdown".into(),
                text: DingTalkSendText { content: String::new() },
                markdown: Some(DingTalkSendMarkdown {
                    title: text.lines().next().unwrap_or("Agent Reply").to_string(),
                    text: text.to_string(),
                }),
                at: None,
            },
            _ => DingTalkSendBody {
                msgtype: "text".into(),
                text: DingTalkSendText { content: text.to_string() },
                markdown: None,
                at: None,
            },
        };

        let resp = self.client
            .post(webhook_url)
            .json(&body)
            .send()
            .await
            .map_err(|e| AgentError::Other(format!("钉钉 sessionWebhook 发送失败: {}", e)))?;

        let result: DingTalkResponse = resp.json().await
            .map_err(|e| AgentError::Other(format!("钉钉响应解析失败: {}", e)))?;

        if result.errcode != 0 {
            warn!("[dingtalk] send error: {} ({})", result.errmsg, result.errcode);
            return Err(AgentError::Other(format!("钉钉发送失败: {} ({})", result.errmsg, result.errcode)));
        }

        debug!("[dingtalk] reply sent via sessionWebhook");
        Ok(())
    }
}

#[async_trait]
impl Platform for DingTalkPlatform {
    fn name(&self) -> &str {
        "dingtalk"
    }

    fn is_enabled(&self) -> bool {
        !self.config.access_token.is_empty()
    }

    async fn parse_incoming(&self, _headers: &[(String, String)], body: &[u8]) -> Result<Vec<GatewayMessage>> {
        let callback: DingTalkCallback = serde_json::from_slice(body)
            .map_err(|e| AgentError::Other(format!("钉钉回调解析失败: {}", e)))?;

        let text = callback
            .text
            .and_then(|t| t.content)
            .unwrap_or_default()
            .trim()
            .to_string();

        if text.is_empty() {
            return Ok(Vec::new());
        }

        let chat_type = match callback.conversation_type.as_deref() {
            Some("1") => ChatType::Private,
            _ => ChatType::Group,
        };

        let msg = GatewayMessage {
            platform: "dingtalk".into(),
            chat_id: callback.conversation_id.unwrap_or_default(),
            user_id: callback.sender_id.unwrap_or_default(),
            user_name: callback.sender_nick.unwrap_or_default(),
            text,
            message_id: callback.msg_id.unwrap_or_default(),
            chat_type,
            reply_token: callback.session_webhook,
            raw: serde_json::from_slice(body).unwrap_or(Value::Null),
        };

        Ok(vec![msg])
    }

    async fn send_reply(&self, reply: &GatewayReply, original: &GatewayMessage) -> Result<()> {
        if let Some(ref webhook_url) = original.reply_token {
            return self.send_via_session_webhook(
                webhook_url,
                &reply.text,
                match reply.msg_type {
                    crate::gateway::message::ReplyType::Markdown => "markdown",
                    _ => "text",
                },
            ).await;
        }

        self.send_outbound(&OutboundMessage {
            msg_type: match reply.msg_type {
                crate::gateway::message::ReplyType::Markdown => crate::gateway::message::OutboundType::Markdown,
                _ => crate::gateway::message::OutboundType::Text,
            },
            content: reply.text.clone(),
            at_user_ids: vec![original.user_id.clone()],
            at_all: false,
        }).await
    }

    async fn send_outbound(&self, msg: &OutboundMessage) -> Result<()> {
        let url = self.sign_url();

        let body = match msg.msg_type {
            crate::gateway::message::OutboundType::Markdown => DingTalkSendBody {
                msgtype: "markdown".into(),
                text: DingTalkSendText { content: String::new() },
                markdown: Some(DingTalkSendMarkdown {
                    title: msg.content.lines().next().unwrap_or("Agent").to_string(),
                    text: msg.content.clone(),
                }),
                at: Some(DingTalkAt {
                    at_user_ids: msg.at_user_ids.clone(),
                    is_at_all: msg.at_all,
                }),
            },
            _ => DingTalkSendBody {
                msgtype: "text".into(),
                text: DingTalkSendText { content: msg.content.clone() },
                markdown: None,
                at: Some(DingTalkAt {
                    at_user_ids: msg.at_user_ids.clone(),
                    is_at_all: msg.at_all,
                }),
            },
        };

        let resp = self.client
            .post(&url)
            .json(&body)
            .send()
            .await
            .map_err(|e| AgentError::Other(format!("钉钉发送失败: {}", e)))?;

        let result: DingTalkResponse = resp.json().await
            .map_err(|e| AgentError::Other(format!("钉钉响应解析失败: {}", e)))?;

        if result.errcode != 0 {
            return Err(AgentError::Other(format!("钉钉发送失败: {} ({})", result.errmsg, result.errcode)));
        }

        Ok(())
    }

    fn verify_challenge(&self, _body: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_url_format() {
        let platform = DingTalkPlatform::new(DingTalkConfig {
            access_token: "test_token".into(),
            secret: "test_secret".into(),
        });
        let url = platform.sign_url();
        assert!(url.contains("access_token=test_token"));
        assert!(url.contains("timestamp="));
        assert!(url.contains("sign="));
    }

    #[test]
    fn sign_url_no_secret() {
        let platform = DingTalkPlatform::new(DingTalkConfig {
            access_token: "test_token".into(),
            secret: String::new(),
        });
        let url = platform.sign_url();
        assert!(url.contains("access_token=test_token"));
        assert!(!url.contains("sign="));
    }

    #[test]
    fn verify_signature_correct() {
        let platform = DingTalkPlatform::new(DingTalkConfig {
            access_token: "test".into(),
            secret: "my_secret".into(),
        });
        let timestamp = "1234567890000";
        let string_to_sign = format!("{}\n{}", timestamp, "my_secret");
        let mut mac = HmacSha256::new_from_slice(b"my_secret").unwrap();
        mac.update(string_to_sign.as_bytes());
        let result = mac.finalize();
        let sign = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, result.into_bytes());

        assert!(platform.verify_signature(timestamp, &sign));
    }

    #[test]
    fn verify_signature_wrong() {
        let platform = DingTalkPlatform::new(DingTalkConfig {
            access_token: "test".into(),
            secret: "my_secret".into(),
        });
        assert!(!platform.verify_signature("123", "wrong_sign"));
    }

    #[test]
    fn verify_signature_no_secret_always_true() {
        let platform = DingTalkPlatform::new(DingTalkConfig {
            access_token: "test".into(),
            secret: String::new(),
        });
        assert!(platform.verify_signature("123", "anything"));
    }

    #[tokio::test]
    async fn parse_incoming_valid() {
        let platform = DingTalkPlatform::new(DingTalkConfig {
            access_token: "test".into(),
            secret: String::new(),
        });
        let body = serde_json::json!({
            "msgId": "msg_123",
            "conversationId": "cid_456",
            "conversationType": "2",
            "senderId": "user_789",
            "senderNick": "Alice",
            "msgtype": "text",
            "text": {"content": " @bot hello"},
            "sessionWebhook": "https://oapi.dingtalk.com/robot/sendBySession?session=abc",
            "isInAtList": true
        });
        let body_bytes = serde_json::to_vec(&body).unwrap();
        let msgs = platform.parse_incoming(&[], &body_bytes).await.unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].text, "@bot hello");
        assert_eq!(msgs[0].platform, "dingtalk");
        assert_eq!(msgs[0].chat_type, ChatType::Group);
        assert!(msgs[0].reply_token.is_some());
    }

    #[tokio::test]
    async fn parse_incoming_empty_text() {
        let platform = DingTalkPlatform::new(DingTalkConfig {
            access_token: "test".into(),
            secret: String::new(),
        });
        let body = serde_json::json!({
            "msgId": "msg_123",
            "msgtype": "text",
            "text": {"content": ""}
        });
        let body_bytes = serde_json::to_vec(&body).unwrap();
        let msgs = platform.parse_incoming(&[], &body_bytes).await.unwrap();
        assert!(msgs.is_empty());
    }

    #[test]
    fn enabled_with_token() {
        let p = DingTalkPlatform::new(DingTalkConfig {
            access_token: "token".into(),
            secret: String::new(),
        });
        assert!(p.is_enabled());
    }

    #[test]
    fn disabled_without_token() {
        let p = DingTalkPlatform::new(DingTalkConfig {
            access_token: String::new(),
            secret: String::new(),
        });
        assert!(!p.is_enabled());
    }
}
