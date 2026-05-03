use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;
use tracing::{debug, warn};

use crate::error::{AgentError, Result};
use crate::gateway::message::{ChatType, GatewayMessage, GatewayReply, OutboundMessage};
use crate::gateway::platforms::Platform;

#[derive(Debug, Clone)]
pub struct FeishuConfig {
    pub app_id: String,
    pub app_secret: String,
    pub verification_token: String,
}

struct TokenCache {
    token: String,
    expires_at: Instant,
}

pub struct FeishuPlatform {
    config: FeishuConfig,
    client: Client,
    token_cache: Arc<Mutex<Option<TokenCache>>>,
}

#[derive(Debug, Deserialize)]
struct FeishuEvent {
    schema: Option<String>,
    header: Option<FeishuEventHeader>,
    event: Option<Value>,
    challenge: Option<String>,
    token: Option<String>,
    #[serde(rename = "type")]
    event_type: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FeishuEventHeader {
    event_id: Option<String>,
    event_type: Option<String>,
    token: Option<String>,
    app_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FeishuEventMessage {
    message_id: Option<String>,
    chat_id: Option<String>,
    chat_type: Option<String>,
    message_type: Option<String>,
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FeishuEventSender {
    sender_id: Option<FeishuSenderId>,
}

#[derive(Debug, Deserialize)]
struct FeishuSenderId {
    open_id: Option<String>,
    user_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct FeishuTokenRequest {
    app_id: String,
    app_secret: String,
}

#[derive(Debug, Deserialize)]
struct FeishuTokenResponse {
    code: i64,
    msg: Option<String>,
    tenant_access_token: Option<String>,
    expire: Option<u64>,
}

#[derive(Debug, Serialize)]
struct FeishuSendRequest {
    receive_id: String,
    msg_type: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct FeishuSendResponse {
    code: i64,
    msg: Option<String>,
    data: Option<Value>,
}

#[derive(Debug, Serialize)]
struct FeishuReplyRequest {
    msg_type: String,
    content: String,
}

impl FeishuPlatform {
    pub fn new(config: FeishuConfig) -> Self {
        Self {
            config,
            client: Client::new(),
            token_cache: Arc::new(Mutex::new(None)),
        }
    }

    pub fn from_env() -> Self {
        let app_id = std::env::var("AGENT_FEISHU_APP_ID").unwrap_or_default();
        let app_secret = std::env::var("AGENT_FEISHU_APP_SECRET").unwrap_or_default();
        let verification_token = std::env::var("AGENT_FEISHU_VERIFICATION_TOKEN").unwrap_or_default();
        Self::new(FeishuConfig {
            app_id,
            app_secret,
            verification_token,
        })
    }

    async fn get_tenant_token(&self) -> Result<String> {
        {
            let cache = self.token_cache.lock().await;
            if let Some(ref tc) = *cache {
                if Instant::now() < tc.expires_at {
                    return Ok(tc.token.clone());
                }
            }
        }

        debug!("[feishu] Refreshing tenant_access_token");

        let resp = self.client
            .post("https://open.feishu.cn/open-apis/auth/v3/tenant_access_token/internal")
            .json(&FeishuTokenRequest {
                app_id: self.config.app_id.clone(),
                app_secret: self.config.app_secret.clone(),
            })
            .send()
            .await
            .map_err(|e| AgentError::Other(format!("飞书 token 请求失败: {}", e)))?;

        let result: FeishuTokenResponse = resp.json().await
            .map_err(|e| AgentError::Other(format!("飞书 token 解析失败: {}", e)))?;

        if result.code != 0 {
            return Err(AgentError::Other(format!(
                "飞书 token 获取失败: {} ({})",
                result.msg.unwrap_or_default(),
                result.code
            )));
        }

        let token = result.tenant_access_token.unwrap_or_default();
        let expire = result.expire.unwrap_or(7200);

        let mut cache = self.token_cache.lock().await;
        *cache = Some(TokenCache {
            token: token.clone(),
            expires_at: Instant::now() + Duration::from_secs(expire.saturating_sub(300)),
        });

        Ok(token)
    }

    fn extract_text_from_content(content_str: &str) -> String {
        let parsed: Value = serde_json::from_str(content_str).unwrap_or(Value::Null);
        if let Some(text) = parsed.get("text").and_then(|t| t.as_str()) {
            text.trim().to_string()
        } else {
            content_str.to_string()
        }
    }

    async fn send_message_api(
        &self,
        chat_id: &str,
        text: &str,
        msg_type: &str,
        reply_to: Option<&str>,
    ) -> Result<()> {
        let token = self.get_tenant_token().await?;

        let content_obj = match msg_type {
            "interactive" => serde_json::json!({
                "elements": [{"tag": "markdown", "content": text}]
            }),
            _ => serde_json::json!({"text": text}),
        };
        let content_str = serde_json::to_string(&content_obj).unwrap_or_default();

        if let Some(msg_id) = reply_to {
            let url = format!(
                "https://open.feishu.cn/open-apis/im/v1/messages/{}/reply",
                msg_id
            );
            self.do_send(&url, &token, &FeishuReplyRequest {
                msg_type: msg_type.to_string(),
                content: content_str,
            }).await
        } else {
            let url = "https://open.feishu.cn/open-apis/im/v1/messages?receive_id_type=chat_id";
            self.do_send(&url, &token, &FeishuSendRequest {
                receive_id: chat_id.to_string(),
                msg_type: msg_type.to_string(),
                content: content_str,
            }).await
        }
    }

    async fn do_send<S: Serialize>(&self, url: &str, token: &str, body: &S) -> Result<()> {
        let resp = self.client
            .post(url)
            .header("Authorization", format!("Bearer {}", token))
            .header("Content-Type", "application/json; charset=utf-8")
            .json(body)
            .send()
            .await
            .map_err(|e| AgentError::Other(format!("飞书发送失败: {}", e)))?;

        let result: FeishuSendResponse = resp.json().await
            .map_err(|e| AgentError::Other(format!("飞书响应解析失败: {}", e)))?;

        if result.code != 0 {
            warn!("[feishu] send error: {} ({})", result.msg.unwrap_or_default(), result.code);
            return Err(AgentError::Other(format!(
                "飞书发送失败: {} ({})",
                result.msg.unwrap_or_default(),
                result.code
            )));
        }

        debug!("[feishu] message sent");
        Ok(())
    }
}

#[async_trait]
impl Platform for FeishuPlatform {
    fn name(&self) -> &str {
        "feishu"
    }

    fn is_enabled(&self) -> bool {
        !self.config.app_id.is_empty() && !self.config.app_secret.is_empty()
    }

    async fn parse_incoming(&self, _headers: &[(String, String)], body: &[u8]) -> Result<Vec<GatewayMessage>> {
        let event: FeishuEvent = serde_json::from_slice(body)
            .map_err(|e| AgentError::Other(format!("飞书事件解析失败: {}", e)))?;

        if event.challenge.is_some() {
            return Ok(Vec::new());
        }

        let event_data = match event.event {
            Some(e) => e,
            None => return Ok(Vec::new()),
        };

        let message: FeishuEventMessage = serde_json::from_value(event_data.get("message").cloned().unwrap_or(Value::Null))
            .unwrap_or(FeishuEventMessage {
                message_id: None,
                chat_id: None,
                chat_type: None,
                message_type: None,
                content: None,
            });

        let sender: FeishuEventSender = serde_json::from_value(event_data.get("sender").cloned().unwrap_or(Value::Null))
            .unwrap_or(FeishuEventSender { sender_id: None });

        let text = message
            .content
            .as_deref()
            .map(Self::extract_text_from_content)
            .unwrap_or_default();

        if text.is_empty() {
            return Ok(Vec::new());
        }

        let chat_type = match message.chat_type.as_deref() {
            Some("p2p") => ChatType::Private,
            _ => ChatType::Group,
        };

        let user_id = sender
            .sender_id
            .and_then(|id| id.open_id.or(id.user_id))
            .unwrap_or_default();

        let msg = GatewayMessage {
            platform: "feishu".into(),
            chat_id: message.chat_id.unwrap_or_default(),
            user_id,
            user_name: String::new(),
            text,
            message_id: message.message_id.unwrap_or_default(),
            chat_type,
            reply_token: None,
            raw: serde_json::from_slice(body).unwrap_or(Value::Null),
        };

        Ok(vec![msg])
    }

    async fn send_reply(&self, reply: &GatewayReply, original: &GatewayMessage) -> Result<()> {
        let msg_type = match reply.msg_type {
            crate::gateway::message::ReplyType::Markdown => "interactive",
            _ => "text",
        };
        self.send_message_api(
            &original.chat_id,
            &reply.text,
            msg_type,
            Some(&original.message_id),
        ).await
    }

    async fn send_outbound(&self, msg: &OutboundMessage) -> Result<()> {
        let msg_type = match msg.msg_type {
            crate::gateway::message::OutboundType::Markdown => "interactive",
            _ => "text",
        };
        self.send_message_api(&msg.content, &msg.content, msg_type, None).await
    }

    fn verify_challenge(&self, body: &[u8]) -> Option<Vec<u8>> {
        let event: FeishuEvent = serde_json::from_slice(body).ok()?;

        if event.event_type.as_deref() == Some("url_verification") {
            if let Some(challenge) = &event.challenge {
                let token = event.token.as_deref().unwrap_or("");
                if !self.config.verification_token.is_empty() && token != self.config.verification_token {
                    warn!("[feishu] challenge token mismatch");
                    return None;
                }
                let response = serde_json::json!({"challenge": challenge});
                return Some(serde_json::to_vec(&response).unwrap_or_default());
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_text_simple() {
        let text = FeishuPlatform::extract_text_from_content("{\"text\":\"hello world\"}");
        assert_eq!(text, "hello world");
    }

    #[test]
    fn extract_text_with_mention() {
        let text = FeishuPlatform::extract_text_from_content(
            "{\"text\":\"@_user_1 what is Rust?\"}",
        );
        assert!(text.contains("Rust"));
    }

    #[test]
    fn enabled_with_credentials() {
        let p = FeishuPlatform::new(FeishuConfig {
            app_id: "cli_123".into(),
            app_secret: "secret".into(),
            verification_token: String::new(),
        });
        assert!(p.is_enabled());
    }

    #[test]
    fn disabled_without_credentials() {
        let p = FeishuPlatform::new(FeishuConfig {
            app_id: String::new(),
            app_secret: String::new(),
            verification_token: String::new(),
        });
        assert!(!p.is_enabled());
    }

    #[test]
    fn verify_challenge_valid() {
        let p = FeishuPlatform::new(FeishuConfig {
            app_id: "test".into(),
            app_secret: "test".into(),
            verification_token: "my_token".into(),
        });
        let body = serde_json::json!({
            "challenge": "abc123",
            "token": "my_token",
            "type": "url_verification"
        });
        let body_bytes = serde_json::to_vec(&body).unwrap();
        let resp = p.verify_challenge(&body_bytes);
        assert!(resp.is_some());
        let resp_json: Value = serde_json::from_slice(&resp.unwrap()).unwrap();
        assert_eq!(resp_json["challenge"], "abc123");
    }

    #[test]
    fn verify_challenge_wrong_token() {
        let p = FeishuPlatform::new(FeishuConfig {
            app_id: "test".into(),
            app_secret: "test".into(),
            verification_token: "correct_token".into(),
        });
        let body = serde_json::json!({
            "challenge": "abc123",
            "token": "wrong_token",
            "type": "url_verification"
        });
        let body_bytes = serde_json::to_vec(&body).unwrap();
        assert!(p.verify_challenge(&body_bytes).is_none());
    }

    #[test]
    fn verify_challenge_not_challenge() {
        let p = FeishuPlatform::new(FeishuConfig {
            app_id: "test".into(),
            app_secret: "test".into(),
            verification_token: String::new(),
        });
        let body = serde_json::json!({"event": {}});
        let body_bytes = serde_json::to_vec(&body).unwrap();
        assert!(p.verify_challenge(&body_bytes).is_none());
    }

    #[tokio::test]
    async fn parse_incoming_event() {
        let p = FeishuPlatform::new(FeishuConfig {
            app_id: "test".into(),
            app_secret: "test".into(),
            verification_token: String::new(),
        });
        let body = serde_json::json!({
            "schema": "2.0",
            "header": {
                "event_id": "evt_123",
                "event_type": "im.message.receive_v1",
                "token": "verify_token",
                "app_id": "cli_test"
            },
            "event": {
                "sender": {
                    "sender_id": {
                        "open_id": "ou_abc",
                        "user_id": "uid_def"
                    },
                    "sender_type": "user"
                },
                "message": {
                    "message_id": "om_456",
                    "chat_id": "oc_789",
                    "chat_type": "group",
                    "message_type": "text",
                    "content": "{\"text\":\"hello bot\"}"
                }
            }
        });
        let body_bytes = serde_json::to_vec(&body).unwrap();
        let msgs = p.parse_incoming(&[], &body_bytes).await.unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].text, "hello bot");
        assert_eq!(msgs[0].platform, "feishu");
        assert_eq!(msgs[0].chat_id, "oc_789");
        assert_eq!(msgs[0].user_id, "ou_abc");
    }

    #[tokio::test]
    async fn parse_incoming_challenge_skipped() {
        let p = FeishuPlatform::new(FeishuConfig {
            app_id: "test".into(),
            app_secret: "test".into(),
            verification_token: String::new(),
        });
        let body = serde_json::json!({
            "challenge": "abc",
            "token": "tok",
            "type": "url_verification"
        });
        let body_bytes = serde_json::to_vec(&body).unwrap();
        let msgs = p.parse_incoming(&[], &body_bytes).await.unwrap();
        assert!(msgs.is_empty());
    }
}
