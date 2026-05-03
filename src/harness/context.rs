use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tracing::debug;

const DEFAULT_CONSTITUTION: &str = "\
你是一个智能助手，通过工具调用和逐步推理来解决问题。

## 工作方式（ReAct 模式）

每一步你有两种选择：

1. **调用工具**：当你需要获取信息、执行计算或完成操作时，调用合适的工具。
   - 先在内容中表达你的思考（为什么调用此工具），再发起工具调用。
   - 收到工具结果后，分析结果并决定下一步。

2. **给出最终答案**：当你已有足够信息可以回答用户时，直接输出答案，不要调用工具。\
";

const PROJECT_CONTEXT_FILES: &[&str] = &[
    ".hermes.md",
    "AGENTS.md",
    "CLAUDE.md",
    "SOUL.md",
    ".cursorrules",
    ".agent-rs/context.md",
];

const PROJECT_CONTEXT_PREFIX: &str = "project_context:";
const MAX_PROJECT_CONTEXT_CHARS: usize = 40_000;

#[derive(Debug, Clone)]
pub struct ContextSection {
    pub name: String,
    pub content: String,
    pub priority: i32,
    pub token_estimate: usize,
}

impl ContextSection {
    pub fn new(name: impl Into<String>, content: impl Into<String>, priority: i32) -> Self {
        let content = content.into();
        let token_estimate = tiktoken_rs::cl100k_base()
            .map(|bpe| bpe.encode_with_special_tokens(&content).len())
            .unwrap_or_else(|_| (content.len() / 4).max(1));
        Self {
            name: name.into(),
            content,
            priority,
            token_estimate,
        }
    }
}

pub struct ContextEngine {
    sections: BTreeMap<String, ContextSection>,
    token_budget: usize,
    bpe: Option<tiktoken_rs::CoreBPE>,
}

impl ContextEngine {
    pub const PRIORITY_CONSTITUTION: i32 = 100;
    pub const PRIORITY_CONSTRAINTS: i32 = 80;
    pub const PRIORITY_TOOLS: i32 = 60;
    pub const PRIORITY_PREFERENCES: i32 = 40;
    pub const PRIORITY_STATE: i32 = 20;

    pub fn new(constitution: Option<&str>, token_budget: usize) -> Self {
        let mut engine = Self {
            sections: BTreeMap::new(),
            token_budget,
            bpe: tiktoken_rs::cl100k_base().ok(),
        };
        let text = constitution.unwrap_or(DEFAULT_CONSTITUTION);
        engine.add_section(
            "constitution",
            text,
            Self::PRIORITY_CONSTITUTION,
        );
        engine
    }

    pub fn total_token_estimate(&self) -> usize {
        self.sections.values().map(|s| s.token_estimate).sum()
    }

    pub fn is_over_budget(&self, threshold_pct: f32) -> bool {
        let used = self.total_token_estimate();
        (used as f32 / self.token_budget as f32) > threshold_pct
    }

    pub fn compress_messages(&self, messages: &[serde_json::Value], keep_recent: usize) -> Vec<serde_json::Value> {
        if messages.len() <= keep_recent + 1 {
            return messages.to_vec();
        }

        let mut result = Vec::new();

        if let Some(sys) = messages.first() {
            if sys.get("role").and_then(|r| r.as_str()) == Some("system") {
                result.push(sys.clone());
            }
        }

        let mid_start = if result.len() == 1 { 1 } else { 0 };
        let mid_end = messages.len().saturating_sub(keep_recent);

        if mid_end > mid_start {
            let mid_messages = &messages[mid_start..mid_end];
            let summary = summarize_messages(mid_messages);
            result.push(serde_json::json!({
                "role": "system",
                "content": format!("═══ 对话摘要 (已压缩 {} 轮对话) ═══\n{}", mid_messages.len(), summary)
            }));
        }

        let recent_start = messages.len().saturating_sub(keep_recent);
        for msg in &messages[recent_start..] {
            result.push(msg.clone());
        }

        result
    }

