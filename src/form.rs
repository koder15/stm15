//! Form tambah/edit tunnel: field dikelompokkan per seksi, `Type` memakai
//! selector (bukan input bebas), `Auto-start` memakai checkbox, dan validasi
//! ditampilkan langsung di form.

use crate::tunnel::TunnelConfig;
use crate::ui::{centered_rect, rect_contains, theme};
use ratatui::{
    layout::{Alignment, Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph},
    Frame,
};

const LABEL_WIDTH: usize = 15;
const SECTION_COUNT: u16 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FieldId {
    Name,
    Group,
    Type,
    LocalPort,
    RemoteHost,
    RemotePort,
    SshHost,
    SshPort,
    SshUser,
    SshKey,
    AutoStart,
}

#[derive(Clone, PartialEq, Debug)]
pub enum FieldKind {
    Text,
    Select { options: Vec<String>, index: usize },
    Toggle(bool),
}

#[derive(Clone, Debug)]
pub struct FormField {
    pub id: FieldId,
    pub label: &'static str,
    pub section: &'static str,
    pub required: bool,
    pub buffer: String,
    pub cursor: usize,
    pub kind: FieldKind,
    pub invalid: bool,
}

impl FormField {
    fn text(id: FieldId, label: &'static str, section: &'static str, required: bool, value: &str) -> Self {
        FormField {
            id,
            label,
            section,
            required,
            buffer: value.to_string(),
            cursor: value.len(),
            kind: FieldKind::Text,
            invalid: false,
        }
    }

    fn select(
        id: FieldId,
        label: &'static str,
        section: &'static str,
        options: &[&str],
        current: &str,
    ) -> Self {
        let opts: Vec<String> = options.iter().map(|s| s.to_string()).collect();
        let index = opts.iter().position(|o| o == current).unwrap_or(0);
        FormField {
            id,
            label,
            section,
            required: false,
            buffer: opts[index].clone(),
            cursor: opts[index].len(),
            kind: FieldKind::Select { options: opts, index },
            invalid: false,
        }
    }

    fn toggle(id: FieldId, label: &'static str, section: &'static str, value: bool) -> Self {
        FormField {
            id,
            label,
            section,
            required: false,
            buffer: String::new(),
            cursor: 0,
            kind: FieldKind::Toggle(value),
            invalid: false,
        }
    }

