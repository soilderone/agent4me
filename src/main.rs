use std::sync::Arc;

use clap::Parser;
use tokio::sync::Mutex;
use tracing::Level;

use agent_rs::config::Config;
use agent_rs::config::file::AgentToml;
use agent_rs::core::agent::Agent;
use agent_rs::cron::jobs::JobStore;
use agent_rs::cron::heartbeat::HeartbeatService;
use agent_rs::cron::scheduler::{default_jobs_path, CronScheduler};
use agent_rs::gateway::DmGuard;
use agent_rs::gateway::GatewayHandler;
use agent_rs::gateway::platforms::dingtalk::DingTalkPlatform;
use agent_rs::gateway::platforms::feishu::FeishuPlatform;
use agent_rs::gateway::platforms::wecom::WeComPlatform;
use agent_rs::gateway::platforms::PlatformRegistry;
use agent_rs::gateway::runner::GatewayRunner;
use agent_rs::gateway::session::SessionStore;
use agent_rs::harness::guardrails::Guardrails;
use agent_rs::harness::hooks::HarnessHooks;
use agent_rs::harness::tracing::ExecutionTracer;
use agent_rs::llm::client::LlmClient;
use agent_rs::memory::MemoryManager;
use agent_rs::memory::SessionDb;
use agent_rs::skills::installer::SkillInstaller;
use agent_rs::skills::loader::SkillLoader;
use agent_rs::skills::skill_tool::SkillTool;
use agent_rs::skills::types::InstallSource;
use agent_rs::plugin::PluginManager;
use agent_rs::tools::browser::BrowserTool;
use agent_rs::tools::calculator::Calculator;
use agent_rs::tools::code_execution::CodeExecution;
use agent_rs::tools::delegate::Delegate;
use agent_rs::tools::file_tools::{ReadFile, WriteFile, PatchFile, SearchFiles};
use agent_rs::tools::image_tool::ImageTool;
use agent_rs::tools::memory_tool::MemoryTool;
use agent_rs::tools::registry::ToolRegistry;
use agent_rs::tools::session_search::SessionSearch;
use agent_rs::tools::terminal::Terminal;
use agent_rs::tools::todo_tool::TodoTool;
use agent_rs::tools::web_search::WebSearch;
use agent_rs::tools::web_extract::WebExtract;
use agent_rs::ui::confirm::create_approval_callback;
use agent_rs::ui::app::{App, LedgerKind, SidePanel};
use agent_rs::ui::commands::{CommandId, ParsedCommand};

#[derive(Parser, Debug)]
#[command(name = "agent-rs", version, about = "ReAct AI Agent with Harness architecture")]
struct Cli {
    #[arg(short, long)]
    verbose: bool,

    #[arg(short, long)]
    debug: bool,

    #[arg(short, long, default_value = "repl")]
    mode: String,

    #[arg(long, help = "Run interactive setup wizard")]
    setup: bool,

    #[command(subcommand)]
    command: Option<SkillCommand>,
}

#[derive(Parser, Debug)]
enum SkillCommand {
    Skill {
        #[command(subcommand)]
        action: SkillAction,
    },
}

#[derive(Parser, Debug)]
enum SkillAction {
    Install {
        source: String,
        #[arg(long)]
        force: bool,
    },
    Search {
        query: String,
    },
    List,
    Update {
        name: Option<String>,
    },
    Uninstall {
        name: String,
    },
    Scan {
        name: String,
    },
}

