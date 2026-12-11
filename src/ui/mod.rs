//! Layout utama: header, sidebar grup, list tunnel, panel detail/log,
//! baris status, dan baris hint kontekstual.

pub mod theme;

use crate::app::{format_duration, App, BottomPane, Command, Focus, LogEntry, TunnelSnapshot};
use crate::tunnel::TunnelStatus;
use ratatui::{
    layout::{Alignment, Constraint, Flex, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, Borders, Cell, HighlightSpacing, List, ListItem, Paragraph, Row, Scrollbar,
        ScrollbarOrientation, ScrollbarState, Table, Wrap,
    },
    Frame,
};

// ── helper ──────────────────────────────────────────────────────────

pub fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

pub fn rect_contains(rect: Rect, x: u16, y: u16) -> bool {
    x >= rect.x
        && x < rect.x.saturating_add(rect.width)
        && y >= rect.y
        && y < rect.y.saturating_add(rect.height)
}

fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut out: String = text.chars().take(width.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn spans_width(spans: &[Span<'static>]) -> usize {
    spans.iter().map(|s| s.content.chars().count()).sum()
}

fn truncate_spans(spans: Vec<Span<'static>>, width: usize) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    let mut used = 0usize;
    for span in spans {
        let len = span.content.chars().count();
        if used + len <= width {
            used += len;
            out.push(span);
            continue;
        }
        let remaining = width.saturating_sub(used);
        if remaining > 0 {
            let text = truncate(&span.content, remaining);
            let style = span.style;
            out.push(Span::styled(text, style));
        }
        break;
    }
    out
}

/// Render satu baris dengan bagian kiri dan kanan (kanan rata tepi).
fn render_split(f: &mut Frame, area: Rect, left: Vec<Span<'static>>, right: Vec<Span<'static>>) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = area.width as usize;
    let right_w = spans_width(&right);
    let mut spans = truncate_spans(left, width.saturating_sub(right_w + 1));
    let used = spans_width(&spans);
    let pad = width.saturating_sub(used + right_w);
    if pad > 0 {
        spans.push(Span::raw(" ".repeat(pad)));
    }
    spans.extend(right);
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

// ── layout ──────────────────────────────────────────────────────────

pub fn render(app: &mut App, f: &mut Frame) {
    let area = f.area();

    let detail_h: u16 = if area.height >= 30 {
        6
    } else if area.height >= 22 {
        5
    } else if area.height >= 14 {
        4
    } else {
        0
    };

    let mut constraints = vec![Constraint::Length(1), Constraint::Min(3)];
    if detail_h > 0 {
        constraints.push(Constraint::Length(detail_h));
    }
    constraints.push(Constraint::Length(1));
    constraints.push(Constraint::Length(1));
    let rows = Layout::vertical(constraints).split(area);

    let header_area = rows[0];
    let body_area = rows[1];
    let mut idx = 2;
    let detail_area = if detail_h > 0 {
        let a = rows[idx];
        idx += 1;
        Some(a)
    } else {
        None
    };
    let status_area = rows[idx];
    let hints_area = rows[idx + 1];

    let sidebar_visible = area.width >= 70;
    let (sidebar_area, list_area) = if sidebar_visible {
        let cols = Layout::horizontal([Constraint::Length(sidebar_width(area.width)), Constraint::Min(20)])
            .split(body_area);
        (Some(cols[0]), cols[1])
    } else {
        (None, body_area)
    };

    render_header(app, f, header_area);

    match sidebar_area {
        Some(a) => render_sidebar(app, f, a),
        None => app.sidebar_rect = Rect::new(0, 0, 0, 0),
    }

    render_list(app, f, list_area, sidebar_visible);

    if let Some(a) = detail_area {
        render_bottom(app, f, a);
    }

    render_status(app, f, status_area);
    render_hints(app, f, hints_area);

    app.render_overlay(area, f);
}

fn sidebar_width(total_width: u16) -> u16 {
    (total_width / 4).clamp(18, 26)
}

// ── header ──────────────────────────────────────────────────────────

fn render_header(app: &App, f: &mut Frame, area: Rect) {
    let mut running = 0;
    let mut retrying = 0;
    let mut stopped = 0;
    for snap in &app.snapshots {
        match snap.status {
            TunnelStatus::Running => running += 1,
            TunnelStatus::Reconnecting { .. } => retrying += 1,
            TunnelStatus::Stopped => stopped += 1,
        }
    }

    let left = vec![
        Span::styled(" STM15 ", theme::accent_bold()),
        Span::styled(" SSH Tunnel Manager ", theme::dim()),
    ];
    let right = vec![
        Span::styled(
            format!("● {running} "),
            Style::default().fg(theme::OK).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("↻ {retrying} "),
            Style::default().fg(theme::WARN).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("◆ {stopped} "), theme::dim()),
        Span::styled(format!("/ {} ", app.snapshots.len()), theme::dim()),
    ];
    render_split(f, area, left, right);
}

// ── sidebar grup ────────────────────────────────────────────────────

fn group_item(name: &str, running: usize, total: usize, width: u16, is_all: bool) -> ListItem<'static> {
    let avail = width.saturating_sub(2) as usize;
    let counts = format!("{running}/{total}");
    let name_w = avail.saturating_sub(counts.chars().count() + 1);
    let name = truncate(name, name_w);
    let name_style = if is_all {
        theme::accent_bold()
    } else {
        Style::default().fg(theme::GROUP)
    };
    ListItem::new(Line::from(vec![
        Span::styled(format!("{name:<name_w$}"), name_style),
        Span::styled(format!(" {counts}"), theme::dim()),
    ]))
}

fn render_sidebar(app: &mut App, f: &mut Frame, area: Rect) {
    let focused = app.focus == Focus::Sidebar;
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme::border(focused))
        .title(Span::styled(" Groups ", theme::title(focused)));
    let inner = block.inner(area);

    let (all_running, all_total) = app.group_counts(None);
    let mut items = vec![group_item("All", all_running, all_total, inner.width, true)];
    let groups = app.groups.clone();
    for g in &groups {
        let (running, total) = app.group_counts(Some(g));
        items.push(group_item(g, running, total, inner.width, false));
    }

    let list = List::new(items)
        .highlight_style(if focused {
            theme::selected()
        } else {
            theme::selected_idle()
        })
        .highlight_symbol("▸ ")
        .highlight_spacing(HighlightSpacing::Always);

    f.render_stateful_widget(list, inner, &mut app.group_state);
    app.sidebar_rect = inner;
    f.render_widget(block, area);
}