    fn is_text(&self) -> bool {
        matches!(self.kind, FieldKind::Text)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FormHit {
    Field(usize),
    Save,
    Cancel,
}

#[derive(Clone)]
pub struct FormScreen {
    pub title: String,
    fields: Vec<FormField>,
    /// Indeks ke daftar field yang sedang terlihat.
    active: usize,
    error: Option<String>,
    scroll: u16,
    hits: Vec<(Rect, FormHit)>,
}

impl FormScreen {
    pub fn new_add() -> Self {
        Self::from_config(
            " Tambah Tunnel ",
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

    pub fn new_edit(config: &TunnelConfig) -> Self {
        Self::from_config(" Edit Tunnel ", config)
    }

    /// Form dengan judul bebas (dipakai importer SSH config).
    pub fn new_with_config(title: &str, config: &TunnelConfig) -> Self {
        Self::from_config(title, config)
    }

    fn from_config(title: &str, c: &TunnelConfig) -> Self {
        let port = |p: u16| if p > 0 { p.to_string() } else { String::new() };

        let fields = vec![
            FormField::text(FieldId::Name, "Name", "Identitas", true, &c.name),
            FormField::text(FieldId::Group, "Group", "Identitas", false, c.group.as_deref().unwrap_or("")),
            FormField::select(FieldId::Type, "Type", "Forward", &["local", "remote", "dynamic"], &c.tunnel_type),
            FormField::text(FieldId::LocalPort, "Local Port", "Forward", true, &port(c.local_port)),
            FormField::text(FieldId::RemoteHost, "Remote Host", "Forward", true, &c.remote_host),
            FormField::text(FieldId::RemotePort, "Remote Port", "Forward", true, &port(c.remote_port)),
            FormField::text(FieldId::SshHost, "SSH Host", "SSH", true, &c.ssh_host),
            FormField::text(FieldId::SshPort, "SSH Port", "SSH", false, &c.ssh_port.to_string()),
            FormField::text(FieldId::SshUser, "SSH User", "SSH", false, &c.ssh_user),
            FormField::text(FieldId::SshKey, "SSH Key", "SSH", false, &c.ssh_key),
            FormField::toggle(FieldId::AutoStart, "Auto-start", "Opsi", c.enabled),
        ];

        FormScreen {
            title: title.to_string(),
            fields,
            active: 0,
            error: None,
            scroll: 0,
            hits: Vec::new(),
        }
    }

    // ── field visibility & navigasi ──────────────────────────────────

    fn type_value(&self) -> String {
        self.fields
            .iter()
            .find(|f| f.id == FieldId::Type)
            .map(|f| f.buffer.clone())
            .unwrap_or_default()
    }

    fn visible_indices(&self) -> Vec<usize> {
        let dynamic = self.type_value() == "dynamic";
        self.fields
            .iter()
            .enumerate()
            .filter(|(_, f)| !(dynamic && matches!(f.id, FieldId::RemoteHost | FieldId::RemotePort)))
            .map(|(i, _)| i)
            .collect()
    }

    fn visible_len(&self) -> usize {
        self.visible_indices().len()
    }

    fn clamp_active(&mut self) {
        let len = self.visible_len();
        if len == 0 {
            self.active = 0;
        } else if self.active >= len {
            self.active = len - 1;
        }
    }

    /// Field aktif adalah input teks (bukan Select / Toggle).
    pub fn active_is_text(&self) -> bool {
        self.visible_indices()
            .get(self.active)
            .map(|&i| self.fields[i].is_text())
            .unwrap_or(false)
    }

    fn active_field_mut(&mut self) -> Option<&mut FormField> {
        let visible = self.visible_indices();
        let idx = *visible.get(self.active)?;
        self.fields.get_mut(idx)
    }

    pub fn next_field(&mut self) {
        let len = self.visible_len();
        if len > 0 {
            self.active = (self.active + 1) % len;
        }
    }

    pub fn prev_field(&mut self) {
        let len = self.visible_len();
        if len > 0 {
            self.active = (self.active + len - 1) % len;
        }
    }

    fn clear_error(&mut self) {
        self.error = None;
    }

    // ── input ────────────────────────────────────────────────────────

    pub fn input_char(&mut self, c: char) {
        self.clear_error();
        if let Some(f) = self.active_field_mut() {
            if !f.is_text() {
                return;
            }
            f.buffer.insert(f.cursor, c);
            f.cursor += c.len_utf8();
            f.invalid = false;
        }
    }

    pub fn backspace(&mut self) {
        self.clear_error();
        if let Some(f) = self.active_field_mut() {
            if !f.is_text() || f.cursor == 0 {
                return;
            }
            let prev = prev_boundary(&f.buffer, f.cursor);
            f.buffer.replace_range(prev..f.cursor, "");
            f.cursor = prev;
            f.invalid = false;
        }
    }

    pub fn delete(&mut self) {
        self.clear_error();
        if let Some(f) = self.active_field_mut() {
            if !f.is_text() || f.cursor >= f.buffer.len() {
                return;
            }
            let next = next_boundary(&f.buffer, f.cursor);
            f.buffer.replace_range(f.cursor..next, "");
            f.invalid = false;
        }
    }

    pub fn clear_active(&mut self) {
        self.clear_error();
        if let Some(f) = self.active_field_mut() {
            if f.is_text() {
                f.buffer.clear();
                f.cursor = 0;
                f.invalid = false;
            }
        }
    }

    pub fn cursor_left(&mut self) {
        if let Some(f) = self.active_field_mut() {
            if f.is_text() {
                f.cursor = prev_boundary(&f.buffer, f.cursor);
            } else {
                self.cycle(false);
            }
        }
    }

    pub fn cursor_right(&mut self) {
        if let Some(f) = self.active_field_mut() {
            if f.is_text() {
                f.cursor = next_boundary(&f.buffer, f.cursor);
            } else {
                self.cycle(true);
            }
        }
    }

    pub fn cursor_home(&mut self) {
        if let Some(f) = self.active_field_mut() {
            if f.is_text() {
                f.cursor = 0;
            }
        }
    }

    pub fn cursor_end(&mut self) {
        if let Some(f) = self.active_field_mut() {
            if f.is_text() {
                f.cursor = f.buffer.len();
            }
        }
    }

    /// Ubah nilai field Select / Toggle. Tidak berefek pada field teks.
    pub fn cycle(&mut self, forward: bool) {
        self.clear_error();
        let mut changed_type = false;
        if let Some(f) = self.active_field_mut() {
            match &mut f.kind {
                FieldKind::Select { options, index } => {
                    if options.is_empty() {
                        return;
                    }
                    let len = options.len();
                    *index = if forward {
                        (*index + 1) % len
                    } else {
                        (*index + len - 1) % len
                    };
                    f.buffer = options[*index].clone();
                    f.cursor = f.buffer.len();
                    changed_type = f.id == FieldId::Type;
                }
                FieldKind::Toggle(on) => {
                    *on = !*on;
                }
                FieldKind::Text => {}
            }
            f.invalid = false;
        }
        if changed_type {
            self.clamp_active();
        }
    }

    // ── validasi ─────────────────────────────────────────────────────

    pub fn validate(&mut self) -> Result<TunnelConfig, String> {
        for f in &mut self.fields {
            f.invalid = false;
        }
        self.error = None;

        let value = |id: FieldId| -> String {
            self.fields
                .iter()
                .find(|f| f.id == id)
                .map(|f| f.buffer.trim().to_string())
                .unwrap_or_default()
        };

        let tunnel_type = value(FieldId::Type);
        let needs_remote = tunnel_type != "dynamic";
        let mut errors: Vec<(FieldId, String)> = Vec::new();

        let name = value(FieldId::Name);
        if name.is_empty() {
            errors.push((FieldId::Name, "Name wajib diisi".into()));
        }

        let local_port = match parse_port(&value(FieldId::LocalPort)) {
            Some(p) => p,
            None => {
                errors.push((FieldId::LocalPort, "Local Port harus 1–65535".into()));
                0
            }
        };

        let remote_host = if needs_remote {
            let h = value(FieldId::RemoteHost);
            if h.is_empty() {
                errors.push((FieldId::RemoteHost, "Remote Host wajib diisi".into()));
            }
            h
        } else {
            String::new()
        };

        let remote_port = if needs_remote {
            match parse_port(&value(FieldId::RemotePort)) {
                Some(p) => p,
                None => {
                    errors.push((FieldId::RemotePort, "Remote Port harus 1–65535".into()));
                    0
                }
            }
        } else {
            0
        };

        let ssh_host = value(FieldId::SshHost);
        if ssh_host.is_empty() {
            errors.push((FieldId::SshHost, "SSH Host wajib diisi".into()));
        }

        let ssh_port_raw = value(FieldId::SshPort);
        let ssh_port = if ssh_port_raw.is_empty() {
            22
        } else {
            match parse_port(&ssh_port_raw) {
                Some(p) => p,
                None => {
                    errors.push((FieldId::SshPort, "SSH Port harus 1–65535".into()));
                    22
                }
            }
        };

        if !errors.is_empty() {
            for (id, _) in &errors {
                if let Some(f) = self.fields.iter_mut().find(|f| f.id == *id) {
                    f.invalid = true;
                }
            }
            // Fokuskan field pertama yang bermasalah supaya langsung terlihat.
            let first = errors[0].0;
            let visible = self.visible_indices();
            if let Some(pos) = visible
                .iter()
                .position(|&i| self.fields[i].id == first)
            {
                self.active = pos;
            }
            let msg = errors
                .iter()
                .map(|(_, m)| m.clone())
                .collect::<Vec<_>>()
                .join(" · ");
            self.error = Some(msg.clone());
            return Err(msg);
        }

        let group = value(FieldId::Group);
        let enabled = self
            .fields
            .iter()
            .find(|f| f.id == FieldId::AutoStart)
            .map(|f| matches!(f.kind, FieldKind::Toggle(true)))
            .unwrap_or(true);

        Ok(TunnelConfig {
            name,
            group: if group.is_empty() { None } else { Some(group) },
            tunnel_type,
            local_port,
            ssh_host,
            ssh_port,
            ssh_user: value(FieldId::SshUser),
            ssh_key: value(FieldId::SshKey),
            remote_host: if remote_host.is_empty() {
                "localhost".into()
            } else {
                remote_host
            },
            remote_port,
            enabled,
        })
    }

    // ── mouse ────────────────────────────────────────────────────────

    pub fn click(&self, x: u16, y: u16) -> Option<FormHit> {
        self.hits
            .iter()
            .find(|(rect, _)| rect_contains(*rect, x, y))
            .map(|(_, hit)| *hit)
    }

    /// Aktifkan field dari hasil klik. Select/Toggle yang sudah aktif akan
    /// langsung di-cycle.
    pub fn activate(&mut self, hit: FormHit) {
        match hit {
            FormHit::Field(vi) => {
                if self.active == vi {
                    self.cycle(true);
                } else {
                    self.active = vi;
                }
            }
            FormHit::Save | FormHit::Cancel => {}
        }
    }

    // ── render ───────────────────────────────────────────────────────

    pub fn render(&mut self, area: Rect, f: &mut Frame) {
        let visible = self.visible_indices();
        let content_h = visible.len() as u16 + SECTION_COUNT;
        let width = 68.min(area.width);
        let height = (content_h + 5).min(area.height);

        let popup = centered_rect(area, width, height);
        f.render_widget(Clear, popup);

        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(theme::border(true))
            .title(self.title.clone())
            .title_alignment(Alignment::Center);
        let inner = block.inner(popup);

        let rows = Layout::vertical([
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(inner);
        let (fields_area, error_area, buttons_area, help_area) = (rows[0], rows[1], rows[2], rows[3]);

        let value_width = fields_area.width.saturating_sub((LABEL_WIDTH + 4) as u16);
        let (lines, field_lines, active_line) = self.build_lines(&visible, value_width);

        // Scroll supaya field aktif selalu terlihat.
        let viewport = fields_area.height as usize;
        let mut scroll = self.scroll as usize;
        if active_line < scroll {
            scroll = active_line;
        }
        if viewport > 0 && active_line >= scroll + viewport {
            scroll = active_line + 1 - viewport;
        }
        scroll = scroll.min(lines.len().saturating_sub(viewport.max(1)));
        self.scroll = scroll as u16;

        self.hits.clear();
        for (vi, line_idx) in field_lines.iter().enumerate() {
            if *line_idx >= scroll && *line_idx < scroll + viewport {
                let y = fields_area.y + (*line_idx - scroll) as u16;
                self.hits.push((
                    Rect::new(fields_area.x, y, fields_area.width, 1),
                    FormHit::Field(vi),
                ));
            }
        }

        f.render_widget(
            Paragraph::new(lines).scroll((self.scroll, 0)),
            fields_area,
        );

        let error_line = match &self.error {
            Some(msg) => Line::from(Span::styled(format!(" ✗ {msg} "), theme::error())),
            None => Line::from(Span::styled(
                " Kolom bertanda * wajib diisi ",
                theme::dim(),
            )),
        };
        f.render_widget(
            Paragraph::new(error_line).alignment(Alignment::Center),
            error_area,
        );

        // Tombol dirender pada rect sendiri supaya area kliknya persis sama
        // dengan teks yang tampil.
        let save = " Save ";
        let cancel = " Cancel ";
        let gap = 2u16;
        let total = save.len() as u16 + cancel.len() as u16 + gap;
        let x0 = buttons_area.x + buttons_area.width.saturating_sub(total) / 2;
        let save_rect = Rect::new(x0, buttons_area.y, save.len() as u16, 1);
        let cancel_rect = Rect::new(
            x0 + save.len() as u16 + gap,
            buttons_area.y,
            cancel.len() as u16,
            1,
        );
        f.render_widget(
            Paragraph::new(Span::styled(save, theme::button(theme::ButtonKind::Primary, true))),
            save_rect,
        );
        f.render_widget(
            Paragraph::new(Span::styled(cancel, theme::button(theme::ButtonKind::Danger, true))),
            cancel_rect,
        );
        self.hits.push((save_rect, FormHit::Save));
        self.hits.push((cancel_rect, FormHit::Cancel));

        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                " Tab/↑↓ pindah · Space/←→ ubah · Enter simpan · Esc batal ",
                theme::dim(),
            )))
            .alignment(Alignment::Center),
            help_area,
        );

        f.render_widget(block, popup);
    }

    fn build_lines(
        &self,
        visible: &[usize],
        value_width: u16,
    ) -> (Vec<Line<'static>>, Vec<usize>, usize) {
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut field_lines: Vec<usize> = Vec::new();
        let mut active_line = 0usize;
        let mut last_section = "";

        for (vi, &fi) in visible.iter().enumerate() {
            let field = &self.fields[fi];
            if field.section != last_section {
                last_section = field.section;
                lines.push(Line::from(Span::styled(
                    format!(" {last_section}"),
                    theme::section(),
                )));
            }
            if vi == self.active {
                active_line = lines.len();
            }
            field_lines.push(lines.len());
            lines.push(self.field_line(field, vi == self.active, value_width));
        }

        (lines, field_lines, active_line)
    }

    fn field_line(&self, field: &FormField, active: bool, value_width: u16) -> Line<'static> {
        let marker = if active { "▸ " } else { "  " };
        let label = format!(
            "{marker}{:<width$}",
            if field.required {
                format!("{}*", field.label)
            } else {
                field.label.to_string()
            },
            width = LABEL_WIDTH - 2
        );

        let label_style = if field.invalid {
            theme::error()
        } else if active {
            theme::accent_bold()
        } else {
            theme::label()
        };

        let mut spans = vec![Span::styled(label, label_style)];

        match &field.kind {
            FieldKind::Text => spans.extend(text_value_spans(field, active, value_width)),
            FieldKind::Select { options, index } => {
                let arrow = theme::accent();
                spans.push(Span::styled("◂ ", arrow));
                spans.push(Span::styled(
                    field.buffer.clone(),
                    if active {
                        theme::value().add_modifier(ratatui::style::Modifier::BOLD)
                    } else {
                        theme::value()
                    },
                ));
                spans.push(Span::styled(" ▸", arrow));
                spans.push(Span::styled(
                    format!("  {}/{}", index + 1, options.len()),
                    theme::dim(),
                ));
            }
            FieldKind::Toggle(on) => {
                let box_style = if active {
                    theme::accent_bold()
                } else {
                    theme::value()
                };
                spans.push(Span::styled(
                    if *on { "[x] " } else { "[ ] " },
                    box_style,
                ));
                spans.push(Span::styled(
                    if *on { "aktif" } else { "nonaktif" },
                    if *on { theme::success() } else { theme::dim() },
                ));
            }
        }

        Line::from(spans)
    }
}

fn text_value_spans(field: &FormField, active: bool, width: u16) -> Vec<Span<'static>> {
    let chars: Vec<char> = field.buffer.chars().collect();
    let cursor = field.buffer[..field.cursor.min(field.buffer.len())]
        .chars()
        .count();
    let width = width as usize;
    if width == 0 {
        return Vec::new();
    }

