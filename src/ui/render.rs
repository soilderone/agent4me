use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Margin, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap},
    Frame,
};

use crate::ui::app::{
    summarize_json, truncate, App, ChatMessage, ChatRole, InteractionState, LedgerEntry,
    LedgerKind, SidePanel,
};
use crate::ui::theme;

pub fn draw(f: &mut Frame, app: &App) {
    f.render_widget(Block::default().style(theme::app_bg()), f.area());

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(8),
            Constraint::Length(5),
            Constraint::Length(1),
        ])
        .split(f.area());

    draw_header(f, app, chunks[0]);

    let main_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(68), Constraint::Percentage(32)])
        .split(chunks[1]);

    draw_chat(f, app, main_chunks[0]);
    draw_side_panel(f, app, main_chunks[1]);
    draw_input(f, app, chunks[2]);
    draw_status_bar(f, app, chunks[3]);

    if app.state == InteractionState::CommandPalette {
        draw_command_palette(f, app, chunks[1]);
    }

    if app.state == InteractionState::ConfirmingTool {
        draw_confirmation(f, app, f.area());
    }
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let run = if app.is_running {
        format!("running | queue {}", app.pending_queue.len())
    } else {
        "idle".to_string()
    };
    let title = Line::from(vec![
        Span::styled(" agent-rs ", theme::strong()),
        Span::styled("| ", theme::muted()),
        Span::styled(truncate(&app.model, 28), theme::muted()),
        Span::styled(" | ", theme::muted()),
        Span::styled(truncate(&app.workspace, 54), theme::muted()),
        Span::styled(" | ", theme::muted()),
        Span::styled(app.mode_label.as_str(), theme::muted()),
    ]);
    let pulse = Line::from(vec![
        Span::styled(" state ", theme::muted()),
        Span::styled(run, state_style(app.state)),
        Span::styled("   run ", theme::muted()),
        Span::styled(truncate(&app.run_status, 48), theme::warning()),
        Span::styled("   ", theme::muted()),
        Span::styled(app.token_overview.as_str(), theme::muted()),
    ]);

    let header = Paragraph::new(vec![title, pulse])
        .block(Block::default().borders(Borders::BOTTOM).border_style(theme::panel(false)))
        .style(theme::app_bg());
    f.render_widget(header, area);
}

fn draw_chat(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .title(Span::styled(" Conversation ", theme::title()))
        .borders(Borders::ALL)
        .border_style(theme::panel(false))
        .style(theme::app_bg());

    let inner_height = area.height.saturating_sub(2) as usize;
    let mut lines = Vec::new();
    for message in &app.chat {
        lines.extend(message_to_lines(message));
        lines.push(Line::raw(""));
    }

    let start = lines.len().saturating_sub(inner_height.max(1));
    let visible = lines.into_iter().skip(start).collect::<Vec<_>>();
    let chat = Paragraph::new(visible)
        .block(block)
        .wrap(Wrap { trim: false });
    f.render_widget(chat, area);
}

fn message_to_lines(message: &ChatMessage) -> Vec<Line<'static>> {
    let (label, style) = match message.role {
        ChatRole::User => ("You", Style::default().fg(theme::USER).bg(theme::BG)),
        ChatRole::Assistant => (
            "Agent",
            Style::default().fg(theme::ASSISTANT).bg(theme::BG),
        ),
        ChatRole::System => ("System", Style::default().fg(theme::MUTED).bg(theme::BG)),
    };

    let mut out = Vec::new();
    let mut content_lines = message.content.lines();
    if let Some(first) = content_lines.next() {
        out.push(Line::from(vec![
            Span::styled(format!("{label}: "), style.add_modifier(Modifier::BOLD)),
            Span::styled(first.to_string(), Style::default().fg(theme::TEXT).bg(theme::BG)),
        ]));
    } else {
        out.push(Line::from(Span::styled(
            format!("{label}:"),
            style.add_modifier(Modifier::BOLD),
        )));
    }

    for line in content_lines {
        out.push(Line::from(vec![
            Span::raw("       "),
            Span::styled(line.to_string(), Style::default().fg(theme::TEXT).bg(theme::BG)),
        ]));
    }
    out
}

fn draw_side_panel(f: &mut Frame, app: &App, area: Rect) {
    match app.side_panel {
        SidePanel::RunLedger => draw_ledger(f, app, area),
        SidePanel::ContextStack => draw_text_panel(
            f,
            area,
            " Context Stack ",
            app.side_panel == SidePanel::ContextStack,
            app.context_lines.iter().cloned().collect(),
        ),
        SidePanel::Skills => draw_text_panel(
            f,
            area,
            " Skills ",
            app.side_panel == SidePanel::Skills,
            app.skill_lines.iter().cloned().collect(),
        ),
        SidePanel::WorkspacePulse => draw_text_panel(
            f,
            area,
            " Workspace Pulse ",
            app.side_panel == SidePanel::WorkspacePulse,
            app.pulse_lines.iter().cloned().collect(),
        ),
    }
}

