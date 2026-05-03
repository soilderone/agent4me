use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::{Mutex, Semaphore};
use tracing::{error, info, warn};

use crate::config::Config;
use crate::core::react::{
    build_degradation_prompt, build_reflection_prompt, parse_react_step,
    ReActStep,
};
use crate::core::stream::StreamEvent;
use crate::harness::context::ContextEngine;
use crate::harness::guardrails::{Guardrails, LoopDetector};
use crate::harness::guardrails::ApprovalCallback;
use crate::harness::hooks::{HarnessHooks, HookType};
use crate::harness::tracing::{ExecutionTracer, TraceEvent};
use crate::llm::client::LlmClient;
use crate::llm::types::TokenUsage;
use crate::memory::memory_manager::MemoryManager;
use crate::memory::session_db::SessionDb;
use crate::skills::loader::SkillLoader;
use crate::tools::registry::{ToolRegistry, ToolResult};

pub struct Agent {
    config: Config,
    llm: Arc<Mutex<LlmClient>>,
    registry: Arc<Mutex<ToolRegistry>>,
    hooks: HarnessHooks,
    guardrails: Guardrails,
    tracer: Arc<Mutex<ExecutionTracer>>,
    loop_detector: LoopDetector,
    context_engine: ContextEngine,
    skill_loader: Arc<Mutex<SkillLoader>>,
    memory_manager: Option<Arc<Mutex<MemoryManager>>>,
    session_db: Option<Arc<Mutex<SessionDb>>>,
    session_id: String,
    session_platform: String,
    concurrency_semaphore: Option<Arc<Semaphore>>,
    messages: Vec<Value>,
}

impl Agent {
    pub fn new(
        config: Config,
        llm: LlmClient,
        registry: ToolRegistry,
        hooks: HarnessHooks,
        guardrails: Guardrails,
        tracer: ExecutionTracer,
        skill_loader: Arc<Mutex<SkillLoader>>,
    ) -> Self {
        let context_engine =
            ContextEngine::new(None, config.context_token_budget);

        let max_concurrent = std::env::var("AGENT_MAX_CONCURRENT_LLM")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(4);
        let concurrency_semaphore = Some(Arc::new(Semaphore::new(max_concurrent)));

        let agent = Self {
            config,
            llm: Arc::new(Mutex::new(llm)),
            registry: Arc::new(Mutex::new(registry)),
            hooks,
            guardrails,
            tracer: Arc::new(Mutex::new(tracer)),
            loop_detector: LoopDetector::new(3),
            context_engine,
            skill_loader,
            memory_manager: None,
            session_db: None,
            session_id: uuid::Uuid::new_v4().to_string(),
            session_platform: "cli".into(),
            concurrency_semaphore,
            messages: Vec::new(),
        };

        agent
    }

    pub fn from_shared(
        config: Config,
        llm: Arc<Mutex<LlmClient>>,
        registry: Arc<Mutex<ToolRegistry>>,
        hooks: HarnessHooks,
        guardrails: Guardrails,
        tracer: ExecutionTracer,
        skill_loader: Arc<Mutex<SkillLoader>>,
    ) -> Self {
        let context_engine =
            ContextEngine::new(None, config.context_token_budget);

        let max_concurrent = std::env::var("AGENT_MAX_CONCURRENT_LLM")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(4);
        let concurrency_semaphore = Some(Arc::new(Semaphore::new(max_concurrent)));

        Self {
            config,
            llm,
            registry,
            hooks,
            guardrails,
            tracer: Arc::new(Mutex::new(tracer)),
            loop_detector: LoopDetector::new(3),
            context_engine,
            skill_loader,
            memory_manager: None,
            session_db: None,
            session_id: uuid::Uuid::new_v4().to_string(),
            session_platform: "cli".into(),
            concurrency_semaphore,
            messages: Vec::new(),
        }
    }

    pub fn skill_loader(&self) -> Arc<Mutex<SkillLoader>> {
        self.skill_loader.clone()
    }

