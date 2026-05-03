use std::io::Write;

const CYAN: &str = "\x1b[36m";
const GREEN: &str = "\x1b[32m";
const RED: &str = "\x1b[31m";
const YELLOW: &str = "\x1b[33m";
const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const RESET: &str = "\x1b[0m";

pub fn print_repl_banner() {
    println!();
    println!("  {}Agent-RS{} | {}Harness 架构 + Skills{}", BOLD, RESET, DIM, RESET);
    println!("  {}────────────────────────────────────────{}", DIM, RESET);
    println!("  Slash 命令:");
    println!("    {}/quit{}   退出          {}/clear{}  清除对话", RED, RESET, YELLOW, RESET);
    println!("    {}/rollback{} 回滚上次文件修改", YELLOW, RESET);
    println!("    {}/status{} Token 用量    {}/trace{}  执行追踪", CYAN, RESET, CYAN, RESET);
    println!("    {}/guard{}  权限配置      {}/context{} 上下文段落", CYAN, RESET, CYAN, RESET);
    println!("    {}/skills{} Skill 管理    {}/memory{}  记忆管理", GREEN, RESET, GREEN, RESET);
    println!("    {}/cron{}   定时任务      {}/plugin{} 插件管理", YELLOW, RESET, YELLOW, RESET);
    println!("    {}/config{} 运行时配置    {}/gw-setup{} 消息平台配置", YELLOW, RESET, YELLOW, RESET);
    println!("  {}兼容旧命令: quit, clear, rollback, stats, context 等{}", DIM, RESET);
    println!("  {}────────────────────────────────────────{}", DIM, RESET);
    println!();
}

pub fn print_help() {
    println!();
    println!("  {}可用命令:", BOLD);
    println!("    {}/quit{}      退出程序", RED, RESET);
    println!("    {}/clear{}     清除对话历史", YELLOW, RESET);
    println!("    {}/rollback{}  回滚最近一次 write_file/patch_file 修改", YELLOW, RESET);
    println!("    {}/status{}    查看 Token 用量面板", CYAN, RESET);
    println!("    {}/trace{}     查看执行追踪", CYAN, RESET);
    println!("    {}/guard{}     查看权限配置", CYAN, RESET);
    println!("    {}/context{}   查看上下文组装", CYAN, RESET);
    println!("    {}/tools{}     查看工具权限", CYAN, RESET);
    println!("    {}/skills{}    打开 Skill 交互管理器", GREEN, RESET);
    println!("    {}/memory{}    查看记忆文件", GREEN, RESET);
    println!("    {}/sessions{}  查看当前会话", GREEN, RESET);
    println!("    {}/cron{}      Cron 任务管理", YELLOW, RESET);
    println!("    {}/plugin{}    插件管理", YELLOW, RESET);
    println!("    {}/config{}    运行时配置", YELLOW, RESET);
    println!("    {}/gw-setup{}  消息平台配置向导", YELLOW, RESET);
    println!("    {}/help{}      显示此帮助", DIM, RESET);
    println!();
}

pub async fn handle_memory_command() {
    println!();
    println!("{}  ┌─ 记忆管理 ──────────────────────────────────────{}", BOLD, CYAN, RESET);

    let memory_path = std::path::Path::new(".agent-rs/MEMORY.md");
    let user_path = std::path::Path::new(".agent-rs/USER.md");

    if memory_path.exists() {
        let content = std::fs::read_to_string(memory_path).unwrap_or_default();
        println!("{}  │{}", BOLD, CYAN, RESET);
        println!("{}  │{}  {}MEMORY.md{} ({} 字符):", BOLD, CYAN, RESET, BOLD, content.len(), RESET);
        for line in content.lines().take(15) {
            println!("{}  │{}    {}", BOLD, CYAN, RESET, line);
        }
        if content.lines().count() > 15 {
            println!("{}  │{}    {}...(共 {} 行){}", BOLD, CYAN, RESET, DIM, content.lines().count(), RESET);
        }
    } else {
        println!("{}  │{}  {}MEMORY.md 未创建{}", BOLD, CYAN, RESET, DIM, RESET);
    }

    if user_path.exists() {
        let content = std::fs::read_to_string(user_path).unwrap_or_default();
        println!("{}  │{}", BOLD, CYAN, RESET);
        println!("{}  │{}  {}USER.md{} ({} 字符):", BOLD, CYAN, RESET, BOLD, content.len(), RESET);
        for line in content.lines().take(15) {
            println!("{}  │{}    {}", BOLD, CYAN, RESET, line);
        }
    } else {
        println!("{}  │{}  {}USER.md 未创建{}", BOLD, CYAN, RESET, DIM, RESET);
    }

    println!("{}  └──────────────────────────────────────────────────{}", BOLD, CYAN, RESET);
    println!();
}