// ── list tunnel ─────────────────────────────────────────────────────

fn tunnel_row(snap: &TunnelSnapshot, show_ssh: bool, show_state: bool) -> Row<'static> {
    let mut cells = vec![
        Cell::from(Span::styled(
            snap.status.symbol().to_string(),
            Style::default().fg(theme::status_color(&snap.status)),
        )),
        Cell::from(snap.config.name.clone()),
    ];

    let forward = snap.forward();
    let (tag, rest) = match forward.split_once(' ') {
        Some((tag, rest)) => (tag.to_string(), rest.to_string()),
        None => (forward.clone(), String::new()),
    };
    cells.push(Cell::from(Line::from(vec![
        Span::styled(tag, theme::accent_bold()),
        Span::styled(format!(" {rest}"), theme::value()),
    ])));

    if show_ssh {
        cells.push(Cell::from(Span::styled(snap.ssh_target(), theme::dim())));
    }

    if show_state {
        let mut spans = vec![Span::styled(
            snap.state_label(),
            Style::default().fg(theme::status_color(&snap.status)),
        )];
        if !snap.error.is_empty() {
            spans.push(Span::styled(" !", theme::error().add_modifier(Modifier::BOLD)));
        }
        cells.push(Cell::from(Line::from(spans)));
    }

    Row::new(cells)
}

