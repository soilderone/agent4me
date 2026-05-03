use agent_rs::harness::hooks::{HarnessHooks, HookType};
use agent_rs::harness::guardrails::{Guardrails, LoopDetector, Permission};
use agent_rs::harness::context::ContextEngine;
use agent_rs::harness::tracing::{ExecutionTracer, TraceEvent};
use agent_rs::llm::types::TokenUsage;
use agent_rs::core::react::{parse_react_step, build_system_prompt, build_reflection_prompt, build_degradation_prompt};
use agent_rs::memory::conversation::ConversationMemory;
use agent_rs::memory::storage::LongTermStorage;
use agent_rs::tools::calculator::Calculator;
use agent_rs::tools::base::Tool;
use agent_rs::workflow::menu::strip_markdown_fences;
use serde_json::json;

#[test]
fn harness_hooks_fire_and_proceed() {
    let hooks = HarnessHooks::new();
    let result = hooks.fire(HookType::OnStart, &json!({"step": 1}));
    assert!(result.proceed);
}

#[test]
fn harness_hooks_can_halt() {
    let mut hooks = HarnessHooks::new();
    hooks.register(HookType::PreTool, Box::new(|_ctx| {
        let mut r = _ctx.clone();
        r.as_object_mut().unwrap().insert("_proceed".into(), json!(false));
        Some(r)
    }));
    let result = hooks.fire(HookType::PreTool, &json!({"tool_name": "test"}));
    assert!(!result.proceed);
}

#[test]
fn guardrails_deny_blocks() {
    let mut g = Guardrails::default();
    g.set_permission("danger", Permission::Deny, true);
    let r = g.check("danger", &json!({}));
    assert!(!r.allowed);
}

#[test]
fn guardrails_deny_no_override() {
    let mut g = Guardrails::default();
    g.set_permission("danger", Permission::Deny, true);
    g.set_permission("danger", Permission::Auto, false);
    let r = g.check("danger", &json!({}));
    assert!(!r.allowed);
}

#[test]
fn guardrails_denied_pattern() {
    let mut g = Guardrails::default();
    g.add_denied_pattern("rm -rf");
    let r = g.check("shell", &json!({"cmd": "rm -rf /"}));
    assert!(!r.allowed);
}

#[test]
fn loop_detector_triggers() {
    let mut ld = LoopDetector::new(3);
    for _ in 0..4 {
        ld.record("calc", &json!({"expr": "1+1"}));
    }
    assert!(ld.record("calc", &json!({"expr": "1+1"})));
}

#[test]
fn loop_detector_different_args_resets() {
    let mut ld = LoopDetector::new(3);
    for _ in 0..3 {
        ld.record("calc", &json!({"expr": "1+1"}));
    }
    assert!(!ld.record("calc", &json!({"expr": "2+2"})));
}

#[test]
fn context_engine_default_has_constitution() {
    let engine = ContextEngine::default();
    assert!(engine.list_sections().iter().any(|s| s["name"] == "constitution"));
    let system = engine.build(None);
    assert!(system.contains("ReAct"));
}

#[test]
fn context_engine_priority_ordering() {
    let mut engine = ContextEngine::default();
    engine.add_section("low", "LOW", 10);
    engine.add_section("high", "HIGH", 90);
    let built = engine.build(Some(10000));
    let high_pos = built.find("HIGH").unwrap();
    let low_pos = built.find("LOW").unwrap();
    assert!(high_pos < low_pos);
}

#[test]
fn context_engine_truncation() {
    let mut engine = ContextEngine::default();
    engine.add_section("big", &"x".repeat(2000), 50);
    let built = engine.build(Some(10));
    assert!(built.contains("已截断"));
}

#[test]
fn context_engine_update_tools() {
    let mut engine = ContextEngine::default();
    let schemas = vec![json!({
        "type": "function",
        "function": {"name": "calc", "description": "math", "parameters": {}}
    })];
    engine.update_tools(&schemas);
    assert!(engine.build(None).contains("calc"));
}

