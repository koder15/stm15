use crate::dialog::{ConfirmKind, ConfirmOutcome, ConfirmScreen, HelpScreen, PickerScreen};
use crate::form::{FormHit, FormScreen};
use crate::tunnel::{self, TunnelConfig, TunnelManager, TunnelStatus};
use crate::ui::{self, rect_contains};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    layout::Rect,
    widgets::{ListState, TableState},
    Frame,
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LOG_CAPACITY: usize = 200;
const TOAST_TTL: Duration = Duration::from_secs(5);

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

/// Aksi yang bisa dipicu dari keyboard maupun dari klik pada baris hint.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Start,
    Stop,
    Restart,
    Toggle,
    StartAll,
    StopAll,
    Add,
    Import,
    Edit,
    Delete,
    Health,
    ToggleLog,
    Help,
    Quit,
    FocusSidebar,
    FocusList,
    StartFilter,
    ClearFilter,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    Sidebar,
    List,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BottomPane {
    Detail,
    Log,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LogLevel {
    Info,
    Success,
    Warn,
    Error,
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub at: Instant,
    pub level: LogLevel,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub at: Instant,
    pub level: LogLevel,
    pub message: String,
}

#[derive(Clone)]
pub struct TunnelSnapshot {
    pub config: TunnelConfig,
    pub status: TunnelStatus,
    pub started: Option<Instant>,
    pub error: String,
    pub ssh_args: Vec<String>,
}

impl TunnelSnapshot {
    pub fn is_active(&self) -> bool {
        matches!(
            self.status,
            TunnelStatus::Running | TunnelStatus::Reconnecting { .. }
        )
    }

    pub fn group(&self) -> &str {
        TunnelManager::group_of(&self.config)
    }

    pub fn type_tag(&self) -> &'static str {
        match self.config.tunnel_type.as_str() {
            "local" => "L",
            "remote" => "R",
            "dynamic" => "D",
            _ => "?",
        }
    }

    /// Ringkasan forwarding: `L 3307 → localhost:3306`, `D 1080`, dst.
    pub fn forward(&self) -> String {
        let c = &self.config;
        match c.tunnel_type.as_str() {
            "dynamic" => format!("D {}", c.local_port),
            "local" | "remote" => {
                let tag = self.type_tag();
                if c.remote_port > 0 {
                    format!("{tag} {} → {}:{}", c.local_port, c.remote_host, c.remote_port)
                } else {
                    format!("{tag} {} → {}", c.local_port, c.remote_host)
                }
            }
            other => format!("{other} {}", c.local_port),
        }
    }

    pub fn ssh_target(&self) -> String {
        let c = &self.config;
        let mut s = if c.ssh_user.is_empty() {
            c.ssh_host.clone()
        } else {
            format!("{}@{}", c.ssh_user, c.ssh_host)
        };
        if c.ssh_port != 22 {
            s.push_str(&format!(":{}", c.ssh_port));
        }
        s
    }

    pub fn uptime(&self) -> String {
        match self.started {
            Some(t) => format_duration(t.elapsed()),
            None => "—".into(),
        }
    }

    /// Label status ringkas untuk kolom State.
    pub fn state_label(&self) -> String {
        match &self.status {
            TunnelStatus::Running => format!("running {}", self.uptime()),
            TunnelStatus::Reconnecting { failures, backoff } => {
                format!("retry {failures} · {backoff}s")
            }
            TunnelStatus::Stopped => "stopped".into(),
        }
    }

    pub fn ssh_command(&self) -> String {
        format!("ssh {}", self.ssh_args.join(" "))
    }

    /// Cocok dengan kata kunci filter (nama, host, user, grup, tipe, port).
    pub fn matches(&self, needle: &str) -> bool {
        let c = &self.config;
        // Tipe sengaja tidak ikut disaring: kata seperti "local" memuat
        // substring umum ("ca") yang membuat hasil filter mengejutkan.
        let haystacks = [
            c.name.as_str(),
            c.ssh_host.as_str(),
            c.ssh_user.as_str(),
            self.group(),
        ];
        haystacks
            .iter()
            .any(|h| h.to_lowercase().contains(needle))
            || c.local_port.to_string().contains(needle)
    }
}