    let start = if cursor >= width { cursor - width + 1 } else { 0 };
    let end = (start + width).min(chars.len());

    if chars.is_empty() {
        let style = if active { theme::cursor() } else { theme::value() };
        return vec![Span::styled(" ", style)];
    }

    let mut spans: Vec<Span<'static>> = Vec::with_capacity(end - start + 1);
    for (i, ch) in chars[start..end].iter().enumerate() {
        let style = if active && start + i == cursor {
            theme::cursor()
        } else {
            theme::value()
        };
        spans.push(Span::styled(ch.to_string(), style));
    }
    if active && cursor >= end {
        spans.push(Span::styled(" ", theme::cursor()));
    }
    spans
}

fn parse_port(raw: &str) -> Option<u16> {
    if raw.is_empty() {
        return None;
    }
    raw.parse::<u16>().ok().filter(|p| *p > 0)
}

fn prev_boundary(s: &str, index: usize) -> usize {
    s[..index.min(s.len())]
        .chars()
        .next_back()
        .map(|c| index - c.len_utf8())
        .unwrap_or(0)
}

fn next_boundary(s: &str, index: usize) -> usize {
    s[index.min(s.len())..]
        .chars()
        .next()
        .map(|c| index + c.len_utf8())
        .unwrap_or(s.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled() -> FormScreen {
        FormScreen::new_edit(&TunnelConfig {
            name: "db".into(),
            group: Some("prod".into()),
            tunnel_type: "local".into(),
            local_port: 3307,
            ssh_host: "db.example.com".into(),
            ssh_port: 22,
            ssh_user: "deploy".into(),
            ssh_key: String::new(),
            remote_host: "localhost".into(),
            remote_port: 3306,
            enabled: true,
        })
    }

    #[test]
    fn valid_form_produces_config() {
        let mut form = filled();
        let cfg = form.validate().expect("form harus valid");
        assert_eq!(cfg.name, "db");
        assert_eq!(cfg.local_port, 3307);
        assert_eq!(cfg.remote_port, 3306);
        assert_eq!(cfg.group.as_deref(), Some("prod"));
        assert!(cfg.enabled);
    }

    #[test]
    fn missing_name_is_reported_and_marked() {
        let mut form = filled();
        form.fields[0].buffer.clear();
        let err = form.validate().unwrap_err();
        assert!(err.contains("Name"), "{err}");
        assert!(form.fields[0].invalid);
    }

    #[test]
    fn invalid_port_is_reported() {
        let mut form = filled();
        let idx = form
            .fields
            .iter()
            .position(|f| f.id == FieldId::LocalPort)
            .unwrap();
        form.fields[idx].buffer = "70000".into();
        let err = form.validate().unwrap_err();
        assert!(err.contains("Local Port"), "{err}");
        assert!(form.fields[idx].invalid);
    }

    #[test]
    fn dynamic_hides_remote_fields_and_skips_them_in_navigation() {
        let mut form = filled();
        let type_idx = form
            .fields
            .iter()
            .position(|f| f.id == FieldId::Type)
            .unwrap();
        // Pindah ke field Type lalu cycle ke "dynamic".
        let visible = form.visible_indices();
        form.active = visible.iter().position(|&i| i == type_idx).unwrap();
        form.cycle(true); // remote
        form.cycle(true); // dynamic
        assert_eq!(form.type_value(), "dynamic");

        let visible = form.visible_indices();
        assert!(visible
            .iter()
            .all(|&i| !matches!(form.fields[i].id, FieldId::RemoteHost | FieldId::RemotePort)));
        assert_eq!(visible.len(), form.fields.len() - 2);

        let cfg = form.validate().expect("dynamic tidak butuh remote");
        assert_eq!(cfg.remote_port, 0);
    }

    #[test]
    fn toggle_field_flips_on_cycle() {
        let mut form = filled();
        let idx = form
            .fields
            .iter()
            .position(|f| f.id == FieldId::AutoStart)
            .unwrap();
        form.active = form.visible_indices().iter().position(|&i| i == idx).unwrap();
        form.cycle(true);
        assert!(!form.validate().unwrap().enabled);
    }

    #[test]
    fn text_editing_respects_char_boundaries() {
        let mut form = FormScreen::new_add();
        form.input_char('a');
        form.input_char('é');
        form.input_char('b');
        assert_eq!(form.fields[0].buffer, "aéb");
        form.cursor_left();
        form.backspace();
        assert_eq!(form.fields[0].buffer, "ab");
        form.cursor_home();
        form.delete();
        assert_eq!(form.fields[0].buffer, "b");
    }

    #[test]
    fn select_field_ignores_typing() {
        let mut form = filled();
        let type_idx = form
            .fields
            .iter()
            .position(|f| f.id == FieldId::Type)
            .unwrap();
        form.active = form.visible_indices().iter().position(|&i| i == type_idx).unwrap();
        form.input_char('x');
        assert_eq!(form.type_value(), "local");
    }
}