fn setup_logging(verbose: bool, debug: bool) {
    let level = if debug {
        Level::DEBUG
    } else if verbose {
        Level::INFO
    } else {
        Level::WARN
    };

    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_target(false)
        .init();
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    setup_logging(cli.verbose, cli.debug);

    let _ = dotenvy::dotenv();

    let toml_config = AgentToml::discover().unwrap_or_default();
    if let Some(ref section) = toml_config.agent {
        fn set_env_if_missing(key: &str, value: &str) {
            if std::env::var(key).is_err() && !value.is_empty() {
                std::env::set_var(key, value);
            }
        }
        if let Some(ref v) = section.model { set_env_if_missing("AGENT_MODEL", v); }
        if let Some(v) = section.temperature { set_env_if_missing("AGENT_TEMPERATURE", &v.to_string()); }
        if let Some(v) = section.max_react_steps { set_env_if_missing("AGENT_MAX_REACT_STEPS", &v.to_string()); }
        if let Some(v) = section.timeout { set_env_if_missing("AGENT_TIMEOUT", &v.to_string()); }
        if let Some(v) = section.tool_timeout { set_env_if_missing("AGENT_TOOL_TIMEOUT", &v.to_string()); }
        if let Some(v) = section.max_context_messages { set_env_if_missing("AGENT_MAX_CONTEXT_MESSAGES", &v.to_string()); }
        if let Some(ref v) = section.api_key { set_env_if_missing("AGENT_API_KEY", v); }
        if let Some(ref v) = section.base_url { set_env_if_missing("AGENT_API_BASE_URL", v); }
        if let Some(v) = section.context_token_budget { set_env_if_missing("AGENT_CONTEXT_TOKEN_BUDGET", &v.to_string()); }
        if let Some(ref gw) = section.gateway {
            if let Some(ref v) = gw.secret { set_env_if_missing("AGENT_GATEWAY_SECRET", v); }
            if let Some(v) = gw.port { set_env_if_missing("AGENT_GATEWAY_PORT", &v.to_string()); }
        }
        if let Some(ref term) = section.terminal {
            if let Some(ref v) = term.backend { set_env_if_missing("AGENT_TERMINAL_BACKEND", v); }
            if let Some(ref v) = term.docker_image { set_env_if_missing("AGENT_DOCKER_IMAGE", v); }
        }
        if let Some(ref voice) = section.voice {
            if let Some(ref v) = voice.tts_provider { set_env_if_missing("AGENT_TTS_PROVIDER", v); }
            if let Some(ref v) = voice.stt_provider { set_env_if_missing("AGENT_STT_PROVIDER", v); }
        }
    }

    if cli.setup {
        match agent_rs::config::setup::run_interactive_setup() {
            Ok(_) => println!("\n配置完成！运行 agent-rs 开始使用。"),
            Err(e) => eprintln!("配置错误：{}", e),
        }
        return;
    }

    let config = match Config::from_env() {
        Ok(c) => c,
        Err(_) => {
            println!("⚠ 未检测到有效配置 (缺少 API Key 或环境变量)");
            println!();
            match agent_rs::config::setup::run_interactive_setup() {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("配置错误：{}", e);
                    std::process::exit(1);
                }
            }
        }
    };

    if let Err(e) = std::fs::create_dir_all(".agent-rs") {
        eprintln!("无法创建 .agent-rs 数据目录: {}", e);
        std::process::exit(1);
    }

    let session_db = Arc::new(Mutex::new(
        SessionDb::open(".agent-rs/sessions.db")
            .unwrap_or_else(|e| {
                tracing::warn!("Failed to open session DB: {}", e);
                SessionDb::open(":memory:").expect("in-memory session DB should open")
            })
    ));
    let memory_manager = Arc::new(Mutex::new(MemoryManager::new(std::path::PathBuf::from(".agent-rs"))));

    let llm = LlmClient::new(&config);
    let tracer_arc = Arc::new(Mutex::new(Some(ExecutionTracer::default())));

    let mut registry = ToolRegistry::new(
        config.tool_timeout,
        HarnessHooks::new(),
        Guardrails::default(),
        tracer_arc.clone(),
    );

    registry.register(Arc::new(Calculator));
    registry.register(Arc::new(WebSearch::new()));
    registry.register(Arc::new(WebExtract::new()));
    registry.register(Arc::new(Terminal::new()));
    registry.register(Arc::new(ReadFile::new()));
    registry.register(Arc::new(WriteFile::new()));
    registry.register(Arc::new(PatchFile::new()));
    registry.register(Arc::new(SearchFiles::new()));
    registry.register(Arc::new(CodeExecution::new()));
    registry.register(Arc::new(TodoTool::new()));
    registry.register(Arc::new(MemoryTool::new(memory_manager.clone())));
    registry.register(Arc::new(SessionSearch::new(session_db.clone())));
    registry.register(Arc::new(ImageTool::from_config()));
    registry.register(Arc::new(BrowserTool::new()));
    registry.set_approval_callback(create_approval_callback());

    let llm_arc = Arc::new(Mutex::new(llm));
    let registry_arc = Arc::new(Mutex::new(registry));
    registry_arc.lock().await.register(Arc::new(
        Delegate::new(llm_arc.clone(), registry_arc.clone())
    ));

    let mut skill_loader = SkillLoader::new();
    match skill_loader.discover() {
        Ok(skills) => {
            let count = skills.len();
            if count > 0 {
                tracing::info!("Discovered {} skills", count);
            }
        }
        Err(e) => tracing::warn!("Skill discovery failed: {}", e),
    }
    let skill_loader_arc = Arc::new(Mutex::new(skill_loader));

    let skills_dir = {
        let l = skill_loader_arc.lock().await;
        l.skills_dir().to_path_buf()
    };

    registry_arc.lock().await.register(Arc::new(SkillTool::new(skill_loader_arc.clone())));

    let mut plugin_manager = PluginManager::new();
    plugin_manager.scan_dirs();
    let plugin_tools = plugin_manager.collect_tools();
    for tool in plugin_tools {
        registry_arc.lock().await.register(tool);
    }

    if let Some(SkillCommand::Skill { action }) = cli.command {
        handle_skill_command(action, skills_dir, skill_loader_arc).await;
        return;
    }

    let mode = if cli.mode.as_str() == "repl" || cli.mode.as_str() == "tui" || cli.mode.as_str() == "gateway" {
        cli.mode.clone()
    } else {
        agent_rs::ui::repl_commands::select_mode().unwrap_or_else(|| "repl".to_string())
    };

    start_cron_scheduler(
        config.clone(),
        llm_arc.clone(),
        registry_arc.clone(),
        skill_loader_arc.clone(),
        session_db.clone(),
        memory_manager.clone(),
    ).await;

    if mode == "gateway" {
        run_gateway(
            config,
            llm_arc,
            registry_arc,
            skill_loader_arc,
            session_db.clone(),
            memory_manager.clone(),
        ).await;
        return;
    }

    let mut agent = Agent::from_shared(
        config.clone(),
        llm_arc.clone(),
        registry_arc.clone(),
        HarnessHooks::new(),
        Guardrails::default(),
        ExecutionTracer::default(),
        skill_loader_arc,
    );
    agent.set_session_db(session_db.clone());
    agent.set_memory_manager(memory_manager.clone());

    let agent = Arc::new(Mutex::new(agent));

    let heartbeat = HeartbeatService::from_env(agent.clone());
    heartbeat.start().await;

    match mode.as_str() {
        "tui" => run_tui(agent).await,
        _ => run_repl(agent).await,
    }
}

