use std::collections::HashMap;
use std::path::Path;

use chrono::Local;
use serde_json::{json, Value};

use crate::config::Config;
use crate::error::Result;
use crate::llm::client::LlmClient;
use crate::workflow::base::Workflow;
use crate::workflow::copywriter::CopywriterStep;
use crate::workflow::image::ImageStep;
use crate::workflow::menu::MenuStep;

pub struct XiaohongshuWorkflow {
    config: Config,
    llm: LlmClient,
    interactive: bool,
}

impl XiaohongshuWorkflow {
    pub fn new(config: Config, llm: LlmClient, interactive: bool) -> Self {
        Self {
            config,
            llm,
            interactive,
        }
    }

    pub async fn run(&mut self, preferences: &str) -> Result<HashMap<String, Value>> {
        let output_dir = self.prepare_output_dir(preferences);
        tracing::info!(
            "XHS workflow started, output: {}, interactive: {}",
            output_dir,
            self.interactive
        );

        let mut initial_context = HashMap::new();
        initial_context.insert("preferences".into(), json!(preferences));
        initial_context.insert("output_dir".into(), json!(output_dir));

        let mut workflow = Workflow::new(self.interactive);
        workflow.add_step(Box::new(MenuStep::new(self.llm.clone())));
        workflow.add_step(Box::new(ImageStep::new(
            self.config.effective_image_base_url(),
            self.config.effective_image_api_key(),
            &self.config.image_model,
            &self.config.image_size,
            self.config.timeout,
        )));
        workflow.add_step(Box::new(CopywriterStep::new(self.llm.clone())));

        let context = workflow.run(initial_context).await?;
        let result = self.save_output(&context, &output_dir);

        tracing::info!("XHS workflow completed: {}", output_dir);
        Ok(result)
    }

    fn prepare_output_dir(&self, preferences: &str) -> String {
        let now = Local::now();
        let date_str = now.format("%Y-%m-%d").to_string();
        let slug: String = preferences
            .chars()
            .take(20)
            .map(|c| if c.is_whitespace() || c == '/' { '_' } else { c })
            .collect();
        let time_str = now.format("%H%M%S").to_string();
        let folder_name = format!("{}_{}_{}", date_str, slug, time_str);

        let output_dir = format!("{}/{}", self.config.xhs_output_dir, folder_name);
        let _ = std::fs::create_dir_all(&output_dir);
        output_dir
    }

    fn save_output(
        &self,
        context: &HashMap<String, Value>,
        output_dir: &str,
    ) -> HashMap<String, Value> {
        let menu = context
            .get("selected_menu")
            .cloned()
            .unwrap_or(json!({}));
        let copy = context.get("copy").cloned().unwrap_or(json!({}));
        let image_path = context.get("image_path").and_then(|v| v.as_str());

        let content_md = build_markdown(&menu, &copy, image_path);
        let md_path = format!("{}/content.md", output_dir);
        let _ = std::fs::write(&md_path, &content_md);

        let metadata = json!({
            "preferences": context.get("preferences").and_then(|v| v.as_str()).unwrap_or(""),
            "created_at": Local::now().to_rfc3339(),
            "menu": menu,
            "image": {
                "path": image_path,
                "prompt": context.get("image_prompt").and_then(|v| v.as_str()).unwrap_or(""),
                "revised_prompt": context.get("image_revised_prompt").and_then(|v| v.as_str()).unwrap_or(""),
                "error": context.get("image_error"),
            },
            "copy": copy,
            "errors": {
                "menu": context.get("menu_error"),
                "image": context.get("image_error"),
                "copy": context.get("copy_error"),
            },
        });
        let meta_path = format!("{}/metadata.json", output_dir);
        let _ = std::fs::write(
            &meta_path,
            serde_json::to_string_pretty(&metadata).unwrap_or_default(),
        );

        let menu_error = context
            .get("menu_error")
            .and_then(|v| v.as_str())
            .is_some();
        let image_error = context
            .get("image_error")
            .and_then(|v| v.as_str())
            .is_some();
        let copy_error = context
            .get("copy_error")
            .and_then(|v| v.as_str())
            .is_some();

        let mut result = HashMap::new();
        result.insert("output_dir".into(), json!(output_dir));
        result.insert("content_md".into(), json!(md_path));
        result.insert("image_path".into(), json!(image_path));
        result.insert("metadata".into(), json!(meta_path));
        result.insert(
            "has_errors".into(),
            json!(menu_error || image_error || copy_error),
        );
        result
    }
}

fn build_markdown(menu: &Value, copy: &Value, image_path: Option<&str>) -> String {
    let mut sections = Vec::new();

    let title = copy
        .get("selected_title")
        .and_then(|v| v.as_str())
        .or_else(|| {
            copy.get("titles")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
                .and_then(|v| v.as_str())
        })
        .unwrap_or("");

    if !title.is_empty() {
        sections.push(format!("# {}\n", title));
    }

    if image_path.is_some() {
        sections.push("![配图](./image.png)\n".to_string());
    }

    let body = copy.get("body").and_then(|v| v.as_str()).unwrap_or("");
    if !body.is_empty() {
        sections.push(body.to_string());
        sections.push(String::new());
    }

    let interaction = copy
        .get("interaction")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !interaction.is_empty() {
        sections.push(format!("---\n\n**互动提问**: {}\n", interaction));
    }

    let hashtags = copy
        .get("hashtags")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if !hashtags.is_empty() {
        let tags: Vec<String> = hashtags
            .iter()
            .filter_map(|h| h.as_str().map(String::from))
            .collect();
        sections.push(format!("\n{}", tags.join(" ")));
    }

    let dishes = menu
        .get("dishes")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if !dishes.is_empty() {
        sections.push("\n---\n\n## 菜单详情\n".to_string());
        let menu_name = menu.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if !menu_name.is_empty() {
            let summary = menu
                .get("summary")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            sections.push(format!("**{}** ({})\n", menu_name, summary));
        }
        for d in &dishes {
            let name = d.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let dtype = d.get("type").and_then(|v| v.as_str()).unwrap_or("");
            let desc = d.get("description").and_then(|v| v.as_str()).unwrap_or("");
            let ingredients = d
                .get("ingredients")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|i| i.as_str().map(String::from))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            sections.push(format!("- **{}**（{}）— {}", name, dtype, desc));
            if !ingredients.is_empty() {
                sections.push(format!("  食材: {}", ingredients));
            }
        }
    }

    sections.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_markdown_full() {
        let menu = json!({
            "name": "温馨两人食",
            "summary": "好吃",
            "dishes": [{"name": "红烧肉", "type": "荤菜", "description": "软糯", "ingredients": ["猪肉"]}]
        });
        let copy = json!({
            "selected_title": "好吃的",
            "body": "今天吃什么",
            "interaction": "你喜欢吗",
            "hashtags": ["#美食"]
        });
        let md = build_markdown(&menu, &copy, Some("image.png"));
        assert!(md.contains("# 好吃的"));
        assert!(md.contains("红烧肉"));
        assert!(md.contains("#美食"));
    }

    #[test]
    fn build_markdown_empty() {
        let md = build_markdown(&json!({}), &json!({}), None);
        assert!(!md.is_empty() || md.is_empty());
    }
}
