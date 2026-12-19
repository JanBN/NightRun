//! Virtualized Ports Table view with multi-column sorting, instant search,
//! quick filter chips, newly-appeared port highlights, inline hover actions,
//! keyboard navigation, and right-click context menu.
use crate::fonts::semibold;
use crate::theme::{Palette, Radius, TextSize};
use crate::widgets::{self, Icon, Pointer as _};
use egui::{Color32, FontId, Frame, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use nightrun_core::model::{
    FilterState, PortEntry, PortKey, ProtoFilter, RefreshInterval, SortColumn, SortDir, TcpState,
};

pub enum PortsAction {
    Select(PortKey),
    Inspect(PortKey),
    Kill { entry: PortEntry, tree: bool },
    OpenBrowser(String),
    CopyText { label: &'static str, text: String },
    OpenFolder(String),
    OpenTerminal(String),
    TogglePin(u16),
    AddAsService(PortEntry),
    ExportCsv,
    ExportJson,
    ToggleInspector,
    RefreshNow,
    TogglePause,
    SetRefreshInterval(RefreshInterval),
}

#[derive(Clone, Copy)]
struct ColSpec {
    col: SortColumn,
    label: &'static str,
    width: f32,
}

const COLUMNS: &[ColSpec] = &[
    ColSpec { col: SortColumn::Port, label: "PORT", width: 92.0 },
    ColSpec { col: SortColumn::Protocol, label: "PROTO", width: 78.0 },
    ColSpec { col: SortColumn::State, label: "STATE", width: 108.0 },
    ColSpec { col: SortColumn::LocalAddr, label: "LOCAL ADDRESS", width: 130.0 },
    ColSpec { col: SortColumn::RemoteAddr, label: "REMOTE", width: 112.0 },
    ColSpec { col: SortColumn::Process, label: "PROCESS", width: 165.0 },
    ColSpec { col: SortColumn::Pid, label: "PID", width: 64.0 },
    ColSpec { col: SortColumn::Cpu, label: "CPU", width: 58.0 },
    ColSpec { col: SortColumn::Memory, label: "RAM", width: 72.0 },
    ColSpec { col: SortColumn::Hint, label: "PROJECT / COMMAND", width: 220.0 },
];

pub fn show(
    ui: &mut Ui,
    filtered: &[&PortEntry],
    total_count: usize,
    filter: &mut FilterState,
    selected: Option<&PortKey>,
    focus_search: &mut bool,
    compact: bool,
    show_inspector: bool,
    refresh_interval: RefreshInterval,
    actions: &mut Vec<PortsAction>,
) {
    let p = Palette::of(ui);
    let row_h = if compact { 23.0 } else { 29.0 };

    // Toolbar: Search bar + filter chips + Export buttons
    Frame::new()
        .fill(p.panel_bg)
        .inner_margin(Margin::symmetric(12, 8))
        .stroke(Stroke::new(1.0, p.border))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);

                // Search box
                let te = widgets::clearable_text_edit(
                    ui,
                    &mut filter.query,
                    Some(260.0),
                    |te| te.hint_text("Search port, process, PID, cmdline… (Ctrl+F)"),
                );
                if *focus_search {
                    te.request_focus();
                    *focus_search = false;
                }

                // Quick filter chips
                if widgets::filter_chip(ui, "Dev Only", filter.dev_only, Some(p.added))
                    .on_hover_text("Hide Windows system noise (svchost, lsass, ephemeral ports)")
                    .clicked()
                {
                    filter.dev_only = !filter.dev_only;
                }
                if widgets::filter_chip(ui, "Listening", filter.listening_only, Some(p.accent))
                    .on_hover_text("Show only listening/bound endpoints")
                    .clicked()
                {
                    filter.listening_only = !filter.listening_only;
                }
                if widgets::filter_chip(
                    ui,
                    &format!("Pinned ({})", filter.pinned_ports.len()),
                    filter.pinned_only,
                    Some(p.modified),
                )
                .on_hover_text("Show only pinned/favorite ports")
                .clicked()
                {
                    filter.pinned_only = !filter.pinned_only;
                }

                // Protocol segmented filter
                let proto_items: Vec<(ProtoFilter, &str)> = ProtoFilter::ALL
                    .iter()
                    .map(|&pf| (pf, pf.label()))
                    .collect();
                if let Some(pf) = widgets::segmented(ui, filter.protocol, &proto_items) {
                    filter.protocol = pf;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::icon_button_tinted(
                        ui,
                        Icon::SidebarRight,
                        "Toggle Process Inspector (Ctrl+I)",
                        None,
                        show_inspector,
                    )
                    .clicked()
                    {
                        actions.push(PortsAction::ToggleInspector);
                    }

                    egui::ComboBox::from_id_salt("ports-refresh-interval-combo")
                        .width(74.0)
                        .selected_text(refresh_interval.label())
                        .show_ui(ui, |ui| {
                            for interval in RefreshInterval::ALL {
                                if ui
                                    .selectable_label(refresh_interval == interval, interval.label())
                                    .pointer()
                                    .clicked()
                                {
                                    actions.push(PortsAction::SetRefreshInterval(interval));
                                }
                            }
                        });

                    let paused = refresh_interval == RefreshInterval::Paused;
                    if widgets::icon_button_tinted(
                        ui,
                        if paused { Icon::Play } else { Icon::Pause },
                        if paused {
                            "Resume auto-refresh"
                        } else {
                            "Pause auto-refresh"
                        },
                        if paused { Some(p.modified) } else { None },
                        paused,
                    )
                    .clicked()
                    {
                        actions.push(PortsAction::TogglePause);
                    }

                    if widgets::icon_button(ui, Icon::Refresh, "Refresh ports now (F5 / Ctrl+R)")
                        .clicked()
                    {
                        actions.push(PortsAction::RefreshNow);
                    }

                    if widgets::icon_button(ui, Icon::Download, "Export filtered ports as CSV")
                        .clicked()
                    {
                        actions.push(PortsAction::ExportCsv);
                    }
                    ui.menu_button("Export", |ui| {
                        if ui.button("Export as CSV…").pointer().clicked() {
                            actions.push(PortsAction::ExportCsv);
                            ui.close();
                        }
                        if ui.button("Export as JSON…").pointer().clicked() {
                            actions.push(PortsAction::ExportJson);
                            ui.close();
                        }
                    });
                    ui.label(
                        RichText::new(format!("{} / {}", filtered.len(), total_count))
                            .font(FontId::monospace(TextSize::XS))
                            .color(p.text_dim),
                    );
                });
            });
        });

    // Header row
    let avail_w = ui.available_width();
    let fixed_sum: f32 = COLUMNS.iter().take(COLUMNS.len() - 1).map(|c| c.width).sum();
    let last_w = (avail_w - fixed_sum - 16.0).max(160.0);

    let (header_rect, _) = ui.allocate_exact_size(vec2(avail_w, 26.0), Sense::hover());
    ui.painter().rect_filled(header_rect, 0.0, p.panel_bg);
    ui.painter().line_segment(
        [
            pos2(header_rect.left(), header_rect.bottom()),
            pos2(header_rect.right(), header_rect.bottom()),
        ],
        Stroke::new(1.0, p.border),
    );

    let mut hx = header_rect.left() + 8.0;
    for (idx, col) in COLUMNS.iter().enumerate() {
        let w = if idx == COLUMNS.len() - 1 { last_w } else { col.width };
        let cell_rect = Rect::from_min_size(pos2(hx, header_rect.top()), vec2(w, header_rect.height()));
        let resp = ui.interact(cell_rect, ui.scope_id().with(("hdr", idx)), Sense::click());
        let is_sorted = filter.sort_col == col.col;
        if resp.hovered() {
            ui.painter().rect_filled(cell_rect, 0.0, p.hover.gamma_multiply(0.5));
        }
        let fg = if is_sorted { p.accent } else { p.text_dim };
        let label = if is_sorted {
            let arrow = match filter.sort_dir {
                SortDir::Asc => " ↑",
                SortDir::Desc => " ↓",
            };
            format!("{}{arrow}", col.label)
        } else {
            col.label.to_string()
        };
        let galley = ui.painter().layout_no_wrap(label, semibold(10.5), fg);
        ui.painter().galley(
            pos2(cell_rect.left() + 4.0, cell_rect.center().y - galley.size().y / 2.0),
            galley,
            fg,
        );
        if resp.pointer().clicked() {
            if is_sorted {
                filter.sort_dir = filter.sort_dir.toggle();
            } else {
                filter.sort_col = col.col;
                filter.sort_dir = match col.col {
                    SortColumn::Cpu | SortColumn::Memory => SortDir::Desc,
                    _ => SortDir::Asc,
                };
            }
        }
        hx += w;
    }

    // Empty state
    if filtered.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(48.0);
                ui.label(
                    RichText::new("No ports match the current filters.")
                        .font(semibold(TextSize::LG))
                        .color(p.text_dim),
                );
                ui.add_space(6.0);
                if ui.button("Reset Filters").pointer().clicked() {
                    filter.query.clear();
                    filter.dev_only = false;
                    filter.pinned_only = false;
                    filter.protocol = ProtoFilter::All;
                    filter.listening_only = true;
                }
            });
        });
        return;
    }

    // Virtualized body
    let body_bg = p.bg;
    let body_rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(body_rect, 0.0, body_bg);

    egui::ScrollArea::vertical()
        .id_salt("ports-virtual-scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, filtered.len(), |ui, row_range| {
            for row_idx in row_range {
                let entry = filtered[row_idx];
                let entry_key = entry.key();
                let is_selected = selected.is_some_and(|s| s == &entry_key);
                let is_pinned = filter.pinned_ports.contains(&entry.local_port);

                let (row_rect, resp) =
                    ui.allocate_exact_size(vec2(avail_w, row_h), Sense::click());

                let bg = if is_selected {
                    p.selected
                } else if entry.is_new {
                    p.added.gamma_multiply(0.16)
                } else if resp.hovered() {
                    p.hover.gamma_multiply(0.75)
                } else if row_idx % 2 == 1 {
                    p.row_alt
                } else {
                    p.bg
                };
                ui.painter().rect_filled(row_rect, 0.0, bg);
                if is_selected {
                    ui.painter().rect_filled(
                        Rect::from_min_size(row_rect.min, vec2(3.0, row_rect.height())),
                        0.0,
                        p.accent,
                    );
                } else if entry.is_new {
                    ui.painter().rect_filled(
                        Rect::from_min_size(row_rect.min, vec2(3.0, row_rect.height())),
                        0.0,
                        p.added,
                    );
                }

                let mut cx = row_rect.left() + 8.0;
                let cy = row_rect.center().y;
                let mono = FontId::monospace(if compact { 11.5 } else { TextSize::SM });
                let body_font = FontId::proportional(if compact { 11.5 } else { TextSize::SM });

                // 0: PORT + Pin dot
                let w0 = COLUMNS[0].width;
                if is_pinned {
                    let pin_r = Rect::from_center_size(pos2(cx + 8.0, cy), vec2(11.0, 11.0));
                    widgets::paint_icon(ui.painter(), pin_r, Icon::PinFilled, p.modified);
                }
                let port_x = cx + if is_pinned { 18.0 } else { 4.0 };
                let port_color = if entry.is_dev { p.accent } else { p.text };
                let port_g = ui.painter().layout_no_wrap(
                    entry.local_port.to_string(),
                    semibold(if compact { 12.0 } else { TextSize::MD }),
                    port_color,
                );
                ui.painter().galley(
                    pos2(port_x, cy - port_g.size().y / 2.0),
                    port_g,
                    port_color,
                );
                cx += w0;

                // 1: PROTO + v4/v6 badge
                let w1 = COLUMNS[1].width;
                let proto_bg = if entry.protocol == nightrun_core::model::Protocol::Tcp {
                    p.accent.gamma_multiply(0.16)
                } else {
                    p.conflict.gamma_multiply(0.16)
                };
                let proto_fg = if entry.protocol == nightrun_core::model::Protocol::Tcp {
                    p.accent
                } else {
                    p.conflict
                };
                let pw = widgets::paint_badge(
                    ui.painter(),
                    pos2(cx + 2.0, cy),
                    entry.protocol.as_str(),
                    proto_bg,
                    proto_fg,
                );
                let v_g = ui.painter().layout_no_wrap(
                    entry.ip_version.short().to_string(),
                    FontId::monospace(10.0),
                    p.text_dim,
                );
                ui.painter().galley(
                    pos2(cx + pw + 6.0, cy - v_g.size().y / 2.0),
                    v_g,
                    p.text_dim,
                );
                cx += w1;

                // 2: STATE colored pill
                let w2 = COLUMNS[2].width;
                let (st_bg, st_fg) = state_colors(&p, entry.state);
                widgets::paint_badge(
                    ui.painter(),
                    pos2(cx + 2.0, cy),
                    entry.state.as_str(),
                    st_bg,
                    st_fg,
                );
                cx += w2;

                // 3: LOCAL ADDRESS
                let w3 = COLUMNS[3].width;
                paint_cell_text(
                    ui.painter(),
                    Rect::from_min_size(pos2(cx, row_rect.top()), vec2(w3 - 4.0, row_h)),
                    &entry.local_addr,
                    mono.clone(),
                    if entry.is_loopback() { p.text } else { p.text_dim },
                );
                cx += w3;

                // 4: REMOTE
                let w4 = COLUMNS[4].width;
                let remote = entry.remote_display();
                paint_cell_text(
                    ui.painter(),
                    Rect::from_min_size(pos2(cx, row_rect.top()), vec2(w4 - 4.0, row_h)),
                    &remote,
                    mono.clone(),
                    p.text_dim,
                );
                cx += w4;

                // 5: PROCESS + subtle badges
                let w5 = COLUMNS[5].width;
                let proc_color = if entry.is_system {
                    p.text_dim
                } else {
                    p.text
                };
                paint_cell_text(
                    ui.painter(),
                    Rect::from_min_size(pos2(cx, row_rect.top()), vec2(w5 - 4.0, row_h)),
                    &entry.process_name,
                    if entry.is_dev { semibold(if compact { 11.5 } else { TextSize::SM }) } else { body_font.clone() },
                    proc_color,
                );
                cx += w5;

                // 6: PID
                let w6 = COLUMNS[6].width;
                paint_cell_text(
                    ui.painter(),
                    Rect::from_min_size(pos2(cx, row_rect.top()), vec2(w6 - 4.0, row_h)),
                    &entry.pid.to_string(),
                    mono.clone(),
                    p.text_dim,
                );
                cx += w6;

                // 7: CPU%
                let w7 = COLUMNS[7].width;
                let cpu_txt = if entry.cpu_percent >= 0.1 {
                    format!("{:.1}%", entry.cpu_percent)
                } else {
                    "0.0%".to_string()
                };
                let cpu_fg = if entry.cpu_percent >= 15.0 {
                    p.deleted
                } else if entry.cpu_percent >= 5.0 {
                    p.modified
                } else {
                    p.text_dim
                };
                paint_cell_text(
                    ui.painter(),
                    Rect::from_min_size(pos2(cx, row_rect.top()), vec2(w7 - 4.0, row_h)),
                    &cpu_txt,
                    mono.clone(),
                    cpu_fg,
                );
                cx += w7;

                // 8: RAM MB
                let w8 = COLUMNS[8].width;
                let ram_txt = if entry.memory_mb >= 1024.0 {
                    format!("{:.2} GB", entry.memory_mb / 1024.0)
                } else if entry.memory_mb > 0.0 {
                    format!("{:.0} MB", entry.memory_mb)
                } else {
                    "—".to_string()
                };
                paint_cell_text(
                    ui.painter(),
                    Rect::from_min_size(pos2(cx, row_rect.top()), vec2(w8 - 4.0, row_h)),
                    &ram_txt,
                    mono.clone(),
                    p.text_dim,
                );
                cx += w8;

                // 9: PROJECT / COMMAND HINT
                let hint_right = if resp.hovered() {
                    row_rect.right() - 88.0
                } else {
                    row_rect.right() - 8.0
                };
                let hint_text = if !entry.project_hint.is_empty() {
                    if !entry.port_label.is_empty() {
                        format!("{} · {}", entry.port_label, entry.project_hint)
                    } else {
                        entry.project_hint.clone()
                    }
                } else if !entry.port_label.is_empty() {
                    entry.port_label.clone()
                } else {
                    String::new()
                };
                if !hint_text.is_empty() && hint_right > cx {
                    paint_cell_text(
                        ui.painter(),
                        Rect::from_min_size(
                            pos2(cx, row_rect.top()),
                            vec2(hint_right - cx, row_h),
                        ),
                        &hint_text,
                        body_font,
                        p.text_dim,
                    );
                }

                // Inline hover quick action icons
                if resp.hovered() {
                    let bx = row_rect.right() - 82.0;
                    let btns = [
                        (bx, Icon::Globe, "Open in browser", 0),
                        (bx + 26.0, Icon::Pin, if is_pinned { "Unpin port" } else { "Pin port" }, 1),
                        (bx + 52.0, Icon::Kill, "Kill process", 2),
                    ];
                    for (x, icon, tip, kind) in btns {
                        let br = Rect::from_center_size(pos2(x + 11.0, cy), vec2(22.0, 22.0));
                        let b_resp = ui.interact(
                            br,
                            ui.scope_id().with(("qa", row_idx, kind)),
                            Sense::click(),
                        );
                        if b_resp.hovered() {
                            ui.painter().rect_filled(
                                br,
                                Radius::SM,
                                if kind == 2 {
                                    p.danger_fill.gamma_multiply(0.28)
                                } else {
                                    p.control
                                },
                            );
                        }
                        let ic_col = if kind == 2 && b_resp.hovered() {
                            p.deleted
                        } else if kind == 1 && is_pinned {
                            p.modified
                        } else {
                            p.text_dim
                        };
                        widgets::paint_icon(ui.painter(), br, icon, ic_col);
                        if b_resp.on_hover_text(tip).pointer().clicked() {
                            match kind {
                                0 => actions.push(PortsAction::OpenBrowser(entry.browser_url())),
                                1 => actions.push(PortsAction::TogglePin(entry.local_port)),
                                _ => actions.push(PortsAction::Kill {
                                    entry: entry.clone(),
                                    tree: false,
                                }),
                            }
                        }
                    }
                }

                // Subtle row divider
                ui.painter().line_segment(
                    [
                        pos2(row_rect.left(), row_rect.bottom()),
                        pos2(row_rect.right(), row_rect.bottom()),
                    ],
                    Stroke::new(0.5, p.border.gamma_multiply(0.45)),
                );

                // Click / double-click
                let resp = resp.pointer();
                if resp.clicked() {
                    actions.push(PortsAction::Select(entry_key.clone()));
                }
                if resp.double_clicked() {
                    actions.push(PortsAction::Inspect(entry_key.clone()));
                }

                // Context menu
                resp.context_menu(|ui| {
                    let url = entry.browser_url();
                    if ui.button("Open in Browser").pointer().clicked() {
                        actions.push(PortsAction::OpenBrowser(url.clone()));
                        ui.close();
                    }
                    if ui.button("Copy URL").pointer().clicked() {
                        actions.push(PortsAction::CopyText { label: "URL", text: url });
                        ui.close();
                    }
                    if ui.button("Copy PID").pointer().clicked() {
                        actions.push(PortsAction::CopyText {
                            label: "PID",
                            text: entry.pid.to_string(),
                        });
                        ui.close();
                    }
                    if !entry.cmdline.is_empty() && ui.button("Copy Command Line").pointer().clicked()
                    {
                        actions.push(PortsAction::CopyText {
                            label: "command line",
                            text: entry.cmdline.clone(),
                        });
                        ui.close();
                    }
                    if !entry.exe_path.is_empty() && ui.button("Copy Exe Path").pointer().clicked()
                    {
                        actions.push(PortsAction::CopyText {
                            label: "exe path",
                            text: entry.exe_path.clone(),
                        });
                        ui.close();
                    }
                    ui.separator();
                    let folder = if !entry.cwd.is_empty() {
                        entry.cwd.clone()
                    } else if !entry.exe_path.is_empty() {
                        parent_of(&entry.exe_path)
                    } else {
                        String::new()
                    };
                    if !folder.is_empty() {
                        if ui.button("Open Folder in Explorer").pointer().clicked() {
                            actions.push(PortsAction::OpenFolder(folder.clone()));
                            ui.close();
                        }
                        if ui.button("Open Terminal in CWD").pointer().clicked() {
                            actions.push(PortsAction::OpenTerminal(folder));
                            ui.close();
                        }
                        ui.separator();
                    }
                    let pin_label = if is_pinned { "Unpin Port" } else { "Pin Port" };
                    if ui.button(pin_label).pointer().clicked() {
                        actions.push(PortsAction::TogglePin(entry.local_port));
                        ui.close();
                    }
                    if ui.button("Save as Dev Service…").pointer().clicked() {
                        actions.push(PortsAction::AddAsService(entry.clone()));
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .button(RichText::new("Kill Process").color(p.deleted))
                        .pointer()
                        .clicked()
                    {
                        actions.push(PortsAction::Kill {
                            entry: entry.clone(),
                            tree: false,
                        });
                        ui.close();
                    }
                    if ui
                        .button(RichText::new("Kill Process Tree").color(p.deleted))
                        .pointer()
                        .clicked()
                    {
                        actions.push(PortsAction::Kill {
                            entry: entry.clone(),
                            tree: true,
                        });
                        ui.close();
                    }
                });

                let _ = StrokeKind::Inside;
            }
        });
}

fn state_colors(p: &Palette, state: TcpState) -> (Color32, Color32) {
    match state {
        TcpState::Listen => (p.added.gamma_multiply(0.18), p.added),
        TcpState::Established => (p.accent.gamma_multiply(0.18), p.accent),
        TcpState::Stateless => (p.conflict.gamma_multiply(0.18), p.conflict),
        TcpState::TimeWait | TcpState::CloseWait | TcpState::FinWait1 | TcpState::FinWait2 => {
            (p.modified.gamma_multiply(0.18), p.modified)
        }
        TcpState::Closed | TcpState::Closing | TcpState::LastAck | TcpState::DeleteTcb => {
            (p.deleted.gamma_multiply(0.18), p.deleted)
        }
        _ => (p.control, p.text_dim),
    }
}

fn paint_cell_text(
    painter: &egui::Painter,
    rect: Rect,
    text: &str,
    font: FontId,
    color: Color32,
) {
    let galley = painter.layout_no_wrap(text.to_owned(), font, color);
    painter.with_clip_rect(rect).galley(
        pos2(rect.left() + 4.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
}

fn parent_of(path: &str) -> String {
    std::path::Path::new(path)
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}
