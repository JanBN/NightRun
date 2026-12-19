//! Floating Mini-HUD mode (toggled from Settings or sidebar).
//!
//! A *monitor first* widget: it shows what is running right now, not a launcher for
//! everything that is configured.
//! - Collapsed: a tiny 52x52 draggable badge (glows green while something runs; spins while starting).
//! - Expanded (hover / click): a card listing running services (name, port, uptime, RAM),
//!   plus any services the user pinned (dimmed, with a Start button when stopped).
//! - "Choose" mode: tick the services that should always be listed in the HUD.
//! - A clear "Full" button restores the main window.
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use egui::text::LayoutJob;
use egui::{
    Align2, Color32, FontId, Frame, Margin, Pos2, Rect, RichText, Sense, Shape, Stroke,
    StrokeKind, Ui, UiBuilder, ViewportCommand, pos2, vec2,
};
use nightports_core::model::{DevServiceConfig, DevServiceState, PortSnapshot};
use nightports_core::services::ServiceManager;

use crate::fonts::semibold;
use crate::theme::{Palette, Radius, TextSize};
use crate::widgets::{self, Icon, Pointer as _};

pub const MINI_HUD_ICON_SIZE: [f32; 2] = [52.0, 52.0];
pub const MINI_HUD_EXPANDED_WIDTH: f32 = 360.0;
const COLLAPSE_GRACE: Duration = Duration::from_millis(450);

const MAX_VISIBLE_ROWS: usize = 6;
const HEADER_H: f32 = 36.0;
const ROW_H: f32 = 44.0;
const ROW_GAP: f32 = 4.0;
const EMPTY_H: f32 = 96.0;
const PORTS_STRIP_H: f32 = 30.0;
const ICON_BTN: f32 = 22.0;

#[derive(Default)]
pub struct MiniHudState {
    pub expanded: bool,
    pub pinned_open: bool,
    pub hover_left_at: Option<Instant>,
    pub last_applied_size: Option<[f32; 2]>,
    pub was_dragging: bool,
    pub stopped_in_hud: HashSet<String>,
}

impl MiniHudState {
    pub fn reset_collapsed(&mut self) {
        self.expanded = false;
        self.pinned_open = false;
        self.hover_left_at = None;
        self.last_applied_size = Some(MINI_HUD_ICON_SIZE);
        self.was_dragging = false;
        self.stopped_in_hud.clear();
    }
}

pub enum MiniHudAction {
    ExitMiniHud,
    StartService(String),
    StopService(String),
    StopAll,
    RestartService(String),
    /// Leave the HUD and show this service in the full window.
    OpenService(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OverallStatus {
    Building,
    Crashed,
    Running,
    Idle,
}

/// Everything a row needs to render, resolved once per frame.
struct RowInfo<'a> {
    svc: &'a DevServiceConfig,
    st: DevServiceState,
    port_live: bool,
    mem_mb: Option<f32>,
    uptime: Option<String>,
    exit_code: Option<i32>,
}

#[derive(Clone)]
pub struct HudServiceStatus {
    pub state: DevServiceState,
    pub uptime_display: Option<String>,
    pub exit_code: Option<i32>,
}

pub trait ServiceStatusLookup {
    fn hud_state(&self, id: &str) -> DevServiceState;
    fn hud_uptime_display(&self, id: &str) -> Option<String>;
    fn hud_exit_code(&self, id: &str) -> Option<i32>;
}

impl ServiceStatusLookup for ServiceManager {
    fn hud_state(&self, id: &str) -> DevServiceState {
        self.state(id)
    }

    fn hud_uptime_display(&self, id: &str) -> Option<String> {
        self.runtime(id).and_then(|r| r.uptime_display())
    }

    fn hud_exit_code(&self, id: &str) -> Option<i32> {
        self.runtime(id).and_then(|r| r.exit_code)
    }
}

impl ServiceStatusLookup for HashMap<String, HudServiceStatus> {
    fn hud_state(&self, id: &str) -> DevServiceState {
        self.get(id).map(|s| s.state).unwrap_or(DevServiceState::Stopped)
    }