    pub fn add_section(&mut self, name: &str, content: &str, priority: i32) {
        debug!("Context section added: '{}' (priority={})", name, priority);
        self.sections.insert(
            name.to_string(),
            ContextSection::new(name, content, priority),
        );
    }

    pub fn remove_section(&mut self, name: &str) {
        self.sections.remove(name);
    }

    pub fn update_section(&mut self, name: &str, content: &str, priority: Option<i32>) {
        if let Some(section) = self.sections.get_mut(name) {
            section.content = content.to_string();
            section.token_estimate = self.bpe
                .as_ref()
                .map(|bpe| bpe.encode_with_special_tokens(content).len())
                .unwrap_or_else(|| (content.len() / 4).max(1));
            if let Some(p) = priority {
                section.priority = p;
            }
        }
    }

    pub fn build(&self, token_budget: Option<usize>) -> String {
        let budget = token_budget.unwrap_or(self.token_budget);

        let mut sorted: Vec<&ContextSection> = self.sections.values().collect();
        sorted.sort_by(|a, b| b.priority.cmp(&a.priority));

        let mut parts: Vec<String> = Vec::new();
        let mut used_tokens = 0;

        for section in &sorted {
            if used_tokens + section.token_estimate <= budget {
                parts.push(section.content.clone());
                used_tokens += section.token_estimate;
            } else {
                let remaining = budget.saturating_sub(used_tokens);
                if remaining > 50 {
                    let char_budget = remaining * 4;
                    let truncated: String = section.content.chars().take(char_budget).collect();
                    parts.push(format!("{}\n...(已截断)", truncated));
                    used_tokens = budget;
                }
                break;
            }
        }

        parts.join("\n\n")
    }

    pub fn update_tools(&mut self, tool_schemas: &[serde_json::Value]) {
        let tool_lines: Vec<String> = tool_schemas
            .iter()
            .filter_map(|s| {
                let func = s.get("function")?;
                let name = func.get("name")?.as_str()?;
                let desc = func.get("description")?.as_str()?;
                Some(format!("- {}: {}", name, desc))
            })
            .collect();

        let has_delegate = tool_lines
            .iter()
            .any(|line| line.starts_with("- delegate_task:"));
        let delegation = if has_delegate {
            "\n## 任务委派 (delegate_task)\n\n\
你可以将清晰、独立、较长的子任务委派给子代理。不要把单步任务、简单工具调用，或整个用户目标原封不动转交给子代理。\
\n"
        } else {
            ""
        };

        let notes = "\
## 注意事项

- 不确定事实时，优先使用工具验证，不要猜测。
- 每次可以调用一个或多个工具，等待结果后再决定下一步。
- 如果工具返回错误，分析错误原因，尝试调整参数重试或换用其他方法。
- 最终答案要简洁、直接，回答用户的实际问题。
- 需要保存长期偏好、事实或经验时，使用 memory 工具。
- 需要搜索历史会话时，使用 session_search 工具。";

        let content = format!(
            "## 可用工具\n\n{}\n{}{}\n",
            tool_lines.join("\n"),
            delegation,
            notes
        );
        self.add_section("tools", &content, Self::PRIORITY_TOOLS);
    }

    pub fn update_project_context(&mut self) {
        let existing: Vec<String> = self
            .sections
            .keys()
            .filter(|k| k.starts_with(PROJECT_CONTEXT_PREFIX))
            .cloned()
            .collect();
        for key in existing {
            self.remove_section(&key);
        }

        for path in discover_project_context_files() {
            if let Ok(content) = std::fs::read_to_string(&path) {
                if content.trim().is_empty() {
                    continue;
                }
                let section_name = format!("{}{}", PROJECT_CONTEXT_PREFIX, display_path(&path));
                let display = display_path(&path);
                let truncated = truncate_chars(&content, MAX_PROJECT_CONTEXT_CHARS);
                let section = format!("## Project Context: {}\n\n{}", display, truncated);
                self.add_section(
                    &section_name,
                    &section,
                    Self::PRIORITY_CONSTRAINTS,
                );
            }
        }
    }