#[test]
fn tracer_lifecycle() {
    let mut tracer = ExecutionTracer::new(10);
    let id = tracer.start_run("hello");
    tracer.record(TraceEvent::new("llm_call", "", 10.0).with_tokens(TokenUsage {
        prompt_tokens: 10,
        completion_tokens: 5,
        total_tokens: 15,
    }));
    tracer.record(TraceEvent::new("tool_start", "calc", 0.0));
    tracer.end_run();

    let summary = tracer.get_run_summary(Some(&id)).unwrap();
    assert_eq!(summary.total_steps, 1);
    assert_eq!(summary.total_tokens, 15);
    assert_eq!(summary.tool_calls.get("calc"), Some(&1));
}

#[test]
fn tracer_max_runs_eviction() {
    let mut tracer = ExecutionTracer::new(2);
    tracer.start_run("first");
    tracer.end_run();
    tracer.start_run("second");
    tracer.end_run();
    tracer.start_run("third");
    tracer.end_run();
    assert_eq!(tracer.get_all_summaries().len(), 2);
}

#[test]
fn conversation_memory_basic() {
    let mut mem = ConversationMemory::new(10);
    mem.add("user", "hello");
    mem.add("assistant", "hi");
    assert_eq!(mem.len(), 2);
}

#[test]
fn conversation_memory_system_prompt_stays_first() {
    let mut mem = ConversationMemory::new(10);
    mem.add("user", "hello");
    mem.set_system_prompt("be helpful");
    let msgs = mem.get_messages();
    assert_eq!(msgs[0]["role"], "system");
    assert_eq!(msgs[1]["role"], "user");
}

#[test]
fn conversation_memory_trim() {
    let mut mem = ConversationMemory::new(3);
    mem.set_system_prompt("sys");
    mem.add("user", "a");
    mem.add("user", "b");
    mem.add("user", "c");
    mem.add("user", "d");
    assert!(mem.len() <= 3);
    assert_eq!(mem.get_messages()[0]["role"], "system");
}

#[test]
fn long_term_storage_crud() {
    let mut s = LongTermStorage::new();
    s.save_fact("name", "Alice");
    s.save_fact("city", "Beijing");
    let results = s.search("ali");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].1, "Alice");
    s.remove("name");
    assert!(s.search("ali").is_empty());
}

#[test]
fn calculator_tool_trait() {
    let calc = Calculator;
    assert_eq!(calc.name(), "calculator");
    assert_eq!(calc.category(), "read");
    assert!(!calc.description().is_empty());
    let errors = calc.validate_args(&json!({"expression": "1+1"}));
    assert!(errors.is_empty());
    let errors = calc.validate_args(&json!({}));
    assert!(!errors.is_empty());
}

#[tokio::test]
async fn calculator_runs() {
    let calc = Calculator;
    let result = calc.run(json!({"expression": "2 + 3"})).await.unwrap();
    assert!(result.contains("5"));
}

#[tokio::test]
async fn calculator_division() {
    let calc = Calculator;
    let result = calc.run(json!({"expression": "10 / 4"})).await.unwrap();
    assert!(result.contains("2.5"));
}

#[tokio::test]
async fn calculator_division_by_zero() {
    let calc = Calculator;
    let result = calc.run(json!({"expression": "1 / 0"})).await.unwrap();
    assert!(result.contains("错误") || result.contains("error") || result.contains("Error"));
}

#[test]
fn react_parse_final_step() {
    let resp = agent_rs::llm::types::LlmResponse {
        content: Some("final answer".into()),
        tool_calls: None,
        raw_message: json!(null),
        usage: TokenUsage::default(),
        finish_reason: Some("stop".into()),
    };
    let step = parse_react_step(&resp);
    assert!(step.is_final());
    assert_eq!(step.thought, "final answer");
}

#[test]
fn react_parse_tool_step() {
    let resp = agent_rs::llm::types::LlmResponse {
        content: Some("thinking".into()),
        tool_calls: Some(vec![agent_rs::llm::types::ToolCall {
            id: "call_1".into(),
            name: "calculator".into(),
            arguments: json!({"expr": "1+1"}),
        }]),
        raw_message: json!(null),
        usage: TokenUsage::default(),
        finish_reason: Some("tool_calls".into()),
    };
    let step = parse_react_step(&resp);
    assert!(!step.is_final());
    assert_eq!(step.action(), Some("calculator"));
}