async fn start_cron_scheduler(
    config: Config,
    llm_arc: Arc<Mutex<LlmClient>>,
    registry_arc: Arc<Mutex<ToolRegistry>>,
    skill_loader_arc: Arc<Mutex<SkillLoader>>,
    session_db: Arc<Mutex<SessionDb>>,
    memory_manager: Arc<Mutex<MemoryManager>>,
) {
    let store = JobStore::load(&default_jobs_path());
    let mut scheduler = CronScheduler::with_default_tick(store);
    scheduler.set_agent_factory(Arc::new(move || {
        let mut agent = Agent::from_shared(
            config.clone(),
            llm_arc.clone(),
            registry_arc.clone(),
            HarnessHooks::new(),
            Guardrails::default(),
            ExecutionTracer::default(),
            skill_loader_arc.clone(),
        );
        agent.set_session_db(session_db.clone());
        agent.set_memory_manager(memory_manager.clone());
        agent.set_session_identity("cron", format!("cron:{}", uuid::Uuid::new_v4()));
        agent
    }));

    tokio::spawn(async move {
        scheduler.start().await;
    });
}

async fn run_gateway(
    config: Config,
    llm_arc: Arc<Mutex<LlmClient>>,
    registry_arc: Arc<Mutex<ToolRegistry>>,
    skill_loader_arc: Arc<Mutex<SkillLoader>>,
    session_db: Arc<Mutex<SessionDb>>,
    memory_manager: Arc<Mutex<MemoryManager>>,
) {
    let shutdown = agent_rs::shutdown::setup_shutdown_handler();
    let _dm_guard = DmGuard::from_env();

    let port: u16 = std::env::var("AGENT_GATEWAY_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8080);

    let config_clone = config.clone();
    let llm_for_factory = llm_arc.clone();
    let registry_for_factory = registry_arc.clone();
    let skill_loader_for_factory = skill_loader_arc.clone();
    let session_db_for_factory = session_db.clone();
    let memory_manager_for_factory = memory_manager.clone();

    let handler = GatewayHandler::new(Arc::new(move || {
        let mut agent = Agent::from_shared(
            config_clone.clone(),
            llm_for_factory.clone(),
            registry_for_factory.clone(),
            HarnessHooks::new(),
            Guardrails::default(),
            ExecutionTracer::default(),
            skill_loader_for_factory.clone(),
        );
        agent.set_session_db(session_db_for_factory.clone());
        agent.set_memory_manager(memory_manager_for_factory.clone());
        agent
    }));

    let mut platform_registry = PlatformRegistry::new();
    platform_registry.register(Box::new(DingTalkPlatform::from_env()));
    platform_registry.register(Box::new(FeishuPlatform::from_env()));
    platform_registry.register(Box::new(WeComPlatform::from_env()));

    let session_store = SessionStore::new(200);

    println!("═══ Agent Gateway 模式 ═══");
    println!("端口: {}", port);
    println!("端点:");
    println!("  POST /gateway/dingtalk  — 钉钉");
    println!("  POST /gateway/feishu    — 飞书");
    println!("  POST /gateway/wecom     — 企业微信");
    println!("  GET  /gateway/status    — 状态");
    println!("  GET  /health            — 健康检查");
    println!("{}", "-".repeat(40));

    let enabled: Vec<String> = platform_registry.enabled_platforms().iter().map(|p| p.name().to_string()).collect();
    println!("已启用平台: {:?}", enabled);

    let runner = GatewayRunner::new(port, platform_registry, handler, session_store);
    tokio::spawn(async move { runner.start().await });
    shutdown.wait().await;
}

async fn run_repl(agent: Arc<Mutex<Agent>>) {
    agent_rs::ui::repl_commands::print_repl_banner();

    let skill_loader = {
        let ag = agent.lock().await;
        ag.skill_loader()
    };

    loop {
        let mut input = String::new();
        print!("You: ");
        use std::io::Write;
        let _ = std::io::stdout().flush();

        match std::io::stdin().read_line(&mut input) {
            Ok(0) => {
                println!("\n再见！");
                break;
            }
            Ok(_) => {}
            Err(_) => {
                println!("\n再见！");
                break;
            }
        }

        let user_input = input.trim().to_string();
        if user_input.is_empty() {
            continue;
        }

        match agent_rs::ui::commands::parse_input(&user_input) {
            agent_rs::ui::commands::ParseOutcome::Empty => continue,
            agent_rs::ui::commands::ParseOutcome::Unknown { name, .. } => {
                println!("  未知命令: /{}", name);
            }
            agent_rs::ui::commands::ParseOutcome::Message(text) => {
                let mut ag = agent.lock().await;
                let answer = ag.run(&text).await;
                drop(ag);
                println!("Agent: {}\n", answer);
            }
            agent_rs::ui::commands::ParseOutcome::Command(parsed) => match parsed.id {
            agent_rs::ui::commands::CommandId::Quit => {
                agent_rs::ui::dashboard::print_stats_dashboard(&agent).await;
                println!("再见！");
                break;
            }
            agent_rs::ui::commands::CommandId::Clear => {
                let mut ag = agent.lock().await;
                ag.clear_messages();
                drop(ag);
                println!("  对话历史已清除");
            }
            agent_rs::ui::commands::CommandId::Rollback => {
                match agent_rs::harness::checkpoint::rollback_latest() {
                    Ok(msg) => println!("  {}", msg),
                    Err(e) => println!("  回滚失败: {}", e),
                }
            }
            agent_rs::ui::commands::CommandId::Status => {
                agent_rs::ui::dashboard::print_stats_dashboard(&agent).await;
            }
            agent_rs::ui::commands::CommandId::Trace => {
                agent_rs::ui::dashboard::print_trace_timeline(&agent).await;
            }
            agent_rs::ui::commands::CommandId::Guard => {
                agent_rs::ui::dashboard::print_guardrails_info(&agent).await;
            }
            agent_rs::ui::commands::CommandId::Context => {
                agent_rs::ui::dashboard::print_context_sections(&agent).await;
            }
            agent_rs::ui::commands::CommandId::Skills => {
                agent_rs::ui::skill_manager::run_skill_manager(skill_loader.clone()).await;
            }
            agent_rs::ui::commands::CommandId::Memory => {
                agent_rs::ui::repl_commands::handle_memory_command().await;
            }
            agent_rs::ui::commands::CommandId::Cron => {
                agent_rs::ui::repl_commands::handle_cron_command().await;
            }
            agent_rs::ui::commands::CommandId::Plugin => {
                agent_rs::ui::repl_commands::handle_plugin_command().await;
            }
            agent_rs::ui::commands::CommandId::Config => {
                agent_rs::ui::repl_commands::handle_config_command().await;
            }
            agent_rs::ui::commands::CommandId::GatewaySetup => {
                agent_rs::ui::repl_commands::handle_gateway_setup().await;
            }
            agent_rs::ui::commands::CommandId::Help => {
                agent_rs::ui::repl_commands::print_help();
            }
            agent_rs::ui::commands::CommandId::Model => {
                let ag = agent.lock().await;
                println!("  当前模型: {}", ag.model_name());
            }
            agent_rs::ui::commands::CommandId::Tools => {
                let tools = {
                    let ag = agent.lock().await;
                    ag.list_tools_info().await
                };
                println!();
                println!("  工具 ({}):", tools.len());
                for tool in tools {
                    let name = tool.get("name").and_then(|v| v.as_str()).unwrap_or("?");
                    let category = tool.get("category").and_then(|v| v.as_str()).unwrap_or("?");
                    let permission = tool.get("permission").and_then(|v| v.as_str()).unwrap_or("?");
                    println!("    {:<22} {:<10} {}", name, category, permission);
                }
                println!();
            }
            agent_rs::ui::commands::CommandId::Sessions => {
                let ag = agent.lock().await;
                println!("  会话: {} ({})", ag.session_id(), ag.session_platform());
                println!("  当前上下文消息数: {}", ag.messages().len());
            }
            },
        };
    }
}

async fn run_tui(agent: Arc<Mutex<Agent>>) {
    use agent_rs::ui::commands::ParseOutcome;
    use agent_rs::ui::event::EventHandler;
    use agent_rs::ui::render;
    use agent_rs::ui::stream_bridge::{
        create_tui_approval_callback, ApprovalDecision, BridgeEvent,
    };

    use crossterm::{
        event::{KeyCode, KeyModifiers},
        execute,
        terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
    };
    use ratatui::backend::CrosstermBackend;
    use ratatui::Terminal;
    use std::time::Duration;
    use tokio::sync::mpsc;

    if let Err(e) = enable_raw_mode() {
        eprintln!("无法启用终端原始模式: {}", e);
        return;
    }
    let mut stdout = std::io::stdout();
    let _ = execute!(stdout, EnterAlternateScreen);
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = match Terminal::new(backend) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("无法创建终端: {}", e);
            let _ = disable_raw_mode();
            return;
        }
    };

    let (bridge_tx, mut bridge_rx) = mpsc::unbounded_channel::<BridgeEvent>();
    {
        let ag = agent.lock().await;
        ag.set_approval_callback(create_tui_approval_callback(bridge_tx.clone()))
            .await;
    }

    let workspace = std::env::current_dir()
        .ok()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| ".".to_string());
    let model = {
        let ag = agent.lock().await;
        ag.model_name().to_string()
    };

    let mut app = App::with_context(model, workspace);
    refresh_tui_snapshot(&mut app, &agent).await;
    let events = EventHandler::new(Duration::from_millis(250));
    let mut current_task: Option<tokio::task::JoinHandle<()>> = None;

    loop {
        while let Ok(event) = bridge_rx.try_recv() {
            match event {
                BridgeEvent::Started { input } => {
                    app.run_status = format!("running: {}", agent_rs::ui::app::truncate(&input, 48));
                }
                BridgeEvent::Stream(event) => {
                    app.apply_stream_event(event);
                }
                BridgeEvent::ApprovalRequest(request) => {
                    app.set_confirmation(request);
                }
                BridgeEvent::WorkerFinished => {
                    current_task = None;
                    app.finish_run();
                    refresh_tui_snapshot(&mut app, &agent).await;
                    if let Some(next) = app.pop_pending_message() {
                        start_tui_run(&mut app, agent.clone(), bridge_tx.clone(), next, &mut current_task);
                    }
                }
                BridgeEvent::WorkerError(err) => {
                    current_task = None;
                    app.push_system_message(format!("Worker error: {}", err));
                    app.push_ledger(LedgerKind::Error, "Worker error", err);
                    app.finish_run();
                }
            }
        }

        if let Err(e) = terminal.draw(|f| render::draw(f, &app)) {
            app.push_system_message(format!("Render error: {}", e));
        }

        match events.next() {
            Ok(event) => match event {
                agent_rs::ui::event::Event::Key(key) => {
                    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                    let alt = key.modifiers.contains(KeyModifiers::ALT);
                    let shift = key.modifiers.contains(KeyModifiers::SHIFT);

                    if app.state == agent_rs::ui::app::InteractionState::ConfirmingTool {
                        match key.code {
                            KeyCode::Char('y') | KeyCode::Char('Y') => {
                                app.answer_confirmation(ApprovalDecision::Allow);
                            }
                            KeyCode::Char('n') | KeyCode::Char('N') => {
                                app.answer_confirmation(ApprovalDecision::Deny);
                            }
                            KeyCode::Char('a') | KeyCode::Char('A') => {
                                app.answer_confirmation(ApprovalDecision::AlwaysAllow);
                            }
                            KeyCode::Char('v') | KeyCode::Char('V') => {
                                app.toggle_confirm_args();
                            }
                            KeyCode::Char('c') if ctrl => {
                                app.request_quit();
                            }
                            _ => {}
                        }
                        continue;
                    }

                    match key.code {
                        KeyCode::Char('c') if ctrl => {
                            app.request_quit();
                        }
                        KeyCode::Char('l') if ctrl => {
                            app.chat.clear();
                            app.ledger.clear();
                            app.push_system_message("Screen cleared. Conversation context is unchanged.");
                            app.push_ledger(LedgerKind::Command, "Clear screen", "UI buffers cleared");
                        }
                        KeyCode::Char('r') if ctrl => {
                            if app.is_running {
                                app.set_status("Rollback is available after the current run finishes");
                            } else {
                                run_tui_rollback(&mut app);
                            }
                        }
                        KeyCode::Enter if alt || shift => {
                            app.insert_newline();
                        }
                        KeyCode::Enter => {
                            match app.submit_input() {
                                ParseOutcome::Empty => {}
                                ParseOutcome::Unknown { name, .. } => {
                                    app.push_system_message(format!("Unknown command: /{}", name));
                                    app.push_ledger(LedgerKind::Error, "Unknown command", name);
                                }
                                ParseOutcome::Command(cmd) => {
                                    handle_tui_command(&mut app, &agent, cmd).await;
                                }
                                ParseOutcome::Message(text) => {
                                    if app.is_running {
                                        app.push_user_message(format!("(queued) {}", text));
                                        app.enqueue_message(text);
                                    } else {
                                        start_tui_run(
                                            &mut app,
                                            agent.clone(),
                                            bridge_tx.clone(),
                                            text,
                                            &mut current_task,
                                        );
                                    }
                                }
                            }
                        }
                        KeyCode::Tab => {
                            if app.state == agent_rs::ui::app::InteractionState::CommandPalette {
                                app.accept_selected_command();
                            } else {
                                app.cycle_side_panel();
                            }
                        }
                        KeyCode::Down => {
                            if app.state == agent_rs::ui::app::InteractionState::CommandPalette {
                                app.select_next_command();
                            }
                        }
                        KeyCode::Esc => {
                            if app.state == agent_rs::ui::app::InteractionState::CommandPalette {
                                app.input.clear();
                            }
                            app.close_overlay();
                        }
                        KeyCode::Backspace => {
                            app.handle_backspace();
                        }
                        KeyCode::Char(c) if !ctrl => {
                            app.handle_input_char(c);
                        }
                        _ => {}
                    }
                }
                _ => {}
            },
            Err(_) => {}
        }

        if app.should_quit {
            break;
        }
    }

    if let Some(request) = app.confirm_request.take() {
        let _ = request.respond_to.send(ApprovalDecision::Deny);
    }
    if let Some(task) = current_task.take() {
        task.abort();
    }

    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();
}