pub async fn handle_cron_command() {
    println!();
    println!("{}  ┌─ Cron 任务管理 ─────────────────────────────────{}", BOLD, CYAN, RESET);
    println!("{}  │{}", BOLD, CYAN, RESET);
    let path = crate::cron::scheduler::default_jobs_path();
    let store = crate::cron::jobs::JobStore::load(&path);
    let scheduler = crate::cron::scheduler::CronScheduler::with_default_tick(store);
    for line in scheduler.list_jobs().await {
        println!("{}  │{}  {}", BOLD, CYAN, RESET, line);
    }
    println!("{}  │{}", BOLD, CYAN, RESET);
    println!(
        "{}  │{}  配置文件: {}",
        BOLD, CYAN, RESET,
        path.display()
    );
    println!(
        "{}  └──────────────────────────────────────────────────{}",
        BOLD, CYAN, RESET
    );
    println!();
}

pub async fn handle_plugin_command() {
    println!();
    println!("{}  ┌─ 插件管理 ──────────────────────────────────────{}", BOLD, CYAN, RESET);
    println!("{}  │{}", BOLD, CYAN, RESET);

    let plugin_dir = std::path::Path::new(".agent-rs/plugins");
    if plugin_dir.exists() {
        let entries: Vec<_> = match std::fs::read_dir(plugin_dir) {
            Ok(rd) => rd.filter_map(|e| e.ok()).collect(),
            Err(e) => {
                println!(
                    "{}  │{}  {}无法读取插件目录: {}{}",
                    BOLD, CYAN, RED, e, RESET
                );
                Vec::new()
            }
        };
        if entries.is_empty() {
            println!(
                "{}  │{}  {}插件目录为空{}",
                BOLD, CYAN, RESET, DIM, RESET
            );
        } else {
            for entry in &entries {
                let name = entry.file_name().to_string_lossy().to_string();
                println!(
                    "{}  │{}    {}{}{}",
                    BOLD, CYAN, RESET, name, RESET
                );
            }
        }
    } else {
        println!(
            "{}  │{}  {}插件目录不存在 (.agent-rs/plugins){}",
            BOLD, CYAN, RESET, DIM, RESET
        );
    }

    println!(
        "{}  └──────────────────────────────────────────────────{}",
        BOLD, CYAN, RESET
    );
    println!();
}

pub async fn handle_config_command() {
    println!();
    println!("{}  ┌─ 运行时配置 ────────────────────────────────────{}", BOLD, CYAN, RESET);
    println!("{}  │{}", BOLD, CYAN, RESET);

    let env_vars = [
        ("AGENT_MODEL", "模型"),
        ("AGENT_API_BASE_URL", "API Base URL"),
        ("AGENT_TEMPERATURE", "温度"),
        ("AGENT_MAX_REACT_STEPS", "最大推理步数"),
        ("AGENT_MAX_CONTEXT_MESSAGES", "最大上下文消息数"),
        ("AGENT_TIMEOUT", "超时 (秒)"),
        ("AGENT_TOOL_TIMEOUT", "工具超时 (秒)"),
        ("AGENT_CONTEXT_TOKEN_BUDGET", "上下文 Token 预算"),
        ("AGENT_DATABASE_URL", "数据库路径"),
        ("AGENT_TERMINAL_BACKEND", "终端后端 (local/docker)"),
        ("AGENT_GATEWAY_PORT", "网关端口"),
    ];

    for (var, label) in &env_vars {
        let val = std::env::var(var).unwrap_or_else(|_| format!("{}(默认){}", DIM, RESET));
        println!(
            "{}  │{}  {}{:<28}{} {}",
            BOLD, CYAN, RESET,
            format!("{}:", label),
            RESET,
            val
        );
    }

    println!("{}  │{}", BOLD, CYAN, RESET);
    println!(
        "{}  │{}  {}修改: 设置环境变量或运行 {}agent-rs --setup{}",
        BOLD, CYAN, RESET, GREEN, RESET
    );
    println!(
        "{}  └──────────────────────────────────────────────────{}",
        BOLD, CYAN, RESET
    );
    println!();
}

