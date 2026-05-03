use async_trait::async_trait;
use serde_json::{json, Value};

use crate::error::{AgentError, Result};
use crate::tools::base::{Permission, Tool};

pub struct ImageTool {
    api_base_url: String,
    api_key: String,
    model: String,
    default_size: String,
}

impl ImageTool {
    pub fn new(api_base_url: &str, api_key: &str, model: &str, default_size: &str) -> Self {
        Self {
            api_base_url: api_base_url.to_string(),
            api_key: api_key.to_string(),
            model: model.to_string(),
            default_size: default_size.to_string(),
        }
    }

    pub fn from_config() -> Self {
        Self::new(
            &std::env::var("AGENT_IMAGE_API_BASE_URL").unwrap_or_else(|_| "https://api.openai.com/v1".into()),
            &std::env::var("AGENT_IMAGE_API_KEY").unwrap_or_default(),
            &std::env::var("AGENT_IMAGE_MODEL").unwrap_or_else(|_| "dall-e-3".into()),
            &std::env::var("AGENT_IMAGE_SIZE").unwrap_or_else(|_| "1024x1024".into()),
        )
    }

    fn is_configured(&self) -> bool {
        !self.api_key.is_empty()
    }

    async fn generate(&self, prompt: &str, size: &str) -> Result<String> {
        if !self.is_configured() {
            return Err(AgentError::Other("Image API Key 未配置 (AGENT_IMAGE_API_KEY)".into()));
        }

        let client = reqwest::Client::new();
        let url = format!("{}/images/generations", self.api_base_url);

        let body = json!({
            "model": self.model,
            "prompt": prompt,
            "n": 1,
            "size": size,
        });

        let resp = client
            .post(&url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .header("Content-Type", "application/json")
            .json(&body)
            .timeout(std::time::Duration::from_secs(120))
            .send()
            .await
            .map_err(|e| AgentError::Other(format!("Image API 请求失败: {}", e)))?;

        let status = resp.status();
        let data: Value = resp.json().await
            .map_err(|e| AgentError::Other(format!("Image API 响应解析失败: {}", e)))?;

        if !status.is_success() {
            let error_msg = data.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()).unwrap_or("unknown");
            return Err(AgentError::Other(format!("Image API 错误 ({}): {}", status, error_msg)));
        }

        let image_url = data
            .get("data")
            .and_then(|d| d.as_array())
            .and_then(|arr| arr.first())
            .and_then(|item| {
                item.get("url").and_then(|u| u.as_str()).map(String::from)
                    .or_else(|| item.get("b64_json").and_then(|b| b.as_str()).map(|b64| format!("data:image/png;base64,{}", b64)))
            })
            .unwrap_or_default();

        let revised_prompt = data
            .get("data").and_then(|d| d.as_array()).and_then(|a| a.first())
            .and_then(|i| i.get("revised_prompt")).and_then(|p| p.as_str()).unwrap_or(prompt);

        Ok(format!("Image URL: {}\nPrompt: {}", image_url, revised_prompt))
    }
}

#[async_trait]
impl Tool for ImageTool {
    fn name(&self) -> &str {
        "generate_image"
    }

    fn description(&self) -> &str {
        "Generate images from text prompts using DALL-E or compatible API. Returns image URL."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "prompt": {
                    "type": "string",
                    "description": "Text description of the image to generate"
                },
                "size": {
                    "type": "string",
                    "description": "Image size: 256x256, 512x512, 1024x1024",
                    "default": "1024x1024"
                }
            },
            "required": ["prompt"]
        })
    }

    fn permission(&self) -> Permission {
        Permission::Auto
    }

    fn category(&self) -> &str {
        "generation"
    }

    async fn run(&self, args: Value) -> Result<String> {
        let prompt = args.get("prompt").and_then(|v| v.as_str()).unwrap_or("");
        if prompt.is_empty() {
            return Ok("错误: prompt 不能为空".to_string());
        }

        let size = args.get("size").and_then(|v| v.as_str()).unwrap_or(&self.default_size);
        self.generate(prompt, size).await
    }
}