fn start_tui_run(
    app: &mut App,
    agent: Arc<Mutex<Agent>>,
    tx: tokio::sync::mpsc::UnboundedSender<agent_rs::ui::stream_bridge::BridgeEvent>,
    text: String,
    current_task: &mut Option<tokio::task::JoinHandle<()>>,
) {
    app.push_user_message(text.clone());
    app.start_run(&text);
    *current_task = Some(agent_rs::ui::stream_bridge::spawn_stream_task(agent, text, tx));
}

async fn handle_tui_command(
    app: &mut App,
    agent: &Arc<Mutex<Agent>>,
    cmd: ParsedCommand,
) {
    if !app.command_available(cmd.id) {
        app.push_ledger(
            LedgerKind::Command,
            format!("/{}", cmd.name),
            "Command is available after the current run finishes",
        );
        app.set_status("Command is available after the current run finishes");
        return;
    }

    match cmd.id {
        CommandId::Help => {
            let lines = agent_rs::ui::commands::all_commands()
                .iter()
                .map(|spec| format!("/{:<12} {}", spec.name, spec.description))
                .collect::<Vec<_>>();
            app.set_pulse_lines(lines);
            app.side_panel = SidePanel::WorkspacePulse;
            app.push_system_message("Slash commands are shown in Workspace Pulse.");
        }
        CommandId::Model => {
            app.push_system_message(format!("Model: {}", app.model));
            app.push_ledger(LedgerKind::Command, "/model", app.model.clone());
        }
        CommandId::Status => {
            if !app.is_running {
                refresh_tui_snapshot(app, agent).await;
            }
            app.side_panel = SidePanel::WorkspacePulse;
            app.push_ledger(LedgerKind::Command, "/status", "Workspace Pulse refreshed");
        }
        CommandId::Context => {
            if !app.is_running {
                refresh_tui_snapshot(app, agent).await;
            }
            app.side_panel = SidePanel::ContextStack;
            app.push_ledger(LedgerKind::Command, "/context", "Context Stack selected");
        }
        CommandId::Tools => {
            if app.is_running {
                app.set_status("Tool list refreshes after the current run finishes");
            } else {
                let tools = {
                    let ag = agent.lock().await;
                    ag.list_tools_info().await
                };
                app.set_pulse_lines(format_tool_lines(&tools));
            }
            app.side_panel = SidePanel::WorkspacePulse;
            app.push_ledger(LedgerKind::Command, "/tools", "Tool inventory selected");
        }
        CommandId::Skills => {
            if !app.is_running {
                refresh_tui_snapshot(app, agent).await;
            }
            app.side_panel = SidePanel::Skills;
            app.push_ledger(LedgerKind::Command, "/skills", "Skills panel selected");
        }
        CommandId::Memory => {
            app.set_pulse_lines(memory_panel_lines());
            app.side_panel = SidePanel::WorkspacePulse;
            app.push_ledger(LedgerKind::Command, "/memory", "Memory files inspected");
        }
        CommandId::Sessions => {
            app.set_pulse_lines(vec![
                format!("Mode: {}", app.mode_label),
                format!("Messages visible: {}", app.chat.len()),
                format!("Ledger entries: {}", app.ledger.len()),
                format!("Pending queue: {}", app.pending_queue.len()),
            ]);
            app.side_panel = SidePanel::WorkspacePulse;
            app.push_ledger(LedgerKind::Command, "/sessions", "Session summary selected");
        }
        CommandId::Clear => {
            let mut ag = agent.lock().await;
            ag.clear_messages();
            drop(ag);
            app.chat.clear();
            app.push_system_message("Conversation history cleared.");
            app.push_ledger(LedgerKind::Command, "/clear", "Agent messages cleared");
        }
        CommandId::Rollback => run_tui_rollback(app),
        CommandId::Config => {
            app.set_pulse_lines(config_panel_lines());
            app.side_panel = SidePanel::WorkspacePulse;
            app.push_ledger(LedgerKind::Command, "/config", "Runtime config selected");
        }
        CommandId::Quit => {
            app.should_quit = true;
        }
        CommandId::Trace => {
            if app.is_running {
                app.set_status("Trace refreshes after the current run finishes");
            } else {
                let trace = {
                    let ag = agent.lock().await;
                    ag.get_last_run_summary().await
                };
                app.set_pulse_lines(format_trace_lines(trace));
            }
            app.side_panel = SidePanel::WorkspacePulse;
            app.push_ledger(LedgerKind::Command, "/trace", "Trace summary selected");
        }
        CommandId::Guard => {
            if app.is_running {
                app.set_status("Guardrail info refreshes after the current run finishes");
            } else {
                let info = {
                    let ag = agent.lock().await;
                    ag.get_guardrails_info()
                };
                app.set_pulse_lines(format_guard_lines(info));
            }
            app.side_panel = SidePanel::WorkspacePulse;
            app.push_ledger(LedgerKind::Command, "/guard", "Guardrail summary selected");
        }
        CommandId::Cron => {
            app.set_pulse_lines(cron_panel_lines().await);
            app.side_panel = SidePanel::WorkspacePulse;
            app.push_ledger(LedgerKind::Command, "/cron", "Cron jobs selected");
        }
        CommandId::Plugin => {
            app.set_pulse_lines(plugin_panel_lines());
            app.side_panel = SidePanel::WorkspacePulse;
            app.push_ledger(LedgerKind::Command, "/plugin", "Plugin inventory selected");
        }
        CommandId::GatewaySetup => {
            app.set_pulse_lines(vec![
                "Gateway setup is interactive and remains available in REPL mode.".to_string(),
                "Run `agent-rs --mode repl` and use /gw-setup for the credential wizard.".to_string(),
            ]);
            app.side_panel = SidePanel::WorkspacePulse;
            app.push_ledger(LedgerKind::Command, "/gw-setup", "Interactive setup not opened inside TUI");
        }
    }
}

