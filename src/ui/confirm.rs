use std::collections::HashSet;
use std::io::Write;
use std::sync::Mutex;

use serde_json::Value;

const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const RED: &str = "\x1b[31m";
const YELLOW: &str = "\x1b[33m";
const GREEN: &str = "\x1b[32m";
const CYAN: &str = "\x1b[36m";
const BLUE: &str = "\x1b[34m";
const RESET: &str = "\x1b[0m";

static SESSION_ALLOWED: std::sync::LazyLock<Mutex<HashSet<String>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashSet::new()));

pub fn create_approval_callback() -> Box<dyn Fn(&str, &Value) -> bool + Send + Sync> {
    Box::new(|tool_name: &str, args: &Value| -> bool {
        let mut allowed = SESSION_ALLOWED.lock().unwrap();
        if allowed.contains(tool_name) {
            return true;
        }

        let result = show_confirmation(tool_name, args);
        if result == ApprovalResult::AlwaysAllow {
            allowed.insert(tool_name.to_string());
            true
        } else {
            result == ApprovalResult::Allow
        }
    })
}

#[derive(PartialEq)]
enum ApprovalResult {
    Allow,
    Deny,
    AlwaysAllow,
}

fn show_confirmation(tool_name: &str, args: &Value) -> ApprovalResult {
    println!();
    println!(
        "{}{}┌─ 工具确认请求 ───────────────────────────────────{}",
        BOLD, YELLOW, RESET
    );

    let (icon, risk) = tool_info(tool_name, args);
    println!(
        "{}{}│  {} {}{}",
        YELLOW, BOLD, icon, tool_name, RESET
    );
    println!(
        "{}{}│{}", YELLOW, BOLD, RESET
    );

    print_tool_details(tool_name, args);

    if !risk.is_empty() {
        println!(
            "{}{}│  风险: {}{}{}{}",
            YELLOW, BOLD, RED, risk, RESET, RESET
        );
    }

    println!(
        "{}{}│{}", YELLOW, BOLD, RESET
    );
    println!(
        "{}{}│  {}[Y]{} 允许  {}[N]{} 拒绝  {}[A]{} 本次会话始终允许{}",
        YELLOW, BOLD,
        GREEN, RESET,
        RED, RESET,
        CYAN, RESET,
        RESET
    );
    println!(
        "{}{}└──────────────────────────────────────────────────{}",
        YELLOW, BOLD, RESET
    );

    loop {
        print!("  选择 [y/n/a]: ");
        std::io::stdout().flush().ok();
        let mut input = String::new();
        if std::io::stdin().read_line(&mut input).is_err() {
            return ApprovalResult::Deny;
        }
        match input.trim().to_lowercase().as_str() {
            "y" | "yes" => return ApprovalResult::Allow,
            "n" | "no" => {
                println!("  {}已拒绝{}", DIM, RESET);
                return ApprovalResult::Deny;
            }
            "a" | "always" => {
                println!("  {}已设置为始终允许 {}{}", DIM, tool_name, RESET);
                return ApprovalResult::AlwaysAllow;
            }
            _ => println!("  {}请输入 y/n/a{}", DIM, RESET),
        }
    }
}

fn tool_info(tool_name: &str, args: &Value) -> (&'static str, String) {
    match tool_name {
        "terminal" => {
            let cmd = args.get("command").and_then(|v| v.as_str()).unwrap_or("?");
            let risk = if cmd.contains("rm ") || cmd.contains("delete") || cmd.contains("drop") {
                "包含删除操作"
            } else if cmd.contains("curl") || cmd.contains("wget") {
                "包含网络请求"
            } else if cmd.contains("sudo") {
                "包含提权操作"
            } else {
                ""
            };
            ("🔧", risk.to_string())
        }
        "write_file" => {
            let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("?");
            let risk = if std::path::Path::new(path).exists() {
                "文件已存在，将覆盖"
            } else {
                ""
            };
            ("📝", risk.to_string())
        }
        "patch_file" => ("✏️", String::new()),
        "code_execution" => {
            let lang = args.get("language").and_then(|v| v.as_str()).unwrap_or("code");
            ("▶️", format!("执行 {} 代码", lang))
        }
        "delegate_task" => ("🔀", String::new()),
        t if t.starts_with("mcp__") => ("🔌", "外部 MCP 工具".to_string()),
        _ => ("❓", String::new()),
    }
}

