use std::io::Write;
use std::sync::Arc;

use tokio::sync::Mutex;

use crate::skills::installer::SkillInstaller;
use crate::skills::loader::SkillLoader;

const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const GREEN: &str = "\x1b[32m";
const RED: &str = "\x1b[31m";
const YELLOW: &str = "\x1b[33m";
const CYAN: &str = "\x1b[36m";
const RESET: &str = "\x1b[0m";
const REVERSE: &str = "\x1b[7m";

pub async fn run_skill_manager(loader: Arc<Mutex<SkillLoader>>) {
    let (discovered, activated_keys) = {
        let l = loader.lock().await;
        let discovered: Vec<(String, String)> = l.get_discovered()
            .iter()
            .map(|(n, m)| (n.clone(), m.description.as_deref().unwrap_or("").to_string()))
            .collect();
        let activated: Vec<String> = l.get_activated().keys().cloned().collect();
        (discovered, activated)
    };

    if discovered.is_empty() {
        println!("  {}未发现任何 Skill{}", DIM, RESET);
        println!("  使用 {}agent-rs skill install <source>{} 安装", CYAN, RESET);
        return;
    }

    let names: Vec<String> = discovered.iter().map(|(n, _)| n.clone()).collect();
    let descs: Vec<String> = discovered.iter().map(|(_, d)| d.clone()).collect();
    let activated_set: std::collections::HashSet<String> = activated_keys.into_iter().collect();

    let mut selected: usize = 0;
    let scroll_size = 12;
    let mut scroll_offset: usize = 0;

    loop {
        print!("\x1b[2J\x1b[H");

        let active_count = names.iter().filter(|n| activated_set.contains(*n)).count();
        println!(
            "{}{}  ┌─ Skill 管理器 ──────────────────────────────────────{}",
            BOLD, CYAN, RESET
        );
        println!(
            "{}{}  │  已激活: {}{}{} / {}{}  │  {}↑↓{} 导航  {}q{} 退出{}",
            BOLD, CYAN,
            GREEN, active_count, RESET,
            names.len(),
            BOLD, CYAN, RESET,
            BOLD, CYAN, RESET
        );
        println!(
            "{}{}  ├──────────────────────────────────────────────────{}",
            BOLD, CYAN, RESET
        );

        let visible_end = (scroll_offset + scroll_size).min(names.len());
        for i in scroll_offset..visible_end {
            let name = &names[i];
            let desc = &descs[i];
            let is_active = activated_set.contains(name);
            let desc_preview = if desc.len() > 30 {
                format!("{}...", &desc[..desc.floor_char_boundary(27)])
            } else {
                desc.clone()
            };

            let status = if is_active {
                format!("{}[已激活]{}", GREEN, RESET)
            } else {
                format!("{}[可用]{}", DIM, RESET)
            };

            let icon = if is_active { "✓" } else { "○" };

            if i == selected {
                println!(
                    "{}{}  │  {}▸{} {}{:<20}{} {} {:<30}{}{}",
                    REVERSE, BOLD, CYAN, RESET,
                    BOLD, name, RESET,
                    icon, status, desc_preview, RESET
                );
            } else {
                println!(
                    "{}{}  │{}    {}{:<20}{} {} {} {:<30}{}",
                    BOLD, CYAN, RESET,
                    DIM, name, RESET,
                    icon, status, desc_preview, RESET
                );
            }
        }

        if names.len() > scroll_size {
            let remaining = names.len() - visible_end;
            if remaining > 0 {
                println!(
                    "{}{}  │{}    {}... 还有 {} 个{}",
                    BOLD, CYAN, RESET, DIM, remaining, RESET
                );
            }
        }

        println!(
            "{}{}  ├──────────────────────────────────────────────────{}",
            BOLD, CYAN, RESET
        );
        let sel_name = &names[selected];
        let sel_active = activated_set.contains(sel_name);
        let actions = if sel_active {
            format!(
                "{}a{}=停用  {}v{}=查看  {}s{}=扫描  {}x{}=卸载",
                YELLOW, RESET, CYAN, RESET, RED, RESET, RED, RESET
            )
        } else {
            format!(
                "{}a{}=激活  {}v{}=查看  {}s{}=扫描  {}i{}=安装",
                GREEN, RESET, CYAN, RESET, RED, RESET, GREEN, RESET
            )
        };
        println!(
            "{}{}  │  {}{}",
            BOLD, CYAN, actions, RESET
        );
        println!(
            "{}{}  └──────────────────────────────────────────────────{}",
            BOLD, CYAN, RESET
        );

        print!("  > ");
        std::io::stdout().flush().ok();

        let mut input = String::new();
        if std::io::stdin().read_line(&mut input).is_err() {
            break;
        }
        let cmd = input.trim().to_lowercase();

        match cmd.as_str() {
            "q" | "quit" | "exit" => break,
            "j" | "down" | "" => {
                if selected + 1 < names.len() {
                    selected += 1;
                    if selected >= scroll_offset + scroll_size {
                        scroll_offset += 1;
                    }
                }
            }
            "k" | "up" => {
                if selected > 0 {
                    selected -= 1;
                    if selected < scroll_offset {
                        scroll_offset = selected;
                    }
                }
            }
            "a" => {
                let name = names[selected].clone();
                let l = loader.lock().await;
                if activated_set.contains(&name) {
                    if let Err(e) = l.deactivate(&name) {
                        println!("  {}停用失败: {}{}", RED, e, RESET);
                    }
                } else {
                    if let Err(e) = l.activate(&name) {
                        println!("  {}激活失败: {}{}", RED, e, RESET);
                    }
                }
                drop(l);
                print!("\x1b[2J\x1b[H");
                return run_skill_manager(loader.clone()).await;
            }
            "v" => {
                let name = names[selected].clone();
                let l = loader.lock().await;
                if let Some(content) = l.view(&name) {
                    println!();
                    println!("  {}── {} {}──{}", BOLD, name, DIM, RESET);
                    for line in content.lines().take(40) {
                        println!("  {}", line);
                    }
                    println!("  {}──{}", DIM, RESET);
                } else {
                    println!("  {}无法查看 {}", RED, name, RESET);
                }
                drop(l);
                print!("  按 Enter 返回...");
                std::io::stdout().flush().ok();
                let mut _pause = String::new();
                let _ = std::io::stdin().read_line(&mut _pause);
            }
            "s" => {
                let name = names[selected].clone();
                let l = loader.lock().await;
                let discovered = l.get_discovered();
                if let Some(meta) = discovered.get(&name) {
                    let content = std::fs::read_to_string(&meta.source_path).unwrap_or_default();
                    let scanner = crate::skills::scanner::SecurityScanner::new();
                    let result = scanner.scan_content(&content, "SKILL.md");
                    drop(l);
                    println!();
                    let risk_color = match result.risk_level {
                        "low" => GREEN,
                        "medium" => YELLOW,
                        _ => RED,
                    };
                    println!(
                        "  扫描结果: {}{}{} — {}",
                        risk_color, result.risk_level, RESET,
                        if result.safe { "安全" } else { "有风险" }
                    );
                    for w in &result.warnings {
                        println!("  {}⚠ {}{}", YELLOW, w, RESET);
                    }
                    for b in &result.blocked {
                        println!("  {}✗ {}{}", RED, b, RESET);
                    }
                } else {
                    drop(l);
                }
                print!("  按 Enter 返回...");
                std::io::stdout().flush().ok();
                let mut _pause = String::new();
                let _ = std::io::stdin().read_line(&mut _pause);
            }
            "x" => {
                let name = names[selected].clone();
                let confirmed = inquire::Confirm::new(&format!("  确认卸载 '{}'?", name))
                    .with_default(false)
                    .prompt()
                    .unwrap_or(false);
                if confirmed {
                    let skills_dir = {
                        let l = loader.lock().await;
                        l.skills_dir().to_path_buf()
                    };
                    let installer = SkillInstaller::new(skills_dir, loader.clone());
                    match installer.uninstall(&name).await {
                        Ok(msg) => println!("  {}{}", GREEN, msg, RESET),
                        Err(e) => println!("  {}{}", RED, e, RESET),
                    }
                    print!("  按 Enter 返回...");
                    std::io::stdout().flush().ok();
                    let mut _pause = String::new();
                    let _ = std::io::stdin().read_line(&mut _pause);
                    return run_skill_manager(loader.clone()).await;
                }
            }
            "i" => {
                println!("  (安装请使用: {}agent-rs skill install <source>{})", CYAN, RESET);
            }
            _ => {}
        }
    }
}