#[test]
fn react_build_system_prompt() {
    let schemas = vec![json!({
        "type": "function",
        "function": {"name": "calc", "description": "math", "parameters": {}}
    })];
    let prompt = build_system_prompt(&schemas, None);
    assert!(prompt.contains("calc"));
    assert!(prompt.contains("ReAct"));
}

#[test]
fn react_reflection_prompt() {
    let p = build_reflection_prompt("timeout", "search");
    assert!(p.contains("search"));
    assert!(p.contains("timeout"));
}

#[test]
fn react_degradation_prompt() {
    let p = build_degradation_prompt(10);
    assert!(p.contains("10"));
}

#[test]
fn strip_markdown_fences_works() {
    let input = "```json\n{\"a\":1}\n```";
    assert_eq!(strip_markdown_fences(input), "{\"a\":1}");
}

#[test]
fn copywriter_parse_valid() {
    let json = r#"{"titles": ["A", "B"], "body": "text", "hashtags": []}"#;
    let text = strip_markdown_fences(json);
    let data: serde_json::Value = serde_json::from_str(text).unwrap();
    assert!(data.get("body").is_some());
}

#[test]
fn error_observation_detection() {
    use agent_rs::core::agent::is_error_observation;
    assert!(is_error_observation("工具调用失败"));
    assert!(is_error_observation("[循环检测] xxx"));
    assert!(is_error_observation("Tool 'x' execution error"));
    assert!(!is_error_observation("计算结果是 42"));
}

#[test]
fn config_default_values() {
    let config = agent_rs::config::Config::default();
    assert_eq!(config.max_react_steps, 10);
    assert_eq!(config.temperature, 0.7);
    assert_eq!(config.tool_timeout, 30);
    assert_eq!(config.max_loop_repeats, 3);
    assert_eq!(config.context_token_budget, 4000);
}

#[test]
fn token_usage_add() {
    let mut usage = TokenUsage::default();
    usage.add(&TokenUsage {
        prompt_tokens: 10,
        completion_tokens: 5,
        total_tokens: 15,
    });
    usage.add(&TokenUsage {
        prompt_tokens: 20,
        completion_tokens: 10,
        total_tokens: 30,
    });
    assert_eq!(usage.prompt_tokens, 30);
    assert_eq!(usage.completion_tokens, 15);
    assert_eq!(usage.total_tokens, 45);
}

mod skill_tests {
    use agent_rs::skills::loader::SkillLoader;
    use agent_rs::skills::types::SkillScope;
    use agent_rs::skills::skill_tool::SkillTool;
    use std::sync::Arc;
    use tokio::sync::Mutex;

