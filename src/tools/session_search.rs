use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::Mutex;

use crate::error::Result;
use crate::memory::session_db::SessionDb;
use crate::tools::base::{Permission, Tool};

pub struct SessionSearch {
    db: Arc<Mutex<SessionDb>>,
}

impl SessionSearch {
    pub fn new(db: Arc<Mutex<SessionDb>>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl Tool for SessionSearch {
    fn name(&self) -> &str {
        "session_search"
    }

    fn description(&self) -> &str {
        "Search past conversation sessions for relevant information. Returns matching messages from previous conversations."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search query to find in past conversations"
                },
                "max_results": {
                    "type": "integer",
                    "description": "Maximum number of results (default: 10, max: 30)"
                }
            },
            "required": ["query"]
        })
    }

    fn permission(&self) -> Permission {
        Permission::Auto
    }

    fn category(&self) -> &str {
        "memory"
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
            .and_then(|v| v.as_u64())
            .unwrap_or(10)
            .min(30) as usize;

        let db = self.db.lock().await;
        let results = db
            .search_messages(query, max)
            .map_err(|e| crate::error::AgentError::Storage(format!("搜索失败: {}", e)))?;

        if results.is_empty() {
            return Ok(format!("未找到与 '{}' 相关的历史对话", query));
        }

        let output: Vec<String> = results
            .iter()
            .map(|msg| {
                let timestamp = chrono::DateTime::from_timestamp(msg.timestamp, 0)
                    .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_else(|| msg.timestamp.to_string());
                format!(
                    "[{}] (session: {}) {}: {}",
                    timestamp,
                    &msg.session_id[..msg.session_id.len().min(12)],
                    msg.role,
                    truncate(&msg.content, 200)
                )
            })
            .collect();

        Ok(output.join("\n\n"))
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        s[..s.floor_char_boundary(max)].to_string() + "..."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_db() -> Arc<Mutex<SessionDb>> {
        let db = SessionDb::open(":memory:").unwrap();
        db.create_session("test-session-001", "cli", "test").unwrap();
        db.save_message("test-session-001", "user", "Rust is a systems programming language").unwrap();
        db.save_message("test-session-001", "assistant", "Yes, Rust provides memory safety without GC").unwrap();
        db.save_message("test-session-001", "user", "What about Python?").unwrap();
        Arc::new(Mutex::new(db))
    }

    #[tokio::test]
    async fn search_finds_results() {
        let tool = SessionSearch::new(setup_db());
        let result = tool
            .run(json!({"query": "Rust programming"}))
            .await
            .unwrap();
        assert!(result.contains("Rust"));
    }

    #[tokio::test]
    async fn search_empty_query() {
        let tool = SessionSearch::new(setup_db());
        let result = tool
            .run(json!({"query": ""}))
            .await
            .unwrap();
        assert!(result.contains("错误"));
    }

    #[tokio::test]
    async fn search_no_results() {
        let tool = SessionSearch::new(setup_db());
        let result = tool
            .run(json!({"query": "quantum computing xyz"}))
            .await
            .unwrap();
        assert!(result.contains("未找到"));
    }
}