fn draw_ledger(f: &mut Frame, app: &App, area: Rect) {
    let items: Vec<ListItem> = app
        .ledger
        .iter()
        .rev()
        .take(area.height.saturating_sub(2) as usize)
        .rev()
        .map(ledger_item)
        .collect();

    let list = List::new(items).block(
        Block::default()
            .title(Span::styled(" Run Ledger ", theme::title()))
            .borders(Borders::ALL)
            .border_style(theme::panel(app.side_panel == SidePanel::RunLedger))
            .style(theme::app_bg()),
    );
    f.render_widget(list, area);
}

fn ledger_item(entry: &LedgerEntry) -> ListItem<'static> {
    let icon = match entry.kind {
        LedgerKind::Llm => "llm",
        LedgerKind::ToolCall => "call",
        LedgerKind::ToolResult => "ok",
        LedgerKind::Checkpoint => "ckpt",
        LedgerKind::Command => "cmd",
        LedgerKind::Error => "err",
        LedgerKind::Done => "done",
    };
    let style = match entry.kind {
        LedgerKind::Error => theme::error(),
        LedgerKind::Done | LedgerKind::ToolResult => theme::success(),
        LedgerKind::ToolCall => Style::default().fg(theme::TOOL).bg(theme::PANEL),
        LedgerKind::Checkpoint | LedgerKind::Command => theme::warning(),
        LedgerKind::Llm => theme::muted(),
    };
    ListItem::new(vec![
        Line::from(vec![
            Span::styled(format!("{} ", entry.timestamp), theme::muted()),
            Span::styled(format!("[{}] ", icon), style.add_modifier(Modifier::BOLD)),
            Span::styled(entry.title.clone(), theme::strong()),
        ]),
        Line::from(Span::styled(
            format!("  {}", truncate(&entry.detail, 96)),
            theme::muted(),
        )),
    ])
}

fn draw_text_panel(
    f: &mut Frame,
    area: Rect,
    title: &'static str,
    active: bool,
    lines: Vec<String>,
) {
    let height = area.height.saturating_sub(2) as usize;
    let start = lines.len().saturating_sub(height.max(1));
    let visible = lines
        .into_iter()
        .skip(start)
        .map(|line| Line::from(Span::styled(line, theme::muted())))
        .collect::<Vec<_>>();
    let panel = Paragraph::new(visible)
        .block(
            Block::default()
                .title(Span::styled(title, theme::title()))
                .borders(Borders::ALL)
                .border_style(theme::panel(active))
                .style(theme::app_bg()),
        )
        .wrap(Wrap { trim: false });
    f.render_widget(panel, area);
}

fn draw_input(f: &mut Frame, app: &App, area: Rect) {
    let title = match app.state {
        InteractionState::Idle => " Input ",
        InteractionState::Composing => " Composing ",
        InteractionState::Running => " Queue While Running ",
        InteractionState::CommandPalette => " Command ",
        InteractionState::ConfirmingTool => " Tool Confirmation ",
        InteractionState::InspectingPanel => " Input ",
    };
    let border = app.state != InteractionState::ConfirmingTool;
    let input = Paragraph::new(app.input.as_str())
        .style(Style::default().fg(theme::TEXT).bg(theme::PANEL))
        .block(
            Block::default()
                .title(Span::styled(title, theme::title()))
                .borders(Borders::ALL)
                .border_style(theme::panel(border))
                .style(Style::default().bg(theme::PANEL)),
        )
        .wrap(Wrap { trim: false });
    f.render_widget(input, area);

    if app.state != InteractionState::ConfirmingTool {
        let (line, col) = cursor_line_col(&app.input);
        let max_x = area.width.saturating_sub(2);
        let max_y = area.height.saturating_sub(2);
        f.set_cursor_position((
            area.x + 1 + (col as u16).min(max_x),
            area.y + 1 + (line as u16).min(max_y),
        ));
    }
}

fn cursor_line_col(input: &str) -> (usize, usize) {
    let line = input.lines().count().saturating_sub(1);
    let col = input.lines().last().unwrap_or("").chars().count();
    (line, col)
}

fn draw_status_bar(f: &mut Frame, app: &App, area: Rect) {
    let hints = format!(
        " {} | panel: {} | pending: {} ",
        app.status_msg,
        side_panel_label(app.side_panel),
        app.pending_queue.len()
    );
    let status = Paragraph::new(Span::styled(hints, theme::status_bg()));
    f.render_widget(status, area);
}

