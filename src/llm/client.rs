use std::sync::Arc;

use futures::StreamExt;
use reqwest::Client;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Mutex};
use tracing::{debug, warn};

use crate::config::Config;
use crate::error::{AgentError, Result};
use crate::llm::anthropic::AnthropicAdapter;
use crate::llm::provider::{ApiMode, ProviderRegistry};
use crate::llm::types::*;

const RETRIABLE_STATUSES: [u16; 5] = [429, 500, 502, 503, 504];

#[derive(Clone)]
pub struct LlmClient {
    client: Client,
    url: String,
    headers: reqwest::header::HeaderMap,
    model: String,
    temperature: f32,
    timeout: u64,
    max_retries: u32,
    total_usage: TokenUsage,
    provider_registry: ProviderRegistry,
    anthropic: Arc<Mutex<Option<AnthropicAdapter>>>,
    fallback_models: Vec<String>,
}

impl LlmClient {
    pub fn new(config: &Config) -> Self {
        let provider_registry = ProviderRegistry::new();
        let provider = provider_registry.resolve(&config.model);

        let url = format!("{}/chat/completions", provider.base_url);

        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::AUTHORIZATION,
            reqwest::header::HeaderValue::from_str(&format!("Bearer {}", provider.api_key))
                .unwrap_or_default(),
        );
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            reqwest::header::HeaderValue::from_static("application/json"),
        );

        let anthropic = if provider.api_mode == ApiMode::Anthropic {
            Some(AnthropicAdapter::new(
                &provider.api_key,
                &provider.base_url,
                &config.model,
                config.timeout,
                config.max_retries,
            ))
        } else {
            None
        };

        let fallback_models: Vec<String> = std::env::var("AGENT_FALLBACK_MODELS")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        Self {
            client: Client::new(),
            url,
            headers,
            model: config.model.clone(),
            temperature: config.temperature,
            timeout: config.timeout,
            max_retries: config.max_retries,
            total_usage: TokenUsage::default(),
            provider_registry,
            anthropic: Arc::new(Mutex::new(anthropic)),
            fallback_models,
        }
    }

    pub fn total_usage(&self) -> &TokenUsage {
        &self.total_usage
    }

    pub async fn chat(
        &mut self,
        messages: Vec<Value>,
        tools: Option<Vec<Value>>,
    ) -> Result<LlmResponse> {
        let anthropic_guard = self.anthropic.lock().await;
        if anthropic_guard.is_some() {
            drop(anthropic_guard);

            let provider = self.provider_registry.resolve(&self.model);
            let adapter = self.anthropic.lock().await;
            let adapter = adapter.as_ref().unwrap();

            let (system_prompt, filtered) = AnthropicAdapter::extract_system_prompt(&messages);
            let resp = adapter.chat(filtered, system_prompt.as_deref(), tools).await?;
            self.total_usage.add(&resp.usage);
            return Ok(resp);
        }

        let payload = self.build_payload(messages.clone(), tools.clone(), false);

        let max_attempts = self.max_retries + 1;
        let mut last_error: Option<AgentError> = None;

        for attempt in 0..max_attempts {
            match self.send_request(&payload).await {
                Ok(resp) => return resp,
                Err(e) => {
                    let should_retry = matches!(
                        &e,
                        AgentError::Llm(msg)
                            if msg.contains("429") || msg.contains("502") || msg.contains("503")
                    ) || matches!(&e, AgentError::Http(_));

                    if should_retry && attempt + 1 < max_attempts {
                        let wait = backoff_time(attempt);
                        warn!("Retry {} after {:.1}s: {}", attempt + 1, wait, e);
                        tokio::time::sleep(std::time::Duration::from_secs_f64(wait)).await;
                        last_error = Some(e);
                        continue;
                    }
                    last_error = Some(e);
                    break;
                }
            }
        }

        for fallback in &self.fallback_models {
            warn!("Trying fallback model: {}", fallback);
            let provider = self.provider_registry.resolve(fallback);
            let fallback_url = format!("{}/chat/completions", provider.base_url);
            let mut fallback_headers = reqwest::header::HeaderMap::new();
            fallback_headers.insert(
                reqwest::header::AUTHORIZATION,
                reqwest::header::HeaderValue::from_str(&format!("Bearer {}", provider.api_key))
                    .unwrap_or_default(),
            );
            fallback_headers.insert(
                reqwest::header::CONTENT_TYPE,
                reqwest::header::HeaderValue::from_static("application/json"),
            );

            let mut fallback_payload = self.build_payload(messages.clone(), tools.clone(), false);
            fallback_payload["model"] = json!(fallback);

            match self.send_request_to(&fallback_url, &fallback_headers, &fallback_payload).await {
                Ok(resp) => {
                    warn!("Fallback model {} succeeded", fallback);
                    return Ok(resp);
                }
                Err(e) => {
                    warn!("Fallback model {} failed: {}", fallback, e);
                    last_error = Some(e);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| AgentError::Llm("Max retries exceeded".into())))
    }

    pub async fn chat_stream(
        &mut self,
        messages: Vec<Value>,
        tools: Option<Vec<Value>>,
        tx: mpsc::Sender<StreamChunk>,
    ) -> Result<LlmResponse> {
        let anthropic_guard = self.anthropic.lock().await;
        if anthropic_guard.is_some() {
            drop(anthropic_guard);

            let (system_prompt, filtered) = AnthropicAdapter::extract_system_prompt(&messages);
            let adapter = self.anthropic.lock().await;
            let adapter = adapter.as_ref().unwrap();
            let resp = adapter
                .stream(filtered, system_prompt.as_deref(), tools, tx)
                .await?;
            self.total_usage.add(&resp.usage);
            return Ok(resp);
        }

        let payload = self.build_payload(messages, tools, true);

        let resp = self
            .client
            .post(&self.url)
            .headers(self.headers.clone())
            .json(&payload)
            .timeout(std::time::Duration::from_secs(self.timeout * 2))
            .send()
            .await
            .map_err(|e| AgentError::Llm(format!("Stream request failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            return Err(AgentError::Llm(format!("HTTP {status}: {}", &text[..text.len().min(500)])));
        }

        self.parse_stream(resp, tx).await
    }

    fn build_payload(
        &self,
        messages: Vec<Value>,
        tools: Option<Vec<Value>>,
        stream: bool,
    ) -> Value {
        let mut payload = json!({
            "model": self.model,
            "messages": messages,
            "temperature": self.temperature,
            "stream": stream,
        });

        if let Some(t) = tools {
            payload["tools"] = json!(t);
            payload["tool_choice"] = json!("auto");
        }

        payload
    }

    async fn send_request(&mut self, payload: &Value) -> Result<LlmResponse> {
        let resp = self
            .client
            .post(&self.url)
            .headers(self.headers.clone())
            .json(payload)
            .timeout(std::time::Duration::from_secs(self.timeout))
            .send()
            .await?;

        let status = resp.status().as_u16();

        if RETRIABLE_STATUSES.contains(&status) {
            return Err(AgentError::Llm(format!("API returned {status}")));
        }

        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(AgentError::Llm(format!(
                "HTTP {status}: {}",
                &text[..text.len().min(500)]
            )));
        }

        let data: Value = resp
            .json()
            .await
            .map_err(|e| AgentError::Llm(format!("Invalid JSON: {e}")))?;

        self.parse_response(data)
    }

    async fn send_request_to(&mut self, url: &str, headers: &reqwest::header::HeaderMap, payload: &Value) -> Result<LlmResponse> {
        let resp = self
            .client
            .post(url)
            .headers(headers.clone())
            .json(payload)
            .timeout(std::time::Duration::from_secs(self.timeout))
            .send()
            .await?;

        let status = resp.status().as_u16();

        if RETRIABLE_STATUSES.contains(&status) || !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(AgentError::Llm(format!("Fallback HTTP {status}: {}", &text[..text.len().min(500)])));
        }

        let data: Value = resp
            .json()
            .await
            .map_err(|e| AgentError::Llm(format!("Invalid JSON: {e}")))?;

        self.parse_response(data)
    }

    fn parse_response(&mut self, data: Value) -> Result<LlmResponse> {
        let choices = data
            .get("choices")
            .and_then(|c| c.as_array())
            .ok_or_else(|| AgentError::Llm("Missing 'choices' in response".into()))?;

        let message = choices[0]
            .get("message")
            .ok_or_else(|| AgentError::Llm("Missing 'message' in first choice".into()))?;

        let content = message.get("content").and_then(|c| c.as_str()).map(String::from);

        let tool_calls = message
            .get("tool_calls")
            .and_then(|tc| tc.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|tc| {
                        let id = tc.get("id")?.as_str()?.to_string();
                        let func = tc.get("function")?;
                        let name = func.get("name")?.as_str()?.to_string();
                        let raw_args = func.get("arguments").and_then(|a| a.as_str()).unwrap_or("{}");
                        let arguments: Value =
                            serde_json::from_str(raw_args).unwrap_or(json!({"_raw": raw_args}));
                        Some(ToolCall {
                            id,
                            name,
                            arguments,
                        })
                    })
                    .collect::<Vec<_>>()
            });

        let usage_data = data.get("usage");
        let usage = TokenUsage {
            prompt_tokens: usage_data.and_then(|u| u.get("prompt_tokens")).and_then(|v| v.as_u64()).unwrap_or(0),
            completion_tokens: usage_data.and_then(|u| u.get("completion_tokens")).and_then(|v| v.as_u64()).unwrap_or(0),
            total_tokens: usage_data.and_then(|u| u.get("total_tokens")).and_then(|v| v.as_u64()).unwrap_or(0),
        };

        self.total_usage.add(&usage);

        let finish_reason = choices[0]
            .get("finish_reason")
            .and_then(|r| r.as_str())
            .map(String::from);

        debug!(
            "Token usage: prompt={} completion={} total={}",
            usage.prompt_tokens, usage.completion_tokens, usage.total_tokens
        );

        Ok(LlmResponse {
            content,
            tool_calls,
            raw_message: message.clone(),
            usage,
            finish_reason,
        })
    }

    async fn parse_stream(
        &mut self,
        resp: reqwest::Response,
        tx: mpsc::Sender<StreamChunk>,
    ) -> Result<LlmResponse> {
        let mut stream = resp.bytes_stream();
        let mut full_content = String::new();
        let mut tool_calls_map: std::collections::HashMap<usize, (String, String, String)> =
            std::collections::HashMap::new();
        let mut finish_reason: Option<String> = None;
        let mut usage = TokenUsage::default();

        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| AgentError::Llm(format!("Stream error: {e}")))?;
            let text = String::from_utf8_lossy(&bytes);

            for line in text.lines() {
                let line = line.trim();
                if !line.starts_with("data: ") {
                    continue;
                }
                let data = &line[6..];
                if data == "[DONE]" {
                    break;
                }

                let Ok(parsed) = serde_json::from_str::<Value>(data) else {
                    continue;
                };

                let Some(choices) = parsed.get("choices").and_then(|c| c.as_array()) else {
                    continue;
                };
                let Some(delta) = choices[0].get("delta") else {
                    continue;
                };

                if let Some(c) = delta.get("content").and_then(|c| c.as_str()) {
                    full_content.push_str(c);
                    let _ = tx
                        .send(StreamChunk {
                            delta_content: Some(c.to_string()),
                            delta_tool_calls: None,
                            finish_reason: None,
                            usage: None,
                        })
                        .await;
                }

                if let Some(tcs) = delta.get("tool_calls").and_then(|t| t.as_array()) {
                    for tc in tcs {
                        let idx = tc.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
                        let entry = tool_calls_map.entry(idx).or_default();

                        if let Some(id) = tc.get("id").and_then(|i| i.as_str()) {
                            entry.0 = id.to_string();
                        }
                        if let Some(func) = tc.get("function") {
                            if let Some(n) = func.get("name").and_then(|n| n.as_str()) {
                                entry.1 = n.to_string();
                            }
                            if let Some(a) = func.get("arguments").and_then(|a| a.as_str()) {
                                entry.2.push_str(a);
                            }
                        }
                    }
                }

                if let Some(fr) = choices[0].get("finish_reason").and_then(|r| r.as_str()) {
                    finish_reason = Some(fr.to_string());
                }

                if let Some(u) = parsed.get("usage") {
                    usage.prompt_tokens = u.get("prompt_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                    usage.completion_tokens = u.get("completion_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                    usage.total_tokens = u.get("total_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                }
            }
        }

        self.total_usage.add(&usage);

        let tool_calls: Option<Vec<ToolCall>> = if tool_calls_map.is_empty() {
            None
        } else {
            let mut calls: Vec<ToolCall> = Vec::new();
            let mut indices: Vec<&usize> = tool_calls_map.keys().collect();
            indices.sort();
            for idx in indices {
                let (id, name, args_str) = &tool_calls_map[idx];
                let arguments: Value = serde_json::from_str(args_str).unwrap_or(json!({"_raw": args_str}));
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

fn backoff_time(attempt: u32) -> f64 {
    let base = 2u64.pow(attempt) as f64;
    let jitter = attempt_based_jitter(attempt);
    (base + jitter).min(60.0)
}

fn attempt_based_jitter(attempt: u32) -> f64 {
    let hash = format!("{attempt}").bytes().fold(0u64, |a, b| a.wrapping_add(b as u64));
    (hash as f64) / (u64::MAX as f64)
}
