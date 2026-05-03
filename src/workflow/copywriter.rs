use std::collections::HashMap;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::error::Result;
use crate::workflow::base::WorkflowStep;
use crate::workflow::menu::strip_markdown_fences;

const COPYWRITER_SYSTEM_PROMPT: &str = "\
你是小红书平台上的美食领域头部博主，粉丝量 50 万+。你的文风亲切自然，像在跟闺蜜分享日常。

## 你的写作风格

1. **标题**：15-25 字，含 1-2 个 emoji，制造好奇心或共鸣
2. **正文**：300-500 字，口语化，多用短句和换行，适当用 emoji 点缀
3. **互动**：结尾必须有 1 个具体的互动提问
4. **标签**：5-8 个相关话题标签

## 输出格式（严格 JSON）

```json
{
  \"titles\": [\"标题1\", \"标题2\", \"标题3\"],
  \"selected_title\": \"标题1\",
  \"body\": \"正文内容...\",
  \"interaction\": \"互动提问内容\",
  \"hashtags\": [\"#标签1\", \"#标签2\", \"#标签3\", \"#标签4\", \"#标签5\"]
}
```

只输出 JSON，不要添加任何解释或 markdown 包裹。\
";

const BODY_PROMPT_TEMPLATE: &str = "\
请根据以下信息生成小红书笔记：

## 菜单信息
菜单名：{menu_name}
推荐语：{summary}
菜品：
{dishes_text}

## 图片描述
{image_desc}

## 用户偏好
{preferences}

## 写作要求
- 开头从"今天吃什么"的纠结切入，引发共鸣
- 中间自然引出这套菜单，简单分享做法亮点
- 语气轻松，像发朋友圈一样
- 适当使用 emoji 但不要过度（全文 8-12 个）
- 正文末尾加互动提问
- 生成 3 个备选标题\
";

pub struct CopywriterStep {
    llm: crate::llm::client::LlmClient,
}

impl CopywriterStep {
    pub fn new(llm: crate::llm::client::LlmClient) -> Self {
        Self { llm }
    }

    fn format_dishes(dishes: &[Value]) -> String {
        if dishes.is_empty() {
            return "（无菜品信息）".to_string();
        }
        dishes
            .iter()
            .map(|d| {
                let name = d.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let dtype = d.get("type").and_then(|v| v.as_str()).unwrap_or("");
                let desc = d.get("description").and_then(|v| v.as_str()).unwrap_or("");
                let time = d.get("cooking_time").and_then(|v| v.as_str()).unwrap_or("");
                format!("- {}（{}）{} [{}]", name, dtype, desc, time)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[async_trait]
impl WorkflowStep for CopywriterStep {
    fn name(&self) -> &str {
        "文案生成"
    }

    async fn execute(&self, context: &mut HashMap<String, Value>) -> Result<()> {
        let menu = context.get("selected_menu").cloned().unwrap_or(json!({}));
        let image_desc = context
            .get("image_revised_prompt")
            .or_else(|| context.get("image_prompt"))
            .and_then(|v| v.as_str())
            .unwrap_or("家常菜美食照片");
        let preferences = context
            .get("preferences")
            .and_then(|v| v.as_str())
            .unwrap_or("无特殊要求");

        let menu_name = menu.get("name").and_then(|v| v.as_str()).unwrap_or("今日菜单");
        let summary = menu.get("summary").and_then(|v| v.as_str()).unwrap_or("");
        let dishes = menu
            .get("dishes")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let user_prompt = BODY_PROMPT_TEMPLATE
            .replace("{menu_name}", menu_name)
            .replace("{summary}", summary)
            .replace("{dishes_text}", &Self::format_dishes(&dishes))
            .replace("{image_desc}", image_desc)
            .replace("{preferences}", preferences);

        let mut llm = self.llm.clone();
        let response = llm
            .chat(
                vec![
                    json!({"role": "system", "content": COPYWRITER_SYSTEM_PROMPT}),
                    json!({"role": "user", "content": user_prompt}),
                ],
                None,
            )
            .await;

        match response {
            Ok(resp) => {
                let content = resp.content.unwrap_or_default().trim().to_string();
                let copy = parse_copy(&content);
                if copy.is_none() {
                    context.insert("copy".into(), Value::Null);
                    context.insert("copy_error".into(), json!("文案解析失败"));
                } else {
                    context.insert("copy".into(), copy.unwrap());
                    context.insert("copy_error".into(), Value::Null);
                }
            }
            Err(e) => {
                context.insert("copy".into(), Value::Null);
                context.insert("copy_error".into(), json!(e.to_string()));
            }
        }

        Ok(())
    }

    fn preview(&self, context: &HashMap<String, Value>) -> String {
        let copy = match context.get("copy") {
            Some(c) if !c.is_null() => c,
            _ => {
                let err = context
                    .get("copy_error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("未知错误");
                return format!("文案生成失败: {}", err);
            }
        };

        let titles = copy
            .get("titles")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let selected = copy
            .get("selected_title")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let body = copy.get("body").and_then(|v| v.as_str()).unwrap_or("");
        let interaction = copy
            .get("interaction")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let hashtags = copy
            .get("hashtags")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let mut lines = Vec::new();

        if !titles.is_empty() {
            lines.push("备选标题:".to_string());
            for (i, t) in titles.iter().enumerate() {
                let tstr = t.as_str().unwrap_or("");
                let marker = if tstr == selected { " <-- " } else { "" };
                lines.push(format!("  {}. {}{}", i + 1, tstr, marker));
            }
        }

        lines.push(String::new());
        lines.push(format!("正文:\n{}", body));

        if !interaction.is_empty() {
            lines.push(format!("\n互动提问: {}", interaction));
        }

        if !hashtags.is_empty() {
            let tags: Vec<String> = hashtags
                .iter()
                .filter_map(|h| h.as_str().map(String::from))
                .collect();
            lines.push(format!("\n标签: {}", tags.join(" ")));
        }

        lines.push("\n输入标题编号（1-3）选择，或 'r' 重新生成".to_string());
        lines.join("\n")
    }
}

fn parse_copy(content: &str) -> Option<Value> {
    let text = strip_markdown_fences(content);
    let data: Value = serde_json::from_str(&text).ok()?;

    if data.get("body").is_none() {
        return None;
    }

    let mut result = data;
    let titles = result.get("titles").and_then(|v| v.as_array());
    if titles.map(|t| !t.is_empty()).unwrap_or(false) {
        if result.get("selected_title").is_none() {
            if let Some(first) = titles.unwrap().first() {
                result
                    .as_object_mut()?
                    .insert("selected_title".into(), first.clone());
            }
        }
    }

    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_valid_copy() {
        let json = r#"{"titles": ["A", "B"], "body": "text", "hashtags": []}"#;
        let result = parse_copy(json);
        assert!(result.is_some());
        assert_eq!(result.unwrap()["selected_title"], "A");
    }

    #[test]
    fn parse_missing_body_returns_none() {
        let json = r#"{"titles": ["A"]}"#;
        assert!(parse_copy(json).is_none());
    }
}
