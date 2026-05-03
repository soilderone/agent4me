use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

use crate::error::{AgentError, Result};
use crate::tools::base::Tool;

pub struct WebSearch {
    backend: WebSearchBackend,
    searxng_url: String,
    client: reqwest::Client,
}

#[derive(Debug, Clone, Copy)]
enum WebSearchBackend {
    DuckDuckGo,
    SearXNG,
}

impl WebSearch {
    pub fn new() -> Self {
        let backend = match std::env::var("AGENT_WEB_SEARCH_BACKEND")
            .unwrap_or_default()
            .to_lowercase()
            .as_str()
        {
            "searxng" => WebSearchBackend::SearXNG,
            _ => WebSearchBackend::DuckDuckGo,
        };

        let searxng_url = std::env::var("AGENT_SEARXNG_URL")
            .unwrap_or_else(|_| "http://localhost:8080".into());

        Self {
            backend,
            searxng_url,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .user_agent("Mozilla/5.0 (compatible; agent-rs/0.1)")
                .build()
                .unwrap_or_default(),
        }
    }
}

#[async_trait]
impl Tool for WebSearch {
    fn name(&self) -> &str {
        "web_search"
    }

    fn description(&self) -> &str {
        "Search the web for information. Returns a list of results with title, URL, and snippet."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search query string"
                },
                "max_results": {
                    "type": "integer",
                    "description": "Maximum number of results to return (default: 8, max: 20)"
                }
            },
            "required": ["query"]
        })
    }

    fn permission(&self) -> crate::tools::base::Permission {
        crate::tools::base::Permission::Auto
    }

    fn category(&self) -> &str {
        "web"
    }

    async fn run(&self, args: Value) -> Result<String> {
        let query = args
            .get("query")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();

        if query.is_empty() {
            return Ok("错误：搜索关键词不能为空".to_string());
        }

        let max = args
            .get("max_results")
            .and_then(|v| -> Option<u64> { v.as_u64() })
            .unwrap_or(8)
            .min(20) as usize;

        match self.backend {
            WebSearchBackend::DuckDuckGo => self.search_duckduckgo(query, max).await,
            WebSearchBackend::SearXNG => self.search_searxng(query, max).await,
        }
    }
}

impl WebSearch {
    async fn search_duckduckgo(&self, query: &str, max: usize) -> Result<String> {
        let url = format!(
            "https://html.duckduckgo.com/html/?q={}",
            urlencoding(query)
        );

        let resp = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|e| AgentError::Llm(format!("Web search request failed: {e}")))?;

        if !resp.status().is_success() {
            return Err(AgentError::Llm(format!(
                "Web search returned HTTP {}",
                resp.status()
            )));
        }

        let html = resp
            .text()
            .await
            .map_err(|e| AgentError::Llm(format!("Failed to read search response: {e}")))?;

        let results = parse_ddg_html(&html, max);

        if results.is_empty() {
            return Ok(format!("未找到与 '{}' 相关的结果", query));
        }

        let output: Vec<String> = results
            .iter()
            .enumerate()
            .map(|(i, r)| {
                format!(
                    "{}. {}\n   URL: {}\n   {}",
                    i + 1,
                    r.title,
                    r.url,
                    r.snippet
                )
            })
            .collect();

