use std::collections::HashMap;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::error::{AgentError, Result};
use crate::workflow::base::WorkflowStep;

const IMAGE_PROMPT_TEMPLATE: &str = "\
A warm and cozy Chinese home dining table, shot from above at a 45-degree angle.
{dish_descriptions}
Beautifully plated on white and celadon ceramic dishes arranged on a light wooden table.
Natural warm afternoon lighting from a nearby window, soft shadows.
Fresh steaming hot food, appetizing colors, garnished with green onions and sesame seeds.
Background: a clean modern Chinese home kitchen with soft bokeh.
Professional food photography style, shallow depth of field.
No text, no watermark, no people.\
";

const FALLBACK_PROMPT: &str = "\
A beautiful Chinese home-cooked meal spread on a warm wooden dining table.
Multiple dishes including stir-fries, soup, and rice in ceramic bowls.
Warm natural lighting, food photography style, shot from above.
Appetizing colors, steam rising from hot dishes.
Clean home kitchen background with soft bokeh.
No text, no watermarks, no people.\
";

pub struct ImageStep {
    client: reqwest::Client,
    url: String,
    model: String,
    size: String,
    api_key: String,
    timeout: u64,
}

impl ImageStep {
    pub fn new(
        api_base_url: &str,
        api_key: &str,
        model: &str,
        size: &str,
        timeout: u64,
    ) -> Self {
        let client = reqwest::Client::new();
        Self {
            client,
            url: format!("{}/images/generations", api_base_url.trim_end_matches('/')),
            model: model.to_string(),
            size: size.to_string(),
            api_key: api_key.to_string(),
            timeout,
        }
    }

    fn build_prompt(&self, menu: Option<&Value>) -> String {
        let menu = match menu {
            Some(m) => m,
            None => return FALLBACK_PROMPT.to_string(),
        };

        let dishes = match menu.get("dishes").and_then(|v| v.as_array()) {
            Some(d) if !d.is_empty() => d,
            _ => return FALLBACK_PROMPT.to_string(),
        };

        let descriptions: Vec<String> = dishes
            .iter()
            .filter_map(|d| {
                let name = d.get("name")?.as_str()?;
                let desc = d.get("description").and_then(|v| v.as_str()).unwrap_or("");
                Some(format!("- {}: {}", name, desc))
            })
            .collect();

        if descriptions.is_empty() {
            return FALLBACK_PROMPT.to_string();
        }

        IMAGE_PROMPT_TEMPLATE.replace("{dish_descriptions}", &descriptions.join("\n"))
    }

    async fn generate_image(
        &self,
        prompt: &str,
        image_path: &str,
        output_dir: &str,
    ) -> Result<(String, String)> {
        let payload = json!({
            "model": self.model,
            "prompt": prompt,
            "n": 1,
            "size": self.size,
            "response_format": "b64_json",
        });

        let resp = self
            .client
            .post(&self.url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .header("Content-Type", "application/json")
            .json(&payload)
            .timeout(std::time::Duration::from_secs(self.timeout * 2))
            .send()
            .await
            .map_err(AgentError::Http)?;

        let status = resp.status();
        let body: Value = resp.json().await.map_err(AgentError::Http)?;

        if !status.is_success() {
            return Err(AgentError::Llm(format!(
                "Image API {}: {}",
                status,
                body.to_string().chars().take(300).collect::<String>()
            )));
        }

        let data = body
            .get("data")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .ok_or_else(|| AgentError::Llm("Image API response missing data".into()))?;

        let revised_prompt = data
            .get("revised_prompt")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        if let Some(b64) = data.get("b64_json").and_then(|v| v.as_str()) {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|e| AgentError::Other(format!("Base64 decode error: {}", e)))?;
            std::fs::create_dir_all(output_dir)?;
            std::fs::write(image_path, &bytes)?;
        } else if let Some(url) = data.get("url").and_then(|v| v.as_str()) {
            let img_resp = reqwest::get(url).await.map_err(AgentError::Http)?;
            let bytes = img_resp.bytes().await.map_err(AgentError::Http)?;
            std::fs::create_dir_all(output_dir)?;
            std::fs::write(image_path, &bytes)?;
        } else {
            return Err(AgentError::Llm(
                "Image response contains neither b64_json nor url".into(),
            ));
        }

        Ok((image_path.to_string(), revised_prompt))
    }
}

#[async_trait]
impl WorkflowStep for ImageStep {
    fn name(&self) -> &str {
        "配图生成"
    }

    async fn execute(&self, context: &mut HashMap<String, Value>) -> Result<()> {
        let menu = context.get("selected_menu");
        let output_dir = context
            .get("output_dir")
            .and_then(|v| v.as_str())
            .unwrap_or(".");

        let prompt = self.build_prompt(menu);
        let image_path = format!("{}/image.png", output_dir);

        let result = self.generate_image(&prompt, &image_path, output_dir).await;

        match result {
            Ok((path, revised)) => {
                context.insert("image_path".into(), json!(path));
                context.insert("image_prompt".into(), json!(prompt));
                context.insert("image_revised_prompt".into(), json!(revised));
                context.insert("image_error".into(), Value::Null);
            }
            Err(e) => {
                context.insert("image_path".into(), Value::Null);
                context.insert("image_prompt".into(), json!(prompt));
                context.insert("image_revised_prompt".into(), json!(""));
                context.insert("image_error".into(), json!(e.to_string()));
            }
        }

        Ok(())
    }

    fn preview(&self, context: &HashMap<String, Value>) -> String {
        let error = context.get("image_error").and_then(|v| v.as_str());
        if let Some(err) = error {
            return format!("图片生成失败: {}", err);
        }

        let image_path = context.get("image_path").and_then(|v| v.as_str());
        if let Some(path) = image_path {
            let revised = context
                .get("image_revised_prompt")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let mut lines = vec![format!("图片已生成: {}", path)];
            if !revised.is_empty() {
                lines.push(format!("AI 调整后的 prompt: {}", &revised[..revised.len().min(200)]));
            }
            return lines.join("\n");
        }

        "(无图片数据)".to_string()
    }
}