pub fn format_duration(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 3600 {
        format!("{}h{:02}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m{:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

// ── app ─────────────────────────────────────────────────────────────

pub(crate) enum AppMode {
    Normal,
    Form(FormScreen),
    Confirm(ConfirmScreen),
    Picker(PickerScreen),
    Help(HelpScreen),
}

pub struct App {
    manager: Arc<Mutex<TunnelManager>>,
    pub(crate) mode: AppMode,
    pub(crate) focus: Focus,
    pub(crate) bottom: BottomPane,
    pub(crate) group_state: ListState,
    pub(crate) list_state: TableState,
    pub(crate) filter: String,
    pub(crate) filter_editing: bool,
    pub(crate) log: Vec<LogEntry>,
    pub(crate) toast: Option<Toast>,
    pub(crate) groups: Vec<String>,
    pub(crate) snapshots: Vec<TunnelSnapshot>,
    pub(crate) visible: Vec<usize>,
    pending: Vec<Action>,
    editing_index: Option<usize>,
    // Rect hasil render untuk hit-testing mouse.
    pub(crate) sidebar_rect: Rect,
    pub(crate) list_rect: Rect,
    pub(crate) list_page: usize,
    pub(crate) hint_rects: Vec<(Rect, Command)>,
}

impl App {
    pub fn new(manager: Arc<Mutex<TunnelManager>>) -> Self {
        let mut group_state = ListState::default();
        group_state.select(Some(0));
        let mut list_state = TableState::default();
        list_state.select(Some(0));

        let mut app = App {
            manager,
            mode: AppMode::Normal,
            focus: Focus::List,
            bottom: BottomPane::Detail,
            group_state,
            list_state,
            filter: String::new(),
            filter_editing: false,
            log: Vec::new(),
            toast: None,
            groups: Vec::new(),
            snapshots: Vec::new(),
            visible: Vec::new(),
            pending: Vec::new(),
            editing_index: None,
            sidebar_rect: Rect::new(0, 0, 0, 0),
            list_rect: Rect::new(0, 0, 0, 0),
            list_page: 1,
            hint_rects: Vec::new(),
        };
        app.refresh();
        app
    }

    // ── data ────────────────────────────────────────────────────────

    /// Ambil snapshot terbaru dari manager (satu kali lock) lalu hitung
    /// ulang baris yang terlihat.
    pub fn refresh(&mut self) {
        let prev_tunnel = self.selected_tunnel_index();

        let (groups, snapshots) = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            let groups = mgr.groups();
            let snapshots: Vec<TunnelSnapshot> = mgr
                .tunnels
                .iter()
                .map(|t| {
                    let (status, started, error) = t.snapshot();
                    TunnelSnapshot {
                        config: t.config.clone(),
                        status,
                        started,
                        error,
                        ssh_args: t.ssh_args(),
                    }
                })
                .collect();
            (groups, snapshots)
        };

        self.groups = groups;
        self.snapshots = snapshots;

        // Clamp pilihan grup: indeks 0 = "All", 1..=groups.len() = grup.
        let max = self.groups.len();
        let clamped = match self.group_state.selected() {
            Some(i) if i <= max => i,
            Some(_) => max,
            None => 0,
        };
        self.group_state.select(Some(clamped));

        self.rebuild_visible(prev_tunnel);
    }

    fn rebuild_visible(&mut self, prev_tunnel: Option<usize>) {
        let group = self.selected_group_name().map(|s| s.to_string());
        let needle = self.filter.trim().to_lowercase();

        let mut visible = Vec::new();
        for (i, snap) in self.snapshots.iter().enumerate() {
            if let Some(g) = &group {
                if snap.group() != g.as_str() {
                    continue;
                }
            }
            if !needle.is_empty() && !snap.matches(&needle) {
                continue;
            }
            visible.push(i);
        }
        self.visible = visible;

        let pos = prev_tunnel
            .and_then(|t| self.visible.iter().position(|i| *i == t))
            .or(if self.visible.is_empty() { None } else { Some(0) });
        self.list_state.select(pos);
    }

    /// `None` berarti entri "All" yang terpilih.
    pub fn selected_group_name(&self) -> Option<&str> {
        let i = self.group_state.selected()?;
        if i == 0 {
            None
        } else {
            self.groups.get(i - 1).map(|s| s.as_str())
        }
    }

    pub fn selected_tunnel_index(&self) -> Option<usize> {
        let row = self.list_state.selected()?;
        self.visible.get(row).copied()
    }

    pub fn selected_snapshot(&self) -> Option<&TunnelSnapshot> {
        self.selected_tunnel_index()
            .and_then(|i| self.snapshots.get(i))
    }

    pub fn group_counts(&self, group: Option<&str>) -> (usize, usize) {
        let mut running = 0;
        let mut total = 0;
        for snap in &self.snapshots {
            if group.is_some_and(|g| snap.group() != g) {
                continue;
            }
            total += 1;
            if matches!(snap.status, TunnelStatus::Running) {
                running += 1;
            }
        }
        (running, total)
    }

    // ── notifikasi & log ────────────────────────────────────────────

    pub fn log_only(&mut self, level: LogLevel, msg: &str) {
        self.log.push(LogEntry {
            at: Instant::now(),
            level,
            message: msg.to_string(),
        });
        if self.log.len() > LOG_CAPACITY {
            let excess = self.log.len() - LOG_CAPACITY;
            self.log.drain(..excess);
        }
    }

    pub fn notify(&mut self, level: LogLevel, msg: &str) {
        self.log_only(level, msg);
        self.toast = Some(Toast {
            at: Instant::now(),
            level,
            message: msg.to_string(),
        });
    }

    pub fn expire_toast(&mut self) {
        if self
            .toast
            .as_ref()
            .is_some_and(|t| t.at.elapsed() > TOAST_TTL)
        {
            self.toast = None;
        }
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.pending)
    }

    pub fn clamp_selection(&mut self) {
        self.refresh();
    }

    /// Arahkan pilihan ke tunnel tertentu (dipakai setelah tambah/edit).
    pub fn focus_tunnel(&mut self, idx: usize) {
        self.refresh();
        if !self.visible.contains(&idx) && !self.filter.is_empty() {
            self.filter.clear();
            self.refresh();
        }
        if !self.visible.contains(&idx) {
            if let Some(snap) = self.snapshots.get(idx) {
                let group = snap.group().to_string();
                let pos = self
                    .groups
                    .iter()
                    .position(|g| *g == group)
                    .map(|p| p + 1)
                    .unwrap_or(0);
                self.group_state.select(Some(pos));
                self.refresh();
            }
        }
        if let Some(pos) = self.visible.iter().position(|i| *i == idx) {
            self.list_state.select(Some(pos));
            self.focus = Focus::List;
        }
    }

    // ── navigasi ────────────────────────────────────────────────────

    pub fn set_focus(&mut self, focus: Focus) {
        self.focus = focus;
    }

    pub fn toggle_focus(&mut self) {
        self.focus = match self.focus {
            Focus::Sidebar => Focus::List,
            Focus::List => Focus::Sidebar,
        };
    }

    fn move_in_focus(&mut self, down: bool, amount: usize) {
        match self.focus {
            Focus::Sidebar => {
                let len = self.groups.len() + 1;
                let cur = self.group_state.selected().unwrap_or(0);
                let next = if down {
                    (cur + amount.max(1)).min(len - 1)
                } else {
                    cur.saturating_sub(amount.max(1))
                };
                if next != cur {
                    self.group_state.select(Some(next));
                    self.rebuild_visible(None);
                }
            }
            Focus::List => {
                if self.visible.is_empty() {
                    return;
                }
                let cur = self.list_state.selected().unwrap_or(0);
                let next = if down {
                    (cur + amount.max(1)).min(self.visible.len() - 1)
                } else {
                    cur.saturating_sub(amount.max(1))
                };
                self.list_state.select(Some(next));
            }
        }
    }

    fn select_edge(&mut self, last: bool) {
        match self.focus {
            Focus::Sidebar => {
                let len = self.groups.len() + 1;
                self.group_state.select(Some(if last { len - 1 } else { 0 }));
                self.rebuild_visible(None);
            }
            Focus::List => {
                if self.visible.is_empty() {
                    return;
                }
                self.list_state
                    .select(Some(if last { self.visible.len() - 1 } else { 0 }));
            }
        }
    }

    // ── permintaan aksi ─────────────────────────────────────────────

    fn request_start(&mut self) {
        match self.focus {
            Focus::Sidebar => match self.selected_group_name().map(|s| s.to_string()) {
                Some(g) => {
                    self.pending.push(Action::StartGroup(g.clone()));
                    self.notify(LogLevel::Info, &format!("Start grup: {g}"));
                }
                None => {
                    self.pending.push(Action::StartAll);
                    self.notify(LogLevel::Info, "Start semua tunnel enabled");
                }
            },
            Focus::List => match self.selected_tunnel_index() {
                Some(i) => {
                    self.pending.push(Action::Start(i));
                    self.notify(LogLevel::Info, "Start tunnel...");
                }
                None => self.notify(LogLevel::Warn, "Tidak ada tunnel terpilih"),
            },
        }
    }

    fn request_stop(&mut self) {
        match self.focus {
            Focus::Sidebar => match self.selected_group_name().map(|s| s.to_string()) {
                Some(g) => {
                    self.pending.push(Action::StopGroup(g.clone()));
                    self.notify(LogLevel::Info, &format!("Stop grup: {g}"));
                }
                None => {
                    self.pending.push(Action::StopAll);
                    self.notify(LogLevel::Info, "Stop semua tunnel");
                }
            },
            Focus::List => match self.selected_tunnel_index() {
                Some(i) => {
                    self.pending.push(Action::Stop(i));
                    self.notify(LogLevel::Info, "Stop tunnel...");
                }
                None => self.notify(LogLevel::Warn, "Tidak ada tunnel terpilih"),
            },
        }
    }

    fn request_restart(&mut self) {
        match self.focus {
            Focus::Sidebar => match self.selected_group_name().map(|s| s.to_string()) {
                Some(g) => {
                    self.pending.push(Action::StopGroup(g.clone()));
                    self.pending.push(Action::StartGroup(g.clone()));
                    self.notify(LogLevel::Info, &format!("Restart grup: {g}"));
                }
                None => {
                    self.pending.push(Action::StopAll);
                    self.pending.push(Action::StartAll);
                    self.notify(LogLevel::Info, "Restart semua tunnel");
                }
            },
            Focus::List => match self.selected_tunnel_index() {
                Some(i) => {
                    self.pending.push(Action::Restart(i));
                    self.notify(LogLevel::Info, "Restart tunnel...");
                }
                None => self.notify(LogLevel::Warn, "Tidak ada tunnel terpilih"),
            },
        }
    }

    fn request_toggle(&mut self) {
        match self.focus {
            Focus::List => match self.selected_tunnel_index() {
                Some(i) => self.toggle_tunnel(i),
                None => self.notify(LogLevel::Warn, "Tidak ada tunnel terpilih"),
            },
            Focus::Sidebar => {
                let group = self.selected_group_name().map(|s| s.to_string());
                let (running, total) = self.group_counts(group.as_deref());
                if total == 0 {
                    self.notify(LogLevel::Warn, "Grup kosong");
                } else if running < total {
                    self.request_start();
                } else {
                    self.request_stop();
                }
            }
        }
    }

    fn toggle_tunnel(&mut self, i: usize) {
        let active = self.snapshots.get(i).map(|s| s.is_active()).unwrap_or(false);
        if active {
            self.pending.push(Action::Stop(i));
            self.notify(LogLevel::Info, "Stop tunnel...");
        } else {
            self.pending.push(Action::Start(i));
            self.notify(LogLevel::Info, "Start tunnel...");
        }
    }

    fn request_health_check(&mut self) {
        self.pending.push(Action::HealthCheck);
        self.notify(LogLevel::Info, "Health check...");
    }

    /// Jumlah tunnel yang masih berjalan (Running atau Reconnecting) dan
    /// akan dimatikan oleh `stop_all()` saat aplikasi keluar.
    pub fn active_count(&self) -> usize {
        self.snapshots.iter().filter(|s| s.is_active()).count()
    }

    /// Keluar langsung bila tidak ada tunnel aktif; bila ada, minta konfirmasi
    /// karena keluar akan mematikan semuanya.
    fn request_quit(&mut self) -> AppMode {
        let active = self.active_count();
        if active == 0 {
            self.pending.push(Action::Quit);
            return AppMode::Normal;
        }
        AppMode::Confirm(ConfirmScreen::new_quit(&format!(
            "Keluar? {active} tunnel yang berjalan akan dihentikan."
        )))
    }

    fn open_add_form(&mut self) -> AppMode {
        self.editing_index = None;
        AppMode::Form(FormScreen::new_add())
    }

    fn open_import(&mut self) -> AppMode {
        let picker = PickerScreen::from_ssh_config();
        if picker.is_empty() {
            self.notify(LogLevel::Warn, "Tidak ada host di ~/.ssh/config");
            AppMode::Normal
        } else {
            AppMode::Picker(picker)
        }
    }

    fn open_edit(&mut self) -> AppMode {
        if self.focus != Focus::List {
            self.notify(LogLevel::Warn, "Pilih tunnel di panel list dulu");
            return AppMode::Normal;
        }
        match self.selected_snapshot() {
            Some(snap) => {
                let config = snap.config.clone();
                let idx = self.selected_tunnel_index();
                self.editing_index = idx;
                AppMode::Form(FormScreen::new_edit(&config))
            }
            None => {
                self.notify(LogLevel::Warn, "Tidak ada tunnel terpilih");
                AppMode::Normal
            }
        }
    }

    fn open_delete_confirm(&mut self) -> AppMode {
        if self.focus != Focus::List {
            self.notify(LogLevel::Warn, "Pilih tunnel di panel list dulu");
            return AppMode::Normal;
        }
        match self.selected_snapshot() {
            Some(snap) => AppMode::Confirm(ConfirmScreen::new(&format!(
                "Hapus tunnel '{}'?",
                snap.config.name
            ))),
            None => {
                self.notify(LogLevel::Warn, "Tidak ada tunnel terpilih");
                AppMode::Normal
            }
        }
    }

    fn commit_form(&mut self, mut form: FormScreen) -> AppMode {
        match form.validate() {
            Ok(config) => {
                match self.editing_index.take() {
                    Some(i) => self.pending.push(Action::EditTunnel(i, config)),
                    None => self.pending.push(Action::AddTunnel(config)),
                }
                AppMode::Normal
            }
            Err(msg) => {
                self.notify(LogLevel::Warn, &msg);
                AppMode::Form(form)
            }
        }
    }

    fn delete_selected(&mut self) -> AppMode {
        if let Some(i) = self.selected_tunnel_index() {
            self.pending.push(Action::DeleteTunnel(i));
        }
        AppMode::Normal
    }

    // ── command ─────────────────────────────────────────────────────

    pub fn run_command(&mut self, cmd: Command) -> AppMode {
        match cmd {
            Command::Start => {
                self.request_start();
                AppMode::Normal
            }
            Command::Stop => {
                self.request_stop();
                AppMode::Normal
            }
            Command::Restart => {
                self.request_restart();
                AppMode::Normal
            }
            Command::Toggle => {
                self.request_toggle();
                AppMode::Normal
            }
            Command::StartAll => {
                self.pending.push(Action::StartAll);
                self.notify(LogLevel::Info, "Start semua tunnel enabled");
                AppMode::Normal
            }
            Command::StopAll => {
                self.pending.push(Action::StopAll);
                self.notify(LogLevel::Info, "Stop semua tunnel");
                AppMode::Normal
            }
            Command::Add => self.open_add_form(),
            Command::Import => self.open_import(),
            Command::Edit => self.open_edit(),
            Command::Delete => self.open_delete_confirm(),
            Command::Health => {
                self.request_health_check();
                AppMode::Normal
            }
            Command::ToggleLog => {
                self.bottom = match self.bottom {
                    BottomPane::Detail => BottomPane::Log,
                    BottomPane::Log => BottomPane::Detail,
                };
                AppMode::Normal
            }
            Command::Help => AppMode::Help(HelpScreen::new()),
            Command::Quit => self.request_quit(),
            Command::FocusSidebar => {
                self.set_focus(Focus::Sidebar);
                AppMode::Normal
            }
            Command::FocusList => {
                self.set_focus(Focus::List);
                AppMode::Normal
            }
            Command::StartFilter => {
                self.filter_editing = true;
                self.set_focus(Focus::List);
                AppMode::Normal
            }
            Command::ClearFilter => {
                if self.filter.is_empty() {
                    return AppMode::Normal;
                }
                self.filter.clear();
                self.filter_editing = false;
                let prev = self.selected_tunnel_index();
                self.rebuild_visible(prev);
                self.notify(LogLevel::Info, "Filter dibersihkan");
                AppMode::Normal
            }
        }
    }

    // ── keyboard ────────────────────────────────────────────────────

    pub fn handle_key(&mut self, key: KeyEvent) {
        self.refresh();

        // Ctrl+C berlaku di mode mana pun (termasuk saat form/dialog terbuka)
        // dan mengikuti aturan konfirmasi quit yang sama dengan `q`.
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.mode = self.request_quit();
            return;
        }

        let mode = std::mem::replace(&mut self.mode, AppMode::Normal);
        self.mode = match mode {
            AppMode::Normal => self.handle_normal(key),
            AppMode::Form(form) => self.handle_form(key, form),
            AppMode::Confirm(confirm) => self.handle_confirm(key, confirm),
            AppMode::Picker(picker) => self.handle_picker(key, picker),
            AppMode::Help(help) => self.handle_help(key, help),
        };
    }

    fn handle_normal(&mut self, key: KeyEvent) -> AppMode {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);

        if self.filter_editing {
            match key.code {
                KeyCode::Esc => return self.run_command(Command::ClearFilter),
                KeyCode::Enter => {
                    self.filter_editing = false;
                    return AppMode::Normal;
                }
                KeyCode::Backspace => {
                    self.filter.pop();
                    let prev = self.selected_tunnel_index();
                    self.rebuild_visible(prev);
                    return AppMode::Normal;
                }
                KeyCode::Down | KeyCode::Up => {
                    self.move_in_focus(key.code == KeyCode::Down, 1);
                    return AppMode::Normal;
                }
                KeyCode::Char(c) if !ctrl && !alt => {
                    self.filter.push(c);
                    let prev = self.selected_tunnel_index();
                    self.rebuild_visible(prev);
                    return AppMode::Normal;
                }
                _ => return AppMode::Normal,
            }
        }

        match key.code {
            KeyCode::Tab | KeyCode::BackTab => {
                self.toggle_focus();
                AppMode::Normal
            }
            KeyCode::Left => self.run_command(Command::FocusSidebar),
            KeyCode::Right => self.run_command(Command::FocusList),
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_in_focus(true, 1);
                AppMode::Normal
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_in_focus(false, 1);
                AppMode::Normal
            }
            KeyCode::PageDown => {
                self.move_in_focus(true, self.list_page);
                AppMode::Normal
            }
            KeyCode::PageUp => {
                self.move_in_focus(false, self.list_page);
                AppMode::Normal
            }
            KeyCode::Char('g') if !ctrl => {
                self.select_edge(false);
                AppMode::Normal
            }
            KeyCode::Char('G') => {
                self.select_edge(true);
                AppMode::Normal
            }
            KeyCode::Char('s') if !ctrl => self.run_command(Command::Start),
            KeyCode::Char('x') if !ctrl => self.run_command(Command::Stop),
            KeyCode::Char('r') if !ctrl => self.run_command(Command::Restart),
            KeyCode::Char('S') => self.run_command(Command::StartAll),
            KeyCode::Char('X') => self.run_command(Command::StopAll),
            KeyCode::Char(' ') | KeyCode::Enter => self.run_command(Command::Toggle),
            KeyCode::Char('a') if !ctrl => self.run_command(Command::Add),
            KeyCode::Char('i') if !ctrl => self.run_command(Command::Import),
            KeyCode::Char('e') if !ctrl => self.run_command(Command::Edit),
            KeyCode::Char('d') if !ctrl => self.run_command(Command::Delete),
            KeyCode::Char('h') if !ctrl => self.run_command(Command::Health),
            KeyCode::Char('l') if !ctrl => self.run_command(Command::ToggleLog),
            KeyCode::Char('?') => self.run_command(Command::Help),
            KeyCode::Char('q') if !ctrl => self.run_command(Command::Quit),
            KeyCode::Char('/') | KeyCode::Char('f') if !ctrl => {
                self.run_command(Command::StartFilter)
            }
            KeyCode::Esc => self.run_command(Command::ClearFilter),
            _ => AppMode::Normal,
        }
    }

    fn handle_form(&mut self, key: KeyEvent, mut form: FormScreen) -> AppMode {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => {
                self.editing_index = None;
                AppMode::Normal
            }
            KeyCode::Enter => self.commit_form(form),
            KeyCode::Char('s') if ctrl => self.commit_form(form),
            KeyCode::Char('u') if ctrl => {
                form.clear_active();
                AppMode::Form(form)
            }
            KeyCode::Tab | KeyCode::Down => {
                form.next_field();
                AppMode::Form(form)
            }
            KeyCode::BackTab | KeyCode::Up => {
                form.prev_field();
                AppMode::Form(form)
            }
            KeyCode::Char(' ') => {
                if form.active_is_text() {
                    form.input_char(' ');
                } else {
                    form.cycle(true);
                }
                AppMode::Form(form)
            }
            KeyCode::Left => {
                form.cursor_left();
                AppMode::Form(form)
            }
            KeyCode::Right => {
                form.cursor_right();
                AppMode::Form(form)
            }
            KeyCode::Home => {
                form.cursor_home();
                AppMode::Form(form)
            }
            KeyCode::End => {
                form.cursor_end();
                AppMode::Form(form)
            }
            KeyCode::Backspace => {
                form.backspace();
                AppMode::Form(form)
            }
            KeyCode::Delete => {
                form.delete();
                AppMode::Form(form)
            }
            KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                form.input_char(c);
                AppMode::Form(form)
            }
            _ => AppMode::Form(form),
        }
    }

    fn handle_confirm(&mut self, key: KeyEvent, mut confirm: ConfirmScreen) -> AppMode {
        match confirm.handle_key(key) {
            Some(ConfirmOutcome::Yes) => self.resolve_confirm(confirm.kind()),
            Some(ConfirmOutcome::No) => AppMode::Normal,
            None => AppMode::Confirm(confirm),
        }
    }

    fn resolve_confirm(&mut self, kind: ConfirmKind) -> AppMode {
        match kind {
            ConfirmKind::Delete => self.delete_selected(),
            ConfirmKind::Quit => {
                self.pending.push(Action::Quit);
                AppMode::Normal
            }
        }
    }

    fn handle_picker(&mut self, key: KeyEvent, mut picker: PickerScreen) -> AppMode {
        if key.code == KeyCode::Esc {
            return AppMode::Normal;
        }
        match picker.handle_key(key) {
            Some(form) => {
                self.editing_index = None;
                AppMode::Form(form)
            }
            None => AppMode::Picker(picker),
        }
    }

    fn handle_help(&mut self, key: KeyEvent, mut help: HelpScreen) -> AppMode {
        match key.code {
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') | KeyCode::Enter => {
                AppMode::Normal
            }
            _ => {
                help.handle_key(key);
                AppMode::Help(help)
            }
        }
    }

    // ── mouse ───────────────────────────────────────────────────────

    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        self.refresh();
        let (x, y) = (mouse.column, mouse.row);
        let mode = std::mem::replace(&mut self.mode, AppMode::Normal);
        self.mode = match mode {
            AppMode::Normal => self.handle_mouse_normal(mouse),
            AppMode::Form(mut form) => {
                if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
                    match form.click(x, y) {
                        Some(FormHit::Save) => self.commit_form(form),
                        Some(FormHit::Cancel) => {
                            self.editing_index = None;
                            AppMode::Normal
                        }
                        Some(hit @ FormHit::Field(_)) => {
                            form.activate(hit);
                            AppMode::Form(form)
                        }
                        None => AppMode::Form(form),
                    }
                } else {
                    AppMode::Form(form)
                }
            }
            AppMode::Confirm(confirm) => {
                if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
                    match confirm.click(x, y) {
                        Some(ConfirmOutcome::Yes) => self.resolve_confirm(confirm.kind()),
                        Some(ConfirmOutcome::No) => AppMode::Normal,
                        None => AppMode::Confirm(confirm),
                    }
                } else {
                    AppMode::Confirm(confirm)
                }
            }
            AppMode::Picker(mut picker) => match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) => match picker.click(x, y) {
                    Some(form) => {
                        self.editing_index = None;
                        AppMode::Form(form)
                    }
                    None => AppMode::Picker(picker),
                },
                MouseEventKind::ScrollUp => {
                    picker.move_selection(false);
                    AppMode::Picker(picker)
                }
                MouseEventKind::ScrollDown => {
                    picker.move_selection(true);
                    AppMode::Picker(picker)
                }
                _ => AppMode::Picker(picker),
            },
            AppMode::Help(help) => {
                if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
                    AppMode::Normal
                } else {
                    AppMode::Help(help)
                }
            }
        };
    }

    fn handle_mouse_normal(&mut self, mouse: MouseEvent) -> AppMode {
        let (x, y) = (mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(cmd) = self
                    .hint_rects
                    .iter()
                    .find(|(rect, _)| rect_contains(*rect, x, y))
                    .map(|(_, cmd)| *cmd)
                {
                    return self.run_command(cmd);
                }

                if rect_contains(self.sidebar_rect, x, y) {
                    let idx = (y - self.sidebar_rect.y) as usize + self.group_state.offset();
                    if idx <= self.groups.len() {
                        self.group_state.select(Some(idx));
                        self.set_focus(Focus::Sidebar);
                        self.rebuild_visible(None);
                    }
                    return AppMode::Normal;
                }

                if rect_contains(self.list_rect, x, y) {
                    let idx = self.list_state.offset() + (y - self.list_rect.y) as usize;
                    if idx < self.visible.len() {
                        self.list_state.select(Some(idx));
                        self.set_focus(Focus::List);
                        if x == self.list_rect.x {
                            let tunnel = self.visible[idx];
                            self.toggle_tunnel(tunnel);
                        }
                    }
                    return AppMode::Normal;
                }

                AppMode::Normal
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let down = matches!(mouse.kind, MouseEventKind::ScrollDown);
                let target = if rect_contains(self.list_rect, x, y) {
                    Focus::List
                } else if rect_contains(self.sidebar_rect, x, y) {
                    Focus::Sidebar
                } else {
                    self.focus
                };
                let saved = self.focus;
                self.focus = target;
                self.move_in_focus(down, 1);
                self.focus = saved;
                AppMode::Normal
            }
            _ => AppMode::Normal,
        }
    }

    // ── render ──────────────────────────────────────────────────────

    pub fn render(&mut self, f: &mut Frame) {
        self.refresh();
        self.expire_toast();
        ui::render(self, f);
    }

    /// Render dialog di atas layout utama.
    pub(crate) fn render_overlay(&mut self, area: Rect, f: &mut Frame) {
        let mode = std::mem::replace(&mut self.mode, AppMode::Normal);
        match mode {
            AppMode::Normal => {}
            AppMode::Form(mut form) => {
                form.render(area, f);
                self.mode = AppMode::Form(form);
            }
            AppMode::Confirm(mut confirm) => {
                confirm.render(area, f);
                self.mode = AppMode::Confirm(confirm);
            }
            AppMode::Picker(mut picker) => {
                picker.render(area, f);
                self.mode = AppMode::Picker(picker);
            }
            AppMode::Help(mut help) => {
                help.render(area, f);
                self.mode = AppMode::Help(help);
            }
        }
    }
}