    fn setup_skill_dir(name: &str) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let skill_dir = dir.path().join(name);
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            format!("---\nname: {}\ndescription: A test skill\ncategory: test\ntags: [test]\n---\n\n# {}\n\nThis is a test skill.", name, name),
        ).unwrap();
        (dir, dir.path().to_string_lossy().to_string())
    }

    #[test]
    fn skill_discover_finds_skill() {
        let (tmp, path) = setup_skill_dir("test-skill");
        let mut loader = SkillLoader::with_search_dirs(vec![path.into()]);
        let skills = loader.discover().unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "test-skill");
        drop(tmp);
    }

    #[test]
    fn skill_load_reads_body() {
        let (tmp, path) = setup_skill_dir("load-test");
        let mut loader = SkillLoader::with_search_dirs(vec![path.into()]);
        loader.discover().unwrap();
        let skill = loader.load("load-test").unwrap();
        assert!(skill.body.contains("This is a test skill"));
        drop(tmp);
    }

    #[test]
    fn skill_activate_deactivate() {
        let (tmp, path) = setup_skill_dir("activate-test");
        let mut loader = SkillLoader::with_search_dirs(vec![path.into()]);
        loader.discover().unwrap();

        let msg = loader.activate("activate-test").unwrap();
        assert!(msg.contains("已激活"));
        assert!(loader.get_activated().contains_key("activate-test"));

        let msg = loader.deactivate("activate-test").unwrap();
        assert!(msg.contains("已停用"));
        assert!(loader.get_activated().is_empty());
        drop(tmp);
    }

    #[test]
    fn skill_activate_twice_is_idempotent() {
        let (tmp, path) = setup_skill_dir("idempotent");
        let mut loader = SkillLoader::with_search_dirs(vec![path.into()]);
        loader.discover().unwrap();

        loader.activate("idempotent").unwrap();
        let msg = loader.activate("idempotent").unwrap();
        assert!(msg.contains("已经激活"));
        drop(tmp);
    }

    #[test]
    fn skill_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let mut loader = SkillLoader::with_search_dirs(vec![dir.path().to_path_buf()]);
        loader.discover().unwrap();
        let result = loader.activate("nonexistent");
        assert!(result.is_err());
    }

    #[test]
    fn skill_build_activated_content() {
        let (tmp, path) = setup_skill_dir("content-test");
        let mut loader = SkillLoader::with_search_dirs(vec![path.into()]);
        loader.discover().unwrap();
        loader.activate("content-test").unwrap();

        let content = loader.build_activated_content();
        assert_eq!(content.len(), 1);
        assert!(content[0].0 == "skill:content-test");
        assert!(content[0].1.contains("content-test"));
        drop(tmp);
    }

    #[test]
    fn skill_list_formatting() {
        let (tmp, path) = setup_skill_dir("format-test");
        let mut loader = SkillLoader::with_search_dirs(vec![path.into()]);
        loader.discover().unwrap();

        let lines = loader.list_available();
        let output = lines.join("\n");
        assert!(output.contains("format-test"));
        assert!(output.contains("可用"));
    }

    #[test]
    fn skill_status_empty() {
        let dir = tempfile::tempdir().unwrap();
        let mut loader = SkillLoader::with_search_dirs(vec![dir.path().to_path_buf()]);
        loader.discover().unwrap();
        let lines = loader.status();
        assert!(lines.join("\n").contains("没有激活"));
    }

    #[tokio::test]
    async fn skill_tool_list_action() {
        let (tmp, path) = setup_skill_dir("tool-list");
        let mut loader = SkillLoader::with_search_dirs(vec![path.into()]);
        loader.discover().unwrap();
        let tool = SkillTool::new(Arc::new(Mutex::new(loader)));

        let result = tool.run(serde_json::json!({"action": "list"})).await.unwrap();
        assert!(result.contains("tool-list"));
        drop(tmp);
    }

    #[tokio::test]
    async fn skill_tool_activate_status_deactivate() {
        let (tmp, path) = setup_skill_dir("tool-flow");
        let mut loader = SkillLoader::with_search_dirs(vec![path.into()]);
        loader.discover().unwrap();
        let tool = SkillTool::new(Arc::new(Mutex::new(loader)));

        let result = tool
            .run(serde_json::json!({"action": "activate", "name": "tool-flow"}))
            .await
            .unwrap();
        assert!(result.contains("已激活"));

        let result = tool
            .run(serde_json::json!({"action": "status"}))
            .await
            .unwrap();
        assert!(result.contains("tool-flow"));

        let result = tool
            .run(serde_json::json!({"action": "deactivate", "name": "tool-flow"}))
            .await
            .unwrap();
        assert!(result.contains("已停用"));
        drop(tmp);
    }

    #[tokio::test]
    async fn skill_tool_missing_name() {
        let dir = tempfile::tempdir().unwrap();
        let loader = SkillLoader::with_search_dirs(vec![dir.path().to_path_buf()]);
        let tool = SkillTool::new(Arc::new(Mutex::new(loader)));

        let result = tool
            .run(serde_json::json!({"action": "activate"}))
            .await
            .unwrap();
        assert!(result.contains("请指定"));
    }

    #[test]
    fn skill_scope_display() {
        assert_eq!(format!("{}", SkillScope::Global), "global");
        assert_eq!(format!("{}", SkillScope::Project), "project");
    }
}
