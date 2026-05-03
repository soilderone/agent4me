use std::collections::VecDeque;

use crate::core::stream::StreamEvent;
use crate::ui::commands::{filter_commands, parse_input, CommandId, CommandSpec, ParseOutcome};
use crate::ui::stream_bridge::{ApprovalDecision, ApprovalRequest};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractionState {
    Idle,
    Composing,
    Running,
    CommandPalette,
    ConfirmingTool,
    InspectingPanel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidePanel {
    RunLedger,
    ContextStack,
    Skills,
    WorkspacePulse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatRole {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerKind {
    Llm,
    ToolCall,
    ToolResult,
    Checkpoint,
    Command,
    Error,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerEntry {
    pub kind: LedgerKind,
    pub title: String,
    pub detail: String,
    pub timestamp: String,
}

pub struct App {
    pub input: String,
    pub state: InteractionState,
    pub side_panel: SidePanel,
    pub chat: VecDeque<ChatMessage>,
    pub ledger: VecDeque<LedgerEntry>,
    pub context_lines: VecDeque<String>,
    pub skill_lines: VecDeque<String>,
    pub pulse_lines: VecDeque<String>,
    pub pending_queue: VecDeque<String>,
    pub status_msg: String,
    pub run_status: String,
    pub model: String,
    pub workspace: String,
    pub mode_label: String,
    pub token_overview: String,
    pub should_quit: bool,
    pub is_running: bool,
    pub assistant_streaming: bool,
    pub selected_command: usize,
    pub confirm_request: Option<ApprovalRequest>,
    pub show_full_confirm_args: bool,
    quit_armed: bool,
    max_chat_messages: usize,
    max_ledger_entries: usize,
}

impl App {
    pub fn new() -> Self {
        Self::with_context(
            std::env::var("AGENT_MODEL").unwrap_or_else(|_| "model?".to_string()),
            std::env::current_dir()
                .ok()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| ".".to_string()),
        )
    }

    pub fn with_context(model: String, workspace: String) -> Self {
        let mut app = Self {
            input: String::new(),
            state: InteractionState::Idle,
            side_panel: SidePanel::RunLedger,
            chat: VecDeque::new(),
            ledger: VecDeque::new(),
            context_lines: VecDeque::new(),
            skill_lines: VecDeque::new(),
            pulse_lines: VecDeque::new(),
            pending_queue: VecDeque::new(),
            status_msg: "Enter send | Alt+Enter newline | / commands | Tab panel | Ctrl+C quit".to_string(),
            run_status: "idle".to_string(),
            model,
            workspace,
            mode_label: "tui".to_string(),
            token_overview: "tokens pending".to_string(),
            should_quit: false,
            is_running: false,
            assistant_streaming: false,
            selected_command: 0,
            confirm_request: None,
            show_full_confirm_args: false,
            quit_armed: false,
            max_chat_messages: 500,
            max_ledger_entries: 300,
        };
        app.push_system_message("agent-rs TUI ready. Start typing or use /help.");
        app.push_ledger(
            LedgerKind::Done,
            "Workspace Pulse",
            "TUI initialized with direct input",
        );
        app
    }

    pub fn push_user_message(&mut self, content: impl Into<String>) {
        self.push_chat(ChatRole::User, content);
    }

    pub fn push_assistant_message(&mut self, content: impl Into<String>) {
        self.assistant_streaming = false;
        self.push_chat(ChatRole::Assistant, content);
    }

    pub fn push_system_message(&mut self, content: impl Into<String>) {
        self.push_chat(ChatRole::System, content);
    }

    fn push_chat(&mut self, role: ChatRole, content: impl Into<String>) {
        if self.chat.len() >= self.max_chat_messages {
            self.chat.pop_front();
        }
        self.chat.push_back(ChatMessage {
            role,
            content: content.into(),
        });
    }

    pub fn push_ledger(
        &mut self,
        kind: LedgerKind,
        title: impl Into<String>,
        detail: impl Into<String>,
    ) {
        if self.ledger.len() >= self.max_ledger_entries {
            self.ledger.pop_front();
        }
        self.ledger.push_back(LedgerEntry {
            kind,
            title: title.into(),
            detail: detail.into(),
            timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
        });
    }

    pub fn set_context_lines(&mut self, lines: Vec<String>) {
        self.context_lines = lines.into();
    }

    pub fn set_skill_lines(&mut self, lines: Vec<String>) {
        self.skill_lines = lines.into();
    }

    pub fn set_pulse_lines(&mut self, lines: Vec<String>) {
        self.pulse_lines = lines.into();
    }

    pub fn set_token_overview(&mut self, overview: impl Into<String>) {
        self.token_overview = overview.into();
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status_msg = msg.into();
    }

    pub fn handle_input_char(&mut self, c: char) {
        if self.state == InteractionState::ConfirmingTool {
            return;
        }
        self.input.push(c);
        self.quit_armed = false;
        self.refresh_state();
    }

    pub fn handle_backspace(&mut self) {
        if self.state == InteractionState::ConfirmingTool {
            return;
        }
        self.input.pop();
        self.refresh_state();
    }

    pub fn insert_newline(&mut self) {
        if self.state == InteractionState::ConfirmingTool {
            return;
        }
        self.input.push('\n');
        self.refresh_state();
    }

    pub fn submit_input(&mut self) -> ParseOutcome {
        if self.state == InteractionState::ConfirmingTool {
            return ParseOutcome::Empty;
        }

        let text = self.input.trim().to_string();
        self.input.clear();
        self.selected_command = 0;
        self.refresh_state();
        parse_input(&text)
    }

    pub fn command_matches(&self) -> Vec<&'static CommandSpec> {
        let line = self.input.lines().last().unwrap_or("");
        filter_commands(line)
    }

    pub fn select_next_command(&mut self) {
        let count = self.command_matches().len();
        if count > 0 {
            self.selected_command = (self.selected_command + 1) % count;
        }
    }

    pub fn accept_selected_command(&mut self) {
        let matches = self.command_matches();
        if matches.is_empty() {
            return;
        }
        let selected = self.selected_command.min(matches.len() - 1);
        self.input = format!("/{} ", matches[selected].name);
        self.refresh_state();
    }

    pub fn cycle_side_panel(&mut self) {
        self.side_panel = match self.side_panel {
            SidePanel::RunLedger => SidePanel::ContextStack,
            SidePanel::ContextStack => SidePanel::Skills,
            SidePanel::Skills => SidePanel::WorkspacePulse,
            SidePanel::WorkspacePulse => SidePanel::RunLedger,
        };
        self.state = InteractionState::InspectingPanel;
    }

    pub fn close_overlay(&mut self) {
        if self.state == InteractionState::ConfirmingTool {
            return;
        }
        self.selected_command = 0;
        self.refresh_state();
    }

    pub fn request_quit(&mut self) {
        if self.quit_armed {
            self.should_quit = true;
            return;
        }
        self.quit_armed = true;
        self.set_status("Press Ctrl+C again to quit");
    }

    pub fn start_run(&mut self, input: &str) {
        self.is_running = true;
        self.assistant_streaming = false;
        self.run_status = "running".to_string();
        self.push_ledger(
            LedgerKind::Llm,
            "LLM step",
            format!("started: {}", truncate(input, 120)),
        );
        self.refresh_state();
    }

    pub fn finish_run(&mut self) {
        self.is_running = false;
        self.assistant_streaming = false;
        self.run_status = if self.pending_queue.is_empty() {
            "idle".to_string()
        } else {
            format!("queued {}", self.pending_queue.len())
        };
        self.refresh_state();
    }

    pub fn enqueue_message(&mut self, message: String) {
        self.pending_queue.push_back(message);
        self.run_status = format!("running | queued {}", self.pending_queue.len());
        self.push_ledger(
            LedgerKind::Command,
            "Pending Queue",
            format!("{} message(s) waiting", self.pending_queue.len()),
        );
        self.refresh_state();
    }

    pub fn pop_pending_message(&mut self) -> Option<String> {
        self.pending_queue.pop_front()
    }

    pub fn apply_stream_event(&mut self, event: StreamEvent) {
        match event {
            StreamEvent::Thinking(text) => {
                self.run_status = text.clone();
                self.push_ledger(LedgerKind::Llm, "Thinking", text);
            }
            StreamEvent::ToolCall { name, arguments } => {
                self.run_status = format!("tool {}", name);
                self.push_ledger(
                    LedgerKind::ToolCall,
                    format!("Tool: {}", name),
                    summarize_json(&arguments, 180),
                );
            }
            StreamEvent::ToolResult { name, result } => {
                let kind = if looks_like_error(&result) {
                    LedgerKind::Error
                } else {
                    LedgerKind::ToolResult
                };
                self.run_status = format!("tool {} done", name);
                self.push_ledger(kind, format!("Result: {}", name), truncate(&result, 220));
            }
            StreamEvent::TextChunk(text) => {
                self.append_assistant_chunk(&text);
            }
            StreamEvent::Done { answer } => {
                if !answer.trim().is_empty() && !self.assistant_streaming {
                    self.push_assistant_message(answer);
                }
                self.assistant_streaming = false;
                self.push_ledger(LedgerKind::Done, "Done", "assistant response completed");
                self.run_status = "done".to_string();
            }
            StreamEvent::Error(err) => {
                self.push_ledger(LedgerKind::Error, "Error", err.clone());
                self.push_system_message(format!("Run error: {}", err));
                self.run_status = "error".to_string();
            }
        }
        self.refresh_state();
    }

    fn append_assistant_chunk(&mut self, chunk: &str) {
        if !self.assistant_streaming {
            self.push_chat(ChatRole::Assistant, String::new());
            self.assistant_streaming = true;
        }
        if let Some(last) = self.chat.back_mut() {
            if last.role == ChatRole::Assistant {
                if !last.content.is_empty() && !last.content.ends_with('\n') {
                    last.content.push('\n');
                }
                last.content.push_str(chunk);
            }
        }
    }

    pub fn set_confirmation(&mut self, request: ApprovalRequest) {
        self.show_full_confirm_args = false;
        self.push_ledger(
            LedgerKind::ToolCall,
            format!("Confirm: {}", request.tool_name),
            summarize_json(&request.arguments, 180),
        );
        self.confirm_request = Some(request);
        self.state = InteractionState::ConfirmingTool;
        self.set_status("Tool confirmation: Y allow | N deny | A always | V expand");
    }

    pub fn answer_confirmation(&mut self, decision: ApprovalDecision) {
        if let Some(request) = self.confirm_request.take() {
            let title = match decision {
                ApprovalDecision::Allow => "Tool allowed",
                ApprovalDecision::Deny => "Tool denied",
                ApprovalDecision::AlwaysAllow => "Tool always allowed",
            };
            let _ = request.respond_to.send(decision);
            self.push_ledger(LedgerKind::Command, title, request.tool_name);
        }
        self.show_full_confirm_args = false;
        self.refresh_state();
    }

    pub fn toggle_confirm_args(&mut self) {
        if self.state == InteractionState::ConfirmingTool {
            self.show_full_confirm_args = !self.show_full_confirm_args;
        }
    }

    pub fn command_available(&self, id: CommandId) -> bool {
        crate::ui::commands::all_commands()
            .iter()
            .find(|spec| spec.id == id)
            .map(|spec| spec.available_while_running || !self.is_running)
            .unwrap_or(true)
    }

    pub fn refresh_state(&mut self) {
        if self.confirm_request.is_some() {
            self.state = InteractionState::ConfirmingTool;
            return;
        }
        let trimmed = self.input.trim_start();
        if trimmed.starts_with('/') {
            self.state = InteractionState::CommandPalette;
            let len = self.command_matches().len();
            if len == 0 {
                self.selected_command = 0;
            } else {
                self.selected_command = self.selected_command.min(len - 1);
            }
        } else if self.is_running {
            self.state = InteractionState::Running;
        } else if self.input.is_empty() {
            self.state = InteractionState::Idle;
        } else {
            self.state = InteractionState::Composing;
        }
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

pub fn summarize_json(value: &serde_json::Value, max: usize) -> String {
    let pretty = match value {
        serde_json::Value::Object(map) => {
            let mut parts = Vec::new();
            for (key, value) in map.iter().take(6) {
                let val = match value {
                    serde_json::Value::String(s) => truncate(s, 60),
                    serde_json::Value::Array(a) => format!("[{} item(s)]", a.len()),
                    serde_json::Value::Object(o) => format!("{{{} key(s)}}", o.len()),
                    other => other.to_string(),
                };
                parts.push(format!("{}={}", key, val));
            }
            if map.len() > 6 {
                parts.push(format!("+{} more", map.len() - 6));
            }
            parts.join(", ")
        }
        other => other.to_string(),
    };
    truncate(&pretty, max)
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        format!("{}...", &s[..s.floor_char_boundary(max.saturating_sub(3))])
    }
}

fn looks_like_error(s: &str) -> bool {
    let lower = s.to_lowercase();
    lower.starts_with("error:")
        || lower.contains(" execution error")
        || lower.contains("timed out")
        || lower.contains("failed")
        || lower.contains("失败")
        || lower.contains("错误")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn starts_in_idle_with_direct_input() {
        let app = App::with_context("m".into(), ".".into());
        assert_eq!(app.state, InteractionState::Idle);
        assert!(!app.status_msg.contains("按 i"));
    }

    #[test]
    fn slash_input_opens_command_palette() {
        let mut app = App::default();
        app.handle_input_char('/');
        app.handle_input_char('c');
        assert_eq!(app.state, InteractionState::CommandPalette);
        assert!(app.command_matches().iter().any(|spec| spec.name == "context"));
    }

    #[test]
    fn running_submit_queues_message() {
        let mut app = App::default();
        app.start_run("first");
        app.enqueue_message("second".into());
        assert_eq!(app.pending_queue.len(), 1);
        assert_eq!(app.state, InteractionState::Running);
    }

    #[test]
    fn stream_events_update_ledger_and_chat() {
        let mut app = App::default();
        app.apply_stream_event(StreamEvent::Thinking("step".into()));
        app.apply_stream_event(StreamEvent::ToolCall {
            name: "calculator".into(),
            arguments: json!({"expression": "2+2"}),
        });
        app.apply_stream_event(StreamEvent::TextChunk("answer".into()));
        app.apply_stream_event(StreamEvent::Done {
            answer: "answer".into(),
        });

        assert!(app.ledger.iter().any(|e| e.title.contains("calculator")));
        assert!(app
            .chat
            .iter()
            .any(|m| m.role == ChatRole::Assistant && m.content.contains("answer")));
    }

    #[test]
    fn unavailable_command_is_detected_while_running() {
        let mut app = App::default();
        app.start_run("first");
        assert!(!app.command_available(CommandId::Rollback));
        assert!(app.command_available(CommandId::Status));
    }

    #[test]
    fn confirmation_modal_sends_decision() {
        let mut app = App::default();
        let (tx, rx) = std::sync::mpsc::channel();
        app.set_confirmation(ApprovalRequest {
            id: 1,
            tool_name: "write_file".into(),
            arguments: json!({"path": "a.txt"}),
            respond_to: tx,
        });

        assert_eq!(app.state, InteractionState::ConfirmingTool);
        app.answer_confirmation(ApprovalDecision::Deny);
        assert_eq!(rx.recv().unwrap(), ApprovalDecision::Deny);
        assert_ne!(app.state, InteractionState::ConfirmingTool);
    }
}
