use crate::tunnel::{self, TunnelConfig, TunnelManager, TunnelStatus};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState},
    Frame,
};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// ── actions ─────────────────────────────────────────────────────────

pub enum Action {
    Start(usize),
    Stop(usize),
    Restart(usize),
    AddTunnel(TunnelConfig),
    EditTunnel(usize, TunnelConfig),
    DeleteTunnel(usize),
    StartAll,
    StopAll,
    StartGroup(String),
    StopGroup(String),
    HealthCheck,
    Quit,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum ActionButton {
    Start,
    Stop,
    Restart,
    Edit,
    Delete,
    Add,
    Import,
    StartAll,
    StopAll,
    Health,
    Help,
    Quit,
}

#[derive(Clone, PartialEq, Debug)]
enum RowKind {
    Header(String),
    Tunnel(usize),
}

#[derive(Clone, PartialEq, Debug)]
enum PendingKey {
    Idle,
    AwaitingGroupDigit,
    AwaitingGroupToggle(usize),
}

// ── input field ─────────────────────────────────────────────────────

#[derive(Clone)]
struct InputField {
    label: String,
    buffer: String,
    cursor: usize,
}

impl InputField {
    fn new(label: &str, value: &str) -> Self {
        InputField {
            label: label.to_string(),
            buffer: value.to_string(),
            cursor: value.len(),
        }
    }

    fn handle_key(&mut self, c: char) {
        self.buffer.insert(self.cursor, c);
        self.cursor += 1;
    }

    fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.buffer.remove(self.cursor);
        }
    }

    fn delete(&mut self) {
        if self.cursor < self.buffer.len() {
            self.buffer.remove(self.cursor);
        }
    }

    fn cursor_left(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
        }
    }

    fn cursor_right(&mut self) {
        if self.cursor < self.buffer.len() {
            self.cursor += 1;
        }
    }

    fn home(&mut self) {
        self.cursor = 0;
    }

    fn end(&mut self) {
        self.cursor = self.buffer.len();
    }

    fn render(&self, width: u16, active: bool) -> Line<'static> {
        let style = if active {
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::REVERSED)
        } else {
            Style::default().fg(Color::White)
        };

        let label = format!("{:>14}: ", self.label);
        let visible_width = width.saturating_sub(label.len() as u16 + 2);
        if visible_width == 0 {
            return Line::from(vec![
                Span::styled(label, style),
                Span::styled("…", Style::default().fg(Color::DarkGray)),
            ]);
        }

        let start = if self.cursor as u16 >= visible_width {
            self.cursor.saturating_sub(visible_width as usize - 1)
        } else {
            0
        };
        let end = (start + visible_width as usize).min(self.buffer.len());
        let display = &self.buffer[start..end];
        let rel_cursor = self.cursor.saturating_sub(start);

        let mut spans: Vec<Span> = vec![Span::styled(label, style)];

        if display.is_empty() {
            spans.push(Span::styled(" ", style));
        } else {
            for (i, ch) in display.chars().enumerate() {
                let cs = if active && i == rel_cursor {
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    style
                };
                spans.push(Span::styled(ch.to_string(), cs));
            }
        }

        // If cursor is at end of buffer beyond visible range
        if active && self.cursor >= start + visible_width as usize {
            spans.push(Span::styled(
                " ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ));
        }

        Line::from(spans)
    }
}

// ── form screen ──────────────────────────────────────────────────────

#[derive(PartialEq, Clone)]
enum FieldType {
    Text,
    Select { options: Vec<String>, index: usize },
}

#[derive(Clone)]
struct FormField {
    label: String,
    input: InputField,
    field_type: FieldType,
}

#[derive(Clone)]
struct FormScreen {
    title: String,
    fields: Vec<FormField>,
    active: usize,
    field_rects: Vec<Rect>,
    save_rect: Rect,
    cancel_rect: Rect,
}

impl FormScreen {
    fn new_add() -> Self {
        Self::from_config(
            "Add Tunnel",
            &TunnelConfig {
                name: String::new(),
                group: None,
                tunnel_type: "local".into(),
                local_port: 0,
                ssh_host: String::new(),
                ssh_port: 22,
                ssh_user: String::new(),
                ssh_key: String::new(),
                remote_host: "localhost".into(),
                remote_port: 0,
                enabled: true,
            },
        )
    }

    fn new_edit(config: &TunnelConfig) -> Self {
        Self::from_config("Edit Tunnel", config)
    }

    fn from_config(title: &str, c: &TunnelConfig) -> Self {
        let build_select = |opts: Vec<String>, current: &str| {
            (opts.clone(), {
                let idx = opts.iter().position(|o| o == current).unwrap_or(0);
                (idx, InputField::new("", &opts[idx]))
            })
        };

        let (type_opts, (type_idx, type_input)) = build_select(
            vec!["local".into(), "remote".into(), "dynamic".into()],
            &c.tunnel_type,
        );

        let (en_opts, (en_idx, en_input)) = build_select(
            vec!["true".into(), "false".into()],
            if c.enabled { "true" } else { "false" },
        );

        let mut fields = Vec::new();

        fields.push(FormField {
            label: "Name".into(),
            input: InputField::new("Name", &c.name),
            field_type: FieldType::Text,
        });

        fields.push(FormField {
            label: "Group".into(),
            input: InputField::new("Group", c.group.as_deref().unwrap_or("")),
            field_type: FieldType::Text,
        });

        fields.push(FormField {
            label: "Type".into(),
            input: type_input,
            field_type: FieldType::Select {
                options: type_opts,
                index: type_idx,
            },
        });

        fields.push(FormField {
            label: "Local Port".into(),
            input: InputField::new(
                "Local Port",
                &if c.local_port > 0 {
                    c.local_port.to_string()
                } else {
                    String::new()
                },
            ),
            field_type: FieldType::Text,
        });

        fields.push(FormField {
            label: "SSH Host".into(),
            input: InputField::new("SSH Host", &c.ssh_host),
            field_type: FieldType::Text,
        });

        fields.push(FormField {
            label: "SSH Port".into(),
            input: InputField::new("SSH Port", &c.ssh_port.to_string()),
            field_type: FieldType::Text,
        });

        fields.push(FormField {
            label: "SSH User".into(),
            input: InputField::new("SSH User", &c.ssh_user),
            field_type: FieldType::Text,
        });

        fields.push(FormField {
            label: "SSH Key".into(),
            input: InputField::new("SSH Key", &c.ssh_key),
            field_type: FieldType::Text,
        });

        fields.push(FormField {
            label: "Remote Host".into(),
            input: InputField::new("Remote Host", &c.remote_host),
            field_type: FieldType::Text,
        });

        fields.push(FormField {
            label: "Remote Port".into(),
            input: InputField::new(
                "Remote Port",
                &if c.remote_port > 0 {
                    c.remote_port.to_string()
                } else {
                    String::new()
                },
            ),
            field_type: FieldType::Text,
        });

        fields.push(FormField {
            label: "Auto-start".into(),
            input: en_input,
            field_type: FieldType::Select {
                options: en_opts,
                index: en_idx,
            },
        });

        FormScreen {
            title: title.to_string(),
            fields,
            active: 0,
            field_rects: Vec::new(),
            save_rect: Rect::new(0, 0, 0, 0),
            cancel_rect: Rect::new(0, 0, 0, 0),
        }
    }

