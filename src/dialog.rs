//! Dialog: konfirmasi, picker host SSH, dan layar bantuan.

use crate::form::FormScreen;
use crate::tunnel::{parse_ssh_config, SshHost, TunnelConfig};
use crate::ui::{centered_rect, rect_contains, theme};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::{Alignment, Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{
        Block, Borders, Clear, List, ListItem, ListState, Paragraph, Scrollbar, ScrollbarOrientation,
        ScrollbarState, Wrap,
    },
    Frame,
};

// ── konfirmasi ──────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConfirmOutcome {
    Yes,
    No,
}

/// Aksi yang sedang menunggu konfirmasi.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConfirmKind {
    Delete,
    Quit,
}

#[derive(Clone)]
pub struct ConfirmScreen {
    message: String,
    kind: ConfirmKind,
    /// Tombol yang sedang disorot. Default-nya "No" supaya aksi destruktif
    /// tidak terpakai hanya karena Enter ditekan tanpa sengaja.
    yes_selected: bool,
    yes_rect: Rect,
    no_rect: Rect,
}

impl ConfirmScreen {
    pub fn new(message: &str) -> Self {
        Self::with_kind(message, ConfirmKind::Delete)
    }

    pub fn new_quit(message: &str) -> Self {
        Self::with_kind(message, ConfirmKind::Quit)
    }

    fn with_kind(message: &str, kind: ConfirmKind) -> Self {
        ConfirmScreen {
            message: message.to_string(),
            kind,
            yes_selected: false,
            yes_rect: Rect::new(0, 0, 0, 0),
            no_rect: Rect::new(0, 0, 0, 0),
        }
    }

    pub fn kind(&self) -> ConfirmKind {
        self.kind
    }

    /// Dipakai tes untuk memverifikasi isi pesan dialog.
    #[cfg(test)]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Mengembalikan `None` bila tombol tidak mengubah apa pun.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<ConfirmOutcome> {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => Some(ConfirmOutcome::Yes),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => Some(ConfirmOutcome::No),
            KeyCode::Left
            | KeyCode::Right
            | KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Char('h')
            | KeyCode::Char('l') => {
                self.yes_selected = !self.yes_selected;
                None
            }
            KeyCode::Enter => Some(if self.yes_selected {
                ConfirmOutcome::Yes
            } else {
                ConfirmOutcome::No
            }),
            _ => None,
        }
    }

    pub fn click(&self, x: u16, y: u16) -> Option<ConfirmOutcome> {
        if rect_contains(self.yes_rect, x, y) {
            Some(ConfirmOutcome::Yes)
        } else if rect_contains(self.no_rect, x, y) {
            Some(ConfirmOutcome::No)
        } else {
            None
        }
    }

    pub fn render(&mut self, area: Rect, f: &mut Frame) {
        let width = 52.min(area.width);
        let height = 5.min(area.height);
        let popup = centered_rect(area, width, height);
        f.render_widget(Clear, popup);

        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(theme::warn())
            .title(" Konfirmasi ")
            .title_alignment(Alignment::Center);
        let inner = block.inner(popup);
        let rows = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(inner);

        f.render_widget(
            Paragraph::new(self.message.clone())
                .wrap(Wrap { trim: true })
                .alignment(Alignment::Center),
            rows[0],
        );

        let yes = " Yes (y) ";
        let no = " No (n) ";
        let gap = 3u16;
        let total = yes.len() as u16 + no.len() as u16 + gap;
        let x0 = rows[1].x + rows[1].width.saturating_sub(total) / 2;

        self.yes_rect = Rect::new(x0, rows[1].y, yes.len() as u16, 1);
        self.no_rect = Rect::new(x0 + yes.len() as u16 + gap, rows[1].y, no.len() as u16, 1);

        f.render_widget(
            Paragraph::new(Span::styled(
                yes,
                theme::button(theme::ButtonKind::Danger, self.yes_selected),
            )),
            self.yes_rect,
        );
        f.render_widget(
            Paragraph::new(Span::styled(
                no,
                theme::button(theme::ButtonKind::Neutral, !self.yes_selected),
            )),
            self.no_rect,
        );

        f.render_widget(block, popup);
    }
}