    fn hud_uptime_display(&self, id: &str) -> Option<String> {
        self.get(id).and_then(|s| s.uptime_display.clone())
    }

    fn hud_exit_code(&self, id: &str) -> Option<i32> {
        self.get(id).and_then(|s| s.exit_code)
    }
}

fn row_info<'a>(
    svc: &'a DevServiceConfig,
    snapshot: &PortSnapshot,
    service_mgr: &impl ServiceStatusLookup,
) -> RowInfo<'a> {
    let st = service_mgr.hud_state(&svc.id);
    let listening = svc.expected_port.and_then(|port| {
        snapshot
            .entries
            .iter()
            .find(|e| e.local_port == port && e.state.is_listening())
    });
    RowInfo {
        svc,
        st,
        port_live: listening.is_some(),
        mem_mb: listening.map(|e| e.memory_mb).filter(|m| *m > 0.0),
        uptime: if st == DevServiceState::Running {
            service_mgr.hud_uptime_display(&svc.id)
        } else {
            None
        },
        exit_code: if st == DevServiceState::Crashed {
            service_mgr.hud_exit_code(&svc.id)
        } else {
            None
        },
    }
}

/// Services shown in the monitor: anything running/starting/failed, plus pinned ones.
/// Active ones come first. Never pads the list with arbitrary stopped services.
fn visible_services<'a>(
    services: &'a [DevServiceConfig],
    snapshot: &PortSnapshot,
    service_mgr: &impl ServiceStatusLookup,
    stopped_in_hud: &HashSet<String>,
) -> Vec<RowInfo<'a>> {
    let mut rows: Vec<RowInfo<'a>> = services
        .iter()
        .map(|s| row_info(s, snapshot, service_mgr))
        .filter(|r| {
            r.svc.hud
                || r.st != DevServiceState::Stopped
                || stopped_in_hud.contains(&r.svc.id)
        })
        .collect();
    rows.sort_by_key(|r| match r.st {
        DevServiceState::Running | DevServiceState::Starting | DevServiceState::Restarting => 0,
        DevServiceState::Crashed => 1,
        DevServiceState::Stopped => 2,
    });
    rows
}

fn compute_overall_status(
    services: &[DevServiceConfig],
    service_mgr: &impl ServiceStatusLookup,
) -> (OverallStatus, usize) {
    let mut building = false;
    let mut crashed = false;
    let mut running_count = 0usize;

    for svc in services {
        match service_mgr.hud_state(&svc.id) {
            DevServiceState::Starting | DevServiceState::Restarting => building = true,
            DevServiceState::Crashed => crashed = true,
            DevServiceState::Running => running_count += 1,
            DevServiceState::Stopped => {}
        }
    }

    let status = if building {
        OverallStatus::Building
    } else if crashed {
        OverallStatus::Crashed
    } else if running_count > 0 {
        OverallStatus::Running
    } else {
        OverallStatus::Idle
    };
    (status, running_count)
}

fn summary_text(services: &[DevServiceConfig], service_mgr: &impl ServiceStatusLookup) -> String {
    let (mut running, mut starting, mut failed) = (0, 0, 0);
    for svc in services {
        match service_mgr.hud_state(&svc.id) {
            DevServiceState::Running => running += 1,
            DevServiceState::Starting | DevServiceState::Restarting => starting += 1,
            DevServiceState::Crashed => failed += 1,
            DevServiceState::Stopped => {}
        }
    }
    let mut parts = Vec::new();
    if running > 0 {
        parts.push(format!("{running} running"));
    }
    if starting > 0 {
        parts.push(format!("{starting} starting"));
    }
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    if parts.is_empty() {
        "Nothing running".to_string()
    } else {
        parts.join(" · ")
    }
}

fn status_color(status: OverallStatus, p: &Palette) -> Color32 {
    match status {
        OverallStatus::Building => p.modified,
        OverallStatus::Crashed => p.deleted,
        OverallStatus::Running => p.added,
        OverallStatus::Idle => p.text_dim,
    }
}