fn render_list(app: &mut App, f: &mut Frame, area: Rect, sidebar_visible: bool) {
    let focused = app.focus == Focus::List;

    let group = app.selected_group_name().map(|s| s.to_string());
    let (running, total) = app.group_counts(group.as_deref());
    let title = match &group {
        Some(g) => format!(" {g} · {running}/{total} running "),
        None => format!(" All tunnels · {running}/{total} running "),
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme::border(focused))
        .title(Span::styled(title, theme::title(focused)));
    let inner = block.inner(area);

    let show_ssh = inner.width >= 84;
    let show_state = inner.width >= 60;

    let mut header_cells = vec![Cell::from(""), Cell::from("Name"), Cell::from("Forward")];
    if show_ssh {
        header_cells.push(Cell::from("SSH"));
    }
    if show_state {
        header_cells.push(Cell::from("State"));
    }

    let widths: Vec<Constraint> = match (show_ssh, show_state) {
        (true, true) => vec![
            Constraint::Length(1),
            Constraint::Min(14),
            Constraint::Length(30),
            Constraint::Min(18),
            Constraint::Length(14),
        ],
        (false, true) => vec![
            Constraint::Length(1),
            Constraint::Min(14),
            Constraint::Min(20),
            Constraint::Length(14),
        ],
        _ => vec![
            Constraint::Length(1),
            Constraint::Min(10),
            Constraint::Min(14),
        ],
    };

    let rows: Vec<Row> = app
        .visible
        .iter()
        .filter_map(|&i| app.snapshots.get(i))
        .map(|snap| tunnel_row(snap, show_ssh, show_state))
        .collect();

    let table = Table::new(rows, widths)
        .header(Row::new(header_cells).style(theme::header()))
        .highlight_style(if focused {
            theme::selected()
        } else {
            theme::selected_idle()
        })
        .highlight_symbol("")
        .column_spacing(1)
        // Legacy membuat kolom Min ikut melebar mengisi sisa area; default
        // (Flex::Start) menyisakan ruang kosong di kanan tabel.
        .flex(Flex::Legacy);

    f.render_stateful_widget(table, inner, &mut app.list_state);

    let rows_area = Rect::new(
        inner.x,
        inner.y.saturating_add(1),
        inner.width,
        inner.height.saturating_sub(1),
    );
    app.list_rect = rows_area;
    app.list_page = rows_area.height.max(1) as usize;

    if app.visible.is_empty() {
        let msg = if !app.filter.is_empty() {
            " Tidak ada tunnel yang cocok dengan filter "
        } else if !sidebar_visible && app.snapshots.is_empty() {
            " Belum ada tunnel — tekan a untuk menambah "
        } else {
            " Belum ada tunnel di grup ini — tekan a untuk menambah "
        };
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(msg, theme::dim())))
                .alignment(Alignment::Center),
            rows_area,
        );
    }

    if app.visible.len() > rows_area.height as usize {
        let mut sb_state = ScrollbarState::new(app.visible.len())
            .position(app.list_state.offset())
            .viewport_content_length(rows_area.height as usize);
        f.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .style(theme::dim()),
            area,
            &mut sb_state,
        );
    }

    f.render_widget(block, area);
}

// ── panel bawah: detail / log ───────────────────────────────────────

fn render_bottom(app: &App, f: &mut Frame, area: Rect) {
    let (title, hint) = match app.bottom {
        BottomPane::Detail => (" Detail ", " l: log "),
        BottomPane::Log => (" Log ", " l: detail "),
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme::border(false))
        .title(Span::styled(title, theme::title(false)))
        .title_bottom(Span::styled(hint, theme::dim()));
    let inner = block.inner(area);

    match app.bottom {
        BottomPane::Detail => render_detail(app, f, inner),
        BottomPane::Log => render_log(app, f, inner),
    }

    f.render_widget(block, area);
}

