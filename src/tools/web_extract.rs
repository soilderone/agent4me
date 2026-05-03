use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

use crate::error::{AgentError, Result};
use crate::tools::base::Tool;

pub struct WebExtract;

const MAX_CONTENT_LENGTH: usize = 15_000;

impl WebExtract {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for WebExtract {
    fn name(&self) -> &str {
        "web_extract"
    }

    fn description(&self) -> &str {
        "Extract and clean text content from a web page URL. Returns the page text with HTML tags removed."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "The URL of the web page to extract content from"
                },
                "max_length": {
                    "type": "integer",
                    "description": "Maximum characters to return (default: 15000, max: 50000)"
                }
            },
            "required": ["url"]
        })
    }

    fn permission(&self) -> crate::tools::base::Permission {
        crate::tools::base::Permission::Auto
    }

    fn category(&self) -> &str {
        "web"
    }

    async fn run(&self, args: Value) -> Result<String> {
        let url = args
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();

        if url.is_empty() {
            return Ok("错误：URL 不能为空".to_string());
        }

        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Ok("错误：URL 必须以 http:// 或 https:// 开头".to_string());
        }

        let max_len = args
            .get("max_length")
            .and_then(|v| v.as_u64())
            .unwrap_or(MAX_CONTENT_LENGTH as u64)
            .min(50_000) as usize;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent("Mozilla/5.0 (compatible; agent-rs/0.1)")
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .unwrap_or_default();

        let resp = client
            .get(url)
            .send()
            .await
            .map_err(|e| AgentError::Llm(format!("请求失败: {e}")))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            return Ok(format!("HTTP 错误 {}: 无法获取页面内容", status));
        }

        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();

        if !content_type.contains("text/html")
            && !content_type.contains("text/plain")
            && !content_type.contains("application/json")
        {
            return Ok(format!(
                "不支持的内容类型: {}。仅支持 HTML 和纯文本页面。",
                content_type
            ));
        }

        let html = resp
            .text()
            .await
            .map_err(|e| AgentError::Llm(format!("读取响应失败: {e}")))?;

        let text = extract_text(&html);

        if text.is_empty() {
            return Ok("页面内容为空或无法提取文本".to_string());
        }

        if text.len() > max_len {
            Ok(format!(
                "{}\n\n...(内容已截断，共 {} 字符，显示前 {} 字符)",
                &text[..max_len],
                text.len(),
                max_len
            ))
        } else {
            Ok(text)
        }
    }
}

fn extract_text(html: &str) -> String {
    let mut result = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    let mut tag_name = String::new();
    let mut collecting_tag = false;
    let mut skip_depth = 0;
    let mut in_entity = false;
    let mut entity_buf = String::new();
    let mut last_was_space = true;
    let mut line_break_pending = false;

    let block_tags = [
        "script", "style", "noscript", "svg", "math", "head", "header", "footer",
        "nav", "aside",
    ];
    let break_tags = [
        "p", "div", "br", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "hr",
        "blockquote", "section", "article", "main", "figure", "figcaption", "dt",
        "dd",
    ];

    let chars: Vec<char> = html.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        let ch = chars[i];

        match ch {
            '<' => {
                in_tag = true;
                collecting_tag = true;
                tag_name.clear();

                if i + 1 < len && chars[i + 1] == '/' {
                    collecting_tag = false;
                }

                if line_break_pending {
                    result.push('\n');
                    last_was_space = true;
                    line_break_pending = false;
                }

                i += 1;
                continue;
            }
            '>' => {
                in_tag = false;

                if skip_depth > 0 {
                    let tn = tag_name.to_lowercase();
                    if tn.starts_with('/') {
                        let inner = tn.trim_start_matches('/');
                        if block_tags.contains(&inner.as_str()) {
                            skip_depth = skip_depth.saturating_sub(1);
                        }
                    }
                    tag_name.clear();
                    i += 1;
                    continue;
                }

                let tn = tag_name.to_lowercase();
                let is_closing = tn.starts_with('/');

                if collecting_tag {
                    if block_tags.contains(&tn.as_str()) {
                        skip_depth += 1;
                    }

                    if break_tags.contains(&tn.as_str()) {
                        line_break_pending = true;
                    }
                }

                if is_closing {
                    let inner = tn.trim_start_matches('/');
                    if break_tags.contains(&inner) {
                        line_break_pending = true;
                    }
                }

                tag_name.clear();
                i += 1;
                continue;
            }
            _ if in_tag => {
                if collecting_tag {
                    if ch.is_ascii_alphabetic() || ch == '/' {
                        tag_name.push(ch);
                    } else {
                        collecting_tag = false;
                    }
                }
                i += 1;
                continue;
            }
            _ if skip_depth > 0 => {
                i += 1;
                continue;
            }
            '&' => {
                in_entity = true;
                entity_buf.clear();
                entity_buf.push(ch);
                i += 1;
                continue;
            }
            ';' if in_entity => {
                in_entity = false;
                entity_buf.push(ch);
                match entity_buf.as_str() {
                    "&amp;" => push_char(&mut result, '&', &mut last_was_space),
                    "&lt;" => push_char(&mut result, '<', &mut last_was_space),
                    "&gt;" => push_char(&mut result, '>', &mut last_was_space),
                    "&quot;" => push_char(&mut result, '"', &mut last_was_space),
                    "&#39;" | "&apos;" => push_char(&mut result, '\'', &mut last_was_space),
                    "&nbsp;" => push_char(&mut result, ' ', &mut last_was_space),
                    _ => {
                        for ec in entity_buf.chars() {
                            push_char(&mut result, ec, &mut last_was_space);
                        }
                    }
                }
                entity_buf.clear();
                i += 1;
                continue;
            }
            _ if in_entity => {
                entity_buf.push(ch);
                i += 1;
                continue;
            }
            _ => {
                if line_break_pending {
                    result.push('\n');
                    last_was_space = true;
                    line_break_pending = false;
                }
                push_char(&mut result, ch, &mut last_was_space);
                i += 1;
            }
        }
    }

    clean_text(&result)
}

