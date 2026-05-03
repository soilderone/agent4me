use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::{debug, warn};

use crate::error::{AgentError, Result};
use crate::gateway::message::{ChatType, GatewayMessage, GatewayReply, OutboundMessage};
use crate::gateway::platforms::Platform;

#[derive(Debug, Clone)]
pub struct WeComConfig {
    pub key: String,
    pub token: String,
    pub encoding_aes_key: String,
    pub corp_id: String,
}

#[derive(Debug, Serialize)]
struct WeComSendBody {
    msgtype: String,
    text: Option<WeComTextContent>,
    markdown: Option<WeComMarkdownContent>,
    #[serde(rename = "mentioned_list")]
    mentioned_list: Option<Vec<String>>,
    #[serde(rename = "mentioned_mobile_list")]
    mentioned_mobile_list: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
struct WeComTextContent {
    content: String,
}

#[derive(Debug, Serialize)]
struct WeComMarkdownContent {
    content: String,
}

#[derive(Debug, Deserialize)]
struct WeComResponse {
    errcode: i64,
    errmsg: String,
}

#[derive(Debug, Deserialize)]
struct WeComXmlCallback {
    #[serde(rename = "Encrypt")]
    encrypt: Option<String>,
    #[serde(rename = "ToUserName")]
    to_user_name: Option<String>,
    #[serde(rename = "AgentID")]
    agent_id: Option<String>,
}

pub struct WeComPlatform {
    config: WeComConfig,
    client: Client,
}

impl WeComPlatform {
    pub fn new(config: WeComConfig) -> Self {
        Self {
            config,
            client: Client::new(),
        }
    }

    pub fn from_env() -> Self {
        let key = std::env::var("AGENT_WECOM_KEY").unwrap_or_default();
        let token = std::env::var("AGENT_WECOM_TOKEN").unwrap_or_default();
        let encoding_aes_key = std::env::var("AGENT_WECOM_ENCODING_AES_KEY").unwrap_or_default();
        let corp_id = std::env::var("AGENT_WECOM_CORP_ID").unwrap_or_default();
        Self::new(WeComConfig {
            key,
            token,
            encoding_aes_key,
            corp_id,
        })
    }

    fn webhook_url(&self) -> String {
        format!(
            "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key={}",
            self.config.key
        )
    }

    pub fn verify_signature(&self, timestamp: &str, nonce: &str, encrypt: &str, provided_signature: &str) -> bool {
        if self.config.token.is_empty() {
            return true;
        }

        let mut parts = vec![self.config.token.as_str(), timestamp, nonce, encrypt];
        parts.sort();
        let joined = parts.join("");
        let computed = sha1_hex(&joined);

        computed == provided_signature
    }

    pub fn decrypt_message(&self, encrypted: &str) -> Result<String> {
        if self.config.encoding_aes_key.is_empty() {
            return Err(AgentError::Other("企微 AES Key 未配置".into()));
        }

        let aes_key_b64 = format!("{}=", self.config.encoding_aes_key);
        let aes_key = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &aes_key_b64)
            .map_err(|e| AgentError::Other(format!("AES Key Base64 解码失败: {}", e)))?;

        let encrypted_bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, encrypted)
            .map_err(|e| AgentError::Other(format!("消息 Base64 解码失败: {}", e)))?;

        use aes::Aes256;
        use cbc::{Decryptor, cipher::{BlockDecryptMut, KeyIvInit}};
        type Aes256CbcDec = Decryptor<Aes256>;

        let iv = &aes_key[..16];
        let decryptor = Aes256CbcDec::new_from_slices(aes_key.as_slice(), iv)
            .map_err(|e| AgentError::Other(format!("AES 初始化失败: {}", e)))?;

        let mut buf = encrypted_bytes.clone();
        let decrypted = decryptor.decrypt_padded_mut::<cbc::cipher::block_padding::Pkcs7>(&mut buf)
            .map_err(|e| AgentError::Other(format!("AES 解密失败: {}", e)))?;

        let content = String::from_utf8_lossy(decrypted).to_string();

        let corp_id_end = content.len();
        if corp_id_end < self.config.corp_id.len() {
            return Ok(content);
        }

        let tail = &content[corp_id_end - self.config.corp_id.len()..];
        if tail == self.config.corp_id {
            let msg_len_end = corp_id_end - self.config.corp_id.len();
            if msg_len_end >= 4 {
                let xml_start = 16 + 4;
                if xml_start < msg_len_end {
                    let xml_content = &content[xml_start..msg_len_end];
                    return Ok(xml_content.to_string());
                }
            }
        }

