use std::sync::Arc;

use tokio::sync::Mutex;

use crate::core::agent::Agent;

const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const GREEN: &str = "\x1b[32m";
const RED: &str = "\x1b[31m";
const YELLOW: &str = "\x1b[33m";
const CYAN: &str = "\x1b[36m";
const BLUE: &str = "\x1b[34m";
const RESET: &str = "\x1b[0m";

pub async fn print_stats_dashboard(agent: &Arc<Mutex<Agent>>) {
    let ag = agent.lock().await;
    let usage = ag.get_token_usage().await;

    println!();
    println!("{}{}  ┌─ Token 用量 ────────────────────────────────────{}", BOLD, CYAN, RESET);
    println!("{}{}  │{}", BOLD, CYAN, RESET);

    let total = usage.total_tokens.max(1);
    let budget: u64 = 100_000;

    let p_pct = ((usage.prompt_tokens as f64 / budget as f64) * 100.0) as usize;
    let c_pct = ((usage.completion_tokens as f64 / budget as f64) * 100.0) as usize;

    println!("{}{}  │{}  Prompt:     {}{:<12}{} {} {}", BOLD, CYAN, RESET,
        BLUE, format_number(usage.prompt_tokens), RESET,
        progress_bar(usage.prompt_tokens, budget), format!("({}%)", p_pct.min(100))
    );
    println!("{}{}  │{}  Completion: {}{:<12}{} {} {}", BOLD, CYAN, RESET,
        BLUE, format_number(usage.completion_tokens), RESET,
        progress_bar(usage.completion_tokens, budget), format!("({}%)", c_pct.min(100))
    );
    println!("{}{}  │{}", BOLD, CYAN, RESET);
    println!("{}{}  │{}  Total: {}{:<12}{} / {} 预算{}", BOLD, CYAN, RESET,
        BOLD, format_number(usage.total_tokens), RESET, format_number(budget), RESET
    );
    println!("{}{}  └──────────────────────────────────────────────────{}", BOLD, CYAN, RESET);
    println!();
}

pub async fn print_trace_timeline(agent: &Arc<Mutex<Agent>>) {
    let ag = agent.lock().await;
    match ag.get_last_run_summary().await {
        Some(s) => {
            println!();
            let steps = s.get("total_steps").and_then(|v| v.as_u64()).unwrap_or(0);
            let dur = s.get("total_duration_ms").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let tokens = s.get("total_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
            let errors = s.get("errors").and_then(|v| v.as_u64()).unwrap_or(0);

            println!(
                "{}{}  ┌─ 执行追踪 ({} 步, {:.1}s) ──────────────────────{}",
                BOLD, CYAN, steps, dur / 1000.0, RESET
            );

            if let Some(id) = s.get("run_id").and_then(|v| v.as_str()) {
                println!("{}{}  │{}  Run ID: {}", BOLD, CYAN, RESET, id);
            }
            if let Some(input) = s.get("user_input").and_then(|v| v.as_str()) {
                let preview = if input.len() > 60 {
                    format!("{}...", &input[..input.floor_char_boundary(57)])
                } else {
                    input.to_string()
                };
                println!("{}{}  │{}  输入:   {}", BOLD, CYAN, RESET, preview);
            }

            println!("{}{}  │{}", BOLD, CYAN, RESET);
            println!(
                "{}{}  │{}  Token: {}  耗时: {:.0}ms  错误: {}{}{}",
                BOLD, CYAN, RESET,
                tokens, dur,
                if errors > 0 { RED } else { GREEN }, errors, RESET
            );
            println!(
                "{}{}  └──────────────────────────────────────────────────{}",
                BOLD, CYAN, RESET
            );
            println!();
        }
        None => println!("  {}尚无运行记录{}", DIM, RESET),
    }
}

pub async fn print_guardrails_info(agent: &Arc<Mutex<Agent>>) {
    let ag = agent.lock().await;
    let info = ag.get_guardrails_info();

    println!();
    println!("{}{}  ┌─ 权限配置 ──────────────────────────────────────{}", BOLD, CYAN, RESET);

    if let Some(perms) = info.get("permissions").and_then(|v| v.as_object()) {
        if perms.is_empty() {
            println!(
                "{}{}  │{}  {}所有工具使用默认权限 (AUTO){}",
                BOLD, CYAN, RESET, DIM, RESET
            );
        } else {
            for (name, perm) in perms {
                let perm_color = match perm.as_str() {
                    Some("auto") => GREEN,
                    Some("confirm") => YELLOW,
                    Some("deny") => RED,
                    _ => DIM,
                };
                println!(
                    "{}{}  │{}  {}{:<20}{} {}{}{}",
                    BOLD, CYAN, RESET,
                    BOLD, name, RESET,
                    perm_color, perm, RESET
                );
            }
        }
    }

    let calls = info.get("loop_detector_calls").and_then(|v| v.as_u64()).unwrap_or(0);
    println!("{}{}  │{}", BOLD, CYAN, RESET);
    println!(
        "{}{}  │{}  循环检测调用: {}{}{}",
        BOLD, CYAN, RESET, DIM, calls, RESET
    );
    println!(
        "{}{}  └──────────────────────────────────────────────────{}",
        BOLD, CYAN, RESET
    );
    println!();
}

pub async fn print_context_sections(agent: &Arc<Mutex<Agent>>) {
    let ag = agent.lock().await;
    let sections = ag.get_context_sections();

    println!();
    println!("{}{}  ┌─ 上下文组装 ────────────────────────────────────{}", BOLD, CYAN, RESET);

    for s in &sections {
        if let (Some(name), Some(priority), Some(tokens)) = (
            s.get("name").and_then(|v| v.as_str()),
            s.get("priority").and_then(|v| v.as_i64()),
            s.get("tokens").and_then(|v| v.as_u64()),
        ) {
            let bar = progress_bar(tokens, 2000);
            println!(
                "{}{}  │{}  {}{:<15}{} pri={}  ~{} tokens {}",
                BOLD, CYAN, RESET,
                BLUE, name, RESET,
                priority,
                tokens, bar
            );
        }
    }

    println!(
        "{}{}  └──────────────────────────────────────────────────{}",
        BOLD, CYAN, RESET
    );
    println!();
}

fn progress_bar(value: u64, max: u64) -> String {
    let bar_width = 16usize;
    let filled = if max > 0 {
        ((value as f64 / max as f64) * bar_width as f64).round() as usize
    } else {
        0
    }
    .min(bar_width);

    let filled: String = "█".repeat(filled);
    let empty: String = "░".repeat(bar_width - filled);
    format!("{}{}{}", filled, empty, RESET)
}

fn format_number(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_number_small() {
        assert_eq!(format_number(42), "42");
    }

    #[test]
    fn format_number_thousands() {
        assert_eq!(format_number(12345), "12.3K");
    }

    #[test]
    fn format_number_millions() {
        assert_eq!(format_number(1_500_000), "1.5M");
    }

    #[test]
    fn progress_bar_zero() {
        let bar = progress_bar(0, 100);
        assert!(bar.contains("░"));
        assert!(!bar.contains("█"));
    }

    #[test]
    fn progress_bar_full() {
        let bar = progress_bar(100, 100);
        assert!(bar.contains("█"));
    }
}
