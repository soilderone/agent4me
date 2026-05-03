use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tracing::{debug, info, warn};

use crate::error::{AgentError, Result};
use crate::harness::guardrails::Guardrails;
use crate::harness::hooks::{HarnessHooks, HookType};
use crate::harness::tracing::{ExecutionTracer, TraceEvent};
use crate::tools::base::{Permission, Tool};

#[derive(Debug, Clone)]
pub struct ToolResult {
    pub tool_name: String,
    pub tool_call_id: String,
    pub output: String,
    pub success: bool,
}

pub struct ToolRegistry {
    tools: HashMap<String, Arc<dyn Tool>>,
    default_timeout: u64,
    hooks: HarnessHooks,
    guardrails: Guardrails,
    tracer: Arc<Mutex<Option<ExecutionTracer>>>,
}

impl ToolRegistry {
    pub fn new(
        default_timeout: u64,
        hooks: HarnessHooks,
        guardrails: Guardrails,
        tracer: Arc<Mutex<Option<ExecutionTracer>>>,
    ) -> Self {
        Self {
            tools: HashMap::new(),
            default_timeout,
            hooks,
            guardrails,
            tracer,
        }
    }

    pub fn register(&mut self, tool: Arc<dyn Tool>) {
        let name = tool.name().to_string();
        self.guardrails.set_permission(&name, tool.permission(), false);
        info!("Registered tool: {} (permission={}, category={})", name, tool.permission(), tool.category());
        self.tools.insert(name, tool);
    }

    pub fn set_approval_callback(&mut self, cb: crate::harness::guardrails::ApprovalCallback) {
        self.guardrails.set_approval_callback(cb);
    }

    pub fn get(&self, name: &str) -> crate::error::Result<&Arc<dyn Tool>> {
        self.tools.get(name).ok_or_else(|| {
            let available: Vec<&String> = self.tools.keys().collect();
            AgentError::ToolNotFound(format!("{name}. Available: {available:?}"))
        })
    }

    pub fn list_schemas(&self) -> Vec<Value> {
        self.tools
            .values()
            .map(|tool| {
                json!({
                    "type": "function",
                    "function": {
                        "name": tool.name(),
                        "description": tool.description(),
                        "parameters": tool.parameters(),
                    }
                })
            })
            .collect()
    }

    pub fn list_tools_info(&self) -> Vec<Value> {
        self.tools
            .values()
            .map(|tool| {
                json!({
                    "name": tool.name(),
                    "category": tool.category(),
                    "permission": tool.permission().to_string(),
                })
            })
            .collect()
    }

    pub async fn execute(&self, name: &str, arguments: Value) -> Result<String> {
        let tool = self.get(name)?;

        let errors = tool.validate_args(&arguments);
        if !errors.is_empty() {
            let msg = format!("Parameter validation failed: {}", errors.join("; "));
            warn!("Tool '{name}': {msg}");
            return Ok(msg);
        }

        let guard_result = self.guardrails.check(name, &arguments);
        if !guard_result.allowed {
            warn!("Tool '{name}' blocked by guardrails: {}", guard_result.reason);
            return Err(AgentError::Guardrails {
                name: name.to_string(),
                reason: guard_result.reason,
            });
        }

        let hook_ctx = json!({"tool_name": name, "arguments": arguments});
        if !self.hooks.fire(HookType::PreTool, &hook_ctx).proceed {
            return Ok(format!("Tool '{name}' blocked by hook"));
        }

        let timeout = self.default_timeout;
        debug!("Executing '{name}' (timeout={timeout}s)");

        let start = Instant::now();
        self.record_trace(TraceEvent::new("tool_start", name, 0.0)).await;

        let result = match tokio::time::timeout(Duration::from_secs(timeout), tool.run(arguments.clone())).await {
            Ok(Ok(output)) => {
                let dur = start.elapsed().as_millis() as f64;
                debug!("Tool '{name}' completed ({dur:.0}ms)");
                self.record_trace(TraceEvent::new("tool_end", name, dur)).await;
                self.hooks.fire(HookType::PostTool, &json!({"tool_name": name, "result": &output}));
                Ok(output)
            }
            Ok(Err(e)) => {
                let dur = start.elapsed().as_millis() as f64;
                warn!("Tool '{name}' failed: {e}");
                self.record_trace(TraceEvent::new("error", name, dur)).await;
                self.hooks.fire(HookType::OnError, &json!({"tool_name": name, "error": e.to_string()}));
                Ok(format!("Tool '{name}' execution error: {e}"))
            }
            Err(_) => {
                let dur = start.elapsed().as_millis() as f64;
                warn!("Tool '{name}' timed out ({timeout}s)");
                self.record_trace(TraceEvent::new("error", name, dur)).await;
                Ok(format!("Tool '{name}' timed out ({timeout}s)"))
            }
        };

        result
    }