    fn handle_key(&mut self, c: char) {
        let field = &mut self.fields[self.active];
        field.input.handle_key(c);
        if let FieldType::Select { options, index } = &mut field.field_type {
            *index = options
                .iter()
                .position(|o| o == &field.input.buffer)
                .unwrap_or(*index);
        }
    }

    fn cycle_select(&mut self, forward: bool) {
        let field = &mut self.fields[self.active];
        if let FieldType::Select { options, index } = &mut field.field_type {
            if forward {
                *index = (*index + 1) % options.len();
            } else {
                *index = (*index + options.len() - 1) % options.len();
            }
            field.input.buffer = options[*index].clone();
            field.input.cursor = field.input.buffer.len();
        }
    }

    fn next_field(&mut self) {
        self.active = (self.active + 1) % self.fields.len();
    }

    fn prev_field(&mut self) {
        self.active = (self.active + self.fields.len() - 1) % self.fields.len();
    }

    fn to_config(&self) -> Result<TunnelConfig, String> {
        let get = |label: &str| -> String {
            self.fields
                .iter()
                .find(|f| f.label == label)
                .map(|f| f.input.buffer.clone())
                .unwrap_or_default()
        };
        let parse_port = |label: &str, default: u16| -> Result<u16, String> {
            let s = get(label);
            if s.is_empty() {
                return Ok(default);
            }
            s.parse::<u16>()
                .map_err(|_| format!("{label}: must be 1–65535"))
        };

        let name = get("Name");
        if name.is_empty() {
            return Err("Name is required".into());
        }
        let local_port = parse_port("Local Port", 0)?;
        let ssh_port = parse_port("SSH Port", 22)?;
        let remote_port = parse_port("Remote Port", 0)?;

        let group_str = get("Group");
        let group = if group_str.is_empty() {
            None
        } else {
            Some(group_str)
        };

        Ok(TunnelConfig {
            name,
            group,
            tunnel_type: get("Type"),
            local_port,
            ssh_host: get("SSH Host"),
            ssh_port,
            ssh_user: get("SSH User"),
            ssh_key: get("SSH Key"),
            remote_host: get("Remote Host"),
            remote_port,
            enabled: get("Auto-start") == "true",
        })
    }

    fn render(&mut self, area: Rect, f: &mut Frame) {
        let width = area.width.saturating_sub(4);
        let content_height = self.fields.len() as u16 + 2;
        let popup_height = content_height + 3;
        let popup_width = width.min(56);

        let popup_area = centered_rect(area, popup_width, popup_height);
        f.render_widget(Clear, popup_area);

        let block = Block::default()
            .borders(Borders::ALL)
            .title(self.title.clone())
            .title_alignment(Alignment::Center)
            .style(Style::default().fg(Color::Cyan));
        let inner = block.inner(popup_area);

        self.field_rects = (0..self.fields.len())
            .map(|i| Rect::new(inner.x, inner.y.saturating_add(i as u16), inner.width, 1))
            .collect();

        let rows: Vec<Line> = self
            .fields
            .iter()
            .enumerate()
            .map(|(i, field)| field.input.render(inner.width, i == self.active))
            .collect();

        f.render_widget(Paragraph::new(ratatui::text::Text::from(rows)), inner);

        let button_y = inner.y.saturating_add(self.fields.len() as u16);
        let save = Span::styled(
            " [ Save ] ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Green)
                .add_modifier(Modifier::BOLD),
        );
        let cancel = Span::styled(
            " [ Cancel ] ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Red)
                .add_modifier(Modifier::BOLD),
        );
        let button_width = 24;
        let button_x = inner
            .x
            .saturating_add(inner.width.saturating_sub(button_width) / 2);
        self.save_rect = Rect::new(button_x, button_y, 10, 1);
        self.cancel_rect = Rect::new(button_x.saturating_add(12), button_y, 12, 1);
        f.render_widget(
            Paragraph::new(Line::from(vec![save, Span::raw("  "), cancel]))
                .alignment(Alignment::Center),
            Rect::new(inner.x, button_y, inner.width, 1),
        );

        f.render_widget(block, popup_area);

        let help = Span::styled(
            "Tab/Up/Dn: next  |  Space: toggle  |  Enter: save  |  Esc: cancel",
            Style::default().fg(Color::DarkGray),
        );
        f.render_widget(
            Paragraph::new(Line::from(help)).alignment(Alignment::Center),
            Rect::new(
                popup_area.x + 1,
                popup_area.y + popup_height - 1,
                popup_area.width.saturating_sub(2),
                1,
            ),
        );
    }
}

// ── picker (host selector) ──────────────────────────────────────────

#[derive(Clone)]
struct PickerScreen {
    items: Vec<(String, crate::tunnel::SshHost)>,
    selected: usize,
    inner: Rect,
}

impl PickerScreen {
    fn from_ssh_config() -> Self {
        let hosts = crate::tunnel::parse_ssh_config();
        let items: Vec<_> = hosts
            .into_iter()
            .map(|h| {
                let desc = if let Some(ref hostname) = h.hostname {
                    if let Some(ref user) = h.user {
                        format!("{}  →  {}@{}:{}", h.name, user, hostname, h.port)
                    } else {
                        format!("{}  →  {}:{}", h.name, hostname, h.port)
                    }
                } else {
                    h.name.clone()
                };
                (desc, h)
            })
            .collect();
        PickerScreen {
            items,
            selected: 0,
            inner: Rect::new(0, 0, 0, 0),
        }
    }

    fn selected_host(&self) -> Option<&crate::tunnel::SshHost> {
        self.items.get(self.selected).map(|(_, h)| h)
    }

    fn selected_form(&self) -> Option<FormScreen> {
        self.selected_host().map(|host| {
            FormScreen::new_edit(&TunnelConfig {
                name: host.name.clone(),
                group: None,
                tunnel_type: "local".into(),
                local_port: 0,
                ssh_host: host.hostname.clone().unwrap_or_default(),
                ssh_port: host.port,
                ssh_user: host.user.clone().unwrap_or_default(),
                ssh_key: host.identity_file.clone().unwrap_or_default(),
                remote_host: "localhost".into(),
                remote_port: 0,
                enabled: true,
            })
        })
    }

    fn up(&mut self) {
        if !self.items.is_empty() {
            self.selected = (self.selected + self.items.len() - 1) % self.items.len();
        }
    }

    fn down(&mut self) {
        if !self.items.is_empty() {
            self.selected = (self.selected + 1) % self.items.len();
        }
    }

