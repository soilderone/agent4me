use async_trait::async_trait;
use regex::Regex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tracing::warn;

use crate::error::Result;
use crate::harness::checkpoint;
use crate::tools::base::{Permission, Tool};

pub struct ReadFile;
pub struct WriteFile;
pub struct PatchFile;
pub struct SearchFiles;

const MAX_FILE_SIZE: usize = 1_000_000;

fn resolve_path(path_str: &str) -> PathBuf {
    let path = PathBuf::from(path_str);
    if path.is_absolute() {
        path
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    }
}

fn validate_path(path: &Path) -> std::result::Result<(), String> {
    let canonical = canonicalize_for_validation(path)?;

    let canonical_str = canonical.to_string_lossy();

    let blocked = ["/etc/passwd", "/etc/shadow", "/etc/hosts", "/proc/", "/sys/"];
    for b in &blocked {
        if canonical_str.starts_with(b) {
            return Err(format!("不允许访问系统文件: {}", b));
        }
    }

    Ok(())
}

fn canonicalize_for_validation(path: &Path) -> std::result::Result<PathBuf, String> {
    if let Ok(canonical) = path.canonicalize() {
        return Ok(canonical);
    }

    let mut missing = Vec::new();
    let mut current = path;
    while !current.exists() {
        if let Some(name) = current.file_name() {
            missing.push(name.to_os_string());
        }
        current = current
            .parent()
            .ok_or_else(|| "路径无效: 找不到可用的父目录".to_string())?;
    }

    let mut canonical = current
        .canonicalize()
        .map_err(|e| format!("路径无效: {}", e))?;
    for part in missing.iter().rev() {
        canonical.push(part);
    }
    Ok(canonical)
}

macro_rules! impl_read_file {
    () => {
        fn name(&self) -> &str {
            "read_file"
        }

        fn description(&self) -> &str {
            "Read the contents of a file. Supports reading specific line ranges."
        }

        fn parameters(&self) -> Value {
            json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Path to the file to read (absolute or relative)"
                    },
                    "offset": {
                        "type": "integer",
                        "description": "Line number to start reading from (1-indexed, default: 1)"
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Maximum number of lines to read (default: 2000)"
                    }
                },
                "required": ["path"]
            })
        }

        fn permission(&self) -> Permission {
            Permission::Auto
        }

        fn category(&self) -> &str {
            "file"
        }

        async fn run(&self, args: Value) -> Result<String> {
            let path_str = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
            if path_str.is_empty() {
                return Ok("错误：文件路径不能为空".to_string());
            }

            let path = resolve_path(path_str);
            validate_path(&path).map_err(|e| crate::error::AgentError::Tool {
                name: "read_file".into(),
                reason: e,
            })?;

            if !path.exists() {
                return Ok(format!("文件不存在: {}", path.display()));
            }

            if !path.is_file() {
                return Ok(format!("路径不是文件: {}", path.display()));
            }

            let metadata = std::fs::metadata(&path).map_err(|e| crate::error::AgentError::Tool {
                name: "read_file".into(),
                reason: format!("无法读取文件元数据: {}", e),
            })?;

            if metadata.len() as usize > MAX_FILE_SIZE {
                return Ok(format!(
                    "文件过大 ({} bytes)，最大支持 {} bytes",
                    metadata.len(),
                    MAX_FILE_SIZE
                ));
            }

            let content = std::fs::read_to_string(&path).map_err(|e| crate::error::AgentError::Tool {
                name: "read_file".into(),
                reason: format!("读取文件失败: {}", e),
            })?;

            let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(1).max(1) as usize;
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(2000).min(5000) as usize;

            let lines: Vec<&str> = content.lines().collect();
            let total_lines = lines.len();

            let start = (offset - 1).min(total_lines);
            let end = (start + limit).min(total_lines);

            if start >= total_lines {
                return Ok(format!(
                    "文件共 {} 行，请求的起始行 {} 超出范围",
                    total_lines, offset
                ));
            }

            let selected: Vec<String> = lines[start..end]
                .iter()
                .enumerate()
                .map(|(i, line)| format!("{}: {}", start + i + 1, line))
                .collect();

            let mut output = selected.join("\n");

            if end < total_lines {
                output.push_str(&format!(
                    "\n\n...(共 {} 行，已显示第 {}-{} 行)",
                    total_lines,
                    start + 1,
                    end
                ));
            }

            Ok(output)
        }
    };
}