fn draw_command_palette(f: &mut Frame, app: &App, base: Rect) {
    let matches = app.command_matches();
    let height = (matches.len() as u16 + 2).clamp(3, 10);
    let width = base.width.min(72);
    let area = Rect {
        x: base.x + base.width.saturating_sub(width) / 2,
        y: base.y + base.height.saturating_sub(height),
        width,
        height,
    };
    f.render_widget(Clear, area);

    let items = if matches.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "No matching command",
            theme::muted(),
        )))]
    } else {
        matches
            .iter()
            .enumerate()
            .map(|(idx, spec)| {
                let selected = idx == app.selected_command.min(matches.len() - 1);
                let style = if selected { theme::strong() } else { theme::muted() };
                let prefix = if selected { "> " } else { "  " };
                ListItem::new(Line::from(vec![
                    Span::styled(prefix, style),
                    Span::styled(format!("/{}", spec.name), style),
                    Span::styled("  ", theme::muted()),
                    Span::styled(spec.description, theme::muted()),
                ]))
            })
            .collect()
    };

    let list = List::new(items).block(
        Block::default()
            .title(Span::styled(" Command Palette ", theme::title()))
            .borders(Borders::ALL)
            .border_style(theme::panel(true))
            .style(Style::default().bg(theme::PANEL)),
    );
    f.render_widget(list, area);
}

fn draw_confirmation(f: &mut Frame, app: &App, base: Rect) {
    let Some(request) = app.confirm_request.as_ref() else {
        return;
    };

    let area = centered_rect(72, if app.show_full_confirm_args { 70 } else { 42 }, base);
    f.render_widget(Clear, area);

    let detail = if app.show_full_confirm_args {
        serde_json::to_string_pretty(&request.arguments)
            .unwrap_or_else(|_| request.arguments.to_string())
    } else {
        summarize_json(&request.arguments, 420)
    };
    let risk = risk_label(&request.tool_name, &request.arguments);
    let lines = vec![
        Line::from(vec![
            Span::styled("Tool ", theme::muted()),
            Span::styled(request.tool_name.as_str(), theme::strong()),
            Span::styled(format!("  #{}", request.id), theme::muted()),
        ]),
        Line::raw(""),
        Line::from(vec![
            Span::styled("Risk: ", theme::muted()),
            Span::styled(risk, theme::warning()),
        ]),
        Line::raw(""),
        Line::from(Span::styled(detail, theme::muted())),
        Line::raw(""),
        Line::from(vec![
            Span::styled("Y", theme::success().add_modifier(Modifier::BOLD)),
            Span::styled(" allow   ", theme::muted()),
            Span::styled("N", theme::error().add_modifier(Modifier::BOLD)),
            Span::styled(" deny   ", theme::muted()),
            Span::styled("A", theme::warning().add_modifier(Modifier::BOLD)),
            Span::styled(" always   ", theme::muted()),
            Span::styled("V", theme::strong()),
            Span::styled(" expand", theme::muted()),
        ]),
    ];

    let modal = Paragraph::new(lines)
        .alignment(Alignment::Left)
        .block(
            Block::default()
                .title(Span::styled(" Confirm Tool ", theme::title()))
                .borders(Borders::ALL)
                .border_style(theme::panel(true))
                .style(Style::default().bg(theme::PANEL)),
        )
        .wrap(Wrap { trim: false });
    f.render_widget(modal, area);
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
        .inner(Margin {
            vertical: 1,
            horizontal: 1,
        })
}

fn state_style(state: InteractionState) -> Style {
    match state {
        InteractionState::Running => theme::warning(),
        InteractionState::ConfirmingTool => theme::error(),
        InteractionState::CommandPalette => theme::success(),
        _ => theme::muted(),
    }
}

fn side_panel_label(panel: SidePanel) -> &'static str {
    match panel {
        SidePanel::RunLedger => "run ledger",
        SidePanel::ContextStack => "context stack",
        SidePanel::Skills => "skills",
        SidePanel::WorkspacePulse => "workspace pulse",
    }
}

fn risk_label(tool_name: &str, args: &serde_json::Value) -> &'static str {
    match tool_name {
        "terminal" => {
            let cmd = args.get("command").and_then(|v| v.as_str()).unwrap_or("");
            if cmd.contains("rm ") || cmd.contains("delete") {
                "destructive command"
            } else if cmd.contains("curl") || cmd.contains("wget") {
                "network command"
            } else if cmd.contains("sudo") {
                "privileged command"
            } else {
                "command execution"
            }
        }
        "write_file" => "file write",
        "patch_file" => "file patch",
        "code_execution" => "code execution",
        t if t.starts_with("mcp__") => "external MCP tool",
        _ => "tool requires confirmation",
    }
}
