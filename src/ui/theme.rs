use ratatui::style::{Color, Modifier, Style};

pub const BG: Color = Color::Rgb(10, 14, 18);
pub const PANEL: Color = Color::Rgb(16, 22, 28);
pub const PANEL_ALT: Color = Color::Rgb(22, 29, 36);
pub const BORDER: Color = Color::Rgb(71, 85, 99);
pub const BORDER_ACTIVE: Color = Color::Rgb(45, 212, 191);
pub const TEXT: Color = Color::Rgb(226, 232, 240);
pub const MUTED: Color = Color::Rgb(148, 163, 184);
pub const DIM: Color = Color::Rgb(100, 116, 139);
pub const ACCENT: Color = Color::Rgb(45, 212, 191);
pub const USER: Color = Color::Rgb(134, 239, 172);
pub const ASSISTANT: Color = Color::Rgb(252, 211, 77);
pub const TOOL: Color = Color::Rgb(147, 197, 253);
pub const ERROR: Color = Color::Rgb(248, 113, 113);
pub const OK: Color = Color::Rgb(74, 222, 128);
pub const WARN: Color = Color::Rgb(251, 191, 36);

pub fn app_bg() -> Style {
    Style::default().fg(TEXT).bg(BG)
}

pub fn panel(active: bool) -> Style {
    let fg = if active { BORDER_ACTIVE } else { BORDER };
    Style::default().fg(fg).bg(PANEL)
}

pub fn title() -> Style {
    Style::default()
        .fg(TEXT)
        .bg(PANEL)
        .add_modifier(Modifier::BOLD)
}

pub fn muted() -> Style {
    Style::default().fg(MUTED).bg(PANEL)
}

pub fn strong() -> Style {
    Style::default()
        .fg(TEXT)
        .bg(PANEL)
        .add_modifier(Modifier::BOLD)
}

pub fn status_bg() -> Style {
    Style::default().fg(TEXT).bg(PANEL_ALT)
}

pub fn success() -> Style {
    Style::default().fg(OK).bg(PANEL)
}

pub fn warning() -> Style {
    Style::default().fg(WARN).bg(PANEL)
}

pub fn error() -> Style {
    Style::default().fg(ERROR).bg(PANEL)
}
