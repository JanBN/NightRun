//! Floating Mini-HUD mode (toggled from Settings or top bar).
//!
//! A *monitor first* widget backed directly by the open service tabs (`ServiceManager::runs`):
//! - Collapsed: draggable badge showing only currently active tabs (one circle per active tab,
//!   with a small top-right plug icon when that process or its descendants listen on a port).
//! - Expanded (hover / click): card listing all open tabs (running first, then crashed/stopped)
//!   with Stop / Restart / Play / Close actions.
//! - A clear "Full" button restores the main window.
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use egui::text::LayoutJob;
use egui::{
    Align2, Color32, FontId, Frame, Margin, Pos2, Rect, RichText, Sense, Shape, Stroke,
    StrokeKind, Ui, UiBuilder, ViewportCommand, pos2, vec2,
};
use nightrun_core::model::{
    DevServiceConfig, DevServiceState, PortSnapshot, ServiceColor, ServiceGroupMeta,
    group_leaf_name,
};
use nightrun_core::services::{
    ServiceManager, ServiceRun, find_live_port, find_owned_live_ports,
};

use crate::fonts::semibold;
use crate::services_view::{color_rgb, normalized_group};
use crate::theme::{Palette, Radius, TextSize};
use crate::widgets::{self, Icon, Pointer as _};

pub const MINI_HUD_ICON_SIZE: [f32; 2] = [38.0, 38.0];
pub const MINI_HUD_EXPANDED_WIDTH: f32 = 360.0;
const COLLAPSE_GRACE: Duration = Duration::from_millis(450);

const MAX_VISIBLE_ROWS: usize = 6;
const HEADER_H: f32 = 36.0;
const ROW_H: f32 = 48.0;
const ROW_GAP: f32 = 4.0;
const EMPTY_H: f32 = 96.0;
const ICON_BTN: f32 = 22.0;

#[derive(Default)]
pub struct MiniHudState {
    pub expanded: bool,
    pub pinned_open: bool,
    pub hover_left_at: Option<Instant>,
    pub last_applied_size: Option<[f32; 2]>,
    pub was_dragging: bool,
    /// Remembered top-left logical position of the collapsed pill so expanding
    /// near a screen edge can open inward and collapsing restores the exact spot.
    pub collapsed_pos: Option<Pos2>,
    /// Remembered collapsed pill size in logical points.
    pub collapsed_size: Option<[f32; 2]>,
    /// Whether the expanded HUD is anchored to the right/bottom edge of the pill.
    pub anchor_right: bool,
    pub anchor_bottom: bool,
    /// Last outer position explicitly sent via `ViewportCommand::OuterPosition`.
    pub last_applied_pos: Option<Pos2>,
    /// Suppress hover-expand briefly after collapsing from an unpinned header drag.
    pub drag_suppress_until: Option<Instant>,
    /// Set when an unpinned expanded header drag requests collapsing to the pill
    /// under the cursor and immediately starting a native window drag.
    pub collapsed_drag_pending: bool,
}