async fn refresh_tui_snapshot(app: &mut App, agent: &Arc<Mutex<Agent>>) {
    let (model, session_id, session_platform, max_context_messages, token_budget, message_count, usage, sections, tools, guard, trace, loader) = {
        let ag = agent.lock().await;
        (
            ag.model_name().to_string(),
            ag.session_id().to_string(),
            ag.session_platform().to_string(),
            ag.max_context_messages(),
            ag.context_token_budget(),
            ag.messages().len(),
            ag.get_token_usage().await,
            ag.get_context_sections(),
            ag.list_tools_info().await,
            ag.get_guardrails_info(),
            ag.get_last_run_summary().await,
            ag.skill_loader(),
        )
    };

    app.model = model;
    app.set_token_overview(format!(
        "tokens {} total (p{} / c{})",
        usage.total_tokens, usage.prompt_tokens, usage.completion_tokens
    ));
    app.set_context_lines(format_context_lines(&sections));
    let skill_lines = {
        let loader = loader.lock().await;
        let mut lines = loader.status();
        lines.push(String::new());
        lines.extend(loader.list_available().into_iter().take(12));
        lines
    };
    app.set_skill_lines(skill_lines);

    let mut pulse = vec![
        format!("Session: {} ({})", session_id, session_platform),
        format!("Model: {}", app.model),
        format!("Context messages: {} / {}", message_count, max_context_messages * 2),
        format!("Context token budget: {}", token_budget),
        format!("Tools: {}", tools.len()),
    ];
    if let Some(trace) = trace {
        let steps = trace.get("total_steps").and_then(|v| v.as_u64()).unwrap_or(0);
        let errors = trace.get("errors").and_then(|v| v.as_u64()).unwrap_or(0);
        pulse.push(format!("Last run: {} step(s), {} error(s)", steps, errors));
    } else {
        pulse.push("Last run: none".to_string());
    }
    let permissions = guard
        .get("permissions")
        .and_then(|v| v.as_object())
        .map(|p| p.len())
        .unwrap_or(0);
    pulse.push(format!("Guardrail entries: {}", permissions));
    pulse.push(String::new());
    pulse.extend(format_tool_lines(&tools).into_iter().take(12));
    app.set_pulse_lines(pulse);
}