    pub async fn execute_batch(&self, calls: Vec<(&str, Value, &str)>) -> Vec<ToolResult> {
        if calls.is_empty() {
            return Vec::new();
        }

        let timeout = self.default_timeout;
        let mut results: Vec<Option<ToolResult>> = vec![None; calls.len()];

        let mut set = tokio::task::JoinSet::new();

        for (i, (name, args, call_id)) in calls.iter().enumerate() {
            match self.get(name) {
                Ok(tool) => {
                    let errors = tool.validate_args(args);
                    if !errors.is_empty() {
                        results[i] = Some(ToolResult {
                            tool_name: name.to_string(),
                            tool_call_id: call_id.to_string(),
                            output: format!("Parameter validation failed: {}", errors.join("; ")),
                            success: false,
                        });
                        continue;
                    }

                    let guard_result = self.guardrails.check(name, args);
                    if !guard_result.allowed {
                        results[i] = Some(ToolResult {
                            tool_name: name.to_string(),
                            tool_call_id: call_id.to_string(),
                            output: guard_result.reason,
                            success: false,
                        });
                        continue;
                    }

                    let tool = tool.clone();
                    let args = args.clone();
                    set.spawn(async move { (i, tool.run(args).await) });
                }
                Err(e) => {
                    results[i] = Some(ToolResult {
                        tool_name: name.to_string(),
                        tool_call_id: call_id.to_string(),
                        output: e.to_string(),
                        success: false,
                    });
                }
            }
        }

        let deadline = tokio::time::sleep(Duration::from_secs(timeout));
        tokio::pin!(deadline);

        loop {
            tokio::select! {
                Some(res) = set.join_next() => {
                    if let Ok((idx, outcome)) = res {
                        let (tc_name, _, tc_id) = &calls[idx];
                        match outcome {
                            Ok(output) => {
                                results[idx] = Some(ToolResult {
                                    tool_name: tc_name.to_string(),
                                    tool_call_id: tc_id.to_string(),
                                    output,
                                    success: true,
                                });
                            }
                            Err(e) => {
                                results[idx] = Some(ToolResult {
                                    tool_name: tc_name.to_string(),
                                    tool_call_id: tc_id.to_string(),
                                    output: format!("Execution error: {e}"),
                                    success: false,
                                });
                            }
                        }
                    }
                }
                _ = &mut deadline => break,
                else => break,
            }
        }

        results
            .into_iter()
            .enumerate()
            .map(|(i, r)| {
                r.unwrap_or_else(|| ToolResult {
                    tool_name: calls[i].0.to_string(),
                    tool_call_id: calls[i].2.to_string(),
                    output: format!("Timed out ({timeout}s)"),
                    success: false,
                })
            })
            .collect()
    }

    async fn record_trace(&self, event: TraceEvent) {
        let tracer = self.tracer.lock().await;
        if let Some(t) = tracer.as_ref() {
            t.record(event);
        }
    }
}
