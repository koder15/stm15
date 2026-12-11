//! Palet & style terpusat. Semua widget memakai helper di sini supaya
//! tampilan konsisten dan mudah diganti.

use crate::app::LogLevel;
use crate::tunnel::TunnelStatus;
use ratatui::style::{Color, Modifier, Style};

pub const ACCENT: Color = Color::Cyan;
pub const OK: Color = Color::Green;
pub const WARN: Color = Color::Yellow;
pub const ERR: Color = Color::Red;
pub const MUTED: Color = Color::DarkGray;
pub const TEXT: Color = Color::White;
pub const GROUP: Color = Color::Magenta;

pub fn status_color(status: &TunnelStatus) -> Color {
    match status {
        TunnelStatus::Running => OK,
        TunnelStatus::Reconnecting { .. } => WARN,
        TunnelStatus::Stopped => MUTED,
    }
}

pub fn level_color(level: LogLevel) -> Color {
    match level {
        LogLevel::Info => ACCENT,
        LogLevel::Success => OK,
        LogLevel::Warn => WARN,
        LogLevel::Error => ERR,
    }
}

pub fn level_symbol(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Info => "•",
        LogLevel::Success => "✓",
        LogLevel::Warn => "!",
        LogLevel::Error => "✗",
    }
}

/// Border pane: terang bila pane sedang fokus, redup bila tidak.
pub fn border(focused: bool) -> Style {
    if focused {
        Style::default().fg(ACCENT)
    } else {
        Style::default().fg(MUTED)
    }
}

pub fn title(focused: bool) -> Style {
    if focused {
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(MUTED)
    }
}

/// Baris terpilih pada pane yang sedang fokus.
pub fn selected() -> Style {
    Style::default()
        .fg(Color::Black)
        .bg(ACCENT)
        .add_modifier(Modifier::BOLD)
}

/// Baris terpilih pada pane yang tidak fokus (tetap terlihat, tapi redup).
pub fn selected_idle() -> Style {
    Style::default().fg(TEXT).bg(Color::DarkGray)
}

pub fn key() -> Style {
    Style::default()
        .fg(Color::Black)
        .bg(ACCENT)
        .add_modifier(Modifier::BOLD)
}

pub fn hint() -> Style {
    Style::default().fg(MUTED)
}

pub fn label() -> Style {
    Style::default().fg(MUTED)
}

pub fn value() -> Style {
    Style::default().fg(TEXT)
}

pub fn dim() -> Style {
    Style::default().fg(MUTED)
}

pub fn accent() -> Style {
    Style::default().fg(ACCENT)
}

pub fn accent_bold() -> Style {
    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
}

pub fn error() -> Style {
    Style::default().fg(ERR)
}

pub fn success() -> Style {
    Style::default().fg(OK)
}

pub fn warn() -> Style {
    Style::default().fg(WARN)
}

pub fn header() -> Style {
    Style::default().fg(MUTED).add_modifier(Modifier::BOLD)
}

pub fn section() -> Style {
    Style::default().fg(GROUP).add_modifier(Modifier::BOLD)
}

pub fn cursor() -> Style {
    Style::default()
        .fg(Color::Black)
        .bg(WARN)
        .add_modifier(Modifier::BOLD)
}

pub fn button(kind: ButtonKind, selected: bool) -> Style {
    let base = match kind {
        ButtonKind::Primary => OK,
        ButtonKind::Danger => ERR,
        ButtonKind::Neutral => MUTED,
    };
    if selected {
        Style::default()
            .fg(Color::Black)
            .bg(base)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(base)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Danger,
    Neutral,
}
