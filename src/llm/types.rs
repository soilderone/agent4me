use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
}

impl TokenUsage {
    pub fn add(&mut self, other: &TokenUsage) {
        self.prompt_tokens += other.prompt_tokens;
        self.completion_tokens += other.completion_tokens;
        self.total_tokens += other.total_tokens;
    }

    pub fn is_empty(&self) -> bool {
        self.total_tokens == 0
    }
}

#[derive(Debug, Clone)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: serde_json::Value,
}

#[derive(Debug, Clone)]
pub struct LlmResponse {
    pub content: Option<String>,
    pub tool_calls: Option<Vec<ToolCall>>,
    pub raw_message: serde_json::Value,
    pub usage: TokenUsage,
    pub finish_reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct StreamChunk {
    pub delta_content: Option<String>,
    pub delta_tool_calls: Option<Vec<StreamToolCall>>,
    pub finish_reason: Option<String>,
    pub usage: Option<TokenUsage>,
}

#[derive(Debug, Clone)]
pub struct StreamToolCall {
    pub index: usize,
    pub id: Option<String>,
    pub name: Option<String>,
    pub arguments: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_usage_default_is_empty() {
        let usage = TokenUsage::default();
        assert!(usage.is_empty());
        assert_eq!(usage.prompt_tokens, 0);
        assert_eq!(usage.completion_tokens, 0);
        assert_eq!(usage.total_tokens, 0);
    }

    #[test]
    fn token_usage_add_accumulates() {
        let mut a = TokenUsage {
            prompt_tokens: 10,
            completion_tokens: 20,
            total_tokens: 30,
        };
        let b = TokenUsage {
            prompt_tokens: 5,
            completion_tokens: 15,
            total_tokens: 20,
        };
        a.add(&b);
        assert_eq!(a.prompt_tokens, 15);
        assert_eq!(a.completion_tokens, 35);
        assert_eq!(a.total_tokens, 50);
    }

    #[test]
    fn token_usage_clone() {
        let usage = TokenUsage {
            prompt_tokens: 100,
            completion_tokens: 200,
            total_tokens: 300,
        };
        let cloned = usage.clone();
        assert_eq!(cloned.prompt_tokens, 100);
        assert_eq!(cloned.total_tokens, 300);
        assert!(!cloned.is_empty());
    }

    #[test]
    fn tool_call_construction() {
        let tc = ToolCall {
            id: "call_123".to_string(),
            name: "calculator".to_string(),
            arguments: serde_json::json!({"expression": "2+2"}),
        };
        assert_eq!(tc.id, "call_123");
        assert_eq!(tc.name, "calculator");
        assert_eq!(tc.arguments["expression"], "2+2");
    }

    #[test]
    fn llm_response_content_extraction() {
        let resp = LlmResponse {
            content: Some("hello world".to_string()),
            tool_calls: None,
            raw_message: serde_json::json!({}),
            usage: TokenUsage::default(),
            finish_reason: Some("stop".to_string()),
        };
        assert_eq!(resp.content.as_deref(), Some("hello world"));
        assert!(resp.tool_calls.is_none());
        assert_eq!(resp.finish_reason.as_deref(), Some("stop"));

        let empty = LlmResponse {
            content: None,
            tool_calls: Some(vec![]),
            raw_message: serde_json::json!({}),
            usage: TokenUsage::default(),
            finish_reason: None,
        };
        assert!(empty.content.is_none());
        assert!(empty.tool_calls.unwrap().is_empty());
    }
}