        Ok(content)
    }

    fn extract_text_from_xml(xml: &str) -> String {
        if let Some(start) = xml.find("<Content><![CDATA[") {
            let content_start = start + "<Content><![CDATA[".len();
            if let Some(end) = xml[content_start..].find("]]></Content>") {
                return xml[content_start..content_start + end].trim().to_string();
            }
        }

        if let Some(start) = xml.find("<Content>") {
            let content_start = start + "<Content>".len();
            if let Some(end) = xml[content_start..].find("</Content>") {
                return xml[content_start..content_start + end].trim().to_string();
            }
        }

        String::new()
    }

    fn extract_from_user_from_xml(xml: &str) -> String {
        if let Some(start) = xml.find("<FromUserName><![CDATA[") {
            let s = start + "<FromUserName><![CDATA[".len();
            if let Some(end) = xml[s..].find("]]></FromUserName>") {
                return xml[s..s + end].to_string();
            }
        }
        String::new()
    }
}

fn sha1_hex(input: &str) -> String {
    use sha1::Sha1;
    use sha1::Digest;
    let hash = Sha1::digest(input.as_bytes());
    hex::encode(hash)
}

fn sha256_hex(input: &str) -> String {
    use sha2::Digest;
    let hash = sha2::Sha256::digest(input.as_bytes());
    hex::encode(hash)
}

#[async_trait]
impl Platform for WeComPlatform {
    fn name(&self) -> &str {
        "wecom"
    }

    fn is_enabled(&self) -> bool {
        !self.config.key.is_empty()
    }

    fn is_bidirectional(&self) -> bool {
        !self.config.encoding_aes_key.is_empty() && !self.config.token.is_empty()
    }

    async fn parse_incoming(&self, _headers: &[(String, String)], body: &[u8]) -> Result<Vec<GatewayMessage>> {
        let body_str = String::from_utf8_lossy(body);

        let encrypt = extract_xml_value(&body_str, "Encrypt");

        let xml_content = if let Some(enc) = encrypt {
            self.decrypt_message(&enc)?
        } else {
            body_str.to_string()
        };

        let text = Self::extract_text_from_xml(&xml_content);
        if text.is_empty() {
            return Ok(Vec::new());
        }

        let from_user = Self::extract_from_user_from_xml(&xml_content);

        let msg = GatewayMessage {
            platform: "wecom".into(),
            chat_id: "wecom_group".into(),
            user_id: from_user,
            user_name: String::new(),
            text,
            message_id: String::new(),
            chat_type: ChatType::Group,
            reply_token: None,
            raw: serde_json::json!({"xml": xml_content}),
        };

        Ok(vec![msg])
    }

    async fn send_reply(&self, reply: &GatewayReply, _original: &GatewayMessage) -> Result<()> {
        self.send_outbound(&OutboundMessage {
            msg_type: match reply.msg_type {
                crate::gateway::message::ReplyType::Markdown => crate::gateway::message::OutboundType::Markdown,
                _ => crate::gateway::message::OutboundType::Text,
            },
            content: reply.text.clone(),
            at_user_ids: Vec::new(),
            at_all: false,
        }).await
    }

    async fn send_outbound(&self, msg: &OutboundMessage) -> Result<()> {
        let url = self.webhook_url();

        let body = match msg.msg_type {
            crate::gateway::message::OutboundType::Markdown => WeComSendBody {
                msgtype: "markdown".into(),
                text: None,
                markdown: Some(WeComMarkdownContent {
                    content: msg.content.clone(),
                }),
                mentioned_list: None,
                mentioned_mobile_list: None,
            },
            _ => WeComSendBody {
                msgtype: "text".into(),
                text: Some(WeComTextContent {
                    content: msg.content.clone(),
                }),
                markdown: None,
                mentioned_list: if msg.at_user_ids.is_empty() { None } else { Some(msg.at_user_ids.clone()) },
                mentioned_mobile_list: None,
            },
        };

        let resp = self.client
            .post(&url)
            .json(&body)
            .send()
            .await
            .map_err(|e| AgentError::Other(format!("企微发送失败: {}", e)))?;

        let result: WeComResponse = resp.json().await
            .map_err(|e| AgentError::Other(format!("企微响应解析失败: {}", e)))?;

        if result.errcode != 0 {
            warn!("[wecom] send error: {} ({})", result.errmsg, result.errcode);
            return Err(AgentError::Other(format!("企微发送失败: {} ({})", result.errmsg, result.errcode)));
        }

        debug!("[wecom] message sent");
        Ok(())
    }