impl ReadFile {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for ReadFile {
    impl_read_file!();
}

impl WriteFile {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for WriteFile {
    fn name(&self) -> &str {
        "write_file"
    }

    fn description(&self) -> &str {
        "Write content to a file. Creates parent directories if needed. Use for creating or completely overwriting files."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to write"
                },
                "content": {
                    "type": "string",
                    "description": "Content to write to the file"
                },
                "append": {
                    "type": "boolean",
                    "description": "If true, append to file instead of overwriting (default: false)"
                }
            },
            "required": ["path", "content"]
        })
    }

    fn permission(&self) -> Permission {
        Permission::Confirm
    }

    fn category(&self) -> &str {
        "file"
    }

    async fn run(&self, args: Value) -> Result<String> {
        let path_str = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
        let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
        let append = args.get("append").and_then(|v| v.as_bool()).unwrap_or(false);

        if path_str.is_empty() {
            return Ok("错误：文件路径不能为空".to_string());
        }

        let path = resolve_path(path_str);
        validate_path(&path).map_err(|e| crate::error::AgentError::Tool {
            name: "write_file".into(),
            reason: e,
        })?;

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| crate::error::AgentError::Tool {
                name: "write_file".into(),
                reason: format!("创建目录失败: {}", e),
            })?;
        }

        let checkpoint_id = checkpoint::create_checkpoint(&[path.clone()], "write_file")
            .map_err(|e| crate::error::AgentError::Tool {
                name: "write_file".into(),
                reason: e,
            })?;

        if append {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(|e| crate::error::AgentError::Tool {
                    name: "write_file".into(),
                    reason: format!("打开文件失败: {}", e),
                })?;
            use std::io::Write;
            write!(file, "{}", content).map_err(|e| crate::error::AgentError::Tool {
                name: "write_file".into(),
                reason: format!("写入文件失败: {}", e),
            })?;
        } else {
            std::fs::write(&path, content).map_err(|e| crate::error::AgentError::Tool {
                name: "write_file".into(),
                reason: format!("写入文件失败: {}", e),
            })?;
        }

        let action = if append { "追加到" } else { "写入" };
        let checkpoint_note = checkpoint_id
            .map(|id| format!("，checkpoint={}", id))
            .unwrap_or_default();
        Ok(format!(
            "已{}文件: {} ({} 字符{})",
            action,
            path.display(),
            content.len(),
            checkpoint_note
        ))
    }
}

impl PatchFile {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for PatchFile {
    fn name(&self) -> &str {
        "patch_file"
    }

    fn description(&self) -> &str {
        "Make a precise replacement in a file. Finds old_string and replaces it with new_string. The old_string must match exactly one location in the file."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to patch"
                },
                "old_string": {
                    "type": "string",
                    "description": "The exact text to find and replace"
                },
                "new_string": {
                    "type": "string",
                    "description": "The replacement text"
                }
            },
            "required": ["path", "old_string", "new_string"]
        })
    }

    fn permission(&self) -> Permission {
        Permission::Confirm
    }

    fn category(&self) -> &str {
        "file"
    }

    async fn run(&self, args: Value) -> Result<String> {
        let path_str = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
        let old_string = args.get("old_string").and_then(|v| v.as_str()).unwrap_or("");
        let new_string = args.get("new_string").and_then(|v| v.as_str()).unwrap_or("");

        if path_str.is_empty() || old_string.is_empty() {
            return Ok("错误：path 和 old_string 不能为空".to_string());
        }

        let path = resolve_path(path_str);
        validate_path(&path).map_err(|e| crate::error::AgentError::Tool {
            name: "patch_file".into(),
            reason: e,
        })?;

        if !path.exists() {
            return Ok(format!("文件不存在: {}", path.display()));
        }

        let content = std::fs::read_to_string(&path).map_err(|e| crate::error::AgentError::Tool {
            name: "patch_file".into(),
            reason: format!("读取文件失败: {}", e),
        })?;

        let count = content.matches(old_string).count();
        if count == 0 {
            return Ok(format!(
                "未找到匹配内容。请检查 old_string 是否与文件中的内容完全一致。"
            ));
        }
        if count > 1 {
            return Ok(format!(
                "找到 {} 处匹配，old_string 必须在文件中唯一。请提供更多上下文以精确匹配。",
                count
            ));
        }

        let new_content = content.replacen(old_string, new_string, 1);

        let checkpoint_id = checkpoint::create_checkpoint(&[path.clone()], "patch_file")
            .map_err(|e| crate::error::AgentError::Tool {
                name: "patch_file".into(),
                reason: e,
            })?;

        std::fs::write(&path, &new_content).map_err(|e| crate::error::AgentError::Tool {
            name: "patch_file".into(),
            reason: format!("写入文件失败: {}", e),
        })?;

        let checkpoint_note = checkpoint_id
            .map(|id| format!("，checkpoint={}", id))
            .unwrap_or_default();
        Ok(format!(
            "已替换文件 {} 中的 1 处内容{}",
            path.display(),
            checkpoint_note
        ))
    }
}