fn state_color(st: DevServiceState, p: &Palette) -> Color32 {
    match st {
        DevServiceState::Running => p.added,
        DevServiceState::Starting | DevServiceState::Restarting => p.modified,
        DevServiceState::Crashed => p.deleted,
        DevServiceState::Stopped => p.text_dim.gamma_multiply(0.5),
    }
}

fn fmt_mem(mb: f32) -> String {
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

/// Paints a smooth spinning arc ring around `center`.
fn paint_spinner(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    stroke_w: f32,
    color: Color32,
    time: f32,
    speed: f32,
) {
    painter.circle_stroke(center, radius, Stroke::new(stroke_w * 0.85, color.gamma_multiply(0.24)));
    let start = time * speed;
    let pts: Vec<Pos2> = (0..=18)
        .map(|i| {
            let a = start + (i as f32 / 18.0) * std::f32::consts::PI * 1.15;
            pos2(center.x + radius * a.cos(), center.y + radius * a.sin())
        })
        .collect();
    painter.add(Shape::line(pts, Stroke::new(stroke_w, color)));
}

/// Status indicator: spinner for starting, glowing dot for running, plain dot otherwise.
fn paint_state_dot(
    painter: &egui::Painter,
    c: Pos2,
    st: DevServiceState,
    color: Color32,
    t: f32,
    r: f32,
) {
    match st {
        DevServiceState::Starting | DevServiceState::Restarting => {
            paint_spinner(painter, c, r, 1.6, color, t, 5.2);
        }
        DevServiceState::Running => {
            painter.circle_filled(c, r * 1.15, color.gamma_multiply(0.22));
            painter.circle_filled(c, r * 0.7, color);
        }
        _ => {
            painter.circle_filled(c, r * 0.7, color);
        }
    }
}

/// Single-line text that ends in an ellipsis instead of overflowing `max_w`.
fn paint_trunc(
    painter: &egui::Painter,
    pos: Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    max_w: f32,
) {
    let mut job = LayoutJob::simple(text.to_owned(), font, color, max_w.max(10.0));
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = painter.layout_job(job);
    painter.galley(pos, galley, color);
}

pub fn expanded_size(
    visible: usize,
    has_pinned_ports: bool,
) -> [f32; 2] {
    // Frame margin (8 + 8) + stroke (1 + 1) + header + separator spacing.
    let base = 18.0 + HEADER_H + 10.0;
    let body = if visible == 0 {
        EMPTY_H
    } else {
        visible.clamp(1, MAX_VISIBLE_ROWS) as f32 * (ROW_H + ROW_GAP)
    };
    let ports = if has_pinned_ports {
        PORTS_STRIP_H
    } else {
        0.0
    };
    [MINI_HUD_EXPANDED_WIDTH, base + body + ports + 4.0]
}

pub fn show(
    ui: &mut Ui,
    state: &mut MiniHudState,
    snapshot: &PortSnapshot,
    services: &[DevServiceConfig],
    service_mgr: &impl ServiceStatusLookup,
    pinned_ports: &HashSet<u16>,
    actions: &mut Vec<MiniHudAction>,
) {
    let p = Palette::of(ui);
    let ctx = ui.ctx().clone();
    let (overall, running_count) = compute_overall_status(services, service_mgr);
    let rows = visible_services(services, snapshot, service_mgr, &state.stopped_in_hud);

    // Animate smoothly only while a service is building/starting.
    if overall == OverallStatus::Building {
        ctx.request_repaint_after(Duration::from_millis(33));
    }

    if !state.expanded {
        show_collapsed(
            ui,
            state,
            overall,
            running_count,
            services,
            service_mgr,
            &p,
            &ctx,
            actions,
        );
    } else {
        show_expanded(
            ui,
            state,
            overall,
            snapshot,
            services,
            &rows,
            service_mgr,
            pinned_ports,
            &p,
            &ctx,
            actions,
        );
    }

    // Apply viewport resize only when target size actually changed.
    let target = if state.expanded {
        expanded_size(
            rows.len(),
            !pinned_ports.is_empty(),
        )
    } else {
        MINI_HUD_ICON_SIZE
    };
    if state.last_applied_size != Some(target) {
        state.last_applied_size = Some(target);
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(target[0], target[1])));
    }
}