fn print_tool_details(tool_name: &str, args: &Value) {
    match tool_name {
        "terminal" => {
            let cmd = args.get("command").and_then(|v| v.as_str()).unwrap_or("?");
            let cwd = args.get("cwd").and_then(|v| v.as_str());
            let timeout = args.get("timeout").and_then(|v| v.as_u64()).unwrap_or(30);
            print_detail_line("命令", truncate_str(cmd, 80));
            if let Some(d) = cwd {
                print_detail_line("目录", d);
            }
            print_detail_line("超时", &format!("{}s", timeout));
        }
        "write_file" => {
            let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("?");
            let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
            let append = args.get("append").and_then(|v| v.as_bool()).unwrap_or(false);
            let mode = if append { "追加" } else { "写入" };
            print_detail_line("路径", path);
            print_detail_line("模式", mode);
            print_detail_line("大小", &format!("{} 字符", content.len()));
            if content.len() > 200 {
                print_detail_line("预览", &format!("{}...", &content[..content.floor_char_boundary(150)]));
            } else if !content.is_empty() {
                print_detail_line("内容", content);
            }
        }
        "patch_file" => {
            let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("?");
            let old = args.get("old_string").and_then(|v| v.as_str()).unwrap_or("");
            let new = args.get("new_string").and_then(|v| v.as_str()).unwrap_or("");
            print_detail_line("路径", path);
            print_detail_line("删除", &format!("{} 字符", old.len()));
            print_detail_line("替换", &format!("{} 字符", new.len()));
            if old.len() <= 100 {
                print_detail_line("旧", &format!("{}{}{}", RED, old, RESET));
            }
            if new.len() <= 100 {
                print_detail_line("新", &format!("{}{}{}", GREEN, new, RESET));
            }
        }
        "code_execution" => {
            let lang = args.get("language").and_then(|v| v.as_str()).unwrap_or("code");
            let code = args.get("code").and_then(|v| v.as_str()).unwrap_or("");
            print_detail_line("语言", lang);
            if code.len() <= 200 {
                for line in code.lines().take(8) {
                    print_detail_line("", line);
                }
            } else {
                let preview = &code[..code.floor_char_boundary(150)];
                for line in preview.lines().take(5) {
                    print_detail_line("", line);
                }
                print_detail_line("", "...(已截断)");
            }
        }
        "delegate_task" => {
            let task = args.get("task").and_then(|v| v.as_str()).unwrap_or("?");
            let tools: Vec<String> = args
                .get("tools")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                .unwrap_or_default();
            print_detail_line("任务", truncate_str(task, 80));
            if !tools.is_empty() {
                print_detail_line("工具", &tools.join(", "));
            }
        }
        _ => {
            let preview = args.to_string();
            if preview.len() <= 200 {
                print_detail_line("参数", &preview);
            } else {
                print_detail_line("参数", &format!("{}...(共 {} 字符)", &preview[..preview.floor_char_boundary(150)], preview.len()));
            }
        }
    }
}

fn print_detail_line(label: &str, value: &str) {
    if label.is_empty() {
        println!(
            "{}{}│{}    {}{}{}",
            YELLOW, BOLD, RESET, DIM, value, RESET
        );
    } else {
        println!(
            "{}{}│{}  {}{}{}:{} {}{}{}",
            YELLOW, BOLD, RESET,
            BLUE, label, RESET,
            DIM, value, RESET
        );
    }
}

fn truncate_str(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        format!("{}...", &s[..s.floor_char_boundary(max - 3)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_info_terminal() {
        let (icon, risk) = tool_info("terminal", &serde_json::json!({"command": "ls -la"}));
        assert_eq!(icon, "🔧");
        assert!(risk.is_empty());
    }

    #[test]
    fn tool_info_terminal_risk() {
        let (_, risk) = tool_info("terminal", &serde_json::json!({"command": "rm -rf node_modules"}));
        assert!(risk.contains("删除"));
    }

    #[test]
    fn tool_info_delegate() {
        let (icon, _) = tool_info("delegate_task", &serde_json::json!({"task": "test"}));
        assert_eq!(icon, "🔀");
    }

    #[test]
    fn tool_info_write_overwrite() {
        let (_, risk) = tool_info("write_file", &serde_json::json!({"path": "/tmp/test.txt"}));
        assert!(!risk.is_empty() || std::path::Path::new("/tmp/test.txt").exists());
    }

    #[test]
    fn truncate_short() {
        assert_eq!(truncate_str("hello", 10), "hello");
    }

    #[test]
    fn truncate_long() {
        let s = "a".repeat(200);
        let t = truncate_str(&s, 50);
        assert!(t.len() < 200);
        assert!(t.ends_with("..."));
    }

    #[test]
    fn session_allowed_smoke() {
        let cb = create_approval_callback();
        assert!(!cb("terminal", &serde_json::json!({"command": "ls"})));
    }
}