fn render_detail(app: &App, f: &mut Frame, area: Rect) {
    let lines: Vec<Line<'static>> = match app.focus {
        Focus::Sidebar => {
            let group = app.selected_group_name().map(|s| s.to_string());
            let (running, total) = app.group_counts(group.as_deref());
            let name = group.clone().unwrap_or_else(|| "All tunnels".into());

            let mut ports: Vec<u16> = app
                .snapshots
                .iter()
                .filter(|s| group.as_deref().is_none_or(|g| s.group() == g))
                .map(|s| s.config.local_port)
                .filter(|p| *p > 0)
                .collect();
            ports.sort_unstable();
            ports.dedup();
            let ports_text = if ports.is_empty() {
                "tidak ada port".to_string()
            } else {
                ports
                    .iter()
                    .take(12)
                    .map(|p| p.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            };

            vec![
                Line::from(vec![
                    Span::styled(name, theme::accent_bold()),
                    Span::styled(format!(" · {running}/{total} running"), theme::value()),
                    Span::styled(
                        format!(" · {} berhenti", total.saturating_sub(running)),
                        theme::dim(),
                    ),
                ]),
                Line::from(vec![
                    Span::styled("port lokal: ", theme::label()),
                    Span::styled(ports_text, theme::value()),
                ]),
                Line::from(Span::styled(
                    "s start · x stop · r restart · Tab untuk masuk ke list",
                    theme::dim(),
                )),
            ]
        }
        Focus::List => match app.selected_snapshot() {
            Some(snap) => {
                let auto = if snap.config.enabled { "on" } else { "off" };
                let mut lines = vec![
                    Line::from(vec![
                        Span::styled(snap.config.name.clone(), theme::accent_bold()),
                        Span::styled(format!(" · {}", snap.group()), theme::dim()),
                        Span::styled(format!(" · {}", snap.config.tunnel_type), theme::value()),
                        Span::styled(format!(" · {}", snap.state_label()), theme::value()),
                        Span::styled(format!(" · auto-start {auto}"), theme::dim()),
                    ]),
                    Line::from(vec![
                        Span::styled(snap.forward(), theme::value()),
                        Span::styled(" via ", theme::label()),
                        Span::styled(snap.ssh_target(), theme::value()),
                    ]),
                ];
                if snap.error.is_empty() {
                    lines.push(Line::from(Span::styled("tanpa error", theme::dim())));
                } else {
                    lines.push(Line::from(vec![
                        Span::styled("error: ", theme::error()),
                        Span::styled(snap.error.clone(), theme::error()),
                    ]));
                }
                // Perintah lengkap ditaruh paling akhir: panjang dan mudah
                // terpotong, jadi tidak boleh menggeser info penting.
                lines.push(Line::from(vec![
                    Span::styled("$ ", theme::dim()),
                    Span::styled(snap.ssh_command(), theme::dim()),
                ]));
                lines
            }
            None => vec![Line::from(Span::styled(
                " Tidak ada tunnel terpilih ",
                theme::dim(),
            ))],
        },
    };

    f.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }),
        area,
    );
}

fn log_line(entry: &LogEntry) -> Line<'static> {
    let style = Style::default().fg(theme::level_color(entry.level));
    Line::from(vec![
        Span::styled(
            format!("{:>6} ", format_duration(entry.at.elapsed())),
            theme::dim(),
        ),
        Span::styled(format!("{} ", theme::level_symbol(entry.level)), style),
        Span::styled(entry.message.clone(), theme::value()),
    ])
}

fn render_log(app: &App, f: &mut Frame, area: Rect) {
    if app.log.is_empty() {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(" Belum ada aktivitas ", theme::dim()))),
            area,
        );
        return;
    }

    let viewport = area.height as usize;
    let start = app.log.len().saturating_sub(viewport);
    let lines: Vec<Line<'static>> = app.log[start..].iter().map(log_line).collect();
    f.render_widget(Paragraph::new(lines), area);
}

// ── status ──────────────────────────────────────────────────────────

