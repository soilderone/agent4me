use std::time::Duration;

use futures::StreamExt;
use reqwest::Client;
use serde_json::{json, Value};
use tracing::debug;

use crate::error::{AgentError, Result};
use crate::llm::types::*;

const ANTHROPIC_VERSION: &str = "2023-06-01";

pub struct AnthropicAdapter {
    client: Client,
    api_key: String,
    base_url: String,
    model: String,
    timeout: u64,
    max_retries: u32,
}

impl AnthropicAdapter {
    pub fn new(api_key: &str, base_url: &str, model: &str, timeout: u64, max_retries: u32) -> Self {
        Self {
            client: Client::new(),
            api_key: api_key.to_string(),
            base_url: base_url.trim_end_matches('/').to_string(),
            model: model.to_string(),
            timeout,
            max_retries,
        }
    }

    pub async fn chat(
        &self,
        messages: Vec<Value>,
        system_prompt: Option<&str>,
        tools: Option<Vec<Value>>,
    ) -> Result<LlmResponse> {
        let payload = self.build_payload(messages, system_prompt, tools, false);

        let max_attempts = self.max_retries + 1;
        let mut last_error: Option<AgentError> = None;

        for attempt in 0..max_attempts {
            match self.send_request(&payload).await {
                Ok(resp) => return resp,
                Err(e) => {
                    let should_retry = matches!(&e, AgentError::Llm(msg)
                        if msg.contains("429") || msg.contains("529") || msg.contains("502") || msg.contains("503")
                    );

                    if should_retry && attempt + 1 < max_attempts {
                        let wait = 2u64.pow(attempt) as f64;
                        debug!("Anthropic retry {} after {:.1}s: {}", attempt + 1, wait, e);
                        tokio::time::sleep(Duration::from_secs_f64(wait)).await;
                        last_error = Some(e);
                        continue;
                    }
                    return Err(e);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| AgentError::Llm("Max retries exceeded".into())))
    }

    pub async fn stream(
        &self,
        messages: Vec<Value>,
        system_prompt: Option<&str>,
        tools: Option<Vec<Value>>,
        tx: tokio::sync::mpsc::Sender<StreamChunk>,
    ) -> Result<LlmResponse> {
        let payload = self.build_payload(messages, system_prompt, tools, true);

        let resp = self
            .client
            .post(format!("{}/messages", self.base_url))
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header("content-type", "application/json")
            .json(&payload)
            .timeout(Duration::from_secs(self.timeout * 2))
            .send()
            .await
            .map_err(|e| AgentError::Llm(format!("Anthropic stream request failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            return Err(AgentError::Llm(format!(
                "Anthropic HTTP {status}: {}",
                &text[..text.len().min(500)]
            )));
        }

        self.parse_anthropic_stream(resp, tx).await
    }

    fn build_payload(
        &self,
        messages: Vec<Value>,
        system_prompt: Option<&str>,
        tools: Option<Vec<Value>>,
        stream: bool,
    ) -> Value {
        let filtered: Vec<Value> = messages
            .into_iter()
            .filter(|m| {
                m.get("role").and_then(|r| r.as_str()) != Some("system")
            })
            .map(|mut m| {
                if m.get("role").and_then(|r| r.as_str()) == Some("tool") {
                    m["role"] = json!("user");
                }
                m
            })
            .collect();

        let mut payload = json!({
            "model": self.model,
            "messages": filtered,
            "max_tokens": 4096,
        });

        if stream {
            payload["stream"] = json!(true);
        }

        if let Some(sys) = system_prompt {
            payload["system"] = json!(sys);
        }

        if let Some(t) = tools {
            let anthropic_tools: Vec<Value> = t
                .iter()
                .filter_map(|tool| {
                    let func = tool.get("function")?;
                    Some(json!({
                        "name": func.get("name")?,
                        "description": func.get("description")?,
                        "input_schema": func.get("parameters").cloned().unwrap_or(json!({"type": "object"})),
                    }))
                })
                .collect();

            if !anthropic_tools.is_empty() {
                payload["tools"] = json!(anthropic_tools);
            }
        }

        payload
    }

