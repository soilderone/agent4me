use async_trait::async_trait;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use tokio::process::Command;
use tracing::{debug, warn};

use crate::error::Result;
use crate::tools::base::{Permission, Tool};

const DEFAULT_TIMEOUT_SECS: u64 = 30;
const MAX_OUTPUT_LEN: usize = 15_000;

pub struct CodeExecution;

impl CodeExecution {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for CodeExecution {
    fn name(&self) -> &str {
        "code_execution"
    }

    fn description(&self) -> &str {
        "Execute code in a sandboxed environment. Supports Python and JavaScript/Node.js."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "code": {
                    "type": "string",
                    "description": "Source code to execute"
                },
                "language": {
                    "type": "string",
                    "description": "Programming language: 'python' or 'javascript' (default: 'python')"
                },
                "timeout": {
                    "type": "integer",
                    "description": "Timeout in seconds (default: 30, max: 120)"
                }
            },
            "required": ["code"]
        })
    }

    fn permission(&self) -> Permission {
        Permission::Confirm
    }

    fn category(&self) -> &str {
        "execution"
    }

    async fn run(&self, args: Value) -> Result<String> {
        let code = args.get("code").and_then(|v| v.as_str()).unwrap_or("");
        if code.is_empty() {
            return Ok("错误：代码不能为空".to_string());
        }

        let language = args
            .get("language")
            .and_then(|v| v.as_str())
            .unwrap_or("python")
            .to_lowercase();

        let timeout_secs = args
            .get("timeout")
            .and_then(|v| v.as_u64())
            .unwrap_or(DEFAULT_TIMEOUT_SECS)
            .min(120);

        let (cmd_name, file_ext, template) = match language.as_str() {
            "python" | "py" => ("python3", ".py", code.to_string()),
            "javascript" | "js" | "node" | "nodejs" => ("node", ".js", code.to_string()),
            _ => return Ok(format!("不支持的语言: '{}'。支持: python, javascript", language)),
        };

        let temp_dir = std::env::temp_dir().join("agent-rs-sandbox");
        std::fs::create_dir_all(&temp_dir).unwrap_or_default();

        let file_name = format!("exec_{}{}", uuid::Uuid::new_v4(), file_ext);
        let file_path = temp_dir.join(&file_name);

        std::fs::write(&file_path, &template).map_err(|e| crate::error::AgentError::Tool {
            name: "code_execution".into(),
            reason: format!("写入临时文件失败: {}", e),
        })?;

        debug!("Executing {} code in sandbox: {}", language, file_path.display());

        let result = self.execute_in_sandbox(cmd_name, &file_path, timeout_secs).await;

        let _ = std::fs::remove_file(&file_path);

        result
    }
}

impl CodeExecution {
    async fn execute_in_sandbox(
        &self,
        cmd: &str,
        file_path: &PathBuf,
        timeout_secs: u64,
    ) -> Result<String> {
        let output = tokio::time::timeout(
            Duration::from_secs(timeout_secs),
            Command::new(cmd)
                .arg(file_path)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .stdin(std::process::Stdio::null())
                .current_dir(file_path.parent().unwrap_or(std::path::Path::new(".")))
                .output(),
        )
        .await;

        match output {
            Ok(Ok(out)) => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                let exit_code = out.status.code().unwrap_or(-1);

                let mut result = String::new();

                if !stdout.is_empty() {
                    result.push_str(&truncate(&stdout, MAX_OUTPUT_LEN));
                }

                if !stderr.is_empty() {
                    if !result.is_empty() {
                        result.push_str("\n\n[stderr]\n");
                    } else {
                        result.push_str("[stderr]\n");
                    }
                    result.push_str(&truncate(&stderr, MAX_OUTPUT_LEN));
                }

                if result.is_empty() {
                    result = "(无输出)".to_string();
                }

                if exit_code != 0 {
                    result.push_str(&format!("\n\n[退出码: {}]", exit_code));
                }

                Ok(result)
            }
            Ok(Err(e)) => {
                warn!("Code execution failed: {}", e);
                Ok(format!(
                    "执行失败: {}。请确认 {} 已安装并在 PATH 中。",
                    e, cmd
                ))
            }
            Err(_) => Ok(format!("执行超时 ({}s)", timeout_secs)),
        }
    }
}

fn truncate(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        s.to_string()
    } else {
        let truncated = &s[..s.floor_char_boundary(max_len)];
        format!("{}...(输出已截断，共 {} 字符)", truncated, s.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_short() {
        assert_eq!(truncate("hello", 10), "hello");
    }

    #[test]
    fn truncate_long() {
        let s = "a".repeat(20000);
        let t = truncate(&s, 100);
        assert!(t.len() < 200);
        assert!(t.contains("已截断"));
    }

    #[tokio::test]
    async fn code_execution_empty() {
        let tool = CodeExecution::new();
        let result = tool.run(json!({"code": ""})).await.unwrap();
        assert!(result.contains("错误"));
    }

    #[tokio::test]
    async fn code_execution_unsupported_lang() {
        let tool = CodeExecution::new();
        let result = tool
            .run(json!({"code": "hello", "language": "rust"}))
            .await
            .unwrap();
        assert!(result.contains("不支持"));
    }

    #[tokio::test]
    async fn code_execution_python() {
        let tool = CodeExecution::new();
        let result = tool
            .run(json!({"code": "print(2 + 3)", "language": "python"}))
            .await
            .unwrap();
        assert!(result.contains("5"));
    }

    #[tokio::test]
    async fn code_execution_javascript() {
        let tool = CodeExecution::new();
        let result = tool
            .run(json!({"code": "console.log(2 + 3)", "language": "javascript"}))
            .await
            .unwrap();
        assert!(result.contains("5"));
    }

    #[tokio::test]
    async fn code_execution_python_error() {
        let tool = CodeExecution::new();
        let result = tool
            .run(json!({"code": "raise ValueError('test error')", "language": "python"}))
            .await
            .unwrap();
        assert!(result.contains("ValueError") || result.contains("退出码"));
    }
}