// ── eksekusi aksi ───────────────────────────────────────────────────

pub async fn execute_action(action: Action, manager: Arc<Mutex<TunnelManager>>, app: &mut App) {
    match action {
        Action::Start(i) => {
            let name = {
                let mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
                let name = mgr.tunnels.get(i).map(|t| t.config.name.clone()).unwrap_or_default();
                mgr.start(i);
                name
            };
            app.notify(LogLevel::Info, &format!("Start: {name}"));
        }
        Action::Stop(i) => {
            let name = {
                let mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
                let name = mgr.tunnels.get(i).map(|t| t.config.name.clone()).unwrap_or_default();
                mgr.stop(i);
                name
            };
            app.notify(LogLevel::Info, &format!("Stop: {name}"));
        }
        Action::Restart(i) => {
            let name = {
                let mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
                let name = mgr.tunnels.get(i).map(|t| t.config.name.clone()).unwrap_or_default();
                mgr.restart(i);
                name
            };
            app.notify(LogLevel::Info, &format!("Restart: {name}"));
        }
        Action::AddTunnel(config) => {
            let name = config.name.clone();
            let enabled = config.enabled;
            let mut mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.add_tunnel(config);
            let idx = mgr.tunnels.len() - 1;
            let save_result = mgr.save_config();
            if enabled {
                mgr.start(idx);
            }
            drop(mgr);
            app.focus_tunnel(idx);
            match save_result {
                Err(e) => app.notify(LogLevel::Error, &format!("Gagal menyimpan: {e}")),
                Ok(()) => app.notify(LogLevel::Success, &format!("Ditambahkan: {name}")),
            }
        }
        Action::EditTunnel(i, config) => {
            let name = config.name.clone();
            let enabled = config.enabled;
            {
                let mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
                mgr.stop(i);
            }
            let save_result = {
                let mut mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(t) = mgr.tunnels.get_mut(i) {
                    t.config = config;
                }
                let save_result = mgr.save_config();
                if enabled {
                    mgr.start(i);
                }
                save_result
            };
            app.focus_tunnel(i);
            match save_result {
                Err(e) => app.notify(LogLevel::Error, &format!("Gagal menyimpan: {e}")),
                Ok(()) => app.notify(LogLevel::Success, &format!("Diperbarui: {name}")),
            }
        }
        Action::DeleteTunnel(i) => {
            let mut mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.stop(i);
            let removed = mgr.remove_tunnel(i);
            let save_result = mgr.save_config();
            drop(mgr);
            app.clamp_selection();
            match save_result {
                Err(e) => app.notify(LogLevel::Error, &format!("Gagal menyimpan: {e}")),
                Ok(()) => {
                    if let Some(t) = removed {
                        app.notify(LogLevel::Success, &format!("Dihapus: {}", t.config.name));
                    }
                }
            }
        }
        Action::StartAll => {
            {
                let mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
                mgr.start_all_enabled();
            }
            app.notify(LogLevel::Info, "Start semua tunnel enabled");
        }
        Action::StopAll => {
            {
                let mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
                mgr.stop_all();
            }
            app.notify(LogLevel::Info, "Stop semua tunnel");
        }
        Action::StartGroup(g) => {
            {
                let mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
                mgr.start_group(&g);
            }
            app.notify(LogLevel::Info, &format!("Start grup: {g}"));
        }
        Action::StopGroup(g) => {
            {
                let mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
                mgr.stop_group(&g);
            }
            app.notify(LogLevel::Info, &format!("Stop grup: {g}"));
        }
        Action::HealthCheck => {
            let results = tunnel::force_health_check(manager.clone()).await;
            if results.is_empty() {
                app.notify(LogLevel::Warn, "Tidak ada tunnel yang berjalan");
            } else {
                let ok = results.iter().filter(|(_, healthy)| *healthy).count();
                let fail = results.len() - ok;
                for (name, healthy) in &results {
                    app.log_only(
                        if *healthy { LogLevel::Success } else { LogLevel::Error },
                        &format!(
                            "health: {name} {}",
                            if *healthy { "OK" } else { "GAGAL" }
                        ),
                    );
                }
                let level = if fail == 0 { LogLevel::Success } else { LogLevel::Warn };
                app.notify(level, &format!("Health check: {ok} OK · {fail} gagal"));
            }
        }
        Action::Quit => {
            app.log_only(LogLevel::Info, "Keluar");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn cfg(name: &str, group: Option<&str>, port: u16) -> TunnelConfig {
        TunnelConfig {
            name: name.into(),
            group: group.map(|s| s.into()),
            tunnel_type: "local".into(),
            local_port: port,
            ssh_host: format!("{name}.example.com"),
            ssh_port: 22,
            ssh_user: "deploy".into(),
            ssh_key: String::new(),
            remote_host: "localhost".into(),
            remote_port: 3306,
            enabled: false,
        }
    }

    fn app_with(tunnels: Vec<TunnelConfig>) -> App {
        let mut mgr = TunnelManager::new(Some(PathBuf::from("/tmp/stm15-test-never-written.yaml")));
        for t in tunnels {
            mgr.add_tunnel(t);
        }
        App::new(Arc::new(Mutex::new(mgr)))
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn all_entry_lists_every_tunnel() {
        let app = app_with(vec![
            cfg("db", Some("prod"), 3307),
            cfg("cache", Some("prod"), 6379),
            cfg("socks", Some("tools"), 1080),
        ]);
        assert_eq!(app.selected_group_name(), None);
        assert_eq!(app.visible, vec![0, 1, 2]);
    }

    #[test]
    fn selecting_a_group_narrows_the_list() {
        let mut app = app_with(vec![
            cfg("db", Some("prod"), 3307),
            cfg("cache", Some("prod"), 6379),
            cfg("socks", Some("tools"), 1080),
        ]);
        app.set_focus(Focus::Sidebar);
        app.handle_key(key(KeyCode::Down)); // prod
        assert_eq!(app.selected_group_name(), Some("prod"));
        assert_eq!(app.visible, vec![0, 1]);

        app.handle_key(key(KeyCode::Down)); // tools
        assert_eq!(app.visible, vec![2]);
    }

    #[test]
    fn filter_narrows_by_name_and_host() {
        let mut app = app_with(vec![
            cfg("db", Some("prod"), 3307),
            cfg("cache", Some("prod"), 6379),
            cfg("socks", Some("tools"), 1080),
        ]);
        app.run_command(Command::StartFilter);
        for c in "ca".chars() {
            app.handle_key(key(KeyCode::Char(c)));
        }
        assert_eq!(app.visible, vec![1]);

        // Enter menutup mode edit tapi filter tetap aktif.
        app.handle_key(key(KeyCode::Enter));
        assert!(!app.filter_editing);
        assert_eq!(app.filter, "ca");

        app.handle_key(key(KeyCode::Esc));
        assert!(app.filter.is_empty());
        assert_eq!(app.visible, vec![0, 1, 2]);
    }

    #[test]
    fn filter_matches_ssh_host_and_port() {
        let mut app = app_with(vec![
            cfg("db", Some("prod"), 3307),
            cfg("socks", Some("tools"), 1080),
        ]);
        app.run_command(Command::StartFilter);
        for c in "1080".chars() {
            app.handle_key(key(KeyCode::Char(c)));
        }
        assert_eq!(app.visible, vec![1]);
    }

    #[test]
    fn navigation_clamps_at_edges() {
        let mut app = app_with(vec![cfg("a", None, 1), cfg("b", None, 2)]);
        app.set_focus(Focus::List);
        app.handle_key(key(KeyCode::Char('k')));
        assert_eq!(app.list_state.selected(), Some(0));
        app.handle_key(key(KeyCode::Char('j')));
        app.handle_key(key(KeyCode::Char('j')));
        assert_eq!(app.list_state.selected(), Some(1));
        app.handle_key(key(KeyCode::Char('G')));
        assert_eq!(app.list_state.selected(), Some(1));
        app.handle_key(key(KeyCode::Char('g')));
        assert_eq!(app.list_state.selected(), Some(0));
    }

    #[test]
    fn tab_switches_focus_and_sidebar_clamps() {
        let mut app = app_with(vec![cfg("a", Some("prod"), 1)]);
        app.handle_key(key(KeyCode::Tab));
        assert_eq!(app.focus, Focus::Sidebar);
        app.handle_key(key(KeyCode::Char('G')));
        assert_eq!(app.group_state.selected(), Some(1));
        app.handle_key(key(KeyCode::Right));
        assert_eq!(app.focus, Focus::List);
    }

    #[test]
    fn start_on_group_queues_group_action() {
        let mut app = app_with(vec![cfg("a", Some("prod"), 1)]);
        app.set_focus(Focus::Sidebar);
        app.handle_key(key(KeyCode::Down));
        app.handle_key(key(KeyCode::Char('s')));
        let actions = app.take_actions();
        assert!(matches!(&actions[0], Action::StartGroup(g) if g == "prod"));
    }

    #[test]
    fn start_on_all_queues_start_all() {
        let mut app = app_with(vec![cfg("a", Some("prod"), 1)]);
        app.set_focus(Focus::Sidebar);
        app.handle_key(key(KeyCode::Char('s')));
        assert!(matches!(app.take_actions()[0], Action::StartAll));
    }

    #[test]
    fn toggle_queues_start_for_stopped_tunnel() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        app.set_focus(Focus::List);
        app.handle_key(key(KeyCode::Char(' ')));
        assert!(matches!(app.take_actions()[0], Action::Start(0)));
    }

    #[test]
    fn edit_and_delete_require_list_focus() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        app.set_focus(Focus::Sidebar);
        app.handle_key(key(KeyCode::Char('e')));
        assert!(matches!(app.mode, AppMode::Normal));
        assert!(app.take_actions().is_empty());

        app.set_focus(Focus::List);
        app.handle_key(key(KeyCode::Char('d')));
        assert!(matches!(app.mode, AppMode::Confirm(_)));
    }

    #[test]
    fn confirm_defaults_to_no() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        app.set_focus(Focus::List);
        app.handle_key(key(KeyCode::Char('d')));
        app.handle_key(key(KeyCode::Enter)); // default = No
        assert!(matches!(app.mode, AppMode::Normal));
        assert!(app.take_actions().is_empty());

        app.handle_key(key(KeyCode::Char('d')));
        app.handle_key(key(KeyCode::Char('y')));
        assert!(matches!(app.take_actions()[0], Action::DeleteTunnel(0)));
    }

    #[test]
    fn form_saves_through_enter_and_reports_errors() {
        let mut app = app_with(vec![]);
        app.handle_key(key(KeyCode::Char('a')));
        assert!(matches!(app.mode, AppMode::Form(_)));

        // Field wajib masih kosong → validasi gagal, form tetap terbuka.
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, AppMode::Form(_)));
        assert!(app.take_actions().is_empty());

        // Isi field wajib: Name, Local Port, Remote Port, SSH Host.
        let type_text = |app: &mut App, text: &str| {
            for c in text.chars() {
                app.handle_key(key(KeyCode::Char(c)));
            }
        };
        type_text(&mut app, "db"); // Name
        app.handle_key(key(KeyCode::Tab)); // Group
        app.handle_key(key(KeyCode::Tab)); // Type (select)
        app.handle_key(key(KeyCode::Tab)); // Local Port
        type_text(&mut app, "3307");
        app.handle_key(key(KeyCode::Tab)); // Remote Host (default localhost)
        app.handle_key(key(KeyCode::Tab)); // Remote Port
        type_text(&mut app, "3306");
        app.handle_key(key(KeyCode::Tab)); // SSH Host
        type_text(&mut app, "db.example.com");

        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, AppMode::Normal));
        let actions = app.take_actions();
        let Action::AddTunnel(config) = &actions[0] else {
            panic!("harus menghasilkan AddTunnel, dapat {:?}", actions.len());
        };
        assert_eq!(config.name, "db");
        assert_eq!(config.local_port, 3307);
        assert_eq!(config.remote_port, 3306);
        assert_eq!(config.ssh_host, "db.example.com");
    }

    #[test]
    fn form_rejects_invalid_port_and_keeps_input() {
        let mut app = app_with(vec![]);
        app.handle_key(key(KeyCode::Char('a')));
        for c in "db".chars() {
            app.handle_key(key(KeyCode::Char(c)));
        }
        app.handle_key(key(KeyCode::Tab)); // Group
        app.handle_key(key(KeyCode::Tab)); // Type
        app.handle_key(key(KeyCode::Tab)); // Local Port
        for c in "abc".chars() {
            app.handle_key(key(KeyCode::Char(c)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, AppMode::Form(_)));
        assert!(app.take_actions().is_empty());
    }

    #[test]
    fn clicking_status_column_toggles_tunnel() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        app.list_rect = Rect::new(10, 5, 40, 6);
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 10,
            row: 5,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.focus, Focus::List);
        assert!(matches!(app.take_actions()[0], Action::Start(0)));
    }

    #[test]
    fn clicking_sidebar_row_selects_group() {
        let mut app = app_with(vec![cfg("a", Some("prod"), 1)]);
        app.sidebar_rect = Rect::new(0, 2, 20, 5);
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 3,
            row: 3, // baris pertama = "All", kedua = "prod"
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.selected_group_name(), Some("prod"));
        assert_eq!(app.focus, Focus::Sidebar);
    }

    #[test]
    fn clicking_hint_runs_command() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        app.hint_rects = vec![(Rect::new(0, 20, 6, 1), Command::Help)];
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 20,
            modifiers: KeyModifiers::NONE,
        });
        assert!(matches!(app.mode, AppMode::Help(_)));
    }

    #[test]
    fn focus_tunnel_switches_group_when_needed() {
        let mut app = app_with(vec![
            cfg("a", Some("prod"), 1),
            cfg("b", Some("tools"), 2),
        ]);
        app.group_state.select(Some(1)); // prod
        app.refresh();
        app.focus_tunnel(1);
        assert_eq!(app.selected_group_name(), Some("tools"));
        assert_eq!(app.selected_tunnel_index(), Some(1));
    }

    #[test]
    fn log_is_capped() {
        let mut app = app_with(vec![]);
        for i in 0..(LOG_CAPACITY + 10) {
            app.log_only(LogLevel::Info, &format!("entry {i}"));
        }
        assert_eq!(app.log.len(), LOG_CAPACITY);
        assert_eq!(app.log[0].message, "entry 10");
    }

    #[test]
    fn forward_and_state_labels() {
        let mut app = app_with(vec![cfg("db", Some("prod"), 3307)]);
        app.refresh();
        let snap = &app.snapshots[0];
        assert_eq!(snap.forward(), "L 3307 → localhost:3306");
        assert_eq!(snap.ssh_target(), "deploy@db.example.com");
        assert_eq!(snap.state_label(), "stopped");
        assert!(snap.ssh_command().starts_with("ssh -N "));
    }

    fn force_status(app: &App, idx: usize, status: TunnelStatus) {
        let mgr = app.manager.lock().unwrap();
        mgr.tunnels[idx].force_status(status);
    }

    fn confirm_of(app: &App) -> &ConfirmScreen {
        match &app.mode {
            AppMode::Confirm(c) => c,
            _ => panic!("mode bukan Confirm"),
        }
    }

    #[test]
    fn quit_without_running_tunnels_is_immediate() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        app.handle_key(key(KeyCode::Char('q')));
        assert!(matches!(app.mode, AppMode::Normal));
        assert!(matches!(app.take_actions()[0], Action::Quit));
    }

    #[test]
    fn quit_with_running_tunnel_asks_confirmation() {
        let mut app = app_with(vec![cfg("a", None, 1), cfg("b", None, 2)]);
        force_status(&app, 0, TunnelStatus::Running);

        app.handle_key(key(KeyCode::Char('q')));
        assert!(matches!(app.mode, AppMode::Confirm(_)));
        assert!(app.take_actions().is_empty(), "belum boleh keluar");
        assert_eq!(confirm_of(&app).kind(), ConfirmKind::Quit);
        assert!(
            confirm_of(&app).message().contains("1 tunnel"),
            "pesan harus menyebut jumlah tunnel: {}",
            confirm_of(&app).message()
        );

        // Default tombol adalah "No" → Enter membatalkan.
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, AppMode::Normal));
        assert!(app.take_actions().is_empty());

        // Konfirmasi ulang lalu jawab "y".
        app.handle_key(key(KeyCode::Char('q')));
        app.handle_key(key(KeyCode::Char('y')));
        assert!(matches!(app.mode, AppMode::Normal));
        assert!(matches!(app.take_actions()[0], Action::Quit));
    }

    #[test]
    fn reconnecting_tunnel_also_counts_as_running() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        force_status(
            &app,
            0,
            TunnelStatus::Reconnecting {
                failures: 2,
                backoff: 4,
            },
        );
        app.refresh();
        assert_eq!(app.active_count(), 1);

        app.handle_key(key(KeyCode::Char('q')));
        assert!(matches!(app.mode, AppMode::Confirm(_)));
    }

    #[test]
    fn esc_cancels_quit_confirmation() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        force_status(&app, 0, TunnelStatus::Running);

        app.handle_key(key(KeyCode::Char('q')));
        app.handle_key(key(KeyCode::Esc));
        assert!(matches!(app.mode, AppMode::Normal));
        assert!(app.take_actions().is_empty());
    }

    #[test]
    fn ctrl_c_opens_quit_confirm_when_tunnel_running() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        force_status(&app, 0, TunnelStatus::Running);

        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(matches!(app.mode, AppMode::Confirm(_)));
        assert!(app.take_actions().is_empty());
    }

    #[test]
    fn ctrl_c_inside_form_opens_quit_confirm() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        force_status(&app, 0, TunnelStatus::Running);

        app.handle_key(key(KeyCode::Char('a')));
        assert!(matches!(app.mode, AppMode::Form(_)));

        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(matches!(app.mode, AppMode::Confirm(_)));
        assert!(app.take_actions().is_empty());
    }

    #[test]
    fn ctrl_c_quits_immediately_without_running_tunnels() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(matches!(app.mode, AppMode::Normal));
        assert!(matches!(app.take_actions()[0], Action::Quit));
    }

    #[test]
    fn q_in_help_closes_help_without_quitting() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        force_status(&app, 0, TunnelStatus::Running);

        app.handle_key(key(KeyCode::Char('?')));
        assert!(matches!(app.mode, AppMode::Help(_)));

        app.handle_key(key(KeyCode::Char('q')));
        assert!(matches!(app.mode, AppMode::Normal));
        assert!(app.take_actions().is_empty());
    }

    #[test]
    fn delete_confirm_still_deletes_and_never_quits() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        force_status(&app, 0, TunnelStatus::Running);

        app.set_focus(Focus::List);
        app.handle_key(key(KeyCode::Char('d')));
        assert_eq!(confirm_of(&app).kind(), ConfirmKind::Delete);

        app.handle_key(key(KeyCode::Char('y')));
        let actions = app.take_actions();
        assert!(matches!(actions[0], Action::DeleteTunnel(0)));
        assert!(!actions.iter().any(|a| matches!(a, Action::Quit)));
    }

    #[test]
    fn clicking_quit_hint_opens_confirmation() {
        let mut app = app_with(vec![cfg("a", None, 1)]);
        force_status(&app, 0, TunnelStatus::Running);
        app.hint_rects = vec![(Rect::new(0, 20, 6, 1), Command::Quit)];

        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 20,
            modifiers: KeyModifiers::NONE,
        });
        assert!(matches!(app.mode, AppMode::Confirm(_)));
        assert!(app.take_actions().is_empty());
    }
}