fn render_status(app: &App, f: &mut Frame, area: Rect) {
    let left: Vec<Span<'static>> = match &app.toast {
        Some(toast) => vec![
            Span::styled(
                format!(" {} ", theme::level_symbol(toast.level)),
                Style::default()
                    .fg(theme::level_color(toast.level))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(toast.message.clone(), theme::value()),
        ],
        None if app.filter_editing || !app.filter.is_empty() => {
            let caret = if app.filter_editing { "▏" } else { "" };
            vec![
                Span::styled(" filter ", theme::key()),
                Span::styled(format!(" {}{} ", app.filter, caret), theme::value()),
            ]
        }
        None => vec![Span::styled(
            format!(
                " {} tunnel · {} grup ",
                app.snapshots.len(),
                app.groups.len()
            ),
            theme::dim(),
        )],
    };

    let focus_label = match app.focus {
        Focus::Sidebar => "grup",
        Focus::List => "list",
    };
    let right = vec![Span::styled(
        format!(
            " {} dari {} · fokus: {focus_label} ",
            app.visible.len(),
            app.snapshots.len()
        ),
        theme::dim(),
    )];

    render_split(f, area, left, right);
}

// ── hint kontekstual ────────────────────────────────────────────────

#[derive(Clone, Copy)]
struct Hint {
    key: &'static str,
    label: &'static str,
    cmd: Command,
    /// Hint yang tidak boleh dibuang saat layar sempit (bantuan selalu ada).
    keep: bool,
}

fn hint_width(h: &Hint) -> usize {
    // " key " + "label " + 1 spasi pemisah
    h.key.chars().count() + h.label.chars().count() + 4
}

fn hints_for(app: &App) -> Vec<Hint> {
    if app.filter_editing {
        return vec![
            Hint {
                key: "ketik",
                label: "saring",
                cmd: Command::StartFilter,
                keep: true,
            },
            Hint {
                key: "Enter",
                label: "selesai",
                cmd: Command::StartFilter,
                keep: true,
            },
            Hint {
                key: "Esc",
                label: "bersihkan",
                cmd: Command::ClearFilter,
                keep: true,
            },
            Hint {
                key: "?",
                label: "help",
                cmd: Command::Help,
                keep: true,
            },
        ];
    }

    let mut hints = Vec::new();
    match app.focus {
        Focus::Sidebar => {
            let all = app.selected_group_name().is_none();
            let (start, stop, restart) = if all {
                ("start all", "stop all", "restart all")
            } else {
                ("start grup", "stop grup", "restart grup")
            };
            hints.push(Hint {
                key: "s",
                label: start,
                cmd: Command::Start,
                keep: false,
            });
            hints.push(Hint {
                key: "x",
                label: stop,
                cmd: Command::Stop,
                keep: false,
            });
            hints.push(Hint {
                key: "r",
                label: restart,
                cmd: Command::Restart,
                keep: false,
            });
            hints.push(Hint {
                key: "Tab",
                label: "list",
                cmd: Command::FocusList,
                keep: false,
            });
        }
        Focus::List => {
            if app.selected_tunnel_index().is_some() {
                hints.push(Hint {
                    key: "s",
                    label: "start",
                    cmd: Command::Start,
                    keep: false,
                });
                hints.push(Hint {
                    key: "x",
                    label: "stop",
                    cmd: Command::Stop,
                    keep: false,
                });
                hints.push(Hint {
                    key: "r",
                    label: "restart",
                    cmd: Command::Restart,
                    keep: false,
                });
                hints.push(Hint {
                    key: "e",
                    label: "edit",
                    cmd: Command::Edit,
                    keep: false,
                });
                hints.push(Hint {
                    key: "d",
                    label: "hapus",
                    cmd: Command::Delete,
                    keep: false,
                });
            }
            hints.push(Hint {
                key: "Tab",
                label: "grup",
                cmd: Command::FocusSidebar,
                keep: false,
            });
        }
    }

    hints.push(Hint {
        key: "a",
        label: "tambah",
        cmd: Command::Add,
        keep: false,
    });
    hints.push(Hint {
        key: "i",
        label: "import",
        cmd: Command::Import,
        keep: false,
    });
    hints.push(Hint {
        key: "/",
        label: "filter",
        cmd: Command::StartFilter,
        keep: false,
    });
    hints.push(Hint {
        key: "h",
        label: "health",
        cmd: Command::Health,
        keep: false,
    });
    hints.push(Hint {
        key: "l",
        label: "log",
        cmd: Command::ToggleLog,
        keep: false,
    });
    hints.push(Hint {
        key: "?",
        label: "help",
        cmd: Command::Help,
        keep: true,
    });
    hints.push(Hint {
        key: "q",
        label: "quit",
        cmd: Command::Quit,
        keep: false,
    });

    hints
}

