use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::{Mutex, Semaphore};
use tracing::{debug, info, warn};

use crate::core::react::parse_react_step;
use crate::llm::client::LlmClient;
use crate::llm::types::TokenUsage;
use crate::tools::registry::ToolRegistry;

const DEFAULT_MAX_STEPS: usize = 25;
const DEFAULT_TIMEOUT_SECS: u64 = 600;

pub const BLOCKED_TOOLS: &[&str] = &[
    "delegate_task",
    "memory_tool",
    "session_search",
    "todo",
];

#[derive(Debug, Clone)]
pub struct SubAgentConfig {
    pub goal: String,
    pub context: String,
    pub tool_names: Vec<String>,
    pub role: SubAgentRole,
    pub max_steps: usize,
    pub timeout_secs: u64,
    pub depth: usize,
    pub max_depth: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SubAgentRole {
    Leaf,
    Orchestrator,
}

impl Default for SubAgentConfig {
    fn default() -> Self {
        Self {
            goal: String::new(),
            context: String::new(),
            tool_names: Vec::new(),
            role: SubAgentRole::Leaf,
            max_steps: DEFAULT_MAX_STEPS,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            depth: 1,
            max_depth: 1,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SubAgentResult {
    pub summary: String,
    pub steps_taken: usize,
    pub tool_calls_made: usize,
    pub usage: TokenUsage,
    pub success: bool,
}

pub struct SubAgent {
    config: SubAgentConfig,
    llm: Arc<Mutex<LlmClient>>,
    registry: Arc<Mutex<ToolRegistry>>,
    messages: Vec<Value>,
    interrupted: Arc<AtomicBool>,
    total_usage: TokenUsage,
    concurrency_semaphore: Option<Arc<Semaphore>>,
}

impl SubAgent {
    pub fn new(
        config: SubAgentConfig,
        llm: Arc<Mutex<LlmClient>>,
        registry: Arc<Mutex<ToolRegistry>>,
        concurrency_semaphore: Option<Arc<Semaphore>>,
    ) -> Self {
        let system_prompt = build_subagent_prompt(&config);
        let messages = vec![
            json!({"role": "system", "content": system_prompt}),
            json!({"role": "user", "content": config.goal.clone()}),
        ];

        Self {
            config,
            llm,
            registry,
            messages,
            interrupted: Arc::new(AtomicBool::new(false)),
            total_usage: TokenUsage::default(),
            concurrency_semaphore,
        }
    }

    pub fn interrupted(&self) -> Arc<AtomicBool> {
        self.interrupted.clone()
    }

    pub async fn run(mut self) -> SubAgentResult {
        let timeout = tokio::time::timeout(
            std::time::Duration::from_secs(self.config.timeout_secs),
            self.run_loop(),
        )
        .await;

        match timeout {
            Ok(result) => result,
            Err(_) => {
                warn!(
                    "SubAgent timed out after {}s (depth={})",
                    self.config.timeout_secs, self.config.depth
                );
                SubAgentResult {
                    summary: format!(
                        "[子代理超时] 在 {}s 后超时。已执行 {} 步。",
                        self.config.timeout_secs, self.messages.len()
                    ),
                    steps_taken: self.messages.len(),
                    tool_calls_made: 0,
                    usage: self.total_usage.clone(),
                    success: false,
                }
            }
        }
    }

    async fn run_loop(&mut self) -> SubAgentResult {
        let max_steps = self.config.max_steps;
        let mut steps_taken = 0;
        let mut tool_calls_made = 0;

        for step_num in 1..=max_steps {
            if self.interrupted.load(Ordering::Relaxed) {
                return SubAgentResult {
                    summary: "[子代理中断] 被父代理或用户中断。".to_string(),
                    steps_taken: step_num,
                    tool_calls_made,
                    usage: self.total_usage.clone(),
                    success: false,
                };
            }

            steps_taken = step_num;
            info!("[subagent depth={}] step {}/{}", self.config.depth, step_num, max_steps);

            let (step, resp_text) = self.llm_call().await;
            let step = match step {
                Some(s) => s,
                None => {
                    return SubAgentResult {
                        summary: resp_text,
                        steps_taken: step_num,
                        tool_calls_made,
                        usage: self.total_usage.clone(),
                        success: false,
                    };
                }
            };

            if step.is_final() {
                let answer = step.thought.clone();
                self.messages.push(json!({
                    "role": "assistant",
                    "content": answer,
                }));

                return SubAgentResult {
                    summary: answer,
                    steps_taken: step_num,
                    tool_calls_made,
                    usage: self.total_usage.clone(),
                    success: true,
                };
            }

            self.messages.push(step.raw_message());

            let observations = self.execute_tools(&step.tool_calls).await;
            tool_calls_made += step.tool_calls.len();

            for (i, obs) in observations.iter().enumerate() {
                if i < step.tool_calls.len() {
                    let tc = &step.tool_calls[i];
                    self.messages.push(json!({
                        "role": "tool",
                        "tool_call_id": tc.tool_call_id,
                        "name": tc.name,
                        "content": obs,
                    }));
                }
            }

            if step_num == max_steps {
                self.messages.push(json!({
                    "role": "system",
                    "content": "已达到最大步数限制。请基于目前获得的信息，给出一个尽可能有帮助的总结。"
                }));

                let (final_step, _) = self.llm_call().await;
                let final_answer = final_step
                    .map(|s| s.thought)
                    .unwrap_or_else(|| "子代理未能在规定步数内完成任务。".to_string());

                return SubAgentResult {
                    summary: final_answer,
                    steps_taken: step_num,
                    tool_calls_made,
                    usage: self.total_usage.clone(),
                    success: false,
                };
            }
        }

        SubAgentResult {
            summary: "子代理执行结束但未产生结果。".to_string(),
            steps_taken,
            tool_calls_made,
            usage: self.total_usage.clone(),
            success: false,
        }
    }

    async fn llm_call(&mut self) -> (Option<crate::core::react::ReActStep>, String) {
        let msgs = self.messages.clone();
        let schemas = {
            let registry = self.registry.lock().await;
            let all_schemas = registry.list_schemas();
            filter_schemas(&all_schemas, &self.config.tool_names, self.config.role)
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
                self.total_usage.add(&resp.usage);
                let step = parse_react_step(&resp);
                (Some(step), String::new())
            }
            Err(e) => {
                warn!("[subagent] LLM call failed: {}", e);
                (None, format!("子代理 LLM 调用失败: {}", e))
            }
        }
    }

    async fn execute_tools(
        &self,
        tool_calls: &[crate::core::react::ToolCallInfo],
    ) -> Vec<String> {
        let registry = self.registry.lock().await;
        let mut results = Vec::with_capacity(tool_calls.len());

        for tc in tool_calls {
            if BLOCKED_TOOLS.contains(&tc.name.as_str()) {
                results.push(format!(
                    "工具 '{}' 在子代理中不可用，请使用其他方法。",
                    tc.name
                ));
                continue;
            }

            match registry.execute(&tc.name, tc.arguments.clone()).await {
                Ok(output) => {
                    debug!("[subagent] tool '{}' ok", tc.name);
                    results.push(output);
                }
                Err(e) => {
                    warn!("[subagent] tool '{}' failed: {}", tc.name, e);
                    results.push(format!("工具 '{}' 执行错误: {}", tc.name, e));
                }
            }
        }

        results
    }
}

fn filter_schemas(
    all_schemas: &[Value],
    allowed_names: &[String],
    role: SubAgentRole,
) -> Vec<Value> {
    all_schemas
        .iter()
        .filter(|schema| {
            let name = schema
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(|n| n.as_str())
                .unwrap_or("");

            if BLOCKED_TOOLS.contains(&name) {
                if role == SubAgentRole::Orchestrator && name == "delegate_task" {
                    return true;
                }
                return false;
            }

            if allowed_names.is_empty() {
                return true;
            }

            allowed_names.iter().any(|n| n == name)
        })
        .cloned()
        .collect()
}

fn build_subagent_prompt(config: &SubAgentConfig) -> String {
    let mut parts = vec![
        "你是一个专注的子代理，负责完成一个特定的委派任务。".to_string(),
        String::new(),
        format!("## 你的任务\n\n{}", config.goal),
    ];

    if !config.context.is_empty() {
        parts.push(String::new());
        parts.push(format!("## 上下文\n\n{}", config.context));
    }

    parts.push(String::new());
    parts.push(
        "## 要求\n\n\
         - 专注完成指定任务，不要偏离目标。\n\
         - 使用可用工具获取信息或执行操作。\n\
         - 完成后，提供清晰的总结，包括：\n\
         - 你做了什么\n\
         - 发现了什么或完成了什么\n\
         - 创建或修改了哪些文件（如有）\n\
         - 遇到的问题（如有）\n\
         - 总结要简洁但完整，因为你的回复会作为摘要返回给父代理。"
            .to_string(),
    );

    if config.role == SubAgentRole::Orchestrator {
        parts.push(String::new());
        parts.push(format!(
            "## 子代理委派（编排者角色）\n\n\
             你可以使用 `delegate_task` 工具来委派子任务给下一级子代理。\n\
             当前深度: {}/{}\n\
             {}",
            config.depth,
            config.max_depth,
            if config.depth >= config.max_depth {
                "注意: 你已达到最大委派深度，你的子代理将无法继续委派。"
            } else {
                "你可以在需要时委派独立的子任务。"
            }
        ));
    }

    parts.join("\n")
}

trait ReActStepExt {
    fn raw_message(&self) -> Value;
}

impl ReActStepExt for crate::core::react::ReActStep {
    fn raw_message(&self) -> Value {
        if self.tool_calls.is_empty() {
            json!({"role": "assistant", "content": self.thought})
        } else {
            let tool_calls_json: Vec<Value> = self
                .tool_calls
                .iter()
                .map(|tc| {
                    json!({
                        "id": tc.tool_call_id,
                        "type": "function",
                        "function": {
                            "name": tc.name,
                            "arguments": tc.arguments.to_string(),
                        }
                    })
                })
                .collect();

            json!({
                "role": "assistant",
                "content": self.thought,
                "tool_calls": tool_calls_json,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subagent_config_default() {
        let config = SubAgentConfig::default();
        assert_eq!(config.role, SubAgentRole::Leaf);
        assert_eq!(config.depth, 1);
        assert_eq!(config.max_steps, DEFAULT_MAX_STEPS);
    }

    #[test]
    fn blocked_tools_contains_delegate() {
        assert!(BLOCKED_TOOLS.contains(&"delegate_task"));
        assert!(BLOCKED_TOOLS.contains(&"memory_tool"));
        assert!(BLOCKED_TOOLS.contains(&"session_search"));
    }

    #[test]
    fn filter_schemas_leaf_blocks_delegate() {
        let schemas = vec![
            json!({"type": "function", "function": {"name": "terminal", "description": "run cmd", "parameters": {}}}),
            json!({"type": "function", "function": {"name": "delegate_task", "description": "delegate", "parameters": {}}}),
            json!({"type": "function", "function": {"name": "memory_tool", "description": "memory", "parameters": {}}}),
        ];

        let filtered = filter_schemas(&schemas, &[], SubAgentRole::Leaf);
        let names: Vec<&str> = filtered
            .iter()
            .map(|s| s["function"]["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"terminal"));
        assert!(!names.contains(&"delegate_task"));
        assert!(!names.contains(&"memory_tool"));
    }

    #[test]
    fn filter_schemas_orchestrator_allows_delegate() {
        let schemas = vec![
            json!({"type": "function", "function": {"name": "terminal", "description": "run cmd", "parameters": {}}}),
            json!({"type": "function", "function": {"name": "delegate_task", "description": "delegate", "parameters": {}}}),
        ];

        let filtered = filter_schemas(&schemas, &[], SubAgentRole::Orchestrator);
        let names: Vec<&str> = filtered
            .iter()
            .map(|s| s["function"]["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"delegate_task"));
    }

    #[test]
    fn filter_schemas_respects_allowed_names() {
        let schemas = vec![
            json!({"type": "function", "function": {"name": "terminal", "description": "run", "parameters": {}}}),
            json!({"type": "function", "function": {"name": "calculator", "description": "calc", "parameters": {}}}),
        ];

        let filtered = filter_schemas(
            &schemas,
            &["terminal".to_string()],
            SubAgentRole::Leaf,
        );
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0]["function"]["name"], "terminal");
    }

    #[test]
    fn build_prompt_leaf() {
        let config = SubAgentConfig {
            goal: "Search for Rust tutorials".into(),
            context: "Focus on async programming".into(),
            role: SubAgentRole::Leaf,
            ..Default::default()
        };
        let prompt = build_subagent_prompt(&config);
        assert!(prompt.contains("Search for Rust tutorials"));
        assert!(prompt.contains("Focus on async programming"));
        assert!(!prompt.contains("编排者"));
    }

    #[test]
    fn build_prompt_orchestrator() {
        let config = SubAgentConfig {
            goal: "Multi-task".into(),
            context: String::new(),
            role: SubAgentRole::Orchestrator,
            depth: 1,
            max_depth: 3,
            ..Default::default()
        };
        let prompt = build_subagent_prompt(&config);
        assert!(prompt.contains("编排者"));
        assert!(prompt.contains("1/3"));
    }

    #[test]
    fn build_prompt_max_depth_reached() {
        let config = SubAgentConfig {
            goal: "Deep task".into(),
            context: String::new(),
            role: SubAgentRole::Orchestrator,
            depth: 3,
            max_depth: 3,
            ..Default::default()
        };
        let prompt = build_subagent_prompt(&config);
        assert!(prompt.contains("已达到最大委派深度"));
    }
}