fn run_tui_rollback(app: &mut App) {
    match agent_rs::harness::checkpoint::rollback_latest() {
        Ok(msg) => {
            app.push_system_message(msg.clone());
            app.push_ledger(LedgerKind::Checkpoint, "Rollback", msg);
        }
        Err(e) => {
            app.push_system_message(format!("Rollback failed: {}", e));
            app.push_ledger(LedgerKind::Error, "Rollback failed", e);
        }
    }
}

fn format_context_lines(sections: &[serde_json::Value]) -> Vec<String> {
    if sections.is_empty() {
        return vec!["No context sections have been built yet.".to_string()];
    }
    sections
        .iter()
        .filter_map(|s| {
            let name = s.get("name").and_then(|v| v.as_str())?;
            let priority = s.get("priority").and_then(|v| v.as_i64()).unwrap_or(0);
            let tokens = s.get("tokens").and_then(|v| v.as_u64()).unwrap_or(0);
            Some(format!("{:<18} pri {:>3}  ~{} tokens", name, priority, tokens))
        })
        .collect()
}

fn format_tool_lines(tools: &[serde_json::Value]) -> Vec<String> {
    if tools.is_empty() {
        return vec!["No tools registered.".to_string()];
    }
    let mut lines = vec![format!("Registered tools ({})", tools.len())];
    for tool in tools {
        let name = tool.get("name").and_then(|v| v.as_str()).unwrap_or("?");
        let category = tool.get("category").and_then(|v| v.as_str()).unwrap_or("?");
        let permission = tool.get("permission").and_then(|v| v.as_str()).unwrap_or("?");
        lines.push(format!("{:<22} {:<10} {}", name, category, permission));
    }
    lines
}