#[cfg(test)]
mod render_tests {
    use super::*;
    use ratatui::{backend::TestBackend, buffer::Buffer, style::Color, Terminal};
    use std::path::PathBuf;

    fn build() -> App {
        let mut mgr = TunnelManager::new(Some(PathBuf::from("/tmp/stm15-render-never-written.yaml")));
        mgr.add_tunnel(cfg("db-primary", Some("prod"), 3307));
        mgr.add_tunnel(cfg("cache", Some("prod"), 6379));
        mgr.add_tunnel(cfg("socks", Some("tools"), 1080));
        App::new(Arc::new(Mutex::new(mgr)))
    }

    fn cfg(name: &str, group: Option<&str>, port: u16) -> TunnelConfig {
        TunnelConfig {
            name: name.into(),
            group: group.map(|s| s.into()),
            tunnel_type: "local".into(),
            local_port: port,
            ssh_host: format!("{name}.example.com"),
            ssh_port: 22,
            ssh_user: "deploy".into(),
            ssh_key: String::new(),
            remote_host: "localhost".into(),
            remote_port: 3306,
            enabled: false,
        }
    }

    fn empty_app() -> App {
        let mgr = TunnelManager::new(Some(PathBuf::from("/tmp/stm15-render-never-written.yaml")));
        App::new(Arc::new(Mutex::new(mgr)))
    }