    fn render(&mut self, area: Rect, f: &mut Frame) {
        let h = (self.items.len() as u16).min(area.height.saturating_sub(4)) + 4;
        let popup = centered_rect(area, 60.min(area.width), h);
        f.render_widget(Clear, popup);

        let block = Block::default()
            .borders(Borders::ALL)
            .title(" Import from SSH config ")
            .title_alignment(Alignment::Center)
            .style(Style::default().fg(Color::Cyan));
        let inner = block.inner(popup);
        self.inner = inner;

        let lines: Vec<Line> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, (desc, _))| {
                let style = if i == self.selected {
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Cyan)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::White)
                };
                Line::from(Span::styled(format!(" {} ", desc), style))
            })
            .collect();

        if lines.is_empty() {
            f.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    " No hosts found in ~/.ssh/config ",
                    Style::default().fg(Color::DarkGray),
                ))),
                inner,
            );
        } else {
            f.render_widget(Paragraph::new(ratatui::text::Text::from(lines)), inner);
        }
        f.render_widget(block, popup);

        let help = Span::styled(
            " j/k: navigate  |  Click/Enter: select  |  Esc: cancel ",
            Style::default().fg(Color::DarkGray),
        );
        f.render_widget(
            Paragraph::new(Line::from(help)).alignment(Alignment::Center),
            Rect::new(
                popup.x + 1,
                popup.y + popup.height - 1,
                popup.width.saturating_sub(2),
                1,
            ),
        );
    }
}

// ── confirm screen ──────────────────────────────────────────────────

pub struct ConfirmScreen {
    message: String,
    yes_rect: Rect,
    no_rect: Rect,
}

impl ConfirmScreen {
    pub fn new(message: &str) -> Self {
        ConfirmScreen {
            message: message.to_string(),
            yes_rect: Rect::new(0, 0, 0, 0),
            no_rect: Rect::new(0, 0, 0, 0),
        }
    }

    fn render(&mut self, area: Rect, f: &mut Frame) {
        let popup_area = centered_rect(area, 42, 6);
        f.render_widget(Clear, popup_area);

        let block = Block::default()
            .borders(Borders::ALL)
            .style(Style::default().fg(Color::Yellow));
        let inner = block.inner(popup_area);

        let msg = Paragraph::new(self.message.clone())
            .alignment(Alignment::Center)
            .style(Style::default().fg(Color::White));
        f.render_widget(msg, Rect::new(inner.x, inner.y, inner.width, 2));

        let start_x = inner.x.saturating_add(inner.width.saturating_sub(15) / 2);
        self.yes_rect = Rect::new(start_x, inner.y + 2, 7, 1);
        self.no_rect = Rect::new(start_x.saturating_add(9), inner.y + 2, 6, 1);

        let help = Paragraph::new(Line::from(vec![
            Span::styled(
                " [Y]es ",
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            ),
            Span::raw("  "),
            Span::styled(
                " [N]o ",
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
        ]))
        .alignment(Alignment::Center);
        f.render_widget(help, Rect::new(inner.x, inner.y + 2, inner.width, 1));

        f.render_widget(block, popup_area);
    }
}

// ── help screen ─────────────────────────────────────────────────────

struct HelpScreen;

impl HelpScreen {
    fn render(&self, area: Rect, f: &mut Frame) {
        let lines = vec![
            ("j / ↓", "Move down"),
            ("k / ↑", "Move up"),
            ("1", "Start selected (tunnel or whole group)"),
            ("0", "Stop selected (tunnel or whole group)"),
            ("r", "Restart selected (tunnel or whole group)"),
            ("Enter", "On group header: expand / collapse"),
            ("a", "Add tunnel (blank form)"),
            ("i", "Import from ~/.ssh/config"),
            ("e", "Edit selected tunnel"),
            ("d", "Delete selected tunnel"),
            ("h", "Health check all running"),
            ("Ctrl+A", "Start all enabled"),
            ("Ctrl+X", "Stop all"),
            ("Ctrl+0", "Stop all"),
            ("Ctrl+G", "Group chord: Alt+<1..9> then 1/0"),
            ("?", "This help"),
            ("Esc", "Cancel / go back"),
            ("q", "Quit"),
            ("Mouse", "Click row/status/marker/footer"),
            ("Mouse", "Wheel scroll; click popup buttons"),
        ];

        let h = lines.len() as u16 + 4;
        let w: u16 = 54;
        let popup = centered_rect(area, w, h);
        f.render_widget(Clear, popup);

        let block = Block::default()
            .borders(Borders::ALL)
            .title(" Help ")
            .title_alignment(Alignment::Center)
            .style(Style::default().fg(Color::Cyan));
        let inner = block.inner(popup);

        let text: Vec<Line> = lines
            .iter()
            .map(|(key, desc)| {
                Line::from(vec![
                    Span::styled(
                        format!(" {:>7} ", key),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(desc.to_string(), Style::default().fg(Color::White)),
                ])
            })
            .collect();

        f.render_widget(Paragraph::new(ratatui::text::Text::from(text)), inner);
        f.render_widget(block, popup);

        let dismiss = Span::styled(
            " Press any key or click to close ",
            Style::default().fg(Color::DarkGray),
        );
        f.render_widget(
            Paragraph::new(Line::from(dismiss)).alignment(Alignment::Center),
            Rect::new(
                popup.x + 1,
                popup.y + popup.height - 1,
                popup.width.saturating_sub(2),
                1,
            ),
        );
    }
}

// ── app ─────────────────────────────────────────────────────────────

enum AppMode {
    Normal,
    Form(FormScreen),
    Confirm(ConfirmScreen),
    Picker(PickerScreen),
    Help,
}

pub struct App {
    pub manager: Arc<Mutex<TunnelManager>>,
    table_state: TableState,
    mode: AppMode,
    notification: Option<(String, Instant)>,
    pending_actions: Vec<Action>,
    editing_index: Option<usize>,
    collapsed_groups: HashSet<String>,
    row_kinds: Vec<RowKind>,
    pending_key: PendingKey,
    table_inner: Rect,
    action_buttons: Vec<(Rect, ActionButton)>,
}

impl App {
    pub fn new(manager: Arc<Mutex<TunnelManager>>) -> Self {
        let mut table_state = TableState::default();
        table_state.select(Some(0));

        App {
            manager,
            table_state,
            mode: AppMode::Normal,
            notification: None,
            pending_actions: Vec::new(),
            editing_index: None,
            collapsed_groups: HashSet::new(),
            row_kinds: Vec::new(),
            pending_key: PendingKey::Idle,
            table_inner: Rect::new(0, 0, 0, 0),
            action_buttons: Vec::new(),
        }
    }

    pub fn selected(&self) -> Option<usize> {
        match self.selected_kind() {
            Some(RowKind::Tunnel(i)) => Some(i),
            _ => None,
        }
    }

    fn selected_kind(&self) -> Option<RowKind> {
        let i = self.table_state.selected()?;
        self.row_kinds.get(i).cloned()
    }

    fn row_count(&self) -> usize {
        self.row_kinds.len()
    }

    fn toggle_group(&mut self, group: &str) {
        // Default = expanded; track only collapsed ones.
        if !self.collapsed_groups.remove(group) {
            self.collapsed_groups.insert(group.to_string());
        }
        let keep = self.selected_kind();
        self.rebuild_row_kinds();
        self.reselect(keep);
    }

    // ── group-by-number chord (Ctrl+g, Alt+<n>, 1/0) ────────────────────