impl MiniHudState {
    pub fn reset_collapsed(&mut self) {
        self.expanded = false;
        self.pinned_open = false;
        self.hover_left_at = None;
        self.last_applied_size = Some(MINI_HUD_ICON_SIZE);
        self.was_dragging = false;
        self.collapsed_pos = None;
        self.collapsed_size = None;
        self.anchor_right = false;
        self.anchor_bottom = false;
        self.last_applied_pos = None;
        self.drag_suppress_until = None;
        self.collapsed_drag_pending = false;
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Point {
        pub x: i32,
        pub y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct RectW {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct MonitorInfo {
        pub cb_size: u32,
        pub rc_monitor: RectW,
        pub rc_work: RectW,
        pub dw_flags: u32,
    }

    pub const MONITOR_DEFAULTTONEAREST: u32 = 2;

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn GetCursorPos(lp_point: *mut Point) -> i32;
        pub fn MonitorFromPoint(pt: Point, dw_flags: u32) -> isize;
        pub fn GetMonitorInfoW(h_monitor: isize, lpmi: *mut MonitorInfo) -> i32;
    }
}

fn cursor_pos_logical(ctx: &egui::Context) -> Option<Pos2> {
    #[cfg(target_os = "windows")]
    {
        let mut pt = win32::Point::default();
        let ok = unsafe { win32::GetCursorPos(&raw mut pt) };
        if ok != 0 {
            let ppp = ctx.pixels_per_point().max(0.5);
            return Some(pos2(pt.x as f32 / ppp, pt.y as f32 / ppp));
        }
    }
    let _ = ctx;
    None
}

/// Returns the monitor work area (excluding taskbar) in logical points for the
/// monitor nearest to `ref_pos`. Falls back to egui's `monitor_size` if unavailable.
fn monitor_work_area_logical(ref_pos: Pos2, ctx: &egui::Context) -> Option<Rect> {
    #[cfg(target_os = "windows")]
    {
        let ppp = ctx.pixels_per_point().max(0.5);
        let pt = win32::Point {
            x: (ref_pos.x * ppp).round() as i32,
            y: (ref_pos.y * ppp).round() as i32,
        };
        let hmon = unsafe { win32::MonitorFromPoint(pt, win32::MONITOR_DEFAULTTONEAREST) };
        if hmon != 0 {
            let mut info = win32::MonitorInfo {
                cb_size: std::mem::size_of::<win32::MonitorInfo>() as u32,
                rc_monitor: win32::RectW::default(),
                rc_work: win32::RectW::default(),
                dw_flags: 0,
            };
            if unsafe { win32::GetMonitorInfoW(hmon, &raw mut info) } != 0 {
                let r = info.rc_work;
                return Some(Rect::from_min_max(
                    pos2(r.left as f32 / ppp, r.top as f32 / ppp),
                    pos2(r.right as f32 / ppp, r.bottom as f32 / ppp),
                ));
            }
        }
    }
    let _ = ref_pos;
    ctx.input(|i| i.viewport().monitor_size)
        .map(|sz| Rect::from_min_size(Pos2::ZERO, sz))
}

/// Places the expanded HUD relative to the collapsed pill so that it opens
/// to the left when near the right edge and upward when near the bottom edge.
fn place_expanded(
    pill_pos: Pos2,
    pill_size: [f32; 2],
    expanded_size: [f32; 2],
    work_area: Option<Rect>,
) -> (Pos2, bool, bool) {
    let pill = Rect::from_min_size(pill_pos, vec2(pill_size[0], pill_size[1]));
    let w = expanded_size[0];
    let h = expanded_size[1];

    let mut x = pill.left();
    let mut y = pill.top();
    let mut anchor_right = false;
    let mut anchor_bottom = false;

    if let Some(area) = work_area {
        if x + w > area.right() {
            x = pill.right() - w;
            anchor_right = true;
        }
        if y + h > area.bottom() {
            y = pill.bottom() - h;
            anchor_bottom = true;
        }
        x = x.clamp(area.left(), (area.right() - w).max(area.left()));
        y = y.clamp(area.top(), (area.bottom() - h).max(area.top()));
    }

    (pos2(x, y), anchor_right, anchor_bottom)
}

fn clamp_pos_to_work_area(pos: Pos2, size: [f32; 2], work_area: Option<Rect>) -> Pos2 {
    if let Some(area) = work_area {
        pos2(
            pos.x.clamp(area.left(), (area.right() - size[0]).max(area.left())),
            pos.y.clamp(area.top(), (area.bottom() - size[1]).max(area.top())),
        )
    } else {
        pos
    }
}

pub enum MiniHudAction {
    ExitMiniHud,
    StartRun { run_id: u64, service_id: String },
    StopRun(u64),
    StopAll,
    RestartRun { run_id: u64, service_id: String },
    CloseRun(u64),
    /// Leave the HUD and show this tab in the full window.
    OpenRun { run_id: u64, service_id: String },
    OpenBrowser(String),
    /// Show or hide this service in the collapsed pill.
    SetCollapsedHidden { service_id: String, hidden: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OverallStatus {
    Building,
    Crashed,
    Running,
    Idle,
}

/// Everything a tab row needs to render, resolved once per frame.
struct RowInfo {
    run_id: u64,
    service_id: String,
    name: String,
    /// Project / group of the service, shown as a colored chip like in the tab strip.
    group: String,
    group_color: ServiceColor,
    st: DevServiceState,
    expected_port: Option<u16>,
    owned_port: Option<u16>,
    port_live: bool,
    live_port: Option<u16>,
    live_ports: Vec<(u16, String)>,
    mem_mb: Option<f32>,
    uptime: Option<String>,
    exit_code: Option<i32>,
}

fn row_info(
    run: &ServiceRun,
    services: &[DevServiceConfig],
    snapshot: &PortSnapshot,
    group_meta: &HashMap<String, ServiceGroupMeta>,
) -> RowInfo {
    let st = run.runtime.state;
    let svc_opt = services.iter().find(|s| s.id == run.service_id);
    let expected_port = svc_opt.and_then(|s| s.expected_port);
    let owned_entries = find_owned_live_ports(Some(&run.runtime), snapshot);
    let owned_entry = owned_entries.first().copied();
    let live_entry = svc_opt
        .and_then(|s| find_live_port(s, Some(&run.runtime), snapshot))
        .or(owned_entry);
    let mut live_ports: Vec<(u16, String)> = owned_entries
        .iter()
        .map(|e| (e.local_port, e.browser_url()))
        .collect();
    if let Some(entry) = live_entry
        && !live_ports.iter().any(|(p, _)| *p == entry.local_port)
    {
        live_ports.push((entry.local_port, entry.browser_url()));
        live_ports.sort_by_key(|(p, _)| *p);
    }
    let group = normalized_group(svc_opt.map_or("", |s| s.group.as_str()));
    let group_color = group_meta.get(&group).map_or(ServiceColor::Amber, |m| m.color);
    RowInfo {
        group,
        group_color,
        run_id: run.run_id,
        service_id: run.service_id.clone(),
        name: run.name.clone(),
        st,
        expected_port,
        owned_port: owned_entry.map(|e| e.local_port),
        port_live: live_entry.is_some(),
        live_port: live_entry.map(|e| e.local_port),
        live_ports,
        mem_mb: live_entry.map(|e| e.memory_mb).filter(|m| *m > 0.0),
        uptime: if st == DevServiceState::Running {
            run.runtime.uptime_display()
        } else {
            None
        },
        exit_code: if st == DevServiceState::Crashed {
            run.runtime.exit_code
        } else {
            None
        },
    }
}

/// All open tabs in the monitor, active ones first.
fn visible_runs(
    services: &[DevServiceConfig],
    snapshot: &PortSnapshot,
    service_mgr: &ServiceManager,
    group_meta: &HashMap<String, ServiceGroupMeta>,
) -> Vec<RowInfo> {
    let mut rows: Vec<RowInfo> = service_mgr
        .runs
        .iter()
        .map(|run| row_info(run, services, snapshot, group_meta))
        .collect();
    rows.sort_by_key(|r| match r.st {
        DevServiceState::Running | DevServiceState::Starting | DevServiceState::Restarting => 0,
        DevServiceState::Crashed => 1,
        DevServiceState::Stopped => 2,
    });
    rows
}

fn compute_overall_status(service_mgr: &ServiceManager) -> (OverallStatus, usize) {
    let mut building = false;
    let mut crashed = false;
    let mut running_count = 0usize;

    for run in &service_mgr.runs {
        match run.runtime.state {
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

/// Same priority as [`compute_overall_status`], limited to the tabs the pill shows.
fn collapsed_status(items: &[&RowInfo]) -> OverallStatus {
    let has = |st| items.iter().any(|r| r.st == st);
    if has(DevServiceState::Starting) || has(DevServiceState::Restarting) {
        OverallStatus::Building
    } else if has(DevServiceState::Crashed) {
        OverallStatus::Crashed
    } else if has(DevServiceState::Running) {
        OverallStatus::Running
    } else {
        OverallStatus::Idle
    }
}

/// Whether the collapsed pill has a reason to be on screen: an active tab that is
/// not hidden from it, or, with nothing active, any tab that is not hidden.
pub fn has_pill_content<'a>(
    runs: impl Iterator<Item = (DevServiceState, &'a str)>,
    hidden: &HashSet<String>,
) -> bool {
    let (mut any_active, mut shown_active, mut shown) = (false, false, false);
    for (st, service_id) in runs {
        let active = st != DevServiceState::Stopped;
        any_active |= active;
        if !hidden.contains(service_id) {
            shown = true;
            shown_active |= active;
        }
    }
    if any_active { shown_active } else { shown }
}

fn summary_text(service_mgr: &ServiceManager) -> String {
    let (mut running, mut starting, mut failed) = (0, 0, 0);
    for run in &service_mgr.runs {
        match run.runtime.state {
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

pub fn expanded_size(visible: usize) -> [f32; 2] {
    // Frame margin (8 + 8) + stroke (1 + 1) + header + separator spacing.
    let base = 18.0 + HEADER_H + 10.0;
    let body = if visible == 0 {
        EMPTY_H
    } else {
        visible.clamp(1, MAX_VISIBLE_ROWS) as f32 * (ROW_H + ROW_GAP)
    };
    [MINI_HUD_EXPANDED_WIDTH, base + body + 4.0]
}

const MAX_COLLAPSED_CIRCLES: usize = 6;
const COLLAPSED_SLOT_W: f32 = 28.0;

pub fn collapsed_size(active_count: usize) -> [f32; 2] {
    if active_count <= 1 {
        MINI_HUD_ICON_SIZE
    } else {
        let count = active_count.min(MAX_COLLAPSED_CIRCLES);
        [10.0 + count as f32 * COLLAPSED_SLOT_W, MINI_HUD_ICON_SIZE[1]]
    }
}

/// Paints a crisp miniature plug icon inside a top-right badge circle.
fn paint_mini_plug(painter: &egui::Painter, c: Pos2, scale: f32, color: Color32) {
    let s = scale;
    let stroke = Stroke::new(1.1, color);
    painter.line_segment(
        [pos2(c.x - 1.6 * s, c.y - 4.5 * s), pos2(c.x - 1.6 * s, c.y - 1.5 * s)],
        stroke,
    );
    painter.line_segment(
        [pos2(c.x + 1.6 * s, c.y - 4.5 * s), pos2(c.x + 1.6 * s, c.y - 1.5 * s)],
        stroke,
    );
    painter.rect_filled(
        Rect::from_min_max(
            pos2(c.x - 2.8 * s, c.y - 1.5 * s),
            pos2(c.x + 2.8 * s, c.y + 1.6 * s),
        ),
        1.0,
        color,
    );
    painter.line_segment(
        [pos2(c.x, c.y + 1.6 * s), pos2(c.x, c.y + 4.5 * s)],
        stroke,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    state: &mut MiniHudState,
    snapshot: &PortSnapshot,
    services: &[DevServiceConfig],
    service_mgr: &ServiceManager,
    _pinned_ports: &HashSet<u16>,
    group_meta: &HashMap<String, ServiceGroupMeta>,
    hidden: &HashSet<String>,
    actions: &mut Vec<MiniHudAction>,
) {
    let p = Palette::of(ui);
    let ctx = ui.ctx().clone();
    let (overall, _running_count) = compute_overall_status(service_mgr);
    let rows = visible_runs(services, snapshot, service_mgr, group_meta);
    let active_rows: Vec<&RowInfo> = rows
        .iter()
        .filter(|r| r.st != DevServiceState::Stopped && !hidden.contains(&r.service_id))
        .collect();

    // Animate smoothly only while a service is building/starting.
    if overall == OverallStatus::Building {
        ctx.request_repaint_after(Duration::from_millis(33));
    }

    let target_collapsed = collapsed_size(active_rows.len());
    let target_expanded = expanded_size(rows.len());
    let was_expanded = state.expanded;
    let outer_pos = ctx.input(|i| i.viewport().outer_rect.map(|r| r.min));

    // Track the current resting position of the pill (when collapsed) or
    // re-derive it if the user dragged a pinned expanded HUD to a new spot.
    if !was_expanded {
        if let Some(pos) = outer_pos {
            state.collapsed_pos = Some(pos);
            state.collapsed_size = Some(target_collapsed);
        }
    } else if let Some(pos) = outer_pos {
        let moved = state
            .last_applied_pos
            .is_some_and(|last| (pos.x - last.x).abs() > 1.5 || (pos.y - last.y).abs() > 1.5);
        if moved {
            let ew = state.last_applied_size.map(|s| s[0]).unwrap_or(target_expanded[0]);
            let eh = state.last_applied_size.map(|s| s[1]).unwrap_or(target_expanded[1]);
            let cw = state.collapsed_size.map(|s| s[0]).unwrap_or(target_collapsed[0]);
            let ch = state.collapsed_size.map(|s| s[1]).unwrap_or(target_collapsed[1]);
            let px = if state.anchor_right { pos.x + ew - cw } else { pos.x };
            let py = if state.anchor_bottom { pos.y + eh - ch } else { pos.y };
            state.collapsed_pos = Some(pos2(px, py));
            state.last_applied_pos = Some(pos);
        }
    }

    if !state.expanded {
        show_collapsed(
            ui,
            state,
            collapsed_status(&active_rows),
            &active_rows,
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
            &rows,
            hidden,
            service_mgr,
            &p,
            &ctx,
            actions,
        );
    }

    // Apply viewport resize & smart edge-aware placement.
    if state.collapsed_drag_pending {
        state.collapsed_drag_pending = false;
        let target = target_collapsed;
        let cursor = cursor_pos_logical(&ctx);
        let raw_pos = if let Some(c) = cursor {
            pos2(c.x - target[0] * 0.5, c.y - target[1] * 0.5)
        } else if let Some(pos) = outer_pos {
            pos
        } else {
            Pos2::ZERO
        };
        let work_area = monitor_work_area_logical(
            cursor.unwrap_or(pos2(raw_pos.x + target[0] * 0.5, raw_pos.y + target[1] * 0.5)),
            &ctx,
        );
        let pill_pos = clamp_pos_to_work_area(raw_pos, target, work_area);
        state.collapsed_pos = Some(pill_pos);
        state.collapsed_size = Some(target);
        state.last_applied_size = Some(target);
        state.last_applied_pos = Some(pill_pos);
        state.anchor_right = false;
        state.anchor_bottom = false;
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(target[0], target[1])));
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pill_pos));
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        ctx.request_repaint();
    } else if state.expanded && (!was_expanded || state.last_applied_size != Some(target_expanded)) {
        if let Some(pill_pos) = state.collapsed_pos.or(outer_pos) {
            let pill_sz = state.collapsed_size.unwrap_or(target_collapsed);
            let work_area = monitor_work_area_logical(
                pos2(pill_pos.x + pill_sz[0] * 0.5, pill_pos.y + pill_sz[1] * 0.5),
                &ctx,
            );
            let (new_pos, anchor_right, anchor_bottom) =
                place_expanded(pill_pos, pill_sz, target_expanded, work_area);
            state.anchor_right = anchor_right;
            state.anchor_bottom = anchor_bottom;
            state.last_applied_pos = Some(new_pos);
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(new_pos));
        }
        state.last_applied_size = Some(target_expanded);
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(
            target_expanded[0],
            target_expanded[1],
        )));
    } else if !state.expanded && was_expanded {
        state.last_applied_size = Some(target_collapsed);
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(
            target_collapsed[0],
            target_collapsed[1],
        )));
        if let Some(mut pill_pos) = state.collapsed_pos {
            // The pill may have changed width while expanded; keep its right edge put.
            if state.anchor_right
                && let Some(old) = state.collapsed_size
            {
                pill_pos.x += old[0] - target_collapsed[0];
            }
            state.collapsed_pos = Some(pill_pos);
            state.collapsed_size = Some(target_collapsed);
            state.last_applied_pos = Some(pill_pos);
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pill_pos));
        }
    } else if !state.expanded && state.last_applied_size != Some(target_collapsed) {
        let old_sz = state.last_applied_size.unwrap_or(target_collapsed);
        if let Some(pos) = outer_pos {
            let work_area = monitor_work_area_logical(
                pos2(pos.x + old_sz[0] * 0.5, pos.y + old_sz[1] * 0.5),
                &ctx,
            );
            if let Some(area) = work_area
                && pos.x + target_collapsed[0] > area.right()
            {
                let new_x = (pos.x + old_sz[0] - target_collapsed[0]).max(area.left());
                let new_pos = pos2(new_x, pos.y);
                state.collapsed_pos = Some(new_pos);
                state.last_applied_pos = Some(new_pos);
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(new_pos));
            }
        }
        state.collapsed_size = Some(target_collapsed);
        state.last_applied_size = Some(target_collapsed);
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(
            target_collapsed[0],
            target_collapsed[1],
        )));
    }
}