fn push_char(result: &mut String, ch: char, last_was_space: &mut bool) {
    if ch == ' ' || ch == '\t' || ch == '\r' {
        if !*last_was_space {
            result.push(' ');
            *last_was_space = true;
        }
    } else if ch == '\n' {
        if !*last_was_space {
            result.push('\n');
            *last_was_space = true;
        }
    } else {
        result.push(ch);
        *last_was_space = false;
    }
}

fn clean_text(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end()).collect();
    let mut cleaned = Vec::new();
    let mut empty_count = 0;

    for line in &lines {
        if line.trim().is_empty() {
            empty_count += 1;
            if empty_count <= 2 {
                cleaned.push("");
            }
        } else {
            empty_count = 0;
            cleaned.push(line);
        }
    }

    while cleaned.first().map_or(false, |l| l.is_empty()) {
        cleaned.remove(0);
    }
    while cleaned.last().map_or(false, |l| l.is_empty()) {
        cleaned.pop();
    }

    cleaned.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_text_simple() {
        let html = "<html><body><p>Hello World</p></body></html>";
        let text = extract_text(html);
        assert!(text.contains("Hello World"));
    }

    #[test]
    fn extract_text_strips_script() {
        let html = "<html><script>alert('xss')</script><body><p>Content</p></body></html>";
        let text = extract_text(html);
        assert!(!text.contains("alert"));
        assert!(text.contains("Content"));
    }

    #[test]
    fn extract_text_strips_style() {
        let html = "<style>body { color: red; }</style><p>Text</p>";
        let text = extract_text(html);
        assert!(!text.contains("color"));
        assert!(text.contains("Text"));
    }

    #[test]
    fn extract_text_entities() {
        let html = "<p>a &amp; b &lt; c</p>";
        let text = extract_text(html);
        assert!(text.contains("a & b < c"));
    }

    #[test]
    fn extract_text_nested() {
        let html = "<div><p>Line 1</p><p>Line 2</p></div>";
        let text = extract_text(html);
        assert!(text.contains("Line 1"));
        assert!(text.contains("Line 2"));
    }

    #[test]
    fn extract_text_empty() {
        assert!(extract_text("").is_empty());
        assert!(extract_text("<html></html>").is_empty());
    }

    #[test]
    fn extract_text_whitespace_cleanup() {
        let html = "<p>   spaced   out   </p>";
        let text = extract_text(html);
        assert!(text.contains("spaced out"));
    }

    #[test]
    fn clean_text_removes_excessive_blanks() {
        let text = "line1\n\n\n\n\nline2";
        let cleaned = clean_text(text);
        assert!(cleaned.matches('\n').count() <= 3);
    }
}
