use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayMessage {
    pub platform: String,
    pub chat_id: String,
    pub user_id: String,
    pub user_name: String,
    pub text: String,
    pub message_id: String,
    pub chat_type: ChatType,
    pub reply_token: Option<String>,
    pub raw: serde_json::Value,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ChatType {
    Private,
    Group,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayReply {
    pub chat_id: String,
    pub text: String,
    pub msg_type: ReplyType,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ReplyType {
    Text,
    Markdown,
}

impl GatewayReply {
    pub fn text(chat_id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            chat_id: chat_id.into(),
            text: text.into(),
            msg_type: ReplyType::Text,
        }
    }

    pub fn markdown(chat_id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            chat_id: chat_id.into(),
            text: text.into(),
            msg_type: ReplyType::Markdown,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutboundMessage {
    pub msg_type: OutboundType,
    pub content: String,
    pub at_user_ids: Vec<String>,
    pub at_all: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum OutboundType {
    Text,
    Markdown,
}

impl Default for OutboundMessage {
    fn default() -> Self {
        Self {
            msg_type: OutboundType::Text,
            content: String::new(),
            at_user_ids: Vec::new(),
            at_all: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_message_serde() {
        let msg = GatewayMessage {
            platform: "dingtalk".into(),
            chat_id: "cid_123".into(),
            user_id: "user_456".into(),
            user_name: "Alice".into(),
            text: "hello".into(),
            message_id: "msg_789".into(),
            chat_type: ChatType::Group,
            reply_token: Some("https://example.com/reply".into()),
            raw: serde_json::json!({"foo": "bar"}),
        };
        let json = serde_json::to_string(&msg).unwrap();
        let parsed: GatewayMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.platform, "dingtalk");
        assert_eq!(parsed.chat_type, ChatType::Group);
    }

    #[test]
    fn reply_text() {
        let r = GatewayReply::text("cid", "hello");
        assert_eq!(r.msg_type, ReplyType::Text);
    }

    #[test]
    fn reply_markdown() {
        let r = GatewayReply::markdown("cid", "# Title");
        assert_eq!(r.msg_type, ReplyType::Markdown);
    }
}