// ── picker host SSH ─────────────────────────────────────────────────

#[derive(Clone)]
pub struct PickerScreen {
    items: Vec<(String, SshHost)>,
    state: ListState,
    inner: Rect,
    viewport: u16,
}

impl PickerScreen {
    pub fn from_ssh_config() -> Self {
        let items: Vec<(String, SshHost)> = parse_ssh_config()
            .into_iter()
            .map(|h| {
                let desc = match (&h.hostname, &h.user) {
                    (Some(hostname), Some(user)) => {
                        format!("{}  →  {}@{}:{}", h.name, user, hostname, h.port)
                    }
                    (Some(hostname), None) => format!("{}  →  {}:{}", h.name, hostname, h.port),
                    (None, _) => h.name.clone(),
                };
                (desc, h)
            })
            .collect();

        let mut state = ListState::default();
        if !items.is_empty() {
            state.select(Some(0));
        }

        PickerScreen {
            items,
            state,
            inner: Rect::new(0, 0, 0, 0),
            viewport: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    fn selected_host(&self) -> Option<&SshHost> {
        self.state
            .selected()
            .and_then(|i| self.items.get(i))
            .map(|(_, h)| h)
    }

    /// Form yang sudah terisi dari host terpilih.
    pub fn selected_form(&self) -> Option<FormScreen> {
        self.selected_host().map(|host| {
            FormScreen::new_with_config(
                " Import Tunnel ",
                &TunnelConfig {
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
                },
            )
        })
    }

    pub fn move_selection(&mut self, down: bool) {
        if self.items.is_empty() {
            return;
        }
        let cur = self.state.selected().unwrap_or(0);
        let next = if down {
            (cur + 1).min(self.items.len() - 1)
        } else {
            cur.saturating_sub(1)
        };
        self.state.select(Some(next));
    }

    pub fn move_page(&mut self, down: bool) {
        let step = self.viewport.max(1) as usize;
        let cur = self.state.selected().unwrap_or(0);
        let next = if down {
            (cur + step).min(self.items.len().saturating_sub(1))
        } else {
            cur.saturating_sub(step)
        };
        self.state.select(Some(next));
    }

    pub fn select_edge(&mut self, last: bool) {
        if self.items.is_empty() {
            return;
        }
        self.state
            .select(Some(if last { self.items.len() - 1 } else { 0 }));
    }

    /// Enter memilih host terpilih.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<FormScreen> {
        match key.code {
            KeyCode::Enter => self.selected_form(),
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_selection(true);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_selection(false);
                None
            }
            KeyCode::PageDown => {
                self.move_page(true);
                None
            }
            KeyCode::PageUp => {
                self.move_page(false);
                None
            }
            KeyCode::Char('g') | KeyCode::Home => {
                self.select_edge(false);
                None
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.select_edge(true);
                None
            }
            _ => None,
        }
    }

    pub fn click(&mut self, x: u16, y: u16) -> Option<FormScreen> {
        if !rect_contains(self.inner, x, y) {
            return None;
        }
        let row = (y - self.inner.y) as usize + self.state.offset();
        if row >= self.items.len() {
            return None;
        }
        self.state.select(Some(row));
        self.selected_form()
    }