#[allow(clippy::too_many_arguments)]
fn show_collapsed(
    ui: &mut Ui,
    state: &mut MiniHudState,
    overall: OverallStatus,
    running_count: usize,
    services: &[DevServiceConfig],
    service_mgr: &impl ServiceStatusLookup,
    p: &Palette,
    ctx: &egui::Context,
    actions: &mut Vec<MiniHudAction>,
) {
    let accent = status_color(overall, p);
    let bg = if overall == OverallStatus::Idle {
        p.panel_bg
    } else {
        p.panel_bg.lerp_to_gamma(accent, 0.14)
    };
    let border = if overall == OverallStatus::Idle {
        p.border
    } else {
        accent.gamma_multiply(0.85)
    };

    egui::CentralPanel::default()
        .frame(
            Frame::new()
                .fill(bg)
                .stroke(Stroke::new(1.5, border))
                .corner_radius(Radius::MD)
                .inner_margin(Margin::ZERO),
        )
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let resp = ui.interact(
                rect,
                ui.scope_id().with("mini-hud-icon"),
                Sense::click_and_drag(),
            );

            // Dragging moves the floating window smoothly.
            if resp.drag_started() {
                state.was_dragging = true;
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            if resp.drag_stopped() {
                state.was_dragging = false;
            }

            let c = rect.center();
            let painter = ui.painter();
            let t = ui.input(|i| i.time) as f32;

            match overall {
                OverallStatus::Building => {
                    paint_spinner(painter, c, 14.0, 2.4, accent, t, 5.2);
                    painter.circle_filled(c, 4.0, accent);
                }
                OverallStatus::Running => {
                    painter.circle_filled(c, 13.0, accent.gamma_multiply(0.18));
                    painter.circle_stroke(c, 13.0, Stroke::new(1.5, accent.gamma_multiply(0.55)));
                    painter.circle_filled(c, 5.2, accent);
                    if running_count > 1 {
                        let badge_c = pos2(rect.right() - 10.0, rect.top() + 10.0);
                        painter.circle_filled(badge_c, 7.0, accent);
                        painter.text(
                            badge_c,
                            Align2::CENTER_CENTER,
                            format!("{running_count}"),
                            semibold(9.5),
                            Color32::from_rgb(12, 16, 14),
                        );
                    }
                }
                OverallStatus::Crashed => {
                    painter.circle_filled(c, 13.0, accent.gamma_multiply(0.18));
                    painter.circle_stroke(c, 13.0, Stroke::new(1.6, accent));
                    painter.text(c, Align2::CENTER_CENTER, "!", semibold(16.0), accent);
                }
                OverallStatus::Idle => {
                    let glyph_rect = Rect::from_center_size(c, vec2(18.0, 18.0));
                    widgets::paint_icon(painter, glyph_rect, Icon::Play, p.text_dim);
                }
            }

            let names: Vec<&str> = services
                .iter()
                .filter(|s| service_mgr.hud_state(&s.id) != DevServiceState::Stopped)
                .map(|s| s.name.as_str())
                .take(6)
                .collect();
            let listing = if names.is_empty() {
                String::new()
            } else {
                format!("\n{}", names.join("\n"))
            };
            resp.clone()
                .on_hover_text(format!(
                    "NightPorts · {}{listing}\n\nHover/click to expand · Drag to move · Right-click for Full UI",
                    summary_text(services, service_mgr)
                ))
                .pointer();

            resp.context_menu(|ui| {
                if ui.button("Open Full NightPorts").clicked() {
                    actions.push(MiniHudAction::ExitMiniHud);
                    ui.close();
                }
                if ui.button("Expand Mini-HUD").clicked() {
                    state.expanded = true;
                    state.pinned_open = true;
                    state.hover_left_at = None;
                    ui.close();
                }
            });

            // Click pins open; hover expands temporarily.
            if resp.clicked() {
                state.expanded = true;
                state.pinned_open = true;
                state.hover_left_at = None;
            } else if resp.hovered() && !resp.dragged() && !state.was_dragging {
                state.expanded = true;
                state.pinned_open = false;
                state.hover_left_at = None;
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn show_expanded(
    ui: &mut Ui,
    state: &mut MiniHudState,
    overall: OverallStatus,
    snapshot: &PortSnapshot,
    services: &[DevServiceConfig],
    rows: &[RowInfo],
    service_mgr: &impl ServiceStatusLookup,
    pinned_ports: &HashSet<u16>,
    p: &Palette,
    ctx: &egui::Context,
    actions: &mut Vec<MiniHudAction>,
) {
    let accent = status_color(overall, p);
    let t = ui.input(|i| i.time) as f32;

    egui::CentralPanel::default()
        .frame(
            Frame::new()
                .fill(p.panel_bg)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(Radius::MD)
                .inner_margin(Margin::symmetric(10, 8)),
        )
        .show(ui, |ui| {
            // ---------------- Header ----------------
            let (hrect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), HEADER_H), Sense::hover());
            let cy = hrect.center().y;
            let mut buttons_left;

            {
                let full_w = 56.0;
                let full_rect = Rect::from_center_size(
                    pos2(hrect.right() - full_w / 2.0, cy),
                    vec2(full_w, ICON_BTN),
                );
                if pill_button(
                    ui,
                    full_rect,
                    "Full",
                    Icon::ExpandAll,
                    false,
                    "Open full NightPorts window",
                    p,
                )
                .clicked()
                {
                    actions.push(MiniHudAction::ExitMiniHud);
                }
                buttons_left = full_rect.left();

                let collapse_rect = Rect::from_center_size(
                    pos2(buttons_left - 4.0 - ICON_BTN / 2.0, cy),
                    vec2(ICON_BTN, ICON_BTN),
                );
                // new_child (not scope_builder): must not move the parent's layout cursor.
                let mut cui = ui.new_child(UiBuilder::new().max_rect(collapse_rect));
                let collapse = widgets::icon_button_sized(
                    &mut cui,
                    Icon::ChevronDown,
                    "Collapse to the small icon",
                    ICON_BTN,
                );
                if collapse.clicked() {
                    state.expanded = false;
                    state.pinned_open = false;
                    state.hover_left_at = None;
                }
                buttons_left = collapse_rect.left();

                // Pin: keeps the HUD open; unpinned, it shrinks to the icon when the mouse leaves.
                let pin_rect = Rect::from_center_size(
                    pos2(buttons_left - 2.0 - ICON_BTN / 2.0, cy),
                    vec2(ICON_BTN, ICON_BTN),
                );
                let mut pui = ui.new_child(UiBuilder::new().max_rect(pin_rect));
                let pin = widgets::icon_button_sized(
                    &mut pui,
                    if state.pinned_open { Icon::PinFilled } else { Icon::Pin },
                    if state.pinned_open {
                        "Pinned: HUD stays open. Click to unpin (it shrinks to the icon when the mouse leaves)"
                    } else {
                        "Pin the HUD so it stays open"
                    },
                    ICON_BTN,
                );
                if pin.clicked() {
                    state.pinned_open = !state.pinned_open;
                    state.hover_left_at = None;
                }
                buttons_left = pin_rect.left();

                if matches!(overall, OverallStatus::Running | OverallStatus::Building) {
                    let stop_rect = Rect::from_center_size(
                        pos2(buttons_left - 2.0 - ICON_BTN / 2.0, cy),
                        vec2(ICON_BTN, ICON_BTN),
                    );
                    let mut sui = ui.new_child(UiBuilder::new().max_rect(stop_rect));
                    let stop_all = widgets::icon_button_sized(
                        &mut sui,
                        Icon::Stop,
                        "Stop all running services",
                        ICON_BTN,
                    );
                    if stop_all.clicked() {
                        for r in rows {
                            if r.st.is_active() {
                                state.stopped_in_hud.insert(r.svc.id.clone());
                            }
                        }
                        actions.push(MiniHudAction::StopAll);
                    }
                    buttons_left = stop_rect.left();
                }

            }

            // Title + live summary (brand first, so it's obvious what this window is).
            let painter = ui.painter();
            let text_x = hrect.left() + 22.0;
            let text_w = buttons_left - text_x - 8.0;
            let ind_c = pos2(hrect.left() + 8.0, cy);
            {
                match overall {
                    OverallStatus::Building => paint_spinner(painter, ind_c, 5.0, 1.6, accent, t, 5.2),
                    OverallStatus::Running => {
                        painter.circle_filled(ind_c, 5.2, accent.gamma_multiply(0.22));
                        painter.circle_filled(ind_c, 3.6, accent);
                    }
                    _ => {
                        painter.circle_filled(ind_c, 3.8, accent);
                    }
                }
                paint_trunc(
                    painter,
                    pos2(text_x, hrect.top() + 3.0),
                    "NightPorts",
                    semibold(TextSize::MD),
                    p.text,
                    text_w,
                );
                let sub_color = if overall == OverallStatus::Idle {
                    p.text_dim
                } else {
                    accent
                };
                paint_trunc(
                    painter,
                    pos2(text_x, hrect.top() + 20.0),
                    &summary_text(services, service_mgr),
                    FontId::proportional(TextSize::XS),
                    sub_color,
                    text_w,
                );
            }

            // Drag the window by the title area only (never over buttons).
            let drag_rect = Rect::from_min_max(hrect.min, pos2(buttons_left - 4.0, hrect.max.y));
            if drag_rect.width() > 4.0 {
                let drag_resp = ui.interact(
                    drag_rect,
                    ui.scope_id().with("mini-hud-drag"),
                    Sense::drag(),
                );
                if drag_resp.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
            }

            ui.add_space(4.0);
            let sep = ui.available_rect_before_wrap();
            ui.painter().line_segment(
                [sep.left_top(), pos2(sep.right(), sep.top())],
                Stroke::new(1.0, p.border),
            );
            ui.add_space(6.0);

            // ---------------- Body ----------------
            if rows.is_empty() {
                if services.is_empty() {
                    empty_state(
                        ui,
                        p,
                        "No dev services yet",
                        "Add them in the full NightPorts window.",
                        None,
                    );
                } else {
                    empty_state(
                        ui,
                        p,
                        "Nothing running",
                        "Started services show up here. Click the HUD icon next to a service in the full window to keep it listed.",
                        None,
                    );
                }
            } else {
                let mut list = |ui: &mut Ui| {
                    ui.spacing_mut().item_spacing.y = ROW_GAP;
                    for info in rows {
                        service_row(ui, info, t, p, &mut state.stopped_in_hud, actions);
                    }
                };
                if rows.len() > MAX_VISIBLE_ROWS {
                    egui::ScrollArea::vertical()
                        .id_salt("mini-hud-services")
                        .max_height(MAX_VISIBLE_ROWS as f32 * (ROW_H + ROW_GAP))
                        .show(ui, list);
                } else {
                    list(ui);
                }
            }

            // Pinned ports quick strip at bottom.
            if !pinned_ports.is_empty() {
                ui.add_space(2.0);
                let mut ports: Vec<u16> = pinned_ports.iter().copied().collect();
                ports.sort_unstable();
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                    for port in ports.into_iter().take(6) {
                        let live = snapshot
                            .entries
                            .iter()
                            .any(|e| e.local_port == port && e.state.is_listening());
                        let (bg, fg) = if live {
                            (p.added.gamma_multiply(0.18), p.added)
                        } else {
                            (Color32::TRANSPARENT, p.text_dim.gamma_multiply(0.75))
                        };
                        Frame::new()
                            .fill(bg)
                            .stroke(Stroke::new(1.0, p.border))
                            .corner_radius(Radius::SM)
                            .inner_margin(Margin::symmetric(5, 1))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!(":{port}"))
                                        .font(FontId::monospace(TextSize::XS))
                                        .color(fg),
                                );
                            });
                    }
                });
            }

            // Right-click anywhere in expanded view also offers Full UI.
            ui.response().context_menu(|ui| {
                if ui.button("Open Full NightPorts").clicked() {
                    actions.push(MiniHudAction::ExitMiniHud);
                    ui.close();
                }
                if ui.button("Collapse to icon").clicked() {
                    state.expanded = false;
                    state.pinned_open = false;
                    state.hover_left_at = None;
                    ui.close();
                }
            });

            // Auto-collapse when mouse leaves (only when expanded by hover, not pinned open).
            if !state.pinned_open {
                let pointer_in = ctx.input(|i| i.pointer.hover_pos().is_some());
                let any_btn_down = ctx.input(|i| i.pointer.any_down());
                if pointer_in || any_btn_down {
                    state.hover_left_at = None;
                } else {
                    let left_at = *state.hover_left_at.get_or_insert_with(Instant::now);
                    if left_at.elapsed() >= COLLAPSE_GRACE {
                        state.expanded = false;
                        state.hover_left_at = None;
                    } else {
                        ctx.request_repaint_after(Duration::from_millis(80));
                    }
                }
            }
        });
}

