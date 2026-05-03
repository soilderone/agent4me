use std::collections::HashMap;
use std::time::Instant;

use serde_json::Value;
use tracing::{debug, info};

use crate::llm::types::TokenUsage;

#[derive(Debug, Clone)]
pub struct TraceEvent {
    pub timestamp_ms: u64,
    pub event_type: String,
    pub duration_ms: f64,
    pub tool_name: Option<String>,
    pub token_usage: Option<TokenUsage>,
    pub metadata: Value,
}

impl TraceEvent {
    pub fn new(event_type: &str, tool_name: &str, duration_ms: f64) -> Self {
        Self {
            timestamp_ms: now_ms(),
            event_type: event_type.to_string(),
            duration_ms,
            tool_name: if tool_name.is_empty() {
                None
            } else {
                Some(tool_name.to_string())
            },
            token_usage: None,
            metadata: Value::Null,
        }
    }

    pub fn with_tokens(mut self, usage: TokenUsage) -> Self {
        self.token_usage = Some(usage);
        self
    }

    pub fn with_metadata(mut self, meta: Value) -> Self {
        self.metadata = meta;
        self
    }

    pub fn to_value(&self) -> Value {
        let mut d = serde_json::json!({
            "timestamp_ms": self.timestamp_ms,
            "event_type": self.event_type,
            "duration_ms": (self.duration_ms * 10.0).round() / 10.0,
        });
        if let Some(ref name) = self.tool_name {
            d["tool_name"] = Value::String(name.clone());
        }
        if let Some(ref usage) = self.token_usage {
            d["tokens"] = serde_json::json!({
                "prompt": usage.prompt_tokens,
                "completion": usage.completion_tokens,
                "total": usage.total_tokens,
            });
        }
        if !self.metadata.is_null() {
            d["metadata"] = self.metadata.clone();
        }
        d
    }
}

#[derive(Debug, Clone)]
pub struct RunSummary {
    pub run_id: String,
    pub user_input: String,
    pub total_steps: usize,
    pub total_duration_ms: f64,
    pub total_tokens: u64,
    pub tool_calls: HashMap<String, usize>,
    pub errors: usize,
    pub events: Vec<TraceEvent>,
}

impl RunSummary {
    pub fn to_value(&self) -> Value {
        let tool_calls: HashMap<&str, usize> = self
            .tool_calls
            .iter()
            .map(|(k, v)| (k.as_str(), *v))
            .collect();
        serde_json::json!({
            "run_id": self.run_id,
            "user_input": &self.user_input[..self.user_input.len().min(100)],
            "total_steps": self.total_steps,
            "total_duration_ms": (self.total_duration_ms * 10.0).round() / 10.0,
            "total_tokens": self.total_tokens,
            "tool_calls": tool_calls,
            "errors": self.errors,
            "event_count": self.events.len(),
        })
    }
}

pub struct ExecutionTracer {
    runs: HashMap<String, RunSummary>,
    max_runs: usize,
    current_run_id: Option<String>,
    run_start: Option<Instant>,
}

impl ExecutionTracer {
    pub fn new(max_runs: usize) -> Self {
        Self {
            runs: HashMap::new(),
            max_runs,
            current_run_id: None,
            run_start: None,
        }
    }

    pub fn start_run(&mut self, user_input: &str) -> String {
        let run_id = format!("run_{}", now_ms());
        self.current_run_id = Some(run_id.clone());
        self.run_start = Some(Instant::now());
        self.runs.insert(
            run_id.clone(),
            RunSummary {
                run_id: run_id.clone(),
                user_input: user_input.to_string(),
                total_steps: 0,
                total_duration_ms: 0.0,
                total_tokens: 0,
                tool_calls: HashMap::new(),
                errors: 0,
                events: Vec::new(),
            },
        );
        debug!("Trace run started: {}", run_id);
        run_id
    }