    pub fn render(&mut self, area: Rect, f: &mut Frame) {
        let width = 66.min(area.width);
        let height = (self.items.len() as u16 + 4).min(area.height);
        let popup = centered_rect(area, width, height);
        f.render_widget(Clear, popup);

        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(theme::border(true))
            .title(format!(
                " Import dari ~/.ssh/config · {} host ",
                self.items.len()
            ))
            .title_alignment(Alignment::Center);
        let inner = block.inner(popup);
        let rows = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(inner);
        let list_area = rows[0];
        self.inner = list_area;
        self.viewport = list_area.height;

        let items: Vec<ListItem> = self
            .items
            .iter()
            .map(|(desc, _)| ListItem::new(Line::from(Span::styled(format!(" {desc}"), theme::value()))))
            .collect();

        let list = List::new(items)
            .highlight_style(theme::selected())
            .highlight_symbol("▸ ");

        f.render_stateful_widget(list, list_area, &mut self.state);

        if self.items.len() > list_area.height as usize {
            let mut sb_state = ScrollbarState::new(self.items.len())
                .position(self.state.offset())
                .viewport_content_length(list_area.height as usize);
            f.render_stateful_widget(
                Scrollbar::new(ScrollbarOrientation::VerticalRight)
                    .begin_symbol(None)
                    .end_symbol(None)
                    .style(theme::dim()),
                list_area,
                &mut sb_state,
            );
        }

        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                " j/k pilih · Enter impor · Esc batal ",
                theme::dim(),
            )))
            .alignment(Alignment::Center),
            rows[1],
        );

        f.render_widget(block, popup);
    }
}

// ── bantuan ─────────────────────────────────────────────────────────

const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Navigasi",
        &[
            ("j / k · ↓ / ↑", "pindah baris"),
            ("Tab · ← / →", "pindah pane grup ↔ list"),
            ("g / G", "awal / akhir daftar"),
            ("PgUp / PgDn", "gulir satu halaman"),
            ("Esc", "bersihkan filter / tutup dialog"),
        ],
    ),
    (
        "Aksi",
        &[
            ("s", "start tunnel / grup terpilih"),
            ("x", "stop tunnel / grup terpilih"),
            ("r", "restart tunnel / grup terpilih"),
            ("Space / Enter", "toggle start ↔ stop"),
            ("S", "start semua tunnel yang enabled"),
            ("X", "stop semua tunnel"),
            ("h", "health check sekarang"),
        ],
    ),
    (
        "Kelola",
        &[
            ("a", "tambah tunnel"),
            ("i", "import dari ~/.ssh/config"),
            ("e", "edit tunnel terpilih"),
            ("d", "hapus tunnel terpilih"),
        ],
    ),
    (
        "Tampilan",
        &[
            ("/ atau f", "filter — ketik untuk menyaring"),
            ("l", "panel bawah: detail ↔ log"),
            ("?", "buka bantuan ini"),
            ("q / Ctrl+C", "keluar — konfirmasi bila ada tunnel berjalan"),
        ],
    ),
    (
        "Mouse",
        &[
            ("Klik baris", "pilih grup / tunnel"),
            ("Klik simbol status", "toggle start ↔ stop"),
            ("Klik hint bawah", "jalankan aksi terkait"),
            ("Scroll", "gulir pane di bawah kursor"),
        ],
    ),
    (
        "Form",
        &[
            ("Tab / ↑ ↓", "pindah field"),
            ("Space / ← →", "ubah pilihan / checkbox"),
            ("Ctrl+U", "kosongkan field"),
            ("Enter / Ctrl+S", "simpan"),
            ("Esc", "batal"),
        ],
    ),
];

#[derive(Clone, Default)]
pub struct HelpScreen {
    scroll: u16,
    total: u16,
    viewport: u16,
}

impl HelpScreen {
    pub fn new() -> Self {
        HelpScreen::default()
    }

    pub fn scroll_by(&mut self, delta: i32) {
        let max = self.total.saturating_sub(self.viewport) as i32;
        let next = (self.scroll as i32 + delta).clamp(0, max.max(0));
        self.scroll = next as u16;
    }