/// Centered message block. Returns true when the optional call-to-action was clicked.
fn empty_state(ui: &mut Ui, p: &Palette, title: &str, hint: &str, cta: Option<&str>) -> bool {
    let mut clicked = false;
    ui.vertical_centered(|ui| {
        ui.add_space(8.0);
        ui.label(
            RichText::new(title)
                .font(semibold(TextSize::MD))
                .color(p.text),
        );
        ui.add_space(2.0);
        ui.label(
            RichText::new(hint)
                .size(TextSize::XS)
                .color(p.text_dim),
        );
        if let Some(label) = cta {
            ui.add_space(8.0);
            let w = 200.0;
            let (rect, _) = ui.allocate_exact_size(vec2(w, ICON_BTN), Sense::hover());
            clicked = pill_button(ui, rect, label, Icon::Pin, false, "Pick the services to list here", p)
                .clicked();
        }
    });
    clicked
}

/// One monitor row: status + name, a detail line (port · uptime · RAM), and actions.
fn service_row(
    ui: &mut Ui,
    info: &RowInfo,
    t: f32,
    p: &Palette,
    stopped_in_hud: &mut HashSet<String>,
    actions: &mut Vec<MiniHudAction>,
) {
    let st = info.st;
    let sc = state_color(st, p);
    let stopped = st == DevServiceState::Stopped;

    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    // Created before the buttons so those stay on top and win their own clicks.
    let row_resp = ui.interact(
        rect,
        ui.scope_id().with(("hud-row", &info.svc.id)),
        Sense::click(),
    );
    if row_resp.clicked() {
        actions.push(MiniHudAction::OpenService(info.svc.id.clone()));
    }
    let hovered = row_resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let fill = if hovered {
        p.bg.lerp_to_gamma(p.text, 0.05)
    } else {
        p.bg
    };
    let stroke = if stopped {
        p.border
    } else {
        sc.gamma_multiply(0.32)
    };
    let painter = ui.painter();
    painter.rect(rect, Radius::SM, fill, Stroke::new(1.0, stroke), StrokeKind::Inside);
    if !stopped {
        painter.rect_filled(
            Rect::from_min_size(rect.min + vec2(1.0, 8.0), vec2(3.0, ROW_H - 16.0)),
            1.5,
            sc,
        );
    }
    paint_state_dot(painter, pos2(rect.left() + 20.0, rect.center().y), st, sc, t, 5.5);

    // Right-side action buttons (computed first so text can avoid them).
    let n_btns = if st == DevServiceState::Running { 2 } else { 1 };
    let btns_w = n_btns as f32 * (ICON_BTN + 2.0) + 6.0;
    let mut bx = rect.right() - 6.0 - ICON_BTN / 2.0;
    let btn_cy = rect.center().y;
    let mut button = |ui: &mut Ui, icon: Icon, tip: &str| -> bool {
        let r = Rect::from_center_size(pos2(bx, btn_cy), vec2(ICON_BTN, ICON_BTN));
        bx -= ICON_BTN + 2.0;
        // new_child: scope_builder would move the parent cursor up into this row.
        let mut child = ui.new_child(UiBuilder::new().max_rect(r));
        widgets::icon_button_sized(&mut child, icon, tip, ICON_BTN).clicked()
    };
    if st.is_active() {
        if button(ui, Icon::Stop, "Stop") {
            stopped_in_hud.insert(info.svc.id.clone());
            actions.push(MiniHudAction::StopService(info.svc.id.clone()));
        }
        if st == DevServiceState::Running && button(ui, Icon::Restart, "Restart") {
            actions.push(MiniHudAction::RestartService(info.svc.id.clone()));
        }
    } else if button(ui, Icon::Play, "Play") {
        stopped_in_hud.remove(&info.svc.id);
        actions.push(MiniHudAction::StartService(info.svc.id.clone()));
    }

    // Name + detail line.
    let text_x = rect.left() + 36.0;
    let text_w = rect.right() - btns_w - text_x - 4.0;
    let name_color = if stopped {
        p.text.gamma_multiply(0.62)
    } else {
        p.text
    };
    let painter = ui.painter();
    paint_trunc(
        painter,
        pos2(text_x, rect.top() + 7.0),
        &info.svc.name,
        semibold(TextSize::MD),
        name_color,
        text_w,
    );

    let port = info.svc.expected_port;
    let (detail, detail_color) = match st {
        DevServiceState::Running => {
            let mut parts: Vec<String> = Vec::new();
            if let Some(port) = port {
                parts.push(if info.port_live {
                    format!(":{port}")
                } else {
                    format!(":{port} (waiting)")
                });
            }
            if let Some(u) = &info.uptime {
                parts.push(u.clone());
            }
            if let Some(m) = info.mem_mb {
                parts.push(fmt_mem(m));
            }
            if parts.is_empty() {
                ("Running".to_string(), p.text_dim)
            } else {
                (parts.join(" · "), p.text_dim)
            }
        }
        DevServiceState::Starting => (
            match port {
                Some(port) => format!("Starting… · :{port}"),
                None => "Starting…".to_string(),
            },
            p.modified,
        ),
        DevServiceState::Restarting => ("Restarting…".to_string(), p.modified),
        DevServiceState::Crashed => (
            match info.exit_code {
                Some(c) => format!("Exited · code {c}"),
                None => "Exited".to_string(),
            },
            p.deleted,
        ),
        DevServiceState::Stopped => (
            match port {
                Some(port) => format!("Stopped · :{port}"),
                None => "Stopped".to_string(),
            },
            p.text_dim.gamma_multiply(0.75),
        ),
    };
    paint_trunc(
        painter,
        pos2(text_x, rect.top() + 25.0),
        &detail,
        FontId::monospace(TextSize::XS),
        detail_color,
        text_w,
    );
}