        Ok(output.join("\n\n"))
    }

    async fn search_searxng(&self, query: &str, max: usize) -> Result<String> {
        let url = format!(
            "{}/search?q={}&format=json&categories=general",
            self.searxng_url.trim_end_matches('/'),
            urlencoding(query)
        );

        let resp = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|e| AgentError::Llm(format!("SearXNG request failed: {e}")))?;

        if !resp.status().is_success() {
            return Err(AgentError::Llm(format!(
                "SearXNG returned HTTP {}",
                resp.status()
            )));
        }

        let data: Value = resp
            .json()
            .await
            .map_err(|e| AgentError::Llm(format!("Invalid SearXNG response: {e}")))?;

        let results = data
            .get("results")
            .and_then(|r| r.as_array())
            .map(|arr| {
                arr.iter()
                    .take(max)
                    .filter_map(|item| {
                        let title = item.get("title")?.as_str()?.to_string();
                        let url = item.get("url")?.as_str()?.to_string();
                        let snippet = item
                            .get("content")
                            .and_then(|c| c.as_str())
                            .unwrap_or("")
                            .to_string();
                        Some(SearchResult {
                            title,
                            url,
                            snippet,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        if results.is_empty() {
            return Ok(format!("未找到与 '{}' 相关的结果", query));
        }

        let output: Vec<String> = results
            .iter()
            .enumerate()
            .map(|(i, r)| {
                format!(
                    "{}. {}\n   URL: {}\n   {}",
                    i + 1,
                    r.title,
                    r.url,
                    r.snippet
                )
            })
            .collect();

        Ok(output.join("\n\n"))
    }
}

struct SearchResult {
    title: String,
    url: String,
    snippet: String,
}

fn parse_ddg_html(html: &str, max: usize) -> Vec<SearchResult> {
    let mut results = Vec::new();
    let mut in_result = false;
    let mut current_title = String::new();
    let mut current_url = String::new();
    let mut current_snippet = String::new();

    for line in html.lines() {
        let trimmed = line.trim();

        if trimmed.contains("class=\"result\"") || trimmed.contains("class='result'") {
            if in_result && !current_title.is_empty() && results.len() < max {
                results.push(SearchResult {
                    title: strip_tags(&current_title),
                    url: current_url.clone(),
                    snippet: strip_tags(&current_snippet),
                });
            }
            in_result = true;
            current_title.clear();
            current_url.clear();
            current_snippet.clear();
            continue;
        }

        if !in_result {
            continue;
        }

        if current_url.is_empty() {
            if let Some(href) = extract_href(trimmed) {
                if href.starts_with("http") {
                    current_url = href;
                }
            }
        }

        if trimmed.contains("class=\"result__a\"") || trimmed.contains("class='result__a'") {
            current_title = strip_tags(trimmed);
        }

        if trimmed.contains("class=\"result__snippet\"")
            || trimmed.contains("class='result__snippet'")
        {
            current_snippet = strip_tags(trimmed);
        }

        if trimmed.contains("</div>") && !current_title.is_empty() {
            if results.len() < max {
                results.push(SearchResult {
                    title: strip_tags(&current_title),
                    url: current_url.clone(),
                    snippet: strip_tags(&current_snippet),
                });
            }
            in_result = false;
            current_title.clear();
            current_url.clear();
            current_snippet.clear();
        }
    }

    results
}

fn strip_tags(html: &str) -> String {
    let mut result = String::new();
    let mut in_tag = false;
    let mut in_entity = false;
    let mut entity = String::new();

    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            '&' if !in_tag => {
                in_entity = true;
                entity.clear();
                entity.push(ch);
            }
            ';' if in_entity => {
                in_entity = false;
                entity.push(ch);
                match entity.as_str() {
                    "&amp;" => result.push('&'),
                    "&lt;" => result.push('<'),
                    "&gt;" => result.push('>'),
                    "&quot;" => result.push('"'),
                    "&#39;" | "&apos;" => result.push('\''),
                    "&nbsp;" => result.push(' '),
                    _ => result.push_str(&entity),
                }
                entity.clear();
            }
            _ if in_tag => {}
            _ if in_entity => entity.push(ch),
            _ => result.push(ch),
        }
    }

    result.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_href(html: &str) -> Option<String> {
    let patterns = ["href=\"", "href='"];
    for pat in &patterns {
        if let Some(start) = html.find(pat) {
            let rest = &html[start + pat.len()..];
            let end_quote = rest.find(if pat.contains('"') { '"' } else { '\'' })?;
            return Some(rest[..end_quote].to_string());
        }
    }
    None
}

fn urlencoding(s: &str) -> String {
    let mut result = String::with_capacity(s.len() * 3);
    for byte in s.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                result.push(*byte as char);
            }
            b' ' => result.push('+'),
            _ => {
                result.push('%');
                result.push_str(&format!("{:02X}", byte));
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_tags_basic() {
        assert_eq!(strip_tags("<b>Hello</b> <i>World</i>"), "Hello World");
    }

    #[test]
    fn strip_tags_entities() {
        assert_eq!(strip_tags("a &amp; b &lt; c"), "a & b < c");
    }

    #[test]
    fn strip_tags_empty() {
        assert_eq!(strip_tags(""), "");
    }

    #[test]
    fn strip_tags_nested() {
        assert_eq!(
            strip_tags("<div><p>Hello</p></div>"),
            "Hello"
        );
    }

    #[test]
    fn extract_href_double_quote() {
        assert_eq!(
            extract_href(r#"<a href="https://example.com">link</a>"#),
            Some("https://example.com".into())
        );
    }

    #[test]
    fn extract_href_single_quote() {
        assert_eq!(
            extract_href("<a href='https://example.com'>link</a>"),
            Some("https://example.com".into())
        );
    }

    #[test]
    fn urlencoding_spaces() {
        assert_eq!(urlencoding("hello world"), "hello+world");
    }

    #[test]
    fn urlencoding_special() {
        assert_eq!(urlencoding("a&b=c"), "a%26b%3Dc");
    }

    #[test]
    fn parse_ddg_html_empty() {
        let results = parse_ddg_html("", 5);
        assert!(results.is_empty());
    }

    #[test]
    fn parse_ddg_html_sample() {
        let html = r#"
<div class="result">
<a href="https://example.com" class="result__a">Example Title</a>
<a class="result__snippet">Example snippet text here</a>
</div>
"#;
        let results = parse_ddg_html(html, 5);
        assert!(!results.is_empty());
        assert_eq!(results[0].title, "Example Title");
        assert_eq!(results[0].url, "https://example.com");
    }
}