pub async fn handle_gateway_setup() {
    println!();
    println!("{}  ┌─ 消息平台配置 ──────────────────────────────────{}", BOLD, CYAN, RESET);
    println!("{}  │{}", BOLD, CYAN, RESET);

    let platforms = [
        ("钉钉", vec!["AGENT_DINGTALK_TOKEN", "AGENT_DINGTALK_SECRET"]),
        ("飞书", vec!["AGENT_FEISHU_APP_ID", "AGENT_FEISHU_APP_SECRET", "AGENT_FEISHU_VERIFICATION_TOKEN"]),
        ("企微", vec!["AGENT_WECOM_KEY", "AGENT_WECOM_TOKEN", "AGENT_WECOM_ENCODING_AES_KEY", "AGENT_WECOM_CORP_ID"]),
    ];

    for (name, vars) in &platforms {
        let configured = vars.iter().all(|v| !std::env::var(v).unwrap_or_default().is_empty());
        let status = if configured {
            format!("{}✓ 已配置{}", GREEN, RESET)
        } else {
            format!("{}○ 未配置{}", DIM, RESET)
        };
        println!(
            "{}  │{}  {}{}  {}",
            BOLD, CYAN, RESET,
            format!("{:<6}", name),
            status
        );
    }

    println!("{}  │{}", BOLD, CYAN, RESET);

    match inquire::Select::new("  选择要配置的平台:", vec!["钉钉", "飞书", "企微", "(跳过)"])
        .prompt()
    {
        Ok("钉钉") => {
            let token = inquire::Password::new("  Access Token:")
                .without_confirmation()
                .prompt()
                .unwrap_or_default();
            let secret = inquire::Password::new("  Secret:")
                .without_confirmation()
                .prompt()
                .unwrap_or_default();
            if !token.is_empty() {
                append_env("AGENT_DINGTALK_TOKEN", &token);
                append_env("AGENT_DINGTALK_SECRET", &secret);
                println!("  {}✓ 钉钉配置已写入 .env{}", GREEN, RESET);
            }
        }
        Ok("飞书") => {
            let app_id = inquire::Text::new("  App ID:").prompt().unwrap_or_default();
            let secret = inquire::Password::new("  App Secret:")
                .without_confirmation()
                .prompt()
                .unwrap_or_default();
            let verify_token = inquire::Text::new("  Verification Token:")
                .prompt()
                .unwrap_or_default();
            if !app_id.is_empty() {
                append_env("AGENT_FEISHU_APP_ID", &app_id);
                append_env("AGENT_FEISHU_APP_SECRET", &secret);
                append_env("AGENT_FEISHU_VERIFICATION_TOKEN", &verify_token);
                println!("  {}✓ 飞书配置已写入 .env{}", GREEN, RESET);
            }
        }
        Ok("企微") => {
            let key = inquire::Password::new("  Webhook Key:")
                .without_confirmation()
                .prompt()
                .unwrap_or_default();
            if !key.is_empty() {
                append_env("AGENT_WECOM_KEY", &key);
                println!("  {}✓ 企微配置已写入 .env{}", GREEN, RESET);
            }
        }
        _ => {}
    }

    println!(
        "{}  └──────────────────────────────────────────────────{}",
        BOLD, CYAN, RESET
    );
    println!();
}

pub fn select_mode() -> Option<String> {
    println!();
    println!("  {}未指定运行模式{}", YELLOW, RESET);
    inquire::Select::new("  选择运行模式:", vec!["repl — 交互式命令行", "tui  — 终端图形界面", "gateway — 消息网关服务器"])
        .prompt()
        .ok()
        .map(|s| s.split("—").next().unwrap_or("repl").trim().to_string())
}

fn append_env(key: &str, value: &str) {
    let env_path = std::path::Path::new(".env");
    let line = format!("{}={}\n", key, value);
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(env_path) {
        use std::io::Write;
        let _ = f.write_all(line.as_bytes());
        std::env::set_var(key, value);
    }
}