    fn alt_digit(key: &crossterm::event::KeyEvent) -> Option<usize> {
        use crossterm::event::{KeyCode, KeyModifiers};
        if !key.modifiers.contains(KeyModifiers::ALT) {
            return None;
        }
        if let KeyCode::Char(c) = key.code {
            c.to_digit(10).map(|d| d as usize)
        } else {
            None
        }
    }

    fn group_name_by_index(&self, idx_1based: usize) -> Option<String> {
        self.manager
            .lock()
            .ok()
            .and_then(|m| m.groups().get(idx_1based - 1).cloned())
    }

    fn handle_group_digit(&mut self, digit: usize) {
        if digit == 0 {
            self.notify("Group: number must be 1-9");
            return;
        }
        match self.group_name_by_index(digit) {
            Some(name) => {
                self.notify(&format!("Group {digit}: {name} (1=start, 0=stop)"));
                self.pending_key = PendingKey::AwaitingGroupToggle(digit);
            }
            None => {
                self.notify(&format!("No group {digit}"));
            }
        }
    }

    fn dispatch_group_toggle(&mut self, digit: usize, enable: bool) {
        match self.group_name_by_index(digit) {
            Some(name) => {
                let action = if enable {
                    Action::StartGroup(name.clone())
                } else {
                    Action::StopGroup(name.clone())
                };
                self.pending_actions.push(action);
                self.notify(&format!(
                    "{} group: {name}",
                    if enable { "Started" } else { "Stopped" }
                ));
            }
            None => {
                self.notify(&format!("No group {digit}"));
            }
        }
    }

    fn notify(&mut self, msg: &str) {
        self.notification = Some((msg.to_string(), Instant::now()));
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        let mut actions = Vec::new();
        std::mem::swap(&mut actions, &mut self.pending_actions);
        actions
    }

    pub fn clamp_selection(&mut self) {
        self.rebuild_row_kinds();
        let n = self.row_count();
        if n == 0 {
            self.table_state.select(None);
        } else if let Some(sel) = self.table_state.selected() {
            if sel >= n {
                self.table_state.select(Some(n - 1));
            }
        }
    }

    fn rebuild_row_kinds(&mut self) {
        let groups = self.manager.lock().map(|m| m.groups()).unwrap_or_default();
        let mut kinds = Vec::new();
        for g in &groups {
            kinds.push(RowKind::Header(g.clone()));
            if !self.collapsed_groups.contains(g) {
                let tunnels = self
                    .manager
                    .lock()
                    .map(|m| m.tunnels_in_group(g))
                    .unwrap_or_default();
                for i in tunnels {
                    kinds.push(RowKind::Tunnel(i));
                }
            }
        }
        self.row_kinds = kinds;
    }

    fn reselect(&mut self, target: Option<RowKind>) {
        let new_idx = match target {
            Some(kind) => self.row_kinds.iter().position(|k| k == &kind),
            None => None,
        };
        if let Some(i) = new_idx {
            self.table_state.select(Some(i));
        } else if !self.row_kinds.is_empty() {
            let cur = self.table_state.selected().unwrap_or(0);
            self.table_state
                .select(Some(cur.min(self.row_kinds.len() - 1)));
        }
    }

    fn clear_notification(&mut self) {
        if let Some((_, ts)) = &self.notification {
            if ts.elapsed() > Duration::from_secs(5) {
                self.notification = None;
            }
        }
    }

    // ── shared actions ──────────────────────────────────────────────

    fn request_start(&mut self) {
        match self.selected_kind() {
            Some(RowKind::Header(g)) => {
                self.pending_actions.push(Action::StartGroup(g.clone()));
                self.notify(&format!("Starting group: {g}"));
            }
            Some(RowKind::Tunnel(i)) => {
                self.pending_actions.push(Action::Start(i));
                self.notify("Starting tunnel...");
            }
            None => {}
        }
    }

    fn request_stop(&mut self) {
        match self.selected_kind() {
            Some(RowKind::Header(g)) => {
                self.pending_actions.push(Action::StopGroup(g.clone()));
                self.notify(&format!("Stopping group: {g}"));
            }
            Some(RowKind::Tunnel(i)) => {
                self.pending_actions.push(Action::Stop(i));
                self.notify("Stopping tunnel...");
            }
            None => {}
        }
    }

    fn request_restart(&mut self) {
        match self.selected_kind() {
            Some(RowKind::Header(g)) => {
                self.pending_actions.push(Action::StopGroup(g.clone()));
                self.pending_actions.push(Action::StartGroup(g.clone()));
                self.notify(&format!("Restarting group: {g}"));
            }
            Some(RowKind::Tunnel(i)) => {
                self.pending_actions.push(Action::Restart(i));
                self.notify("Restarting tunnel...");
            }
            None => {}
        }
    }

    fn request_start_all(&mut self) {
        self.pending_actions.push(Action::StartAll);
        self.notify("Starting all enabled tunnels...");
    }

    fn request_stop_all(&mut self) {
        self.pending_actions.push(Action::StopAll);
        self.notify("Stopping all tunnels...");
    }

    fn request_health_check(&mut self) {
        self.pending_actions.push(Action::HealthCheck);
        self.notify("Running health check...");
    }

    fn request_quit(&mut self) {
        self.pending_actions.push(Action::Quit);
    }

    fn open_add_form(&mut self) -> AppMode {
        self.editing_index = None;
        AppMode::Form(FormScreen::new_add())
    }

    fn open_import(&mut self) -> AppMode {
        let picker = PickerScreen::from_ssh_config();
        if picker.items.is_empty() {
            self.notify("No hosts in ~/.ssh/config");
            AppMode::Normal
        } else {
            AppMode::Picker(picker)
        }
    }

    fn open_edit(&mut self) -> AppMode {
        if let Some(i) = self.selected() {
            if let Ok(mgr) = self.manager.lock() {
                if let Some(t) = mgr.tunnels.get(i) {
                    self.editing_index = Some(i);
                    return AppMode::Form(FormScreen::new_edit(&t.config));
                }
            }
        }
        AppMode::Normal
    }

    fn open_delete_confirm(&mut self) -> AppMode {
        if let Some(i) = self.selected() {
            if let Ok(mgr) = self.manager.lock() {
                if let Some(t) = mgr.tunnels.get(i) {
                    return AppMode::Confirm(ConfirmScreen::new(&format!(
                        "Delete tunnel '{}'?",
                        t.config.name
                    )));
                }
            }
        }
        AppMode::Normal
    }

    fn commit_form(&mut self, form: &FormScreen) -> Result<(), String> {
        let config = form.to_config()?;
        if let Some(i) = self.editing_index.take() {
            self.pending_actions.push(Action::EditTunnel(i, config));
        } else {
            self.pending_actions.push(Action::AddTunnel(config));
        }
        Ok(())
    }

    // ── mouse handling ──────────────────────────────────────────────

    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        let old_mode = std::mem::replace(&mut self.mode, AppMode::Normal);
        let new_mode = match old_mode {
            AppMode::Form(form) => self.handle_mouse_form(mouse, form),
            AppMode::Confirm(confirm) => self.handle_mouse_confirm(mouse, confirm),
            AppMode::Picker(picker) => self.handle_mouse_picker(mouse, picker),
            AppMode::Help => self.handle_mouse_help(mouse),
            AppMode::Normal => self.handle_mouse_normal(mouse),
        };
        self.mode = new_mode;
    }