fn memory_panel_lines() -> Vec<String> {
    let mut lines = Vec::new();
    for path in [".agent-rs/MEMORY.md", ".agent-rs/USER.md"] {
        let p = std::path::Path::new(path);
        if p.exists() {
            let content = std::fs::read_to_string(p).unwrap_or_default();
            lines.push(format!("{} ({} chars)", path, content.len()));
            lines.extend(content.lines().take(8).map(|line| format!("  {}", line)));
        } else {
            lines.push(format!("{} not found", path));
        }
        lines.push(String::new());
    }
    lines
}

fn config_panel_lines() -> Vec<String> {
    [
        ("AGENT_MODEL", "Model"),
        ("AGENT_API_BASE_URL", "API base"),
        ("AGENT_TEMPERATURE", "Temperature"),
        ("AGENT_MAX_REACT_STEPS", "Max ReAct steps"),
        ("AGENT_MAX_CONTEXT_MESSAGES", "Max context messages"),
        ("AGENT_TOOL_TIMEOUT", "Tool timeout"),
        ("AGENT_CONTEXT_TOKEN_BUDGET", "Context token budget"),
        ("AGENT_TERMINAL_BACKEND", "Terminal backend"),
    ]
    .iter()
    .map(|(key, label)| {
        let value = std::env::var(key).unwrap_or_else(|_| "(default)".to_string());
        format!("{:<24} {}", format!("{}:", label), value)
    })
    .collect()
}

fn format_trace_lines(trace: Option<serde_json::Value>) -> Vec<String> {
    let Some(trace) = trace else {
        return vec!["No run trace yet.".to_string()];
    };
    vec![
        format!("Run ID: {}", trace.get("run_id").and_then(|v| v.as_str()).unwrap_or("?")),
        format!("Steps: {}", trace.get("total_steps").and_then(|v| v.as_u64()).unwrap_or(0)),
        format!("Tokens: {}", trace.get("total_tokens").and_then(|v| v.as_u64()).unwrap_or(0)),
        format!("Errors: {}", trace.get("errors").and_then(|v| v.as_u64()).unwrap_or(0)),
        format!(
            "Duration: {:.0} ms",
            trace.get("total_duration_ms").and_then(|v| v.as_f64()).unwrap_or(0.0)
        ),
    ]
}