    async fn send_request(&self, payload: &Value) -> Result<LlmResponse> {
        let resp = self
            .client
            .post(format!("{}/messages", self.base_url))
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header("content-type", "application/json")
            .json(payload)
            .timeout(Duration::from_secs(self.timeout))
            .send()
            .await
            .map_err(|e| AgentError::Llm(format!("Anthropic request failed: {e}")))?;

        let status = resp.status().as_u16();

        if status == 429 || status == 529 || status >= 500 {
            return Err(AgentError::Llm(format!("API returned {}", status)));
        }

        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(AgentError::Llm(format!(
                "Anthropic HTTP {}: {}",
                status,
                &text[..text.len().min(500)]
            )));
        }

        let data: Value = resp
            .json()
            .await
            .map_err(|e| AgentError::Llm(format!("Invalid Anthropic JSON: {e}")))?;

        self.parse_response(data)
    }

    fn parse_response(&self, data: Value) -> Result<LlmResponse> {
        let content_blocks = data
            .get("content")
            .and_then(|c| c.as_array())
            .cloned()
            .unwrap_or_default();

        let mut text_parts: Vec<String> = Vec::new();
        let mut tool_calls: Vec<ToolCall> = Vec::new();

        for block in &content_blocks {
            let block_type = block.get("type").and_then(|t| t.as_str()).unwrap_or("");

            match block_type {
                "text" => {
                    if let Some(text) = block.get("text").and_then(|t| t.as_str()) {
                        text_parts.push(text.to_string());
                    }
                }
                "tool_use" => {
                    let id = block
                        .get("id")
                        .and_then(|i| i.as_str())
                        .unwrap_or("unknown")
                        .to_string();
                    let name = block
                        .get("name")
                        .and_then(|n| n.as_str())
                        .unwrap_or("unknown")
                        .to_string();
                    let arguments = block
                        .get("input")
                        .cloned()
                        .unwrap_or(json!({}));

                    tool_calls.push(ToolCall {
                        id,
                        name,
                        arguments,
                    });
                }
                _ => {}
            }
        }

        let content = if text_parts.is_empty() {
            None
        } else {
            Some(text_parts.join(""))
        };

        let usage_data = data.get("usage");
        let usage = TokenUsage {
            prompt_tokens: usage_data
                .and_then(|u| u.get("input_tokens"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            completion_tokens: usage_data
                .and_then(|u| u.get("output_tokens"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            total_tokens: {
                let input = usage_data
                    .and_then(|u| u.get("input_tokens"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let output = usage_data
                    .and_then(|u| u.get("output_tokens"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                input + output
            },
        };

        let stop_reason = data
            .get("stop_reason")
            .and_then(|r| r.as_str())
            .map(String::from);

        let finish_reason = stop_reason.map(|r| match r.as_str() {
            "end_turn" => "stop".to_string(),
            "tool_use" => "tool_calls".to_string(),
            "max_tokens" => "length".to_string(),
            other => other.to_string(),
        });

        let raw_message = json!({
            "role": "assistant",
            "content": content,
        });

        debug!(
            "Anthropic response: {} text blocks, {} tool calls, {} tokens",
            text_parts.len(),
            tool_calls.len(),
            usage.total_tokens
        );

        Ok(LlmResponse {
            content,
            tool_calls: if tool_calls.is_empty() {
                None
            } else {
                Some(tool_calls)
            },
            raw_message,
            usage,
            finish_reason,
        })
    }

    pub fn extract_system_prompt(messages: &[Value]) -> (Option<String>, Vec<Value>) {
        let mut system = None;
        let mut rest = Vec::new();

        for msg in messages {
            if msg.get("role").and_then(|r| r.as_str()) == Some("system") {
                if system.is_none() {
                    system = msg
                        .get("content")
                        .and_then(|c| c.as_str())
                        .map(String::from);
                }
            } else {
                rest.push(msg.clone());
            }
        }

        (system, rest)
    }

    async fn parse_anthropic_stream(
        &self,
        resp: reqwest::Response,
        tx: tokio::sync::mpsc::Sender<StreamChunk>,
    ) -> Result<LlmResponse> {
        let mut stream = resp.bytes_stream();
        let mut full_content = String::new();
        let mut tool_calls_map: std::collections::HashMap<usize, (String, String, String)> =
            std::collections::HashMap::new();
        let mut stop_reason: Option<String> = None;
        let mut usage = TokenUsage::default();

        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| AgentError::Llm(format!("Stream error: {e}")))?;
            let text = String::from_utf8_lossy(&bytes);

            let mut current_event = String::new();
            let mut current_data = String::new();

            for line in text.lines() {
                let line = line.trim();
                if line.starts_with("event: ") {
                    current_event = line[7..].to_string();
                } else if line.starts_with("data: ") {
                    current_data = line[6..].to_string();
                } else if line.is_empty() && !current_data.is_empty() {
                    let Ok(parsed) = serde_json::from_str::<Value>(&current_data) else {
                        current_event.clear();
                        current_data.clear();
                        continue;
                    };

                    match current_event.as_str() {
                        "content_block_start" => {
                            if let Some(block) = parsed.get("content_block") {
                                let idx = parsed
                                    .get("index")
                                    .and_then(|i| i.as_u64())
                                    .unwrap_or(0) as usize;
                                let block_type = block
                                    .get("type")
                                    .and_then(|t| t.as_str())
                                    .unwrap_or("");
                                if block_type == "tool_use" {
                                    let id = block
                                        .get("id")
                                        .and_then(|i| i.as_str())
                                        .unwrap_or("unknown")
                                        .to_string();
                                    let name = block
                                        .get("name")
                                        .and_then(|n| n.as_str())
                                        .unwrap_or("unknown")
                                        .to_string();
                                    tool_calls_map.entry(idx).or_insert((id, name, String::new()));
                                }
                            }
                        }
                        "content_block_delta" => {
                            if let Some(delta) = parsed.get("delta") {
                                let delta_type = delta.get("type").and_then(|t| t.as_str()).unwrap_or("");
                                match delta_type {
                                    "text_delta" => {
                                        if let Some(t) = delta.get("text").and_then(|t| t.as_str()) {
                                            full_content.push_str(t);
                                            let _ = tx
                                                .send(StreamChunk {
                                                    delta_content: Some(t.to_string()),
                                                    delta_tool_calls: None,
                                                    finish_reason: None,
                                                    usage: None,
                                                })
                                                .await;
                                        }
                                    }
                                    "input_json_delta" => {
                                        let idx = parsed
                                            .get("index")
                                            .and_then(|i| i.as_u64())
                                            .unwrap_or(0) as usize;
                                        if let Some(partial) =
                                            delta.get("partial_json").and_then(|p| p.as_str())
                                        {
                                            let entry = tool_calls_map.entry(idx).or_default();
                                            entry.2.push_str(partial);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        "message_delta" => {
                            if let Some(delta) = parsed.get("delta") {
                                if let Some(sr) = delta.get("stop_reason").and_then(|r| r.as_str()) {
                                    stop_reason = Some(sr.to_string());
                                }
                            }
                            if let Some(u) = parsed.get("usage") {
                                usage.completion_tokens =
                                    u.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                            }
                        }
                        "message_start" => {
                            if let Some(msg) = parsed.get("message") {
                                if let Some(u) = msg.get("usage") {
                                    usage.prompt_tokens =
                                        u.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                                }
                            }
                        }
                        _ => {}
                    }

                    current_event.clear();
                    current_data.clear();
                }
            }
        }

        usage.total_tokens = usage.prompt_tokens + usage.completion_tokens;

        let finish_reason = stop_reason.map(|r| match r.as_str() {
            "end_turn" => "stop".to_string(),
            "tool_use" => "tool_calls".to_string(),
            "max_tokens" => "length".to_string(),
            other => other.to_string(),
        });

        let tool_calls: Option<Vec<ToolCall>> = if tool_calls_map.is_empty() {
            None
        } else {
            let mut calls: Vec<ToolCall> = Vec::new();
            let mut indices: Vec<&usize> = tool_calls_map.keys().collect();
            indices.sort();
            for idx in indices {
                let (id, name, args_str) = &tool_calls_map[idx];
                let arguments: Value =
                    serde_json::from_str(args_str).unwrap_or(json!({"_raw": args_str}));
                calls.push(ToolCall {
                    id: id.clone(),
                    name: name.clone(),
                    arguments,
                });
            }
            Some(calls)
        };

        let content_val = if full_content.is_empty() {
            None
        } else {
            Some(full_content)
        };

        let raw_message = json!({
            "role": "assistant",
            "content": content_val,
        });

        Ok(LlmResponse {
            content: content_val,
            tool_calls,
            raw_message,
            usage,
            finish_reason,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_payload_filters_system() {
        let adapter = AnthropicAdapter::new("key", "https://api.anthropic.com/v1", "claude-sonnet-4-20250514", 60, 3);
        let messages = vec![
            json!({"role": "system", "content": "be helpful"}),
            json!({"role": "user", "content": "hello"}),
        ];

        let (system, rest) = AnthropicAdapter::extract_system_prompt(&messages);
        assert_eq!(system, Some("be helpful".into()));
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0]["role"], "user");
    }

    #[test]
    fn build_payload_converts_tool_role() {
        let adapter = AnthropicAdapter::new("key", "https://api.anthropic.com/v1", "claude-sonnet-4-20250514", 60, 3);
        let messages = vec![
            json!({"role": "user", "content": "hello"}),
            json!({"role": "tool", "content": "result", "tool_call_id": "t1", "name": "calc"}),
        ];

        let payload = adapter.build_payload(messages, None, None, false);
        let msgs = payload["messages"].as_array().unwrap();
        assert_eq!(msgs[1]["role"], "user");
    }

    #[test]
    fn build_payload_adds_system_field() {
        let adapter = AnthropicAdapter::new("key", "https://api.anthropic.com/v1", "claude-sonnet-4-20250514", 60, 3);
        let messages = vec![json!({"role": "user", "content": "hello"})];

        let payload = adapter.build_payload(messages, Some("be concise"), None, false);
        assert_eq!(payload["system"], "be concise");
    }

    #[test]
    fn parse_response_text_only() {
        let adapter = AnthropicAdapter::new("key", "https://api.anthropic.com/v1", "claude-sonnet-4-20250514", 60, 3);
        let data = json!({
            "content": [{"type": "text", "text": "Hello!"}],
            "usage": {"input_tokens": 10, "output_tokens": 5},
            "stop_reason": "end_turn"
        });

        let resp = adapter.parse_response(data).unwrap();
        assert_eq!(resp.content, Some("Hello!".into()));
        assert!(resp.tool_calls.is_none());
        assert_eq!(resp.finish_reason, Some("stop".into()));
    }

    #[test]
    fn parse_response_tool_use() {
        let adapter = AnthropicAdapter::new("key", "https://api.anthropic.com/v1", "claude-sonnet-4-20250514", 60, 3);
        let data = json!({
            "content": [
                {"type": "text", "text": "Let me calculate"},
                {"type": "tool_use", "id": "tu_1", "name": "calculator", "input": {"expression": "1+1"}}
            ],
            "usage": {"input_tokens": 20, "output_tokens": 10},
            "stop_reason": "tool_use"
        });

        let resp = adapter.parse_response(data).unwrap();
        assert!(resp.content.is_some());
        let tcs = resp.tool_calls.unwrap();
        assert_eq!(tcs.len(), 1);
        assert_eq!(tcs[0].name, "calculator");
        assert_eq!(resp.finish_reason, Some("tool_calls".into()));
    }

    #[test]
    fn convert_openai_tools_to_anthropic() {
        let adapter = AnthropicAdapter::new("key", "https://api.anthropic.com/v1", "claude-sonnet-4-20250514", 60, 3);
        let openai_tools = vec![json!({
            "type": "function",
            "function": {
                "name": "calc",
                "description": "math",
                "parameters": {"type": "object", "properties": {"expr": {"type": "string"}}}
            }
        })];

        let payload = adapter.build_payload(vec![json!({"role": "user", "content": "hi"})], None, Some(openai_tools), false);
        let tools = payload["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "calc");
        assert!(tools[0].get("input_schema").is_some());
    }
}