    fn handle_mouse_normal(&mut self, mouse: MouseEvent) -> AppMode {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let hit = self
                    .action_buttons
                    .iter()
                    .find(|(rect, _)| rect_contains(*rect, mouse.column, mouse.row))
                    .map(|(_, button)| *button);
                if let Some(button) = hit {
                    return self.activate_action_button(button);
                }

                let Some(idx) = visible_row_index(
                    self.table_inner,
                    mouse.column,
                    mouse.row,
                    self.table_state.offset(),
                    self.row_kinds.len(),
                ) else {
                    return AppMode::Normal;
                };

                self.table_state.select(Some(idx));
                if mouse.column == self.table_inner.x {
                    match self.row_kinds[idx].clone() {
                        RowKind::Header(g) => self.toggle_group(&g),
                        RowKind::Tunnel(i) => self.toggle_tunnel(i),
                    }
                }
                AppMode::Normal
            }
            MouseEventKind::ScrollUp => {
                self.move_selection(false);
                AppMode::Normal
            }
            MouseEventKind::ScrollDown => {
                self.move_selection(true);
                AppMode::Normal
            }
            _ => AppMode::Normal,
        }
    }

    fn activate_action_button(&mut self, button: ActionButton) -> AppMode {
        match button {
            ActionButton::Start => {
                self.request_start();
                AppMode::Normal
            }
            ActionButton::Stop => {
                self.request_stop();
                AppMode::Normal
            }
            ActionButton::Restart => {
                self.request_restart();
                AppMode::Normal
            }
            ActionButton::Edit => self.open_edit(),
            ActionButton::Delete => self.open_delete_confirm(),
            ActionButton::Add => self.open_add_form(),
            ActionButton::Import => self.open_import(),
            ActionButton::StartAll => {
                self.request_start_all();
                AppMode::Normal
            }
            ActionButton::StopAll => {
                self.request_stop_all();
                AppMode::Normal
            }
            ActionButton::Health => {
                self.request_health_check();
                AppMode::Normal
            }
            ActionButton::Help => AppMode::Help,
            ActionButton::Quit => {
                self.request_quit();
                AppMode::Normal
            }
        }
    }

    fn handle_mouse_form(&mut self, mouse: MouseEvent, mut form: FormScreen) -> AppMode {
        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
            if rect_contains(form.save_rect, mouse.column, mouse.row) {
                return match self.commit_form(&form) {
                    Ok(()) => AppMode::Normal,
                    Err(msg) => {
                        self.notify(&msg);
                        AppMode::Form(form)
                    }
                };
            }
            if rect_contains(form.cancel_rect, mouse.column, mouse.row) {
                self.editing_index = None;
                return AppMode::Normal;
            }
            if let Some(i) = form
                .field_rects
                .iter()
                .position(|rect| rect_contains(*rect, mouse.column, mouse.row))
            {
                if form.active == i && matches!(form.fields[i].field_type, FieldType::Select { .. })
                {
                    form.cycle_select(true);
                } else {
                    form.active = i;
                }
            }
        }
        AppMode::Form(form)
    }

    fn handle_mouse_confirm(&mut self, mouse: MouseEvent, confirm: ConfirmScreen) -> AppMode {
        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
            if rect_contains(confirm.yes_rect, mouse.column, mouse.row) {
                if let Some(i) = self.selected() {
                    self.pending_actions.push(Action::DeleteTunnel(i));
                }
                return AppMode::Normal;
            }
            if rect_contains(confirm.no_rect, mouse.column, mouse.row) {
                return AppMode::Normal;
            }
        }
        AppMode::Confirm(confirm)
    }

    fn handle_mouse_picker(&mut self, mouse: MouseEvent, mut picker: PickerScreen) -> AppMode {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left)
                if rect_contains(picker.inner, mouse.column, mouse.row) =>
            {
                let row = mouse.row.saturating_sub(picker.inner.y) as usize;
                if row < picker.items.len() {
                    picker.selected = row;
                    if let Some(form) = picker.selected_form() {
                        return AppMode::Form(form);
                    }
                }
            }
            MouseEventKind::ScrollUp => picker.up(),
            MouseEventKind::ScrollDown => picker.down(),
            _ => {}
        }
        AppMode::Picker(picker)
    }

    fn handle_mouse_help(&mut self, mouse: MouseEvent) -> AppMode {
        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
            AppMode::Normal
        } else {
            AppMode::Help
        }
    }

    fn toggle_tunnel(&mut self, i: usize) {
        let running = self
            .manager
            .lock()
            .ok()
            .and_then(|mgr| mgr.snapshot(i))
            .map(|(status, _, _)| {
                matches!(
                    status,
                    TunnelStatus::Running | TunnelStatus::Reconnecting { .. }
                )
            })
            .unwrap_or(false);
        if running {
            self.pending_actions.push(Action::Stop(i));
            self.notify("Stopping tunnel...");
        } else {
            self.pending_actions.push(Action::Start(i));
            self.notify("Starting tunnel...");
        }
    }

    fn move_selection(&mut self, down: bool) {
        let n = self.row_count();
        if n == 0 {
            return;
        }
        let i = self.table_state.selected().unwrap_or(0);
        let next = if down {
            if i + 1 < n {
                i + 1
            } else {
                0
            }
        } else if i > 0 {
            i - 1
        } else {
            n - 1
        };
        self.table_state.select(Some(next));
    }

    // ── key handling ────────────────────────────────────────────────

    pub fn handle_key(&mut self, key: crossterm::event::KeyEvent) {
        // Esc always cancels modals
        if key.code == crossterm::event::KeyCode::Esc
            && matches!(
                &self.mode,
                AppMode::Form(_) | AppMode::Confirm(_) | AppMode::Picker(_) | AppMode::Help
            )
        {
            self.mode = AppMode::Normal;
            self.editing_index = None;
            return;
        }

        let old_mode = std::mem::replace(&mut self.mode, AppMode::Normal);
        let new_mode = match old_mode {
            AppMode::Form(mut form) => self.handle_form(key, &mut form),
            AppMode::Confirm(confirm) => self.handle_confirm(key, confirm),
            AppMode::Picker(mut picker) => self.handle_picker(key, &mut picker),
            AppMode::Help => AppMode::Normal,
            AppMode::Normal => self.handle_normal(key),
        };
        self.mode = new_mode;
    }

    fn handle_normal(&mut self, key: crossterm::event::KeyEvent) -> AppMode {
        // Drain a pending key sequence first (Ctrl+g → Alt+N → 1/0).
        match std::mem::replace(&mut self.pending_key, PendingKey::Idle) {
            PendingKey::AwaitingGroupDigit => {
                if let Some(digit) = Self::alt_digit(&key) {
                    self.handle_group_digit(digit);
                    return AppMode::Normal;
                }
                // unmatched → fall through and treat as fresh key
            }
            PendingKey::AwaitingGroupToggle(digit) => {
                match key.code {
                    crossterm::event::KeyCode::Char('1') => {
                        self.dispatch_group_toggle(digit, true);
                        return AppMode::Normal;
                    }
                    crossterm::event::KeyCode::Char('0') => {
                        self.dispatch_group_toggle(digit, false);
                        return AppMode::Normal;
                    }
                    _ => {
                        // unmatched → fall through
                    }
                }
            }
            PendingKey::Idle => {}
        }

        self.handle_normal_key(key)
    }

    fn handle_normal_key(&mut self, key: crossterm::event::KeyEvent) -> AppMode {
        use crossterm::event::{KeyCode, KeyModifiers};

        match key.code {
            KeyCode::Char('q') => {
                self.request_quit();
                AppMode::Normal
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_selection(true);
                AppMode::Normal
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_selection(false);
                AppMode::Normal
            }
            KeyCode::Char('1') => {
                self.request_start();
                AppMode::Normal
            }
            KeyCode::Char('0') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.request_stop_all();
                AppMode::Normal
            }
            KeyCode::Char('0') => {
                self.request_stop();
                AppMode::Normal
            }
            KeyCode::Char('r') => {
                self.request_restart();
                AppMode::Normal
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(RowKind::Header(g)) = self.selected_kind() {
                    self.toggle_group(&g);
                }
                AppMode::Normal
            }
            KeyCode::Char('?') => AppMode::Help,
            KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.pending_key = PendingKey::AwaitingGroupDigit;
                self.notify("Group: Alt+<1..9> to pick");
                AppMode::Normal
            }
            KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.request_start_all();
                AppMode::Normal
            }
            KeyCode::Char('a') => self.open_add_form(),
            KeyCode::Char('i') => self.open_import(),
            KeyCode::Char('e') => self.open_edit(),
            KeyCode::Char('d') => self.open_delete_confirm(),
            KeyCode::Char('h') => {
                self.request_health_check();
                AppMode::Normal
            }
            KeyCode::Char('x') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.request_stop_all();
                AppMode::Normal
            }
            _ => AppMode::Normal,
        }
    }

    fn handle_form(&mut self, key: crossterm::event::KeyEvent, form: &mut FormScreen) -> AppMode {
        use crossterm::event::KeyCode;

        match key.code {
            KeyCode::Enter => match self.commit_form(form) {
                Ok(()) => AppMode::Normal,
                Err(msg) => {
                    self.notify(&msg);
                    AppMode::Form(form.clone())
                }
            },
            KeyCode::Tab | KeyCode::Down => {
                form.next_field();
                AppMode::Form(form.clone())
            }
            KeyCode::BackTab | KeyCode::Up => {
                form.prev_field();
                AppMode::Form(form.clone())
            }
            KeyCode::Char(' ') => {
                form.cycle_select(true);
                AppMode::Form(form.clone())
            }
            KeyCode::Backspace => {
                form.fields[form.active].input.backspace();
                AppMode::Form(form.clone())
            }
            KeyCode::Delete => {
                form.fields[form.active].input.delete();
                AppMode::Form(form.clone())
            }
            KeyCode::Left => {
                form.fields[form.active].input.cursor_left();
                AppMode::Form(form.clone())
            }
            KeyCode::Right => {
                form.fields[form.active].input.cursor_right();
                AppMode::Form(form.clone())
            }
            KeyCode::Home => {
                form.fields[form.active].input.home();
                AppMode::Form(form.clone())
            }
            KeyCode::End => {
                form.fields[form.active].input.end();
                AppMode::Form(form.clone())
            }
            KeyCode::Char(c) => {
                form.handle_key(c);
                AppMode::Form(form.clone())
            }
            _ => AppMode::Form(form.clone()),
        }
    }

    fn handle_confirm(
        &mut self,
        key: crossterm::event::KeyEvent,
        _confirm: ConfirmScreen,
    ) -> AppMode {
        use crossterm::event::KeyCode;

        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                if let Some(i) = self.selected() {
                    self.pending_actions.push(Action::DeleteTunnel(i));
                }
                AppMode::Normal
            }
            KeyCode::Char('n') | KeyCode::Char('N') => AppMode::Normal,
            _ => AppMode::Confirm(_confirm),
        }
    }

    fn handle_picker(
        &mut self,
        key: crossterm::event::KeyEvent,
        picker: &mut PickerScreen,
    ) -> AppMode {
        use crossterm::event::KeyCode;

        match key.code {
            KeyCode::Enter => {
                if let Some(form) = picker.selected_form() {
                    return AppMode::Form(form);
                }
                AppMode::Picker(picker.clone())
            }
            KeyCode::Char('j') | KeyCode::Down => {
                picker.down();
                AppMode::Picker(picker.clone())
            }
            KeyCode::Char('k') | KeyCode::Up => {
                picker.up();
                AppMode::Picker(picker.clone())
            }
            _ => AppMode::Picker(picker.clone()),
        }
    }

    // ── rendering ───────────────────────────────────────────────────

    pub fn render(&mut self, f: &mut Frame) {
        self.clear_notification();
        let area = f.area();

        let layout = Layout::default()
            .direction(ratatui::layout::Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Min(3),
                Constraint::Length(1),
                Constraint::Length(2),
            ])
            .split(area);

        self.render_header(f, layout[0]);
        self.render_table(f, layout[1]);
        self.render_status(f, layout[2]);
        self.render_action_bar(f, layout[3]);

        match &mut self.mode {
            AppMode::Form(form) => form.render(area, f),
            AppMode::Confirm(confirm) => confirm.render(area, f),
            AppMode::Picker(picker) => picker.render(area, f),
            AppMode::Help => HelpScreen.render(area, f),
            _ => {}
        }
    }

    fn render_header(&self, f: &mut Frame, area: Rect) {
        let text = Line::from(vec![
            Span::styled(
                " STM15 ",
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "─ SSH Tunnel Manager ",
                Style::default().fg(Color::DarkGray),
            ),
        ]);
        f.render_widget(Paragraph::new(text), area);
    }

    fn render_table(&mut self, f: &mut Frame, area: Rect) {
        self.rebuild_row_kinds();
        self.table_inner = Rect::new(
            area.x.saturating_add(1),
            area.y.saturating_add(1),
            area.width.saturating_sub(2),
            area.height.saturating_sub(2),
        );

        let snapshots: Vec<(TunnelConfig, TunnelStatus, Option<Instant>, String)> = {
            let mgr = self.manager.lock().unwrap();
            (0..mgr.tunnels.len())
                .map(|i| {
                    let config = mgr.tunnels[i].config.clone();
                    let (status, start, err) =
                        mgr.snapshot(i)
                            .unwrap_or((TunnelStatus::Stopped, None, String::new()));
                    (config, status, start, err)
                })
                .collect()
        };

        let group_running = {
            let mgr = self.manager.lock().unwrap();
            mgr.groups()
                .into_iter()
                .map(|g| {
                    let (running, total) =
                        mgr.tunnels_in_group(&g).iter().fold((0, 0), |(r, t), i| {
                            let is_running = matches!(
                                snapshots.get(*i).map(|(_, s, _, _)| s),
                                Some(TunnelStatus::Running)
                            );
                            (r + if is_running { 1 } else { 0 }, t + 1)
                        });
                    (g, running, total)
                })
                .collect::<Vec<_>>()
        };

        let header = Row::new(vec![
            Cell::from(""),
            Cell::from(Span::styled(
                " Name ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                " Type ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                " Local ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                " Remote ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                " SSH Host ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                " Uptime ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Cell::from(Span::styled(
                " Error ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
        ]);

        let widths = [
            Constraint::Length(1),
            Constraint::Percentage(20),
            Constraint::Length(9),
            Constraint::Length(7),
            Constraint::Percentage(18),
            Constraint::Percentage(22),
            Constraint::Length(8),
            Constraint::Percentage(24),
        ];

        let empty_snap: (TunnelConfig, TunnelStatus, Option<Instant>, String) = (
            TunnelConfig {
                name: String::new(),
                group: None,
                tunnel_type: String::new(),
                local_port: 0,
                ssh_host: String::new(),
                ssh_port: 22,
                ssh_user: String::new(),
                ssh_key: String::new(),
                remote_host: String::new(),
                remote_port: 0,
                enabled: false,
            },
            TunnelStatus::Stopped,
            None,
            String::new(),
        );

        let rows: Vec<Row> = self
            .row_kinds
            .iter()
            .map(|kind| match kind {
                RowKind::Header(g) => {
                    let expanded = !self.collapsed_groups.contains(g);
                    let marker = if expanded { "▼" } else { "▶" };
                    let (running, total) = group_running
                        .iter()
                        .find(|(name, _, _)| name == g)
                        .map(|(_, r, t)| (*r, *t))
                        .unwrap_or((0, 0));
                    Row::new(vec![
                        Cell::from(Span::styled(
                            marker,
                            Style::default()
                                .fg(Color::Magenta)
                                .add_modifier(Modifier::BOLD),
                        )),
                        Cell::from(Span::styled(
                            format!(" {g}"),
                            Style::default()
                                .fg(Color::Magenta)
                                .add_modifier(Modifier::BOLD),
                        )),
                        Cell::from(""),
                        Cell::from(""),
                        Cell::from(Span::styled(
                            format!("{running}/{total} running"),
                            Style::default().fg(Color::DarkGray),
                        )),
                        Cell::from(""),
                        Cell::from(""),
                        Cell::from(""),
                    ])
                }
                RowKind::Tunnel(i) => {
                    let (config, status, start, err) = snapshots.get(*i).unwrap_or(&empty_snap);

                    let symbol = status.symbol();
                    let color = match status {
                        TunnelStatus::Running => Color::Green,
                        TunnelStatus::Reconnecting { .. } => Color::Yellow,
                        TunnelStatus::Stopped => Color::DarkGray,
                    };

                    let uptime_str = match start {
                        Some(t) => {
                            let elapsed = t.elapsed().as_secs();
                            if elapsed >= 3600 {
                                format!("{}h{:02}m", elapsed / 3600, (elapsed % 3600) / 60)
                            } else if elapsed >= 60 {
                                format!("{}m{:02}s", elapsed / 60, elapsed % 60)
                            } else {
                                format!("{}s", elapsed)
                            }
                        }
                        None => "-".into(),
                    };

                    let remote = if config.remote_port > 0 {
                        format!("{}:{}", config.remote_host, config.remote_port)
                    } else {
                        "-".into()
                    };

                    let ssh = if config.ssh_user.is_empty() {
                        config.ssh_host.clone()
                    } else {
                        format!("{}@{}", config.ssh_user, config.ssh_host)
                    };

                    let err_display: String = err.chars().take(40).collect();

                    Row::new(vec![
                        Cell::from(Span::styled(symbol, Style::default().fg(color))),
                        Cell::from(format!("  {}", config.name)),
                        Cell::from(Span::styled(
                            config.tunnel_type.clone(),
                            Style::default().fg(Color::Cyan),
                        )),
                        Cell::from(config.local_port.to_string()),
                        Cell::from(remote),
                        Cell::from(ssh),
                        Cell::from(uptime_str),
                        Cell::from(Span::styled(err_display, Style::default().fg(Color::Red))),
                    ])
                }
            })
            .collect();

        let table = Table::new(rows, widths)
            .header(header)
            .block(Block::default().borders(Borders::ALL))
            .highlight_style(
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("");

        f.render_stateful_widget(table, area, &mut self.table_state);
    }

    fn render_action_bar(&mut self, f: &mut Frame, area: Rect) {
        self.action_buttons.clear();
        if area.width == 0 || area.height < 2 {
            return;
        }

        let rows = Layout::default()
            .direction(ratatui::layout::Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Length(1)])
            .split(area);
        let right = area.x.saturating_add(area.width);

        let mut spans: Vec<Span> = Vec::new();
        let mut x = area.x.saturating_add(1);
        match self.selected_kind() {
            Some(RowKind::Header(_)) => {
                for (label, button) in [
                    ("Start", ActionButton::Start),
                    ("Stop", ActionButton::Stop),
                    ("Restart", ActionButton::Restart),
                ] {
                    push_action_button(
                        &mut spans,
                        &mut self.action_buttons,
                        &mut x,
                        right,
                        rows[0].y,
                        label,
                        button,
                    );
                }
            }
            Some(RowKind::Tunnel(_)) => {
                for (label, button) in [
                    ("Start", ActionButton::Start),
                    ("Stop", ActionButton::Stop),
                    ("Restart", ActionButton::Restart),
                    ("Edit", ActionButton::Edit),
                    ("Delete", ActionButton::Delete),
                ] {
                    push_action_button(
                        &mut spans,
                        &mut self.action_buttons,
                        &mut x,
                        right,
                        rows[0].y,
                        label,
                        button,
                    );
                }
            }
            None => {}
        }
        f.render_widget(Paragraph::new(Line::from(spans)), rows[0]);

        let mut spans: Vec<Span> = Vec::new();
        let mut x = area.x.saturating_add(1);
        for (label, button) in [
            ("Add", ActionButton::Add),
            ("Import", ActionButton::Import),
            ("Start all", ActionButton::StartAll),
            ("Stop all", ActionButton::StopAll),
            ("Health", ActionButton::Health),
            ("Help", ActionButton::Help),
            ("Quit", ActionButton::Quit),
        ] {
            push_action_button(
                &mut spans,
                &mut self.action_buttons,
                &mut x,
                right,
                rows[1].y,
                label,
                button,
            );
        }
        f.render_widget(Paragraph::new(Line::from(spans)), rows[1]);
    }

    fn render_status(&self, f: &mut Frame, area: Rect) {
        let summary = self
            .manager
            .lock()
            .map(|mgr| mgr.status_summary())
            .unwrap_or_else(|_| "…".into());

        let mut spans = vec![Span::styled(
            format!(" {} ", summary),
            Style::default().fg(Color::DarkGray),
        )];

        if let Some((msg, _)) = &self.notification {
            spans.push(Span::styled(
                format!(" | {} ", msg),
                Style::default().fg(Color::Yellow),
            ));
        }

        f.render_widget(Paragraph::new(Line::from(spans)), area);
    }
}

// ── action execution ────────────────────────────────────────────────

pub async fn execute_action(action: Action, manager: Arc<Mutex<TunnelManager>>, app: &mut App) {
    match action {
        Action::Start(i) => {
            let mgr = manager.lock().unwrap();
            let name = mgr
                .tunnels
                .get(i)
                .map(|t| t.config.name.clone())
                .unwrap_or_default();
            mgr.start(i);
            drop(mgr);
            app.notify(&format!("Started: {name}"));
        }
        Action::Stop(i) => {
            let mgr = manager.lock().unwrap();
            let name = mgr
                .tunnels
                .get(i)
                .map(|t| t.config.name.clone())
                .unwrap_or_default();
            mgr.stop(i);
            drop(mgr);
            app.notify(&format!("Stopped: {name}"));
        }
        Action::Restart(i) => {
            let mgr = manager.lock().unwrap();
            let name = mgr
                .tunnels
                .get(i)
                .map(|t| t.config.name.clone())
                .unwrap_or_default();
            mgr.restart(i);
            drop(mgr);
            app.notify(&format!("Restarted: {name}"));
        }
        Action::AddTunnel(config) => {
            let name = config.name.clone();
            let enabled = config.enabled;
            let mut mgr = manager.lock().unwrap();
            mgr.add_tunnel(config);
            let idx = mgr.tunnels.len() - 1;
            let save_result = mgr.save_config();
            if enabled {
                mgr.start(idx);
            }
            drop(mgr);
            match save_result {
                Err(e) => app.notify(&format!("Save failed: {e}")),
                Ok(()) => app.notify(&format!("Added: {name}")),
            }
        }
        Action::EditTunnel(i, config) => {
            let name = config.name.clone();
            let enabled = config.enabled;
            {
                let mgr = manager.lock().unwrap();
                mgr.stop(i);
                drop(mgr);
            }
            {
                let mut mgr = manager.lock().unwrap();
                if let Some(t) = mgr.tunnels.get_mut(i) {
                    t.config = config;
                }
                let save_result = mgr.save_config();
                if enabled {
                    mgr.start(i);
                }
                drop(mgr);
                match save_result {
                    Err(e) => app.notify(&format!("Save failed: {e}")),
                    Ok(()) => app.notify(&format!("Updated: {name}")),
                }
            }
        }
        Action::DeleteTunnel(i) => {
            let mut mgr = manager.lock().unwrap();
            mgr.stop(i);
            let t = mgr.remove_tunnel(i);
            let save_result = mgr.save_config();
            drop(mgr);
            app.clamp_selection();
            match save_result {
                Err(e) => app.notify(&format!("Save failed: {e}")),
                Ok(()) => {
                    if let Some(t) = t {
                        app.notify(&format!("Deleted: {}", t.config.name));
                    }
                }
            }
        }
        Action::StartAll => {
            let mgr = manager.lock().unwrap();
            mgr.start_all_enabled();
            drop(mgr);
            app.notify("Started all enabled tunnels");
        }
        Action::StopAll => {
            let mgr = manager.lock().unwrap();
            mgr.stop_all();
            drop(mgr);
            app.notify("Stopped all tunnels");
        }
        Action::StartGroup(g) => {
            let mgr = manager.lock().unwrap();
            mgr.start_group(&g);
            drop(mgr);
            app.notify(&format!("Started group: {g}"));
        }
        Action::StopGroup(g) => {
            let mgr = manager.lock().unwrap();
            mgr.stop_group(&g);
            drop(mgr);
            app.notify(&format!("Stopped group: {g}"));
        }
        Action::HealthCheck => {
            let results = tunnel::force_health_check(manager.clone()).await;
            let msg: Vec<String> = results
                .iter()
                .map(|(name, ok)| format!("{name}: {}", if *ok { "OK" } else { "FAIL" }))
                .collect();
            if msg.is_empty() {
                app.notify("No running tunnels");
            } else {
                app.notify(&msg.join(" | "));
            }
        }
        Action::Quit => {
            app.notify("Quitting...");
        }
    }
}

// ── helpers ─────────────────────────────────────────────────────────

fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    Rect::new(x, y, width.min(area.width), height.min(area.height))
}

fn rect_contains(rect: Rect, x: u16, y: u16) -> bool {
    x >= rect.x
        && x < rect.x.saturating_add(rect.width)
        && y >= rect.y
        && y < rect.y.saturating_add(rect.height)
}

fn visible_row_index(
    inner: Rect,
    x: u16,
    y: u16,
    offset: usize,
    row_count: usize,
) -> Option<usize> {
    if !rect_contains(inner, x, y) {
        return None;
    }
    let data_top = inner.y.saturating_add(1);
    if y < data_top {
        return None;
    }
    let idx = offset + (y - data_top) as usize;
    (idx < row_count).then_some(idx)
}

fn push_action_button(
    spans: &mut Vec<Span<'static>>,
    rects: &mut Vec<(Rect, ActionButton)>,
    x: &mut u16,
    right: u16,
    row: u16,
    label: &str,
    button: ActionButton,
) {
    let text = format!("[{label}] ");
    let width = text.chars().count() as u16;
    if x.saturating_add(width) > right {
        return;
    }
    spans.push(Span::styled(
        text,
        Style::default()
            .fg(Color::White)
            .bg(Color::DarkGray)
            .add_modifier(Modifier::BOLD),
    ));
    rects.push((Rect::new(*x, row, width, 1), button));
    *x = x.saturating_add(width);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn alt_digit_recognises_alt_number_keys() {
        let key = KeyEvent::new(KeyCode::Char('3'), KeyModifiers::ALT);
        assert_eq!(App::alt_digit(&key), Some(3));
    }

    #[test]
    fn alt_digit_rejects_non_alt_or_non_digit() {
        let plain = KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE);
        assert_eq!(App::alt_digit(&plain), None);
        let alt_letter = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT);
        assert_eq!(App::alt_digit(&alt_letter), None);
        let ctrl_digit = KeyEvent::new(KeyCode::Char('7'), KeyModifiers::CONTROL);
        assert_eq!(App::alt_digit(&ctrl_digit), None);
    }

    #[test]
    fn visible_row_index_skips_header_and_applies_offset() {
        let inner = Rect::new(1, 1, 20, 10);
        assert_eq!(visible_row_index(inner, 5, 1, 0, 5), None);
        assert_eq!(visible_row_index(inner, 5, 2, 0, 5), Some(0));
        assert_eq!(visible_row_index(inner, 5, 4, 2, 5), Some(4));
        assert_eq!(visible_row_index(inner, 5, 6, 2, 5), None);
        assert_eq!(visible_row_index(inner, 0, 2, 0, 5), None);
    }

    #[test]
    fn mouse_click_selects_table_row() {
        let manager = Arc::new(Mutex::new(TunnelManager::new(Some(
            std::path::PathBuf::from("/tmp/stm15-test-no-config"),
        ))));
        let mut app = App::new(manager);
        app.row_kinds = vec![RowKind::Header("default".into()), RowKind::Tunnel(0)];
        app.table_inner = Rect::new(1, 1, 20, 10);
        app.table_state.select(Some(0));

        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 5,
            row: 3,
            modifiers: KeyModifiers::NONE,
        });

        assert_eq!(app.table_state.selected(), Some(1));
    }
}
