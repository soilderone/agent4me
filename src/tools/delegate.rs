use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::{Mutex, Semaphore};
use tracing::{info, warn};

use crate::core::subagent::{SubAgent, SubAgentConfig, SubAgentRole};
use crate::error::Result;
use crate::llm::client::LlmClient;
use crate::tools::base::{Permission, Tool};
use crate::tools::registry::ToolRegistry;

const MAX_CONCURRENT: usize = 3;

pub struct Delegate {
    llm: Arc<Mutex<LlmClient>>,
    registry: Arc<Mutex<ToolRegistry>>,
    max_depth: usize,
    default_max_steps: usize,
    default_timeout_secs: u64,
    concurrency_semaphore: Arc<Semaphore>,
}

impl Delegate {
    pub fn new(
        llm: Arc<Mutex<LlmClient>>,
        registry: Arc<Mutex<ToolRegistry>>,
    ) -> Self {
        let max_depth = std::env::var("AGENT_MAX_SPAWN_DEPTH")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1)
            .min(3);

        let default_max_steps = std::env::var("AGENT_SUBAGENT_MAX_STEPS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(25);

        let default_timeout_secs = std::env::var("AGENT_SUBAGENT_TIMEOUT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(600);

        let max_concurrent = std::env::var("AGENT_MAX_CONCURRENT_LLM")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(4);
        let concurrency_semaphore = Arc::new(Semaphore::new(max_concurrent));

        Self {
            llm,
            registry,
            max_depth,
            default_max_steps,
            default_timeout_secs,
            concurrency_semaphore,
        }
    }
}

#[async_trait]
impl Tool for Delegate {
    fn name(&self) -> &str {
        "delegate_task"
    }

    fn description(&self) -> &str {
        "Delegate a task to an isolated sub-agent. The sub-agent runs its own ReAct loop with restricted tools and returns a summary. \
         Use when: the task decomposes into independent subtasks, a subtask would flood your context with intermediate data, \
         or you need parallel execution. \
         Do NOT use for: single-step tasks, trivial one-tool-call work, or re-delegating your entire goal."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "task": {
                    "type": "string",
                    "description": "The task description for the sub-agent to complete"
                },
                "context": {
                    "type": "string",
                    "description": "Additional context or background information from the parent conversation"
                },
                "tools": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Tool names the sub-agent can use. Default: all available (minus blocked tools like delegate_task, memory)"
                },
                "role": {
                    "type": "string",
                    "enum": ["leaf", "orchestrator"],
                    "description": "leaf=cannot spawn children (default), orchestrator=can spawn its own sub-agents"
                },
                "max_steps": {
                    "type": "integer",
                    "description": "Max ReAct steps for the sub-agent (default: 25)"
                },
                "tasks": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "task": {"type": "string"},
                            "context": {"type": "string"},
                            "tools": {
                                "type": "array",
                                "items": {"type": "string"}
                            }
                        },
                        "required": ["task"]
                    },
                    "description": "Batch mode: array of tasks to run in parallel (up to 3). Use instead of 'task' for parallel execution."
                }
            },
            "oneOf": [
                {"required": ["task"]},
                {"required": ["tasks"]}
            ]
        })
    }

    fn permission(&self) -> Permission {
        Permission::Confirm
    }

    fn category(&self) -> &str {
        "orchestration"
    }

    async fn run(&self, args: Value) -> Result<String> {
        if let Some(tasks) = args.get("tasks").and_then(|t| t.as_array()) {
            return self.run_batch(tasks).await;
        }

        let task = args
            .get("task")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if task.is_empty() {
            return Ok("错误：任务描述不能为空。请提供 'task' 或 'tasks' 参数。".to_string());
        }

        let context = args
            .get("context")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        let tools: Vec<String> = args
            .get("tools")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();

        let role = match args
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or("leaf")
        {
            "orchestrator" => SubAgentRole::Orchestrator,
            _ => SubAgentRole::Leaf,
        };

        let max_steps = args
            .get("max_steps")
            .and_then(|v| v.as_u64())
            .unwrap_or(self.default_max_steps as u64) as usize;

        let config = SubAgentConfig {
            goal: task.to_string(),
            context: context.to_string(),
            tool_names: tools,
            role,
            max_steps,
            timeout_secs: self.default_timeout_secs,
            depth: 1,
            max_depth: self.max_depth,
        };

        info!("Spawning sub-agent: goal='{}' role={:?} steps={}", task, role, max_steps);

        let subagent = SubAgent::new(config, self.llm.clone(), self.registry.clone(), Some(self.concurrency_semaphore.clone()));
        let result = subagent.run().await;

        let status = if result.success { "成功" } else { "部分完成" };
        Ok(format!(
            "═══ 子代理结果 [{}] ═══\n\
             步骤: {} | 工具调用: {} | Token: {}\n\
             ─────────────────────────\n\
             {}",
            status,
            result.steps_taken,
            result.tool_calls_made,
            result.usage.total_tokens,
            result.summary,
        ))
    }
}

impl Delegate {
    async fn run_batch(&self, tasks: &[Value]) -> Result<String> {
        if tasks.is_empty() {
            return Ok("错误：tasks 数组不能为空。".to_string());
        }

        let batch_size = tasks.len().min(MAX_CONCURRENT);
        let tasks_to_run = &tasks[..batch_size];

        if tasks.len() > MAX_CONCURRENT {
            warn!(
                "Batch delegation: {} tasks requested, running first {}",
                tasks.len(),
                MAX_CONCURRENT
            );
        }

        info!("Spawning {} sub-agents in parallel", batch_size);

        let mut handles = Vec::with_capacity(batch_size);

        for (i, task_def) in tasks_to_run.iter().enumerate() {
            let goal = task_def
                .get("task")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            if goal.is_empty() {
                continue;
            }

            let context = task_def
                .get("context")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            let tools: Vec<String> = task_def
                .get("tools")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();

            let config = SubAgentConfig {
                goal,
                context,
                tool_names: tools,
                role: SubAgentRole::Leaf,
                max_steps: self.default_max_steps,
                timeout_secs: self.default_timeout_secs,
                depth: 1,
                max_depth: self.max_depth,
            };

            let llm = self.llm.clone();
            let registry = self.registry.clone();
            let sem = self.concurrency_semaphore.clone();

            let handle = tokio::spawn(async move {
                let subagent = SubAgent::new(config, llm, registry, Some(sem));
                (i, subagent.run().await)
            });

            handles.push(handle);
        }

        let mut results = Vec::new();
        for handle in handles {
            match handle.await {
                Ok((idx, result)) => {
                    let status = if result.success { "成功" } else { "部分完成" };
                    results.push(format!(
                        "### 任务 #{} [{}]\n\
                         步骤: {} | 工具调用: {} | Token: {}\n\
                         {}\n",
                        idx + 1,
                        status,
                        result.steps_taken,
                        result.tool_calls_made,
                        result.usage.total_tokens,
                        result.summary,
                    ));
                }
                Err(e) => {
                    results.push(format!("### 任务失败\nJoin error: {}\n", e));
                }
            }
        }

        Ok(format!(
            "═══ 批量子代理结果 ({}/{}) ═══\n\n{}",
            results.len(),
            tasks.len(),
            results.join("\n"),
        ))
    }
}