#[allow(clippy::too_many_arguments)]
fn show_collapsed(
    ui: &mut Ui,
    state: &mut MiniHudState,
    overall: OverallStatus,
    items: &[&RowInfo],
    service_mgr: &ServiceManager,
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

            if items.is_empty() {
                let glyph_rect = Rect::from_center_size(c, vec2(14.0, 14.0));
                widgets::paint_icon(painter, glyph_rect, Icon::Play, p.text_dim);
            } else {
                let visible = items.len().min(MAX_COLLAPSED_CIRCLES);
                let multi = visible > 1;
                let ring_r = if multi { 8.2 } else { 9.5 };
                let dot_r = if multi { 3.3 } else { 4.0 };
                let badge_r = if multi { 4.7 } else { 5.5 };
                let plug_scale = if multi { 0.54 } else { 0.65 };

                for (idx, item) in items.iter().take(visible).enumerate() {
                    let ic = if multi {
                        pos2(
                            rect.left() + 5.0 + COLLAPSED_SLOT_W * (idx as f32 + 0.5),
                            c.y,
                        )
                    } else {
                        c
                    };
                    let item_color = state_color(item.st, p);
                    match item.st {
                        DevServiceState::Starting | DevServiceState::Restarting => {
                            paint_spinner(painter, ic, ring_r, 1.9, item_color, t, 5.2);
                            painter.circle_filled(ic, dot_r * 0.75, item_color);
                        }
                        DevServiceState::Running => {
                            painter.circle_filled(ic, ring_r, item_color.gamma_multiply(0.18));
                            painter.circle_stroke(
                                ic,
                                ring_r,
                                Stroke::new(1.4, item_color.gamma_multiply(0.55)),
                            );
                            painter.circle_filled(ic, dot_r, item_color);
                        }
                        DevServiceState::Crashed => {
                            painter.circle_filled(ic, ring_r, item_color.gamma_multiply(0.18));
                            painter.circle_stroke(ic, ring_r, Stroke::new(1.5, item_color));
                            painter.text(
                                ic,
                                Align2::CENTER_CENTER,
                                "!",
                                semibold(if multi { 11.5 } else { 13.0 }),
                                item_color,
                            );
                        }
                        DevServiceState::Stopped => {}
                    }

                    if item.owned_port.is_some() {
                        let badge_c = if multi {
                            pos2(ic.x + ring_r * 0.82, ic.y - ring_r * 0.82)
                        } else {
                            pos2(rect.right() - 8.0, rect.top() + 8.0)
                        };
                        painter.circle_filled(badge_c, badge_r, item_color);
                        paint_mini_plug(
                            painter,
                            badge_c,
                            plug_scale,
                            Color32::from_rgb(12, 16, 14),
                        );
                    }
                }
            }

            let lines: Vec<String> = items
                .iter()
                .take(6)
                .map(|item| match item.owned_port {
                    Some(port) => format!("{} · :{port}", item.name),
                    None => item.name.clone(),
                })
                .collect();
            let listing = if lines.is_empty() {
                String::new()
            } else {
                format!("\n{}", lines.join("\n"))
            };
            resp.clone()
                .on_hover_text(format!(
                    "NightRun · {}{listing}\n\nHover/click to expand · Drag to move · Right-click for Full UI",
                    summary_text(service_mgr)
                ))
                .pointer();

            resp.context_menu(|ui| {
                if ui.button("Open Full NightRun").clicked() {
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

            // Clear drag suppression once the native drag ends and mouse button is up.
            let any_down = ctx.input(|i| i.pointer.any_down());
            let suppress_active = if let Some(until) = state.drag_suppress_until {
                if any_down || Instant::now() < until {
                    true
                } else {
                    state.drag_suppress_until = None;
                    state.was_dragging = false;
                    false
                }
            } else {
                false
            };

            // Click pins open; hover expands temporarily.
            if resp.clicked() {
                state.expanded = true;
                state.pinned_open = true;
                state.hover_left_at = None;
                state.was_dragging = false;
                state.drag_suppress_until = None;
            } else if resp.hovered() && !resp.dragged() && !state.was_dragging && !suppress_active {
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
    rows: &[RowInfo],
    hidden: &HashSet<String>,
    service_mgr: &ServiceManager,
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
                    "Open full NightRun window",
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
                    "NightRun",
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
                    &summary_text(service_mgr),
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
                    if !state.pinned_open {
                        // Collapse to the small pill under the cursor so the user
                        // can position it precisely into screen corners.
                        state.expanded = false;
                        state.hover_left_at = None;
                        state.was_dragging = true;
                        state.drag_suppress_until =
                            Some(Instant::now() + Duration::from_millis(350));
                        state.collapsed_drag_pending = true;
                    } else {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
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
                empty_state(
                    ui,
                    p,
                    "No open tabs",
                    "Started services appear here as tabs.",
                    None,
                );
            } else {
                let mut list = |ui: &mut Ui| {
                    ui.spacing_mut().item_spacing.y = ROW_GAP;
                    for info in rows {
                        service_row(ui, info, hidden.contains(&info.service_id), t, p, actions);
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

            // Right-click anywhere in expanded view also offers Full UI.
            ui.response().context_menu(|ui| {
                if ui.button("Open Full NightRun").clicked() {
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

const CHIP_H: f32 = 15.0;
const CHIP_PAD_X: f32 = 6.0;

/// Lays out the project label (last segment of a nested group) and picks its colors.
fn group_chip(
    painter: &egui::Painter,
    info: &RowInfo,
    max_w: f32,
) -> (std::sync::Arc<egui::Galley>, Color32, Color32) {
    let color = color_rgb(info.group_color);
    let lum =
        0.299 * color.r() as f32 + 0.587 * color.g() as f32 + 0.114 * color.b() as f32;
    let fg = if lum > 155.0 {
        Color32::from_rgb(20, 24, 30)
    } else {
        Color32::from_rgb(248, 250, 252)
    };
    let mut job = LayoutJob::simple(
        group_leaf_name(&info.group).to_string(),
        semibold(TextSize::XS - 1.0),
        fg,
        (max_w - CHIP_PAD_X * 2.0).max(10.0),
    );
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    (painter.layout_job(job), color, fg)
}

fn paint_group_chip(
    painter: &egui::Painter,
    pos: Pos2,
    (galley, color, fg): (std::sync::Arc<egui::Galley>, Color32, Color32),
    dim: bool,
) {
    let chip = Rect::from_min_size(pos, vec2(galley.size().x + CHIP_PAD_X * 2.0, CHIP_H));
    let bg = if dim { color.gamma_multiply(0.6) } else { color };
    painter.rect_filled(chip, 4.0, bg);
    painter.galley(
        pos2(chip.left() + CHIP_PAD_X, chip.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
}

/// One monitor row: status + name, a detail line (port · uptime · RAM), and actions.
fn service_row(
    ui: &mut Ui,
    info: &RowInfo,
    collapsed_hidden: bool,
    t: f32,
    p: &Palette,
    actions: &mut Vec<MiniHudAction>,
) {
    let st = info.st;
    let sc = state_color(st, p);
    let stopped = st == DevServiceState::Stopped;

    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    // Created before the buttons so those stay on top and win their own clicks.
    let row_resp = ui.interact(
        rect,
        ui.scope_id().with(("hud-row", info.run_id)),
        Sense::click(),
    );
    if row_resp.clicked() {
        actions.push(MiniHudAction::OpenRun {
            run_id: info.run_id,
            service_id: info.service_id.clone(),
        });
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
    let n_btns = if st == DevServiceState::Running || !st.is_active() {
        3
    } else {
        2
    };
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
            actions.push(MiniHudAction::StopRun(info.run_id));
        }
        if st == DevServiceState::Running && button(ui, Icon::Restart, "Restart") {
            actions.push(MiniHudAction::RestartRun {
                run_id: info.run_id,
                service_id: info.service_id.clone(),
            });
        }
    } else {
        if button(ui, Icon::Close, "Close tab") {
            actions.push(MiniHudAction::CloseRun(info.run_id));
        }
        if button(ui, Icon::Play, "Play") {
            actions.push(MiniHudAction::StartRun {
                run_id: info.run_id,
                service_id: info.service_id.clone(),
            });
        }
    }

    let (eye, tip) = if collapsed_hidden {
        (Icon::EyeOff, "Hidden in the collapsed HUD. Click to show it there")
    } else {
        (Icon::Eye, "Shown in the collapsed HUD. Click to hide it there")
    };
    if button(ui, eye, tip) {
        actions.push(MiniHudAction::SetCollapsedHidden {
            service_id: info.service_id.clone(),
            hidden: !collapsed_hidden,
        });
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
    // Project chip first, then the service name, which gets the remaining width.
    let chip = group_chip(painter, info, text_w * 0.45);
    let chip_w = chip.0.size().x + CHIP_PAD_X * 2.0;
    let mut name_job = LayoutJob::simple(
        info.name.clone(),
        semibold(TextSize::MD),
        name_color,
        (text_w - chip_w - 6.0).max(10.0),
    );
    name_job.wrap.max_rows = 1;
    name_job.wrap.break_anywhere = true;
    let name_galley = painter.layout_job(name_job);
    // Chip top and port chip bottom are equally far from the row edges.
    let line_cy = rect.top() + 15.0;
    paint_group_chip(
        painter,
        pos2(text_x, line_cy - CHIP_H * 0.5),
        chip,
        stopped,
    );
    // The glyphs sit low in their line box, so lift the name by a point.
    let name_pos = pos2(text_x + chip_w + 6.0, line_cy - name_galley.size().y * 0.5 - 1.0);
    painter.galley(name_pos, name_galley, name_color);

    let port = info.live_port.or(info.expected_port);
    let show_chips = matches!(st, DevServiceState::Running | DevServiceState::Starting)
        && !info.live_ports.is_empty();

    if show_chips {
        let chip_font = FontId::monospace(TextSize::XS - 1.0);
        let chip_h = 16.0;
        let chip_pad_x = 5.0;
        let chip_gap = 4.0;
        let max_x = rect.right() - btns_w - 4.0;
        let chip_y = rect.top() + 24.5;
        let mut cx = text_x;

        for (p_num, url) in &info.live_ports {
            let label = format!(":{p_num}");
            let text_galley = ui
                .painter()
                .layout_no_wrap(label.clone(), chip_font.clone(), p.added);
            let chip_w = text_galley.size().x + chip_pad_x * 2.0;
            if cx + chip_w > max_x && cx > text_x {
                break;
            }
            let chip_rect = Rect::from_min_size(pos2(cx, chip_y), vec2(chip_w, chip_h));
            let resp = ui
                .interact(
                    chip_rect,
                    ui.scope_id().with(("hud-row-port", info.run_id, *p_num)),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("Open {url} in browser"));
            let (bg, border) = if resp.hovered() {
                (p.added.gamma_multiply(0.30), p.added)
            } else {
                (p.added.gamma_multiply(0.18), p.added.gamma_multiply(0.35))
            };
            let painter = ui.painter();
            painter.rect(
                chip_rect,
                Radius::SM,
                bg,
                Stroke::new(1.0, border),
                StrokeKind::Inside,
            );
            painter.galley(
                pos2(
                    chip_rect.left() + chip_pad_x,
                    chip_rect.center().y - text_galley.size().y * 0.5,
                ),
                text_galley,
                p.added,
            );
            if resp.clicked() {
                actions.push(MiniHudAction::OpenBrowser(url.clone()));
            }
            cx += chip_w + chip_gap;
        }

        let mut parts: Vec<String> = Vec::new();
        if st == DevServiceState::Starting {
            parts.push("Starting…".to_string());
        } else {
            if let Some(u) = &info.uptime {
                parts.push(u.clone());
            }
            if let Some(m) = info.mem_mb {
                parts.push(fmt_mem(m));
            }
        }
        if !parts.is_empty() && cx + 16.0 < max_x {
            let meta = format!("· {}", parts.join(" · "));
            let meta_color = if st == DevServiceState::Starting {
                p.modified
            } else {
                p.text_dim
            };
            paint_trunc(
                ui.painter(),
                pos2(cx + 2.0, chip_y + 1.5),
                &meta,
                FontId::monospace(TextSize::XS),
                meta_color,
                max_x - (cx + 2.0),
            );
        }
    } else {
        let (detail, detail_color) = match st {
            DevServiceState::Running => {
                let mut parts: Vec<String> = Vec::new();
                let waiting_port = info.expected_port.is_some() && !info.port_live;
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
                } else if waiting_port {
                    (parts.join(" · "), p.modified)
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
            pos2(text_x, rect.top() + 25.5),
            &detail,
            FontId::monospace(TextSize::XS),
            detail_color,
            text_w,
        );
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use DevServiceState::{Running, Stopped};

    #[test]
    fn pill_is_gone_when_only_hidden_services_would_be_in_it() {
        let hidden = HashSet::from(["db".to_string()]);
        let has = |runs: &[(DevServiceState, &str)]| has_pill_content(runs.iter().copied(), &hidden);

        assert!(!has(&[]));
        assert!(!has(&[(Running, "db")]));
        assert!(!has(&[(Stopped, "db")]));
        assert!(!has(&[(Running, "db"), (Stopped, "web")]));
        assert!(has(&[(Running, "db"), (Running, "web")]));
        assert!(has(&[(Stopped, "db"), (Stopped, "web")]));
    }
}