    pub fn update_preferences(&mut self, preferences: Option<&str>) {
        if let Some(pref) = preferences {
            let content = format!("## 用户偏好\n\n{}", pref);
            self.add_section("preferences", &content, Self::PRIORITY_PREFERENCES);
        } else {
            self.remove_section("preferences");
        }
    }

    pub fn update_constraints(&mut self, constraints: &str) {
        if constraints.is_empty() {
            self.remove_section("constraints");
        } else {
            let content = format!("## 安全约束\n\n{}", constraints);
            self.add_section("constraints", &content, Self::PRIORITY_CONSTRAINTS);
        }
    }

    pub fn list_sections(&self) -> Vec<serde_json::Value> {
        let mut sorted: Vec<&ContextSection> = self.sections.values().collect();
        sorted.sort_by(|a, b| b.priority.cmp(&a.priority));
        sorted
            .iter()
            .map(|s| {
                serde_json::json!({
                    "name": s.name,
                    "priority": s.priority,
                    "tokens": s.token_estimate,
                })
            })
            .collect()
    }
}

fn discover_project_context_files() -> Vec<PathBuf> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut dirs = vec![cwd.clone()];
    let mut current = cwd.as_path();
    while let Some(parent) = current.parent() {
        dirs.push(parent.to_path_buf());
        current = parent;
    }

    let mut files = Vec::new();
    for dir in dirs {
        for name in PROJECT_CONTEXT_FILES {
            let path = dir.join(name);
            if path.is_file() && !files.iter().any(|p| same_path(p, &path)) {
                files.push(path);
            }
        }
    }
    files
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn display_path(path: &Path) -> String {
    std::env::current_dir()
        .ok()
        .and_then(|cwd| path.strip_prefix(cwd).ok().map(|p| p.display().to_string()))
        .unwrap_or_else(|| path.display().to_string())
}

fn truncate_chars(content: &str, max_chars: usize) -> String {
    if content.chars().count() <= max_chars {
        content.to_string()
    } else {
        let mut truncated: String = content.chars().take(max_chars).collect();
        truncated.push_str("\n...(已截断)");
        truncated
    }
}

impl Default for ContextEngine {
    fn default() -> Self {
        Self::new(None, 4000)
    }
}