/// Rounded pill button with an icon + label (used for "Full" and "Done").
fn pill_button(
    ui: &mut Ui,
    rect: Rect,
    label: &str,
    icon: Icon,
    primary: bool,
    tooltip: &str,
    p: &Palette,
) -> egui::Response {
    let resp = ui.interact(rect, ui.scope_id().with(("hud-pill", label)), Sense::click());
    let hovered = resp.hovered();
    let active = resp.is_pointer_button_down_on();

    let (fill, stroke, fg) = if active {
        (p.accent.gamma_multiply(0.28), p.accent, p.text)
    } else if hovered {
        (
            p.accent.gamma_multiply(0.18),
            p.accent.gamma_multiply(0.85),
            p.text,
        )
    } else if primary {
        (p.accent.gamma_multiply(0.14), p.accent.gamma_multiply(0.6), p.text)
    } else {
        (p.bg, p.border, p.text_dim)
    };

    let painter = ui.painter();
    painter.rect(rect, Radius::SM, fill, Stroke::new(1.0, stroke), StrokeKind::Inside);

    let icon_rect = Rect::from_center_size(
        pos2(rect.left() + 11.0, rect.center().y),
        vec2(11.0, 11.0),
    );
    widgets::paint_icon(painter, icon_rect, icon, fg);
    painter.text(
        pos2(rect.left() + 21.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        semibold(TextSize::XS - 0.5),
        fg,
    );

    resp.on_hover_text(tooltip).pointer()
}