fn format_guard_lines(info: serde_json::Value) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(perms) = info.get("permissions").and_then(|v| v.as_object()) {
        if perms.is_empty() {
            lines.push("All tools use default permissions.".to_string());
        } else {
            for (name, perm) in perms {
                lines.push(format!(
                    "{:<22} {}",
                    name,
                    perm.as_str().unwrap_or("?")
                ));
            }
        }
    }
    let calls = info.get("loop_detector_calls").and_then(|v| v.as_u64()).unwrap_or(0);
    lines.push(format!("Loop detector calls: {}", calls));
    lines
}

async fn cron_panel_lines() -> Vec<String> {
    let path = agent_rs::cron::scheduler::default_jobs_path();
    let store = agent_rs::cron::jobs::JobStore::load(&path);
    let scheduler = agent_rs::cron::scheduler::CronScheduler::with_default_tick(store);
    let mut lines = scheduler.list_jobs().await;
    lines.push(String::new());
    lines.push(format!("Config: {}", path.display()));
    lines
}

fn plugin_panel_lines() -> Vec<String> {
    let plugin_dir = std::path::Path::new(".agent-rs/plugins");
    if !plugin_dir.exists() {
        return vec!["Plugin directory not found: .agent-rs/plugins".to_string()];
    }
    let entries = match std::fs::read_dir(plugin_dir) {
        Ok(entries) => entries,
        Err(e) => return vec![format!("Unable to read plugin directory: {}", e)],
    };
    let mut lines = vec!["Installed plugins".to_string()];
    for entry in entries.filter_map(|e| e.ok()) {
        lines.push(format!("  {}", entry.file_name().to_string_lossy()));
    }
    if lines.len() == 1 {
        lines.push("  (none)".to_string());
    }
    lines
}

async fn handle_skill_command(
    action: SkillAction,
    skills_dir: std::path::PathBuf,
    loader: Arc<Mutex<SkillLoader>>,
) {
    match action {
        SkillAction::Install { source, force } => {
            let install_source = match InstallSource::parse(&source) {
                Some(s) => s,
                None => {
                    eprintln!("无法解析安装源: '{}'。支持: clawhub:slug, github:owner/repo, URL, 本地路径", source);
                    return;
                }
            };

            let installer = SkillInstaller::new(skills_dir, loader).with_force(force);
            match installer.install(&install_source).await {
                Ok(result) => {
                    println!("✓ Skill '{}' 安装成功", result.name);
                    println!("  来源: {}", result.source);
                    if let Some(v) = &result.version {
                        println!("  版本: {}", v);
                    }
                    println!("  路径: {}", result.path.display());
                    if !result.scan_result.warnings.is_empty() {
                        println!("  安全扫描: {} ({} 个警告)", result.scan_result.risk_level, result.scan_result.warnings.len());
                        for w in &result.scan_result.warnings {
                            println!("    ⚠ {}", w);
                        }
                    }
                }
                Err(e) => eprintln!("✗ 安装失败: {}", e),
            }
        }
        SkillAction::Search { query } => {
            let installer = SkillInstaller::new(skills_dir, loader);
            let results = installer.search(&query).await;
            if results.is_empty() {
                println!("未找到与 '{}' 相关的 skill", query);
                return;
            }
            println!("搜索 '{}' 结果 ({} 个):", query, results.len());
            for r in &results {
                let installed = if r.installed { " [已安装]" } else { "" };
                let desc = r.description.as_deref().unwrap_or("(无描述)");
                println!("  {} ({}) — {}{}", r.name, r.source, desc, installed);
            }
        }
        SkillAction::List => {
            let l = loader.lock().await;
            let lines = l.list_available();
            println!("{}", lines.join("\n"));
        }
        SkillAction::Update { name } => {
            let installer = SkillInstaller::new(skills_dir, loader);
            let results = installer.update(name.as_deref()).await;
            for r in &results {
                println!("{}", r);
            }
        }
        SkillAction::Uninstall { name } => {
            let installer = SkillInstaller::new(skills_dir, loader);
            match installer.uninstall(&name).await {
                Ok(msg) => println!("✓ {}", msg),
                Err(e) => eprintln!("✗ {}", e),
            }
        }
        SkillAction::Scan { name } => {
            let scanner = agent_rs::skills::scanner::SecurityScanner::new();
            let l = loader.lock().await;
            let discovered = l.get_discovered();
            let meta = match discovered.get(&name) {
                Some(m) => m,
                None => {
                    eprintln!("Skill '{}' 未发现", name);
                    return;
                }
            };
            let content = std::fs::read_to_string(&meta.source_path).unwrap_or_default();
            let result = scanner.scan_content(&content, "SKILL.md");
            println!("Skill '{}' 安全扫描结果: {}", name, result.risk_level);
            if result.safe {
                println!("  状态: 安全");
            } else {
                println!("  状态: 有风险");
            }
            for w in &result.warnings {
                println!("  ⚠ {}", w);
            }
            for b in &result.blocked {
                println!("  ✗ {}", b);
            }
        }
    }
}