    pub fn record(&mut self, event: TraceEvent) {
        let run_id = match self.current_run_id {
            Some(ref id) => id.clone(),
            None => return,
        };
        let run = match self.runs.get_mut(&run_id) {
            Some(r) => r,
            None => return,
        };

        match event.event_type.as_str() {
            "llm_call" => {
                run.total_steps += 1;
                if let Some(ref usage) = event.token_usage {
                    run.total_tokens += usage.total_tokens;
                }
            }
            "tool_start" => {
                let name = event.tool_name.as_deref().unwrap_or("unknown");
                *run.tool_calls.entry(name.to_string()).or_insert(0) += 1;
            }
            "error" => {
                run.errors += 1;
            }
            _ => {}
        }

        run.events.push(event);
        self.update_duration(run);
    }

    pub fn end_run(&mut self) {
        if let (Some(ref run_id), Some(start)) = (&self.current_run_id, self.run_start) {
            if let Some(run) = self.runs.get_mut(run_id) {
                run.total_duration_ms = start.elapsed().as_millis() as f64;
                info!(
                    "Run {}: {} steps, {:.0}ms, {} tokens, {} errors",
                    run.run_id, run.total_steps, run.total_duration_ms, run.total_tokens, run.errors,
                );
            }
        }

        if self.runs.len() > self.max_runs {
            let oldest = self.runs.keys().next().cloned();
            if let Some(key) = oldest {
                self.runs.remove(&key);
            }
        }

        self.current_run_id = None;
        self.run_start = None;
    }

    pub fn get_run_summary(&self, run_id: Option<&str>) -> Option<&RunSummary> {
        let id = run_id.or(self.current_run_id.as_deref())?;
        self.runs.get(id)
    }

    pub fn get_all_summaries(&self) -> Vec<Value> {
        self.runs.values().map(|r| r.to_value()).collect()
    }

    fn update_duration(&self, run: &mut RunSummary) {
        if let Some(start) = self.run_start {
            run.total_duration_ms = start.elapsed().as_millis() as f64;
        }
    }
}

impl Default for ExecutionTracer {
    fn default() -> Self {
        Self::new(100)
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_and_end_run() {
        let mut tracer = ExecutionTracer::new(10);
        let id = tracer.start_run("hello");
        assert!(tracer.get_run_summary(None).is_some());
        tracer.end_run();
        assert!(tracer.get_run_summary(Some(&id)).is_some());
        assert!(tracer.current_run_id.is_none());
    }

    #[test]
    fn record_counts_events() {
        let mut tracer = ExecutionTracer::new(10);
        tracer.start_run("test");
        tracer.record(TraceEvent::new("llm_call", "", 10.0).with_tokens(TokenUsage {
            prompt_tokens: 10,
            completion_tokens: 5,
            total_tokens: 15,
        }));
        tracer.record(TraceEvent::new("tool_start", "calc", 0.0));
        tracer.record(TraceEvent::new("error", "calc", 100.0));
        tracer.end_run();

        let summary = tracer.get_run_summary(None);
        assert!(summary.is_none());

        let all = tracer.get_all_summaries();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0]["total_steps"], 1);
        assert_eq!(all[0]["errors"], 1);
    }

    #[test]
    fn max_runs_evicts_oldest() {
        let mut tracer = ExecutionTracer::new(2);
        tracer.start_run("first");
        tracer.end_run();
        tracer.start_run("second");
        tracer.end_run();
        tracer.start_run("third");
        tracer.end_run();
        assert_eq!(tracer.runs.len(), 2);
    }

    #[test]
    fn trace_event_to_value() {
        let event = TraceEvent::new("tool_start", "calc", 42.5)
            .with_tokens(TokenUsage {
                prompt_tokens: 10,
                completion_tokens: 5,
                total_tokens: 15,
            });
        let v = event.to_value();
        assert_eq!(v["event_type"], "tool_start");
        assert_eq!(v["tool_name"], "calc");
        assert_eq!(v["tokens"]["total"], 15);
    }
}