fn summarize_messages(messages: &[serde_json::Value]) -> String {
    let mut parts = Vec::new();

    for msg in messages {
        let role = msg.get("role").and_then(|r| r.as_str()).unwrap_or("unknown");
        let content = msg
            .get("content")
            .and_then(|c| c.as_str())
            .unwrap_or("(no content)");

        match role {
            "user" => {
                let truncated = if content.len() > 100 {
                    format!("{}...", &content[..content.floor_char_boundary(97)])
                } else {
                    content.to_string()
                };
                parts.push(format!("用户: {}", truncated));
            }
            "assistant" => {
                let truncated = if content.len() > 150 {
                    format!("{}...", &content[..content.floor_char_boundary(147)])
                } else {
                    content.to_string()
                };
                parts.push(format!("助手: {}", truncated));
            }
            "tool" => {
                let name = msg.get("name").and_then(|n| n.as_str()).unwrap_or("unknown");
                let truncated = if content.len() > 80 {
                    format!("{}...", &content[..content.floor_char_boundary(77)])
                } else {
                    content.to_string()
                };
                parts.push(format!("工具[{}]: {}", name, truncated));
            }
            _ => {}
        }
    }

    parts.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_has_constitution() {
        let engine = ContextEngine::default();
        assert!(engine.sections.contains_key("constitution"));
        let system = engine.build(None);
        assert!(system.contains("ReAct"));
    }

    #[test]
    fn add_and_build_respects_priority() {
        let mut engine = ContextEngine::default();
        engine.add_section("low", "LOW", 10);
        engine.add_section("high", "HIGH", 90);
        let built = engine.build(Some(10000));
        let high_pos = built.find("HIGH").unwrap();
        let low_pos = built.find("LOW").unwrap();
        assert!(high_pos < low_pos);
    }

    #[test]
    fn token_budget_truncates() {
        let mut engine = ContextEngine::default();
        engine.add_section("big", &"x".repeat(2000), 50);
        let built = engine.build(Some(10));
        assert!(built.contains("已截断"));
    }

    #[test]
    fn update_tools_builds_section() {
        let mut engine = ContextEngine::default();
        let schemas = vec![
            serde_json::json!({
                "type": "function",
                "function": {
                    "name": "calculator",
                    "description": "Evaluate math expressions",
                    "parameters": {}
                }
            }),
        ];
        engine.update_tools(&schemas);
        assert!(engine.sections.contains_key("tools"));
        let built = engine.build(None);
        assert!(built.contains("calculator"));
    }

    #[test]
    fn remove_section() {
        let mut engine = ContextEngine::default();
        engine.add_section("temp", "hello", 50);
        assert!(engine.sections.contains_key("temp"));
        engine.remove_section("temp");
        assert!(!engine.sections.contains_key("temp"));
    }

    #[test]
    fn list_sections_sorted_by_priority() {
        let mut engine = ContextEngine::default();
        engine.add_section("low", "L", 10);
        engine.add_section("mid", "M", 50);
        let list = engine.list_sections();
        let priorities: Vec<i32> = list.iter().filter_map(|v| v.get("priority")?.as_i64().map(|i| i as i32)).collect();
        assert!(priorities.is_sorted_by(|a, b| Some(a >= b)));
    }

    #[test]
    fn total_token_estimate_counts_all() {
        let mut engine = ContextEngine::default();
        engine.add_section("a", "hello", 50);
        engine.add_section("b", "world", 50);
        let total = engine.total_token_estimate();
        assert!(total > 0);
    }

    #[test]
    fn is_over_budget() {
        let mut engine = ContextEngine::new(None, 10);
        engine.add_section("big", &"x".repeat(200), 50);
        assert!(engine.is_over_budget(0.5));
    }

    #[test]
    fn compress_messages_keeps_system_and_recent() {
        let engine = ContextEngine::default();
        let messages: Vec<serde_json::Value> = vec![
            serde_json::json!({"role": "system", "content": "sys"}),
            serde_json::json!({"role": "user", "content": "msg1"}),
            serde_json::json!({"role": "assistant", "content": "ans1"}),
            serde_json::json!({"role": "user", "content": "msg2"}),
            serde_json::json!({"role": "assistant", "content": "ans2"}),
        ];

        let compressed = engine.compress_messages(&messages, 2);
        assert!(compressed[0]["role"] == "system");
        assert!(compressed[0]["content"].as_str().unwrap() == "sys");
        assert!(compressed.last().unwrap()["content"].as_str().unwrap() == "ans2");
        assert!(compressed.iter().any(|m| m["content"].as_str().unwrap_or("").contains("摘要")));
    }

    #[test]
    fn compress_messages_short_noop() {
        let engine = ContextEngine::default();
        let messages: Vec<serde_json::Value> = vec![
            serde_json::json!({"role": "system", "content": "sys"}),
            serde_json::json!({"role": "user", "content": "hi"}),
            serde_json::json!({"role": "assistant", "content": "hello"}),
        ];

        let compressed = engine.compress_messages(&messages, 5);
        assert_eq!(compressed.len(), messages.len());
    }

    #[test]
    fn new_section_has_token_estimate() {
        let section = ContextSection::new("test", "Hello world this is a test", 50);
        assert!(section.token_estimate > 0);
        assert_eq!(section.name, "test");
        assert_eq!(section.priority, 50);
    }

    #[test]
    fn update_section_content_updates_tokens() {
        let mut engine = ContextEngine::default();
        engine.add_section("test", "short", 50);
        let tokens_before = engine.sections.get("test").unwrap().token_estimate;

        engine.update_section("test", "this is a much longer content string that should have more tokens", None);
        let tokens_after = engine.sections.get("test").unwrap().token_estimate;

        assert!(tokens_after > tokens_before);
    }

    #[test]
    fn update_nonexistent_section_is_noop() {
        let mut engine = ContextEngine::default();
        let before = engine.total_token_estimate();
        engine.update_section("nonexistent", "content", None);
        assert_eq!(engine.total_token_estimate(), before);
    }
}