    pub fn scroll_to(&mut self, last: bool) {
        self.scroll = if last {
            self.total.saturating_sub(self.viewport)
        } else {
            0
        };
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        let page = self.viewport.max(1) as i32;
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.scroll_by(1),
            KeyCode::Char('k') | KeyCode::Up => self.scroll_by(-1),
            KeyCode::PageDown => self.scroll_by(page),
            KeyCode::PageUp => self.scroll_by(-page),
            KeyCode::Char('g') | KeyCode::Home => self.scroll_to(false),
            KeyCode::Char('G') | KeyCode::End => self.scroll_to(true),
            _ => {}
        }
    }

    pub fn render(&mut self, area: Rect, f: &mut Frame) {
        let mut lines: Vec<Line<'static>> = Vec::new();
        for (section, entries) in HELP {
            if !lines.is_empty() {
                lines.push(Line::from(""));
            }
            lines.push(Line::from(Span::styled(
                format!(" {section}"),
                theme::section(),
            )));
            for (key, desc) in entries.iter() {
                lines.push(Line::from(vec![
                    Span::styled(format!("   {key:<16}"), theme::accent_bold()),
                    Span::styled(desc.to_string(), theme::value()),
                ]));
            }
        }
        self.total = lines.len() as u16;

        let width = 72.min(area.width);
        let height = (self.total + 3).min(area.height);
        let popup = centered_rect(area, width, height);
        f.render_widget(Clear, popup);

        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(theme::border(true))
            .title(" Bantuan ")
            .title_alignment(Alignment::Center);
        let inner = block.inner(popup);
        let rows = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(inner);
        let body = rows[0];
        self.viewport = body.height;
        self.scroll = self.scroll.min(self.total.saturating_sub(self.viewport));

        f.render_widget(Paragraph::new(lines).scroll((self.scroll, 0)), body);

        if self.total > self.viewport {
            let mut sb_state = ScrollbarState::new(self.total as usize)
                .position(self.scroll as usize)
                .viewport_content_length(self.viewport as usize);
            f.render_stateful_widget(
                Scrollbar::new(ScrollbarOrientation::VerticalRight)
                    .begin_symbol(None)
                    .end_symbol(None)
                    .style(theme::dim()),
                body,
                &mut sb_state,
            );
        }

        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                " j/k gulir · Esc atau ? untuk menutup ",
                theme::dim(),
            )))
            .alignment(Alignment::Center),
            rows[1],
        );

        f.render_widget(block, popup);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    #[test]
    fn confirm_defaults_to_no_and_toggles() {
        let mut c = ConfirmScreen::new("Hapus?");
        assert_eq!(
            c.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            Some(ConfirmOutcome::No)
        );
        c.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(
            c.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            Some(ConfirmOutcome::Yes)
        );
        assert_eq!(
            c.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE)),
            Some(ConfirmOutcome::No)
        );
    }

    #[test]
    fn help_scroll_is_clamped() {
        let mut h = HelpScreen::new();
        h.total = 10;
        h.viewport = 4;
        h.scroll_by(-5);
        assert_eq!(h.scroll, 0);
        h.scroll_by(100);
        assert_eq!(h.scroll, 6);
        h.scroll_to(false);
        assert_eq!(h.scroll, 0);
    }

    #[test]
    fn picker_selection_never_goes_out_of_bounds() {
        let mut p = PickerScreen {
            items: vec![
                (
                    "a".into(),
                    SshHost {
                        name: "a".into(),
                        hostname: None,
                        port: 22,
                        user: None,
                        identity_file: None,
                    },
                ),
                (
                    "b".into(),
                    SshHost {
                        name: "b".into(),
                        hostname: None,
                        port: 22,
                        user: None,
                        identity_file: None,
                    },
                ),
            ],
            state: ListState::default(),
            inner: Rect::new(0, 0, 0, 0),
            viewport: 5,
        };
        p.state.select(Some(0));
        p.move_selection(false);
        assert_eq!(p.state.selected(), Some(0));
        p.move_selection(true);
        p.move_selection(true);
        assert_eq!(p.state.selected(), Some(1));
    }
}