    fn verify_challenge(&self, body: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

fn extract_xml_value(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{}><![CDATA[", tag);
    let close = format!("]]></{}>", tag);
    let start = xml.find(&open)?;
    let content_start = start + open.len();
    let end = xml[content_start..].find(&close)?;
    Some(xml[content_start..content_start + end].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_text_from_xml_cdata() {
        let xml = "<xml><Content><![CDATA[hello world]]></Content></xml>";
        assert_eq!(WeComPlatform::extract_text_from_xml(xml), "hello world");
    }

    #[test]
    fn extract_text_from_xml_plain() {
        let xml = "<xml><Content>hello</Content></xml>";
        assert_eq!(WeComPlatform::extract_text_from_xml(xml), "hello");
    }

    #[test]
    fn extract_text_from_xml_empty() {
        assert_eq!(WeComPlatform::extract_text_from_xml("<xml></xml>"), "");
    }

    #[test]
    fn extract_xml_value_cdata() {
        let xml = "<xml><Encrypt><![CDATA[abc123]]></Encrypt></xml>";
        assert_eq!(extract_xml_value(xml, "Encrypt"), Some("abc123".into()));
    }

    #[test]
    fn extract_from_user() {
        let xml = "<xml><FromUserName><![CDATA[UserID001]]></FromUserName></xml>";
        assert_eq!(WeComPlatform::extract_from_user_from_xml(xml), "UserID001");
    }

    #[test]
    fn webhook_url_format() {
        let p = WeComPlatform::new(WeComConfig {
            key: "my_key".into(),
            token: String::new(),
            encoding_aes_key: String::new(),
            corp_id: String::new(),
        });
        assert_eq!(p.webhook_url(), "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=my_key");
    }

    #[test]
    fn enabled_with_key() {
        let p = WeComPlatform::new(WeComConfig {
            key: "key".into(),
            token: String::new(),
            encoding_aes_key: String::new(),
            corp_id: String::new(),
        });
        assert!(p.is_enabled());
    }

    #[test]
    fn disabled_without_key() {
        let p = WeComPlatform::new(WeComConfig {
            key: String::new(),
            token: String::new(),
            encoding_aes_key: String::new(),
            corp_id: String::new(),
        });
        assert!(!p.is_enabled());
    }

    #[test]
    fn bidirectional_needs_aes_key() {
        let p = WeComPlatform::new(WeComConfig {
            key: "key".into(),
            token: "token".into(),
            encoding_aes_key: String::new(),
            corp_id: String::new(),
        });
        assert!(!p.is_bidirectional());
    }

    #[test]
    fn verify_signature_matches() {
        let p = WeComPlatform::new(WeComConfig {
            key: "key".into(),
            token: "test_token".into(),
            encoding_aes_key: String::new(),
            corp_id: String::new(),
        });
        let timestamp = "1234567890";
        let nonce = "nonce";
        let encrypt = "encrypted_data";
        let mut parts = vec!["test_token", timestamp, nonce, encrypt];
        parts.sort();
        let computed = sha1_hex(&parts.join(""));
        assert!(p.verify_signature(timestamp, nonce, encrypt, &computed));
    }

    #[test]
    fn verify_signature_mismatch() {
        let p = WeComPlatform::new(WeComConfig {
            key: "key".into(),
            token: "test_token".into(),
            encoding_aes_key: String::new(),
            corp_id: String::new(),
        });
        assert!(!p.verify_signature("123", "nonce", "enc", "wrong_signature"));
    }

    #[test]
    fn verify_signature_empty_token() {
        let p = WeComPlatform::new(WeComConfig {
            key: "key".into(),
            token: String::new(),
            encoding_aes_key: String::new(),
            corp_id: String::new(),
        });
        assert!(p.verify_signature("123", "nonce", "enc", "anything"));
    }

    #[tokio::test]
    async fn parse_incoming_text_message() {
        let p = WeComPlatform::new(WeComConfig {
            key: "test".into(),
            token: String::new(),
            encoding_aes_key: String::new(),
            corp_id: String::new(),
        });
        let body = b"<xml><Content><![CDATA[hello bot]]></Content><FromUserName><![CDATA[user_123]]></FromUserName></xml>";
        let msgs = p.parse_incoming(&[], body).await.unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].text, "hello bot");
        assert_eq!(msgs[0].platform, "wecom");
        assert_eq!(msgs[0].user_id, "user_123");
    }
}
