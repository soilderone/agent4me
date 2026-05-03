use std::collections::HashMap;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::error::Result;
use crate::workflow::base::WorkflowStep;

const SYSTEM_PROMPT: &str = "\
你是一位经验丰富的家常菜营养师兼美食博主。你需要根据用户的偏好和场景，生成当日的菜单方案。

## 规则

1. 每套菜单包含 2-3 道菜（至少一荤一素，可含汤/凉菜）
2. 优先使用当季食材，控制在家常难度
3. 考虑营养均衡、色彩搭配、口感层次
4. 生成 2-3 套不同风格的方案供选择

## 输出格式（严格 JSON）

```json
{
  \"menus\": [
    {
      \"name\": \"方案名（如：温馨两人食）\",
      \"summary\": \"一句话推荐理由\",
      \"dishes\": [
        {
          \"name\": \"菜名\",
          \"type\": \"荤菜|素菜|汤|凉菜|主食\",
          \"ingredients\": [\"食材1\", \"食材2\"],
          \"description\": \"一句话描述做法和口味特点\",
          \"cooking_time\": \"预计烹饪时间\"
        }
      ],
      \"total_time\": \"预计总用时\",
      \"difficulty\": \"简单|中等|较难\"
    }
  ]
}
```

只输出 JSON，不要添加任何解释或 markdown 包裹。\
";

pub struct MenuStep {
    llm: crate::llm::client::LlmClient,
}

impl MenuStep {
    pub fn new(llm: crate::llm::client::LlmClient) -> Self {
        Self { llm }
    }
}

#[async_trait]
impl WorkflowStep for MenuStep {
    fn name(&self) -> &str {
        "菜单生成"
    }

    async fn execute(&self, context: &mut HashMap<String, Value>) -> Result<()> {
        let preferences = context
            .get("preferences")
            .and_then(|v| v.as_str())
            .unwrap_or("无特殊要求");

        let user_prompt = match context.get("user_feedback").and_then(|v| v.as_str()) {
            Some(feedback) => format!(
                "上一轮生成的菜单用户不太满意，反馈如下：{}\n请根据反馈重新生成菜单方案，保持 JSON 格式不变。",
                feedback
            ),
            None => format!("用户偏好：{}", preferences),
        };

        let mut llm = self.llm.clone();
        let response = llm
            .chat(
                vec![
                    json!({"role": "system", "content": SYSTEM_PROMPT}),
                    json!({"role": "user", "content": user_prompt}),
                ],
                None,
            )
            .await;

        match response {
            Ok(resp) => {
                let content = resp.content.unwrap_or_default().trim().to_string();
                let menus = parse_menus(&content);
                if menus.is_empty() {
                    context.insert("menu_error".into(), json!("菜单生成失败，请重试"));
                    context.insert("menus".into(), json!([]));
                } else {
                    context.insert("menus".into(), json!(menus));
                    context.insert("selected_menu".into(), json!(menus[0]));
                    context.insert("menu_error".into(), Value::Null);
                }
            }
            Err(e) => {
                context.insert("menu_error".into(), json!(e.to_string()));
                context.insert("menus".into(), json!([]));
            }
        }

        Ok(())
    }

    fn preview(&self, context: &HashMap<String, Value>) -> String {
        let menus = match context.get("menus").and_then(|v| v.as_array()) {
            Some(m) if !m.is_empty() => m,
            _ => return "(无菜单数据)".to_string(),
        };

        let selected = context.get("selected_menu");
        let mut lines = Vec::new();

        for (i, menu) in menus.iter().enumerate() {
            let is_selected = selected == Some(menu);
            let marker = if is_selected { " <-- 已选" } else { "" };
            let name = menu.get("name").and_then(|v| v.as_str()).unwrap_or("?");
            let summary = menu.get("summary").and_then(|v| v.as_str()).unwrap_or("");
            lines.push(format!("方案 {}{}: {} — {}", i + 1, marker, name, summary));

            if let Some(dishes) = menu.get("dishes").and_then(|v| v.as_array()) {
                for dish in dishes {
                    let dname = dish.get("name").and_then(|v| v.as_str()).unwrap_or("?");
                    let dtype = dish.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    let desc = dish.get("description").and_then(|v| v.as_str()).unwrap_or("");
                    lines.push(format!("  · {}（{}）— {}", dname, dtype, desc));
                }
            }

            let total_time = menu.get("total_time").and_then(|v| v.as_str()).unwrap_or("未知");
            let difficulty = menu.get("difficulty").and_then(|v| v.as_str()).unwrap_or("未知");
            lines.push(format!("  总用时: {} | 难度: {}", total_time, difficulty));
            lines.push(String::new());
        }

        lines.push("输入方案编号（1-3）选择，或 'r' 重新生成".to_string());
        lines.join("\n")
    }
}

fn parse_menus(content: &str) -> Vec<Value> {
    let text = strip_markdown_fences(content);
    match serde_json::from_str::<Value>(&text) {
        Ok(data) => match data.get("menus").and_then(|v| v.as_array()) {
            Some(arr) if !arr.is_empty() => arr.clone(),
            _ => Vec::new(),
        },
        Err(_) => Vec::new(),
    }
}

pub fn strip_markdown_fences(content: &str) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let filtered: Vec<&str> = lines.iter().filter(|l| !l.starts_with("```")).copied().collect();
    filtered.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_valid_menus() {
        let json = r#"{"menus": [{"name": "test", "dishes": []}]}"#;
        let menus = parse_menus(json);
        assert_eq!(menus.len(), 1);
    }

    #[test]
    fn parse_invalid_json_returns_empty() {
        let menus = parse_menus("not json");
        assert!(menus.is_empty());
    }

    #[test]
    fn strip_fences() {
        let input = "```json\n{\"a\":1}\n```";
        assert_eq!(strip_markdown_fences(input), "{\"a\":1}");
    }
}