    pub fn model_name(&self) -> &str {
        &self.config.model
    }

    pub fn context_token_budget(&self) -> usize {
        self.config.context_token_budget
    }

    pub fn max_context_messages(&self) -> usize {
        self.config.max_context_messages
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn session_platform(&self) -> &str {
        &self.session_platform
    }

    pub async fn set_approval_callback(&self, cb: ApprovalCallback) {
        let mut registry = self.registry.lock().await;
        registry.set_approval_callback(cb);
    }

    pub async fn list_tools_info(&self) -> Vec<Value> {
        let registry = self.registry.lock().await;
        registry.list_tools_info()
    }

    pub fn set_session_db(&mut self, db: Arc<Mutex<SessionDb>>) {
        self.session_db = Some(db);
    }

    pub fn set_memory_manager(&mut self, manager: Arc<Mutex<MemoryManager>>) {
        self.memory_manager = Some(manager);
    }

    pub fn set_session_identity(&mut self, platform: impl Into<String>, session_id: impl Into<String>) {
        self.session_platform = platform.into();
        self.session_id = session_id.into();
    }

    pub async fn run(&mut self, user_input: &str) -> String {
        self.sync_context().await;
        let expanded_input = crate::harness::references::expand_references(user_input).await;

        {
            let mut tracer = self.tracer.lock().await;
            tracer.start_run(user_input);
        }
        self.hooks
            .fire(HookType::OnStart, &json!({"user_input": user_input}));
        self.loop_detector.reset();

        self.messages.push(json!({
            "role": "user",
            "content": expanded_input,
        }));

        if self.messages.len() > self.config.max_context_messages * 2 {
            let keep = self.config.max_context_messages;
            let drain_count = self.messages.len().saturating_sub(keep);
            self.messages.drain(1..drain_count + 1);
        }

        let mut final_answer = String::new();
        let max_steps = self.config.max_react_steps;

        for step_num in 1..=max_steps {
            info!("ReAct step {}/{}", step_num, max_steps);

            let (step, resp) = self.llm_call(step_num).await;
            let step = match step {
                Some(s) => s,
                None => {
                    final_answer = resp;
                    break;
                }
            };

            if step.is_final() {
                final_answer = step.thought.clone();
                self.messages.push(json!({
                    "role": "assistant",
                    "content": final_answer,
                }));
                self.hooks.fire(
                    HookType::OnFinal,
                    &json!({"answer": &final_answer, "step": step_num}),
                );
                info!("Final answer (step {})", step_num);
                break;
            }

            self.messages.push(resp.raw_message);

            let observations = self.execute_tool_calls(&step).await;
            {
                let step_tool_calls = &step.tool_calls;
                for (i, obs) in observations.iter().enumerate() {
                    if i < step_tool_calls.len() {
                        let tc = &step_tool_calls[i];
                        self.messages.push(json!({
                            "role": "tool",
                            "tool_call_id": tc.tool_call_id,
                            "name": tc.name,
                            "content": obs,
                        }));

                        if is_error_observation(obs) {
                            let reflection = build_reflection_prompt(obs, &tc.name);
                            self.messages.push(json!({
                                "role": "system",
                                "content": reflection,
                            }));
                            info!("Added reflection for failed tool '{}'", tc.name);
                        }
                    }
                }
            }

            if step_num == max_steps {
                warn!("Max steps ({}) reached", max_steps);
                final_answer = self.graceful_degradation(step_num).await;
            }
        }

        {
            let mut tracer = self.tracer.lock().await;
            tracer.end_run();
        }

        if let Some(db) = &self.session_db {
            let db = db.lock().await;
            let title: String = user_input.chars().take(50).collect();
            let _ = db.create_session(&self.session_id, &self.session_platform, &title);
            let _ = db.save_message(&self.session_id, "user", user_input);
            let _ = db.save_message(&self.session_id, "assistant", &final_answer);
        }

        final_answer
    }

    pub async fn run_stream(
        &mut self,
        user_input: &str,
    ) -> tokio::sync::mpsc::Receiver<StreamEvent> {
        let (tx, rx) = tokio::sync::mpsc::channel(256);

        self.sync_context().await;
        let expanded_input = crate::harness::references::expand_references(user_input).await;
        {
            let mut tracer = self.tracer.lock().await;
            tracer.start_run(user_input);
        }
        self.hooks
            .fire(HookType::OnStart, &json!({"user_input": user_input}));
        self.loop_detector.reset();

        self.messages.push(json!({
            "role": "user",
            "content": expanded_input,
        }));

        if self.messages.len() > self.config.max_context_messages * 2 {
            let keep = self.config.max_context_messages;
            let drain_count = self.messages.len().saturating_sub(keep);
            self.messages.drain(1..drain_count + 1);
        }

        let _ = tx
            .send(StreamEvent::Thinking(format!("处理: {}", user_input)))
            .await;

        let max_steps = self.config.max_react_steps;
        let mut final_answer = String::new();

        for step_num in 0..max_steps {
            let tool_schemas = {
                let registry = self.registry.lock().await;
                registry.list_schemas()
            };

            let messages_for_llm = self.messages.clone();

            let _ = tx
                .send(StreamEvent::Thinking(format!("Step {}...", step_num + 1)))
                .await;

            let llm_response = {
                let _permit = if let Some(sem) = &self.concurrency_semaphore {
                    Some(sem.acquire().await.unwrap())
                } else {
                    None
                };
                let mut llm = self.llm.lock().await;
                llm.chat(messages_for_llm, Some(tool_schemas)).await
            };

            let llm_response = match llm_response {
                Ok(resp) => resp,
                Err(e) => {
                    let _ = tx
                        .send(StreamEvent::Error(format!("LLM error: {}", e)))
                        .await;
                    let _ = tx
                        .send(StreamEvent::Done {
                            answer: final_answer.clone(),
                        })
                        .await;
                    return rx;
                }
            };

            let content = llm_response.content.clone().unwrap_or_default();

            if content.is_empty() && llm_response.tool_calls.is_none() {
                continue;
            }

            self.messages.push(json!({
                "role": "assistant",
                "content": content,
                "tool_calls": llm_response.tool_calls.as_ref().map(|tcs| tcs.iter().map(|tc| json!({
                    "id": tc.id,
                    "type": "function",
                    "function": {"name": tc.name, "arguments": tc.arguments.to_string()}
                })).collect::<Vec<_>>())
            }));

            if !content.is_empty() {
                let _ = tx.send(StreamEvent::TextChunk(content)).await;
            }

            match llm_response.tool_calls {
                Some(tcs) if !tcs.is_empty() => {
                    for tc in &tcs {
                        let _ = tx
                            .send(StreamEvent::ToolCall {
                                name: tc.name.clone(),
                                arguments: tc.arguments.clone(),
                            })
                            .await;

                        let registry = self.registry.lock().await;
                        let result = registry.execute(&tc.name, tc.arguments.clone()).await;
                        drop(registry);

                        let obs = match result {
                            Ok(output) => {
                                let _ = tx
                                    .send(StreamEvent::ToolResult {
                                        name: tc.name.clone(),
                                        result: output.clone(),
                                    })
                                    .await;
                                output
                            }
                            Err(e) => {
                                let err_msg = e.to_string();
                                let _ = tx
                                    .send(StreamEvent::ToolResult {
                                        name: tc.name.clone(),
                                        result: format!("Error: {}", err_msg),
                                    })
                                    .await;
                                format!("Tool '{}' error: {}", tc.name, err_msg)
                            }
                        };

                        self.messages.push(json!({
                            "role": "tool",
                            "tool_call_id": tc.id,
                            "content": obs,
                        }));
                    }

                    if self.loop_detector.record(&tcs[0].name, &tcs[0].arguments) {
                        let _ = tx.send(StreamEvent::Error("Loop detected".into())).await;
                        break;
                    }
                }
                _ => {
                    final_answer = llm_response.content.unwrap_or_default();
                    break;
                }
            }
        }

        if final_answer.is_empty() && !self.messages.is_empty() {
            if let Some(last) = self.messages.last() {
                if let Some(c) = last.get("content").and_then(|v| v.as_str()) {
                    final_answer = c.to_string();
                }
            }
        }

        {
            let mut tracer = self.tracer.lock().await;
            tracer.end_run();
        }
        self.hooks
            .fire(HookType::OnEnd, &json!({"answer": &final_answer}));

        if let Some(db) = &self.session_db {
            let db = db.lock().await;
            let title: String = user_input.chars().take(50).collect();
            let _ = db.create_session(&self.session_id, &self.session_platform, &title);
            let _ = db.save_message(&self.session_id, "user", user_input);
            let _ = db.save_message(&self.session_id, "assistant", &final_answer);
        }

        let _ = tx
            .send(StreamEvent::Done {
                answer: final_answer.clone(),
            })
            .await;
        rx
    }

    async fn sync_context(&mut self) {
        let schemas = {
            let registry = self.registry.lock().await;
            registry.list_schemas()
        };
        self.context_engine.update_tools(&schemas);
        self.context_engine.update_project_context();

        if let Some(manager) = &self.memory_manager {
            let mut mgr = manager.lock().await;
            let _ = mgr.load();
            let memory = mgr.build_system_injection();
            drop(mgr);
            if memory.trim().is_empty() {
                self.context_engine.remove_section("persistent_memory");
            } else {
                self.context_engine.add_section(
                    "persistent_memory",
                    &memory,
                    ContextEngine::PRIORITY_PREFERENCES,
                );
            }
        }

        let loader = self.skill_loader.lock().await;
        let activated = loader.build_activated_content();
        drop(loader);

        for (section_name, _content) in &activated {
            self.context_engine.remove_section(section_name);
        }
        for (section_name, content) in activated {
            self.context_engine.add_section(
                &section_name,
                &content,
                ContextEngine::PRIORITY_PREFERENCES,
            );
        }

        let system_prompt = self.context_engine.build(None);
        self.messages.retain(|m| m.get("role").and_then(|r| r.as_str()) != Some("system"));
        self.messages.insert(
            0,
            json!({"role": "system", "content": system_prompt}),
        );
    }

    async fn llm_call(&mut self, step_num: usize) -> (Option<ReActStep>, String) {
        let start = std::time::Instant::now();
        let msgs = self.messages.clone();
        let schemas = {
            let registry = self.registry.lock().await;
            registry.list_schemas()
        };

        let _permit = if let Some(sem) = &self.concurrency_semaphore {
            Some(sem.acquire().await.unwrap())
        } else {
            None
        };

        let response = {
            let mut llm = self.llm.lock().await;
            llm.chat(msgs, Some(schemas)).await
        };

        match response {
            Ok(resp) => {
                let duration = start.elapsed().as_millis() as f64;
                {
                    let mut tracer = self.tracer.lock().await;
                    tracer.record(
                        TraceEvent::new("llm_call", "", duration)
                            .with_tokens(resp.usage.clone())
                            .with_metadata(json!({"step": step_num})),
                    );
                }
                let step = parse_react_step(&resp);
                (Some(step), String::new())
            }
            Err(e) => {
                let duration = start.elapsed().as_millis() as f64;
                error!("LLM call failed: {}", e);
                {
                    let mut tracer = self.tracer.lock().await;
                    tracer.record(
                        TraceEvent::new("error", "", duration)
                            .with_metadata(json!({"error": e.to_string()})),
                    );
                }
                self.hooks.fire(
                    HookType::OnError,
                    &json!({"error": e.to_string(), "step": step_num}),
                );
                (None, format!("抱歉，AI 服务暂时不可用：{}", e))
            }
        }
    }

    async fn execute_tool_calls(&mut self, step: &ReActStep) -> Vec<String> {
        if step.tool_calls.is_empty() {
            return Vec::new();
        }

        if step.tool_calls.len() == 1 {
            let tc = &step.tool_calls[0];

            if self.loop_detector.record(&tc.name, &tc.arguments) {
                warn!("Loop detected for tool '{}', injecting break prompt", tc.name);
                return vec![format!(
                    "[循环检测] 工具 '{}' 已连续多次使用相似参数。请尝试不同的方法或直接给出当前最佳答案。",
                    tc.name
                )];
            }

            let registry = self.registry.lock().await;
            match registry.execute(&tc.name, tc.arguments.clone()).await {
                Ok(output) => {
                    info!("Executed tool '{}'", tc.name);
                    vec![output]
                }
                Err(e) => {
                    warn!("Tool '{}' failed: {}", tc.name, e);
                    vec![format!("Tool '{}' execution error: {}", tc.name, e)]
                }
            }
        } else {
            let calls: Vec<(&str, Value, &str)> = step
                .tool_calls
                .iter()
                .map(|tc| (tc.name.as_str(), tc.arguments.clone(), tc.tool_call_id.as_str()))
                .collect();

            let registry = self.registry.lock().await;
            let results: Vec<ToolResult> = registry.execute_batch(calls).await;
            info!("Executed {} tools in parallel", results.len());
            results.into_iter().map(|r| r.output).collect()
        }
    }

    async fn graceful_degradation(&mut self, steps_taken: usize) -> String {
        let degradation_msg = build_degradation_prompt(steps_taken);
        self.messages.push(json!({
            "role": "system",
            "content": degradation_msg,
        }));

        let msgs = self.messages.clone();
        let _permit = if let Some(sem) = &self.concurrency_semaphore {
            Some(sem.acquire().await.unwrap())
        } else {
            None
        };
        let response = {
            let mut llm = self.llm.lock().await;
            llm.chat(msgs, None).await
        };

        match response {
            Ok(resp) => {
                let answer = resp.content.unwrap_or_default();
                if !answer.is_empty() {
                    self.messages.push(json!({
                        "role": "assistant",
                        "content": &answer,
                    }));
                    return answer;
                }
            }
            Err(e) => {
                error!("Degradation LLM call failed: {}", e);
            }
        }

        "抱歉，我在规定步骤内未能完成任务，请尝试更具体地描述你的需求。".to_string()
    }

    pub async fn get_token_usage(&self) -> TokenUsage {
        let llm = self.llm.lock().await;
        llm.total_usage().clone()
    }

    pub async fn get_last_run_summary(&self) -> Option<serde_json::Value> {
        let tracer = self.tracer.lock().await;
        tracer.get_run_summary(None).map(|s| s.to_value())
    }

    pub fn get_context_sections(&self) -> Vec<Value> {
        self.context_engine.list_sections()
    }

    pub fn get_guardrails_info(&self) -> Value {
        json!({
            "permissions": self.guardrails.get_permissions(),
            "loop_detector_calls": self.loop_detector.call_count(),
        })
    }

    pub fn messages(&self) -> &[Value] {
        &self.messages
    }

    pub fn clear_messages(&mut self) {
        self.messages.clear();
    }

    pub async fn add_message(&mut self, role: &str, content: &str) {
        self.messages.push(json!({
            "role": role,
            "content": content,
        }));
    }
}

pub fn is_error_observation(obs: &str) -> bool {
    let prefixes = [
        "工具",
        "执行出错",
        "执行超时",
        "参数校验失败",
        "请求失败",
        "请求超时",
        "安全限制",
        "不允许的",
        "计算失败",
        "文件不存在",
        "无法打开",
        "翻译过程中出错",
        "搜索失败",
        "[循环检测]",
        "Tool",
        "Parameter validation failed",
        "timed out",
        "blocked by guardrails",
        "blocked by hook",
        "execution error",
    ];
    prefixes.iter().any(|p| obs.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_detection() {
        assert!(is_error_observation("工具调用失败"));
        assert!(is_error_observation("[循环检测] xxx"));
        assert!(is_error_observation("Tool 'x' execution error"));
        assert!(!is_error_observation("计算结果是 42"));
    }
}