/// Buang hint dari belakang sampai muat; hint `keep` (bantuan) dipertahankan
/// sebisa mungkin.
fn fit_hints(hints: Vec<Hint>, available: usize) -> Vec<Hint> {
    let total = |hs: &[Hint]| hs.iter().map(hint_width).sum::<usize>();
    let mut chosen = hints;
    if total(&chosen) <= available {
        return chosen;
    }
    let mut i = chosen.len();
    while i > 0 && total(&chosen) > available {
        i -= 1;
        if !chosen[i].keep {
            chosen.remove(i);
        }
    }
    chosen
}

fn render_hints(app: &mut App, f: &mut Frame, area: Rect) {
    app.hint_rects.clear();
    if area.width == 0 || area.height == 0 {
        return;
    }

    let available = area.width as usize;
    let chosen = fit_hints(hints_for(app), available);

    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut x = area.x;
    let mut budget = area.width;

    for (i, h) in chosen.iter().enumerate() {
        let key_text = format!(" {} ", h.key);
        let label_text = format!("{} ", h.label);
        let w = (key_text.chars().count() + label_text.chars().count()) as u16;
        if w > budget {
            break;
        }
        spans.push(Span::styled(key_text, theme::key()));
        spans.push(Span::styled(label_text, theme::hint()));
        app.hint_rects.push((Rect::new(x, area.y, w, 1), h.cmd));
        x += w;
        budget -= w;

        if i + 1 < chosen.len() && budget >= 1 {
            spans.push(Span::raw(" "));
            x += 1;
            budget -= 1;
        }
    }

    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hint(key: &'static str, label: &'static str, keep: bool) -> Hint {
        Hint {
            key,
            label,
            cmd: Command::Help,
            keep,
        }
    }

    #[test]
    fn truncate_adds_ellipsis() {
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
        assert_eq!(truncate("abc", 0), "");
    }

    #[test]
    fn fit_keeps_help_and_drops_from_the_end() {
        let hints = vec![
            hint("s", "start", false),
            hint("x", "stop", false),
            hint("q", "quit", false),
            hint("?", "help", true),
        ];
        let fitted = fit_hints(hints, 20);
        assert!(fitted.iter().any(|h| h.key == "?"));
        assert!(!fitted.iter().any(|h| h.key == "q"));
    }

    #[test]
    fn fit_returns_everything_when_there_is_room() {
        let hints = vec![hint("s", "start", false), hint("?", "help", true)];
        assert_eq!(fit_hints(hints, 200).len(), 2);
    }

    #[test]
    fn truncate_spans_respects_budget() {
        let spans = vec![
            Span::raw("abc"),
            Span::raw("defgh"),
            Span::raw("ij"),
        ];
        let out = truncate_spans(spans, 5);
        let width: usize = out.iter().map(|s| s.content.chars().count()).sum();
        assert!(width <= 5);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn centered_rect_stays_inside_area() {
        let area = Rect::new(0, 0, 40, 20);
        let r = centered_rect(area, 100, 100);
        assert_eq!(r, area);
        let r = centered_rect(area, 10, 4);
        assert_eq!(r, Rect::new(15, 8, 10, 4));
    }

    #[test]
    fn rect_contains_is_half_open() {
        let r = Rect::new(2, 2, 3, 2);
        assert!(rect_contains(r, 2, 2));
        assert!(rect_contains(r, 4, 3));
        assert!(!rect_contains(r, 5, 3));
        assert!(!rect_contains(r, 2, 4));
    }

    #[test]
    fn sidebar_width_is_clamped() {
        assert_eq!(sidebar_width(60), 18);
        assert_eq!(sidebar_width(120), 26);
        assert_eq!(sidebar_width(100), 25);
    }
}