impl SearchFiles {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for SearchFiles {
    fn name(&self) -> &str {
        "search_files"
    }

    fn description(&self) -> &str {
        "Search for a regex pattern in files. Returns matching file paths and line numbers."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Regex pattern to search for"
                },
                "path": {
                    "type": "string",
                    "description": "Directory to search in (default: current directory)"
                },
                "include": {
                    "type": "string",
                    "description": "File glob pattern to include, e.g. '*.rs' or '*.py' (default: all files)"
                },
                "max_results": {
                    "type": "integer",
                    "description": "Maximum number of results (default: 50, max: 200)"
                }
            },
            "required": ["pattern"]
        })
    }

    fn permission(&self) -> Permission {
        Permission::Auto
    }

    fn category(&self) -> &str {
        "file"
    }

    async fn run(&self, args: Value) -> Result<String> {
        let pattern_str = args.get("pattern").and_then(|v| v.as_str()).unwrap_or("");
        if pattern_str.is_empty() {
            return Ok("错误：搜索模式不能为空".to_string());
        }

        let re = match Regex::new(pattern_str) {
            Ok(r) => r,
            Err(e) => return Ok(format!("无效的正则表达式: {}", e)),
        };

        let search_dir = args
            .get("path")
            .and_then(|v| v.as_str())
            .map(resolve_path)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());

        if !search_dir.is_dir() {
            return Ok(format!("目录不存在: {}", search_dir.display()));
        }

        let include_glob = args.get("include").and_then(|v| v.as_str()).unwrap_or("**/*");
        let max_results = args
            .get("max_results")
            .and_then(|v| v.as_u64())
            .unwrap_or(50)
            .min(200) as usize;

        let glob_pattern = format!("{}/{}", search_dir.display(), include_glob);
        let paths = match glob::glob(&glob_pattern) {
            Ok(p) => p,
            Err(e) => return Ok(format!("无效的 glob 模式 '{}': {}", include_glob, e)),
        };

        let mut results = Vec::new();
        let skip_dirs = [
            "node_modules", ".git", "target", "__pycache__", ".venv", "venv",
            "dist", "build", ".next", ".nuxt",
        ];

        for entry in paths {
            let entry = match entry {
                Ok(e) => e,
                Err(_) => continue,
            };

            let path_str_entry = entry.to_string_lossy();
            if skip_dirs.iter().any(|d| path_str_entry.contains(d)) {
                continue;
            }

            if !entry.is_file() {
                continue;
            }

            let content = match std::fs::read_to_string(&entry) {
                Ok(c) => c,
                Err(_) => continue,
            };

            for (line_num, line) in content.lines().enumerate() {
                if re.is_match(line) {
                    let relative = entry
                        .strip_prefix(&search_dir)
                        .unwrap_or(&entry)
                        .display()
                        .to_string();

                    let trimmed = line.trim();
                    let display_line = if trimmed.len() > 200 {
                        format!("{}...", &trimmed[..trimmed.floor_char_boundary(197)])
                    } else {
                        trimmed.to_string()
                    };

                    results.push(format!("{}:{}: {}", relative, line_num + 1, display_line));

                    if results.len() >= max_results {
                        break;
                    }
                }
            }

            if results.len() >= max_results {
                break;
            }
        }

        if results.is_empty() {
            Ok(format!(
                "在 {} 中未找到匹配 '{}' 的内容",
                search_dir.display(),
                pattern_str
            ))
        } else {
            let mut output = results.join("\n");
            if results.len() >= max_results {
                output.push_str(&format!(
                    "\n\n...(已达到最大结果数 {})",
                    max_results
                ));
            }
            Ok(output)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_path_absolute() {
        let p = resolve_path("/tmp/test.txt");
        assert!(p.is_absolute());
    }

    #[test]
    fn resolve_path_relative() {
        let p = resolve_path("test.txt");
        assert!(p.is_absolute());
    }

    #[tokio::test]
    async fn read_file_missing() {
        let tool = ReadFile::new();
        let result = tool
            .run(json!({"path": "/nonexistent/file.txt"}))
            .await
            .unwrap();
        assert!(result.contains("文件不存在") || result.contains("路径无效"));
    }

    #[tokio::test]
    async fn read_file_empty_path() {
        let tool = ReadFile::new();
        let result = tool.run(json!({"path": ""})).await.unwrap();
        assert!(result.contains("错误"));
    }

    #[tokio::test]
    async fn write_file_empty_path() {
        let tool = WriteFile::new();
        let result = tool.run(json!({"path": "", "content": "hi"})).await.unwrap();
        assert!(result.contains("错误"));
    }

    #[tokio::test]
    async fn patch_file_empty_old() {
        let tool = PatchFile::new();
        let result = tool
            .run(json!({"path": "test.txt", "old_string": "", "new_string": "x"}))
            .await
            .unwrap();
        assert!(result.contains("错误"));
    }

    #[tokio::test]
    async fn search_files_bad_regex() {
        let tool = SearchFiles::new();
        let result = tool
            .run(json!({"pattern": "[invalid"}))
            .await
            .unwrap();
        assert!(result.contains("无效"));
    }

    #[tokio::test]
    async fn write_and_read_file() {
        let dir = std::env::temp_dir().join("agent_rs_test_write_read");
        let _ = std::fs::create_dir_all(&dir);
        let file_path = dir.join("test.txt");
        let file_str = file_path.to_string_lossy().to_string();

        let writer = WriteFile::new();
        let result = writer
            .run(json!({"path": file_str, "content": "line1\nline2\nline3"}))
            .await
            .unwrap();
        assert!(result.contains("写入"));

        let reader = ReadFile::new();
        let result = reader
            .run(json!({"path": file_str}))
            .await
            .unwrap();
        assert!(result.contains("line1"));
        assert!(result.contains("line3"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn patch_file_unique_match() {
        let dir = std::env::temp_dir().join("agent_rs_test_patch");
        let _ = std::fs::create_dir_all(&dir);
        let file_path = dir.join("patch_test.txt");
        let file_str = file_path.to_string_lossy().to_string();

        std::fs::write(&file_path, "hello world\nfoo bar\nhello world").unwrap();

        let patcher = PatchFile::new();
        let result = patcher
            .run(json!({
                "path": file_str,
                "old_string": "foo bar",
                "new_string": "baz qux"
            }))
            .await
            .unwrap();
        assert!(result.contains("已替换"));

        let content = std::fs::read_to_string(&file_path).unwrap();
        assert!(content.contains("baz qux"));
        assert!(!content.contains("foo bar"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn patch_file_multiple_match() {
        let dir = std::env::temp_dir().join("agent_rs_test_patch_multi");
        let _ = std::fs::create_dir_all(&dir);
        let file_path = dir.join("multi.txt");
        let file_str = file_path.to_string_lossy().to_string();

        std::fs::write(&file_path, "aaa\nbbb\naaa").unwrap();

        let patcher = PatchFile::new();
        let result = patcher
            .run(json!({
                "path": file_str,
                "old_string": "aaa",
                "new_string": "ccc"
            }))
            .await
            .unwrap();
        assert!(result.contains("2 处匹配"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn search_files_finds_pattern() {
        let dir = std::env::temp_dir().join("agent_rs_test_search");
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("example.rs"), "fn hello() {\n    println!(\"world\");\n}").unwrap();

        let searcher = SearchFiles::new();
        let result = searcher
            .run(json!({
                "pattern": "fn hello",
                "path": dir.to_string_lossy()
            }))
            .await
            .unwrap();
        assert!(result.contains("example.rs"));
        assert!(result.contains("fn hello"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