    fn render(app: &mut App, w: u16, h: u16) -> Buffer {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| app.render(f)).unwrap();
        term.backend().buffer().clone()
    }

    fn plain_text(buf: &Buffer) -> String {
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn renders_without_panic_across_sizes() {
        let mut app = build();
        for (w, h) in [
            (120, 40),
            (100, 30),
            (80, 24),
            (70, 20),
            (60, 20),
            (40, 12),
            (30, 8),
            (20, 5),
        ] {
            render(&mut app, w, h);
        }
    }

    #[test]
    fn sidebar_hidden_on_narrow_terminal() {
        let mut app = build();
        render(&mut app, 60, 20);
        assert_eq!(app.sidebar_rect, Rect::new(0, 0, 0, 0));

        render(&mut app, 100, 30);
        assert!(app.sidebar_rect.width > 0);
    }

    #[test]
    fn focus_changes_highlight_colour() {
        let mut app = build();
        app.set_focus(Focus::List);
        let buf = render(&mut app, 120, 30);
        let x = app.list_rect.x + 3;
        let y = app.list_rect.y;
        assert_eq!(buf[(x, y)].bg, Color::Cyan, "pane fokus harus disorot terang");

        app.set_focus(Focus::Sidebar);
        let buf = render(&mut app, 120, 30);
        assert_eq!(buf[(x, y)].bg, Color::DarkGray, "pane tidak fokus harus redup");
    }

    #[test]
    fn hint_rects_stay_on_the_last_row_without_overlap() {
        let mut app = build();
        render(&mut app, 120, 30);
        assert!(!app.hint_rects.is_empty());

        let mut prev_end = 0;
        for (rect, _) in &app.hint_rects {
            assert_eq!(rect.y, 29);
            assert!(rect.x >= prev_end, "rect hint tidak boleh tumpang tindih");
            assert!(rect.x + rect.width <= 120);
            prev_end = rect.x + rect.width;
        }
        assert!(app.hint_rects.iter().any(|(_, c)| *c == Command::Help));
    }

    #[test]
    fn help_hint_survives_narrow_terminal() {
        let mut app = build();
        render(&mut app, 60, 20);
        assert!(
            app.hint_rects.iter().any(|(_, c)| *c == Command::Help),
            "bantuan harus tetap bisa diklik di terminal sempit"
        );
    }

    #[test]
    fn detail_pane_shows_selected_tunnel() {
        let mut app = build();
        app.set_focus(Focus::List);
        let buf = render(&mut app, 120, 40);
        let text = plain_text(&buf);
        assert!(text.contains("db-primary · prod"), "{text}");
        assert!(text.contains("via deploy@db-primary.example.com"), "{text}");
        assert!(text.contains("tanpa error"), "{text}");
    }

    #[test]
    fn overlays_render_without_panic() {
        let mut app = build();
        app.set_focus(Focus::List);

        app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
        render(&mut app, 80, 24);
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

        app.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        render(&mut app, 80, 24);
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

        app.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
        render(&mut app, 80, 24);
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

        app.run_command(Command::ToggleLog);
        render(&mut app, 80, 24);
    }

    #[test]
    fn empty_config_renders_placeholder() {
        let mut app = empty_app();
        let buf = render(&mut app, 100, 30);
        let text = plain_text(&buf);
        assert!(text.contains("Belum ada tunnel"), "{text}");
    }
}
