//! Sysinternals Process Explorer–style process tree dialog with per-process and
//! process-tree termination, search, filtering, sorting, and detailed inspection.
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::{
    Color32, FontId, Frame, Key, Margin, Rect, RichText, ScrollArea, Sense, Stroke, pos2,
    vec2,
};
use nightrun_core::model::{PortSnapshot, ProcessInfo};
use nightrun_core::tree;
use serde::{Deserialize, Serialize};

use crate::fonts::semibold;
use crate::ram_view::format_ram;
use crate::theme::{Palette, Radius, Space, TextSize};
use crate::widgets::{self, Icon, Pointer as _};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProcessSort {
    Name,
    Pid,
    Cpu,
    Ram,
    Threads,
    Ports,
}

impl ProcessSort {
    fn default_asc(self) -> bool {
        match self {
            Self::Name | Self::Pid | Self::Ports => true,
            Self::Cpu | Self::Ram | Self::Threads => false,
        }
    }
}

/// Widths of the resizable columns: process tree, PID, CPU, RAM, THR.
/// The trailing PORTS / CMD column takes the remaining width.
const DEFAULT_COL_WIDTHS: [f32; 5] = [380.0, 68.0, 68.0, 86.0, 56.0];
const MIN_COL_WIDTH: f32 = 40.0;

/// State of the Process Explorer remembered between runs (stored in settings.json).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcessExplorerPrefs {
    pub query: String,
    pub ports_only: bool,
    pub hide_system: bool,
    pub sort_by: ProcessSort,
    pub sort_asc: bool,
    pub col_widths: [f32; 5],
    pub window_pos: Option<[f32; 2]>,
    pub window_size: Option<[f32; 2]>,
}

impl Default for ProcessExplorerPrefs {
    fn default() -> Self {
        Self {
            query: String::new(),
            ports_only: false,
            hide_system: false,
            sort_by: ProcessSort::Ram,
            sort_asc: false,
            col_widths: DEFAULT_COL_WIDTHS,
            window_pos: None,
            window_size: None,
        }
    }
}

pub enum ProcessExplorerAction {
    Close,
    KillPid(u32),
    KillTree(u32),
    Refresh,
}

pub struct ProcessExplorerDialog {
    pub query: String,
    pub scope_label: Option<String>,
    pub scope_pids: HashSet<u32>,
    pub ports_only: bool,
    pub hide_system: bool,
    pub sort_by: ProcessSort,
    pub sort_asc: bool,
    pub collapsed: HashSet<u32>,
    pub selected_pid: Option<u32>,
    pub col_widths: [f32; 5],
    pub window_pos: Option<[f32; 2]>,
    pub window_size: Option<[f32; 2]>,
}

impl ProcessExplorerDialog {
    fn from_prefs(prefs: &ProcessExplorerPrefs) -> Self {
        let mut col_widths = prefs.col_widths;
        for w in &mut col_widths {
            *w = if w.is_finite() { w.max(MIN_COL_WIDTH) } else { MIN_COL_WIDTH };
        }
        Self {
            query: prefs.query.clone(),
            scope_label: None,
            scope_pids: HashSet::new(),
            ports_only: prefs.ports_only,
            hide_system: prefs.hide_system,
            sort_by: prefs.sort_by,
            sort_asc: prefs.sort_asc,
            collapsed: HashSet::new(),
            selected_pid: None,
            col_widths,
            window_pos: prefs.window_pos,
            window_size: prefs.window_size,
        }
    }

    pub fn open_all(prefs: &ProcessExplorerPrefs) -> Self {
        Self::from_prefs(prefs)
    }

    pub fn open_scoped(prefs: &ProcessExplorerPrefs, label: String, pids: Vec<u32>) -> Self {
        let mut dlg = Self::from_prefs(prefs);
        dlg.selected_pid = pids.first().copied();
        dlg.scope_label = Some(label);
        dlg.scope_pids = pids.into_iter().collect();
        dlg
    }

    pub fn prefs(&self) -> ProcessExplorerPrefs {
        ProcessExplorerPrefs {
            query: self.query.clone(),
            ports_only: self.ports_only,
            hide_system: self.hide_system,
            sort_by: self.sort_by,
            sort_asc: self.sort_asc,
            col_widths: self.col_widths,
            window_pos: self.window_pos,
            window_size: self.window_size,
        }
    }
}

struct TreeRow {
    pid: u32,
    depth: usize,
    has_children: bool,
    is_collapsed: bool,
    /// Ancestor chain guide flags: `true` if that ancestor still has more siblings below.
    guides: Vec<bool>,
    is_last: bool,
}

fn sort_pids(
    pids: &mut [u32],
    processes: &HashMap<u32, ProcessInfo>,
    pid_ports: &HashMap<u32, Vec<u16>>,
    sort_by: ProcessSort,
    sort_asc: bool,
) {
    pids.sort_by(|a, b| {
        let pa = processes.get(a);
        let pb = processes.get(b);
        let ord = match sort_by {
            ProcessSort::Ram => {
                let ra = pa.map(|p| p.memory_mb).unwrap_or(0.0);
                let rb = pb.map(|p| p.memory_mb).unwrap_or(0.0);
                ra.total_cmp(&rb).then_with(|| a.cmp(b))
            }
            ProcessSort::Cpu => {
                let ca = pa.map(|p| p.cpu_percent).unwrap_or(0.0);
                let cb = pb.map(|p| p.cpu_percent).unwrap_or(0.0);
                ca.total_cmp(&cb).then_with(|| a.cmp(b))
            }
            ProcessSort::Threads => {
                let ta = pa.map(|p| p.thread_count).unwrap_or(0);
                let tb = pb.map(|p| p.thread_count).unwrap_or(0);
                ta.cmp(&tb).then_with(|| a.cmp(b))
            }
            ProcessSort::Name => {
                let na = pa.map(|p| p.name.to_ascii_lowercase()).unwrap_or_default();
                let nb = pb.map(|p| p.name.to_ascii_lowercase()).unwrap_or_default();
                na.cmp(&nb).then_with(|| a.cmp(b))
            }
            ProcessSort::Pid => a.cmp(b),
            ProcessSort::Ports => {
                // Processes with ports first (by lowest port), the rest by command line.
                let key = |pid: &u32, p: Option<&ProcessInfo>| {
                    let port = pid_ports.get(pid).and_then(|v| v.first().copied());
                    let cmd = p.map(|p| p.cmdline.to_ascii_lowercase()).unwrap_or_default();
                    (port.is_none(), port.unwrap_or(0), cmd)
                };
                key(a, pa).cmp(&key(b, pb)).then_with(|| a.cmp(b))
            }
        };
        if sort_asc { ord } else { ord.reverse() }
    });
}

fn build_visible_tree(
    snapshot: &PortSnapshot,
    pid_ports: &HashMap<u32, Vec<u16>>,
    dlg: &ProcessExplorerDialog,
) -> (Vec<TreeRow>, HashSet<u32>) {
    let processes = &snapshot.processes;
    let q = dlg.query.trim().to_ascii_lowercase();
    let has_scope = dlg.scope_label.is_some() && !dlg.scope_pids.is_empty();
    let has_filter = has_scope || !q.is_empty() || dlg.ports_only || dlg.hide_system;

    // 1. Determine direct matches.
    let mut direct_matches: HashSet<u32> = HashSet::new();
    for (&pid, info) in processes {
        if pid == 0 {
            continue;
        }
        if dlg.hide_system && (info.is_system || pid == 4) {
            continue;
        }
        if dlg.ports_only && !pid_ports.contains_key(&pid) {
            continue;
        }
        if has_scope && !dlg.scope_pids.contains(&pid) {
            continue;
        }
        if !q.is_empty() {
            let ports_match = pid_ports
                .get(&pid)
                .map(|pts| pts.iter().any(|pt| pt.to_string().contains(&q)))
                .unwrap_or(false);
            let name_match = info.name.to_ascii_lowercase().contains(&q);
            let pid_match = pid.to_string().contains(&q);
            let cmd_match = info.cmdline.to_ascii_lowercase().contains(&q);
            if !(name_match || pid_match || cmd_match || ports_match) {
                continue;
            }
        }
        direct_matches.insert(pid);
    }

    // When scoped to a group (e.g. Mobile), also include descendants of the scoped PIDs
    // so child processes spawned by the group are visible in the tree.
    if has_scope && q.is_empty() {
        let seeds: Vec<u32> = direct_matches.iter().copied().collect();
        for seed in seeds {
            for (desc_pid, _) in tree::descendants_with_depth(seed, processes) {
                if let Some(info) = processes.get(&desc_pid) {
                    if dlg.hide_system && (info.is_system || desc_pid == 4) {
                        continue;
                    }
                    if dlg.ports_only && !pid_ports.contains_key(&desc_pid) {
                        continue;
                    }
                    direct_matches.insert(desc_pid);
                }
            }
        }
    }

    // 2. Include ancestors of all direct matches so the tree hierarchy stays intact.
    let mut visible: HashSet<u32> = direct_matches.clone();
    if has_filter {
        for &pid in &direct_matches {
            for anc in tree::ancestors(pid, processes) {
                visible.insert(anc);
            }
        }
    }

    // 3. Build parent -> visible children map.
    let full_children = tree::children_map(processes);
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&ppid, kids) in &full_children {
        if !visible.contains(&ppid) {
            continue;
        }
        let mut vis_kids: Vec<u32> = kids
            .iter()
            .copied()
            .filter(|k| visible.contains(k))
            .collect();
        if !vis_kids.is_empty() {
            sort_pids(&mut vis_kids, processes, pid_ports, dlg.sort_by, dlg.sort_asc);
            children.insert(ppid, vis_kids);
        }
    }

    // 4. Find roots among visible PIDs.
    let mut roots: Vec<u32> = visible
        .iter()
        .copied()
        .filter(|&pid| {
            let ppid = processes.get(&pid).map(|p| p.ppid).unwrap_or(0);
            ppid == 0 || ppid == pid || !visible.contains(&ppid)
        })
        .collect();
    sort_pids(&mut roots, processes, pid_ports, dlg.sort_by, dlg.sort_asc);

    // 5. DFS flatten.
    let mut rows = Vec::with_capacity(visible.len());
    let mut visited = HashSet::new();

    #[allow(clippy::too_many_arguments)]
    fn walk(
        pid: u32,
        depth: usize,
        guides: Vec<bool>,
        is_last: bool,
        children: &HashMap<u32, Vec<u32>>,
        dlg: &ProcessExplorerDialog,
        visited: &mut HashSet<u32>,
        rows: &mut Vec<TreeRow>,
    ) {
        if !visited.insert(pid) {
            return;
        }
        let kids = children.get(&pid);
        let has_children = kids.map(|k| !k.is_empty()).unwrap_or(false);
        let is_collapsed = dlg.collapsed.contains(&pid);
        rows.push(TreeRow {
            pid,
            depth,
            has_children,
            is_collapsed,
            guides: guides.clone(),
            is_last,
        });
        if !is_collapsed {
            if let Some(kids) = kids {
                let len = kids.len();
                for (i, &kid) in kids.iter().enumerate() {
                    let kid_last = i + 1 == len;
                    let mut next_guides = guides.clone();
                    if depth > 0 {
                        next_guides.push(!is_last);
                    }
                    walk(
                        kid,
                        depth + 1,
                        next_guides,
                        kid_last,
                        children,
                        dlg,
                        visited,
                        rows,
                    );
                }
            }
        }
    }

    let root_len = roots.len();
    for (i, root) in roots.into_iter().enumerate() {
        walk(
            root,
            0,
            Vec::new(),
            i + 1 == root_len,
            &children,
            dlg,
            &mut visited,
            &mut rows,
        );
    }

    (rows, direct_matches)
}

pub fn show(
    ctx: &egui::Context,
    snapshot: &PortSnapshot,
    dlg: &mut ProcessExplorerDialog,
) -> Vec<ProcessExplorerAction> {
    let mut actions = Vec::new();
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        actions.push(ProcessExplorerAction::Close);
        return actions;
    }

    let screen = ctx.content_rect();
    let (win_w, win_h) = match dlg.window_size {
        Some([w, h]) if w.is_finite() && h.is_finite() => (
            w.clamp(680.0, screen.width().max(680.0)),
            h.clamp(420.0, screen.height().max(420.0)),
        ),
        _ => (
            (screen.width() * 0.86).clamp(720.0, 1180.0),
            (screen.height() * 0.84).clamp(480.0, 820.0),
        ),
    };
    let default_pos = match dlg.window_pos {
        Some([x, y]) if screen.contains(pos2(x + 40.0, y + 20.0)) => pos2(x, y),
        _ => pos2(
            screen.center().x - win_w / 2.0,
            screen.center().y - win_h / 2.0,
        ),
    };

    let mut pid_ports: HashMap<u32, Vec<u16>> = HashMap::new();
    for e in &snapshot.entries {
        let pts = pid_ports.entry(e.pid).or_default();
        if !pts.contains(&e.local_port) {
            pts.push(e.local_port);
        }
    }
    for pts in pid_ports.values_mut() {
        pts.sort_unstable();
    }

    let title = match &dlg.scope_label {
        Some(lbl) => format!("Process Explorer — {lbl}"),
        None => "Process Explorer — All Processes".to_string(),
    };

    let mut open = true;
    let mut content_size = None;
    let win_resp = egui::Window::new(title)
        .id(egui::Id::unique("process-explorer-window"))
        .open(&mut open)
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(true)
        .default_pos(default_pos)
        .default_size(vec2(win_w, win_h))
        .min_width(680.0)
        .min_height(420.0)
        .show(ctx, |ui| {
            let p = Palette::of(ui);
            content_size = Some(ui.max_rect().size());

            // 1. Toolbar
            Frame::new()
                .fill(p.panel_bg)
                .inner_margin(Margin::symmetric(10, 8))
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(Radius::MD)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        widgets::clearable_text_edit(ui, &mut dlg.query, Some(220.0), |te| {
                            te.hint_text("Filter name, PID, port, cmd…")
                        });

                        if let Some(scope) = dlg.scope_label.clone() {
                            if widgets::filter_chip(
                                ui,
                                &format!("Scope: {scope}  ×"),
                                true,
                                Some(p.accent),
                            )
                            .on_hover_text("Click to clear group scope and show all processes")
                            .clicked()
                            {
                                dlg.scope_label = None;
                                dlg.scope_pids.clear();
                            }
                        }

                        if widgets::filter_chip(
                            ui,
                            "Ports Only",
                            dlg.ports_only,
                            Some(p.accent),
                        )
                        .clicked()
                        {
                            dlg.ports_only = !dlg.ports_only;
                        }

                        if widgets::filter_chip(
                            ui,
                            "Hide System",
                            dlg.hide_system,
                            Some(p.modified),
                        )
                        .clicked()
                        {
                            dlg.hide_system = !dlg.hide_system;
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if widgets::icon_button(ui, Icon::Refresh, "Rescan processes now")
                                .clicked()
                            {
                                actions.push(ProcessExplorerAction::Refresh);
                            }
                            if widgets::icon_text_button(
                                ui,
                                Icon::ChevronUp,
                                "Collapse All",
                                false,
                            )
                            .on_hover_text("Collapse all parent processes")
                            .clicked()
                            {
                                for info in snapshot.processes.values() {
                                    dlg.collapsed.insert(info.pid);
                                }
                            }
                            if widgets::icon_text_button(
                                ui,
                                Icon::ExpandAll,
                                "Expand All",
                                false,
                            )
                            .on_hover_text("Expand all processes")
                            .clicked()
                            {
                                dlg.collapsed.clear();
                            }
                        });
                    });
                });

            ui.add_space(Space::SM);

            let (rows, direct_matches) = build_visible_tree(snapshot, &pid_ports, dlg);
            let total_ram: f32 = snapshot
                .processes
                .values()
                .filter(|pr| pr.pid != 0)
                .map(|pr| pr.memory_mb)
                .sum();

            // Summary strip
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} visible processes  •  {} total system processes  •  {} total working set",
                        rows.len(),
                        snapshot.processes.len().saturating_sub(1),
                        format_ram(total_ram),
                    ))
                    .size(TextSize::XS)
                    .color(p.text_dim),
                );
            });

            ui.add_space(Space::XS);

            // Reserve space for the bottom inspector pane when a process is selected.
            let detail_h = if dlg.selected_pid.is_some() { 138.0 } else { 0.0 };
            let table_h = (ui.available_height() - detail_h - Space::SM).max(160.0);

            // 2. Tree Table
            Frame::new()
                .fill(p.bg)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(Radius::MD)
                .show(ui, |ui| {
                    // Column header
                    let hdr_h = 26.0;
                    let (hdr_rect, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), hdr_h),
                        Sense::hover(),
                    );
                    ui.painter()
                        .rect_filled(hdr_rect, 0.0, p.panel_bg);
                    ui.painter().line_segment(
                        [hdr_rect.left_bottom(), hdr_rect.right_bottom()],
                        Stroke::new(1.0, p.border),
                    );

                    let w = dlg.col_widths;
                    let pid_x = hdr_rect.left() + w[0];
                    let cpu_x = pid_x + w[1];
                    let ram_x = cpu_x + w[2];
                    let thr_x = ram_x + w[3];
                    let port_x = thr_x + w[4];
                    let col_xs = [
                        hdr_rect.left(),
                        pid_x,
                        cpu_x,
                        ram_x,
                        thr_x,
                        port_x,
                        hdr_rect.right().max(port_x + 20.0),
                    ];
                    let cols: [(&str, ProcessSort); 6] = [
                        ("PROCESS TREE", ProcessSort::Name),
                        ("PID", ProcessSort::Pid),
                        ("CPU", ProcessSort::Cpu),
                        ("RAM", ProcessSort::Ram),
                        ("THR", ProcessSort::Threads),
                        ("PORTS / CMD", ProcessSort::Ports),
                    ];

                    for (i, (text, col)) in cols.iter().enumerate() {
                        let (x0, x1) = (col_xs[i], col_xs[i + 1]);
                        let text_x = if i == 0 { x0 + 10.0 } else { x0 };
                        let click_rect = Rect::from_min_max(
                            pos2(x0, hdr_rect.top()),
                            pos2((x1 - 5.0).max(x0 + 8.0), hdr_rect.bottom()),
                        );
                        let resp = ui.interact(
                            click_rect,
                            ui.scope_id().with(("pe-hdr", *text)),
                            Sense::click(),
                        );
                        let active = dlg.sort_by == *col;
                        let label = if active {
                            if dlg.sort_asc {
                                format!("{text} ▲")
                            } else {
                                format!("{text} ▼")
                            }
                        } else {
                            text.to_string()
                        };
                        let color = if active {
                            p.accent
                        } else if resp.hovered() {
                            p.text
                        } else {
                            p.text_dim
                        };
                        let g = ui.painter().layout_no_wrap(label, semibold(TextSize::XS), color);
                        ui.painter().with_clip_rect(click_rect).galley(
                            pos2(text_x, hdr_rect.center().y - g.size().y / 2.0),
                            g,
                            color,
                        );
                        if resp
                            .on_hover_text(format!("Sort by {text}"))
                            .pointer()
                            .clicked()
                        {
                            if dlg.sort_by == *col {
                                dlg.sort_asc = !dlg.sort_asc;
                            } else {
                                dlg.sort_by = *col;
                                dlg.sort_asc = col.default_asc();
                            }
                        }
                    }

                    // Column resize grips on the right edge of every column but the last.
                    for i in 0..5 {
                        let grip = Rect::from_center_size(
                            pos2(col_xs[i + 1], hdr_rect.center().y),
                            vec2(8.0, hdr_h),
                        );
                        let gresp = ui
                            .interact(
                                grip,
                                ui.scope_id().with(("pe-resize", i)),
                                Sense::click_and_drag(),
                            )
                            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
                            .on_hover_text("Drag to resize, double-click to reset");
                        if gresp.dragged() {
                            dlg.col_widths[i] =
                                (dlg.col_widths[i] + gresp.drag_delta().x).max(MIN_COL_WIDTH);
                        }
                        if gresp.double_clicked() {
                            dlg.col_widths[i] = DEFAULT_COL_WIDTHS[i];
                        }
                        let active = gresp.hovered() || gresp.dragged();
                        let c = grip.center();
                        ui.painter().line_segment(
                            [pos2(c.x, c.y - 7.0), pos2(c.x, c.y + 7.0)],
                            Stroke::new(
                                if active { 2.0 } else { 1.0 },
                                if active { p.accent } else { p.border },
                            ),
                        );
                    }

                    ScrollArea::vertical()
                        .id_salt("proc-explorer-tree-scroll")
                        .max_height(table_h - hdr_h)
                        .auto_shrink([false, false])
                        .show_rows(ui, 26.0, rows.len(), |ui, row_range| {
                            let avail_w = ui.available_width();
                            for idx in row_range {
                                let row = &rows[idx];
                                let Some(info) = snapshot.processes.get(&row.pid) else {
                                    continue;
                                };
                                let is_selected = dlg.selected_pid == Some(row.pid);
                                let is_match = direct_matches.contains(&row.pid);

                                let (row_rect, row_resp) = ui.allocate_exact_size(
                                    vec2(avail_w, 26.0),
                                    Sense::click(),
                                );

                                let bg = if is_selected {
                                    p.accent.gamma_multiply(0.18)
                                } else if row_resp.hovered() {
                                    p.hover
                                } else if idx % 2 == 1 {
                                    p.panel_bg.gamma_multiply(0.45)
                                } else {
                                    Color32::TRANSPARENT
                                };
                                if bg != Color32::TRANSPARENT {
                                    ui.painter().rect_filled(row_rect, 0.0, bg);
                                }
                                if is_selected {
                                    ui.painter().rect_filled(
                                        Rect::from_min_size(
                                            row_rect.left_top(),
                                            vec2(3.0, row_rect.height()),
                                        ),
                                        0.0,
                                        p.accent,
                                    );
                                }

                                let cy = row_rect.center().y;
                                let indent_step = 16.0;
                                let base_x = row_rect.left() + 8.0;

                                // Tree guide lines
                                let guide_color = p.border.gamma_multiply(0.85);
                                for (d, &has_more) in row.guides.iter().enumerate() {
                                    if has_more {
                                        let gx = base_x + (d as f32) * indent_step + 7.0;
                                        ui.painter().line_segment(
                                            [
                                                pos2(gx, row_rect.top()),
                                                pos2(gx, row_rect.bottom()),
                                            ],
                                            Stroke::new(1.0, guide_color),
                                        );
                                    }
                                }
                                if row.depth > 0 {
                                    let gx = base_x + ((row.depth - 1) as f32) * indent_step + 7.0;
                                    let bottom_y = if row.is_last { cy } else { row_rect.bottom() };
                                    ui.painter().line_segment(
                                        [pos2(gx, row_rect.top()), pos2(gx, bottom_y)],
                                        Stroke::new(1.0, guide_color),
                                    );
                                    ui.painter().line_segment(
                                        [pos2(gx, cy), pos2(gx + 8.0, cy)],
                                        Stroke::new(1.0, guide_color),
                                    );
                                }

                                let node_x = base_x + (row.depth as f32) * indent_step;

                                // Expand/collapse chevron
                                if row.has_children {
                                    let chev_rect = Rect::from_min_size(
                                        pos2(node_x, cy - 8.0),
                                        vec2(16.0, 16.0),
                                    );
                                    let chev_resp = ui.interact(
                                        chev_rect,
                                        ui.scope_id().with(("pe-chev", row.pid)),
                                        Sense::click(),
                                    );
                                    widgets::paint_icon(
                                        ui.painter(),
                                        chev_rect,
                                        if row.is_collapsed {
                                            Icon::ChevronRight
                                        } else {
                                            Icon::ChevronDown
                                        },
                                        if chev_resp.hovered() {
                                            p.text
                                        } else {
                                            p.text_dim
                                        },
                                    );
                                    if chev_resp.pointer().clicked() {
                                        if row.is_collapsed {
                                            dlg.collapsed.remove(&row.pid);
                                        } else {
                                            dlg.collapsed.insert(row.pid);
                                        }
                                    }
                                }

                                // Process name (clipped to name column)
                                let label_x = node_x + 18.0;
                                let max_name_w = (pid_x - label_x - 6.0).max(40.0);
                                let name_color = if is_match {
                                    if info.is_system {
                                        p.text_dim
                                    } else {
                                        p.text
                                    }
                                } else {
                                    p.text_dim.gamma_multiply(0.65)
                                };
                                let mut name_text = info.name.clone();
                                if info.is_system {
                                    name_text.push_str("  [SYS]");
                                } else if info.is_elevated {
                                    name_text.push_str("  [ADMIN]");
                                }
                                let name_clip = Rect::from_min_max(
                                    pos2(label_x, row_rect.top()),
                                    pos2(label_x + max_name_w, row_rect.bottom()),
                                );
                                let name_g = ui.painter().layout_no_wrap(
                                    name_text,
                                    if is_match && !info.is_system {
                                        semibold(TextSize::SM)
                                    } else {
                                        FontId::proportional(TextSize::SM)
                                    },
                                    name_color,
                                );
                                ui.painter().with_clip_rect(name_clip).galley(
                                    pos2(label_x, cy - name_g.size().y / 2.0),
                                    name_g,
                                    name_color,
                                );

                                // PID
                                let pid_g = ui.painter().layout_no_wrap(
                                    info.pid.to_string(),
                                    FontId::monospace(TextSize::XS),
                                    p.text_dim,
                                );
                                ui.painter()
                                    .with_clip_rect(Rect::from_min_max(
                                        pos2(pid_x, row_rect.top()),
                                        pos2(pid_x + w[1] - 4.0, row_rect.bottom()),
                                    ))
                                    .galley(
                                    pos2(pid_x, cy - pid_g.size().y / 2.0),
                                    pid_g,
                                    p.text_dim,
                                );

                                // CPU%
                                let cpu_color = if info.cpu_percent >= 10.0 {
                                    p.deleted
                                } else if info.cpu_percent >= 1.5 {
                                    p.modified
                                } else {
                                    p.text_dim
                                };
                                let cpu_g = ui.painter().layout_no_wrap(
                                    format!("{:.1}%", info.cpu_percent),
                                    FontId::monospace(TextSize::XS),
                                    cpu_color,
                                );
                                ui.painter()
                                    .with_clip_rect(Rect::from_min_max(
                                        pos2(cpu_x, row_rect.top()),
                                        pos2(cpu_x + w[2] - 4.0, row_rect.bottom()),
                                    ))
                                    .galley(
                                    pos2(cpu_x, cy - cpu_g.size().y / 2.0),
                                    cpu_g,
                                    cpu_color,
                                );

                                // RAM
                                let ram_color = if info.memory_mb >= 500.0 {
                                    p.modified
                                } else if info.memory_mb >= 100.0 {
                                    p.text
                                } else {
                                    p.text_dim
                                };
                                let ram_g = ui.painter().layout_no_wrap(
                                    format_ram(info.memory_mb),
                                    FontId::monospace(TextSize::XS),
                                    ram_color,
                                );
                                ui.painter()
                                    .with_clip_rect(Rect::from_min_max(
                                        pos2(ram_x, row_rect.top()),
                                        pos2(ram_x + w[3] - 4.0, row_rect.bottom()),
                                    ))
                                    .galley(
                                    pos2(ram_x, cy - ram_g.size().y / 2.0),
                                    ram_g,
                                    ram_color,
                                );

                                // Threads
                                let thr_g = ui.painter().layout_no_wrap(
                                    info.thread_count.to_string(),
                                    FontId::monospace(TextSize::XS),
                                    p.text_dim,
                                );
                                ui.painter()
                                    .with_clip_rect(Rect::from_min_max(
                                        pos2(thr_x, row_rect.top()),
                                        pos2(thr_x + w[4] - 4.0, row_rect.bottom()),
                                    ))
                                    .galley(
                                    pos2(thr_x, cy - thr_g.size().y / 2.0),
                                    thr_g,
                                    p.text_dim,
                                );

                                // Ports / Cmd
                                let actions_w = 56.0;
                                let port_max_w =
                                    (row_rect.right() - actions_w - port_x - 6.0).max(20.0);
                                let extra_str = if let Some(pts) = pid_ports.get(&row.pid) {
                                    let s: Vec<String> =
                                        pts.iter().take(4).map(|pt| format!(":{pt}")).collect();
                                    let mut out = s.join(" ");
                                    if pts.len() > 4 {
                                        out.push_str(&format!(" +{}", pts.len() - 4));
                                    }
                                    out
                                } else {
                                    info.cmdline.clone()
                                };
                                if !extra_str.is_empty() {
                                    let extra_color = if pid_ports.contains_key(&row.pid) {
                                        p.accent
                                    } else {
                                        p.text_dim
                                    };
                                    let clip = Rect::from_min_max(
                                        pos2(port_x, row_rect.top()),
                                        pos2(port_x + port_max_w, row_rect.bottom()),
                                    );
                                    let g = ui.painter().layout_no_wrap(
                                        extra_str,
                                        FontId::monospace(TextSize::XS),
                                        extra_color,
                                    );
                                    ui.painter().with_clip_rect(clip).galley(
                                        pos2(port_x, cy - g.size().y / 2.0),
                                        g,
                                        extra_color,
                                    );
                                }

                                // Row action buttons: Kill PID & Kill Tree
                                if row.pid != 4 && row.pid != std::process::id() {
                                    let kill_rect = Rect::from_min_size(
                                        pos2(row_rect.right() - 50.0, cy - 10.0),
                                        vec2(20.0, 20.0),
                                    );
                                    let tree_rect = Rect::from_min_size(
                                        pos2(row_rect.right() - 26.0, cy - 10.0),
                                        vec2(20.0, 20.0),
                                    );

                                    let k_resp = ui.interact(
                                        kill_rect,
                                        ui.scope_id().with(("pe-kill", row.pid)),
                                        Sense::click(),
                                    );
                                    if k_resp.hovered() {
                                        ui.painter().rect_filled(
                                            kill_rect,
                                            Radius::SM,
                                            p.deleted.gamma_multiply(0.22),
                                        );
                                    }
                                    widgets::paint_icon(
                                        ui.painter(),
                                        kill_rect,
                                        Icon::Kill,
                                        if k_resp.hovered() { p.deleted } else { p.text_dim },
                                    );
                                    if k_resp
                                        .on_hover_text(format!("Kill process {} (PID {})", info.name, row.pid))
                                        .pointer()
                                        .clicked()
                                    {
                                        actions.push(ProcessExplorerAction::KillPid(row.pid));
                                    }

                                    let t_resp = ui.interact(
                                        tree_rect,
                                        ui.scope_id().with(("pe-ktree", row.pid)),
                                        Sense::click(),
                                    );
                                    if t_resp.hovered() {
                                        ui.painter().rect_filled(
                                            tree_rect,
                                            Radius::SM,
                                            p.deleted.gamma_multiply(0.28),
                                        );
                                    }
                                    widgets::paint_icon(
                                        ui.painter(),
                                        tree_rect,
                                        Icon::Trash,
                                        if t_resp.hovered() { p.deleted } else { p.text_dim },
                                    );
                                    if t_resp
                                        .on_hover_text(format!(
                                            "Kill process tree for {} (PID {} + all children)",
                                            info.name, row.pid
                                        ))
                                        .pointer()
                                        .clicked()
                                    {
                                        actions.push(ProcessExplorerAction::KillTree(row.pid));
                                    }
                                }

                                if row_resp.double_clicked() && row.has_children {
                                    if row.is_collapsed {
                                        dlg.collapsed.remove(&row.pid);
                                    } else {
                                        dlg.collapsed.insert(row.pid);
                                    }
                                } else if row_resp.pointer().clicked() {
                                    dlg.selected_pid = Some(row.pid);
                                }
                            }
                        });
                });

            // 3. Bottom Inspector Pane for selected process
            if let Some(sel_pid) = dlg.selected_pid {
                if let Some(info) = snapshot.processes.get(&sel_pid) {
                    ui.add_space(Space::SM);
                    let now_secs = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    let desc_count =
                        tree::descendants_with_depth(sel_pid, &snapshot.processes).len();

                    Frame::new()
                        .fill(p.panel_bg)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(Radius::MD)
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("{} (PID {})", info.name, info.pid))
                                        .font(semibold(TextSize::MD))
                                        .color(p.text),
                                );
                                ui.add_space(8.0);
                                if info.ppid != 0 && snapshot.processes.contains_key(&info.ppid) {
                                    let p_name = snapshot
                                        .processes
                                        .get(&info.ppid)
                                        .map(|pr| pr.name.as_str())
                                        .unwrap_or("parent");
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(format!(
                                                    "Parent: {p_name} ({})",
                                                    info.ppid
                                                ))
                                                .size(TextSize::XS)
                                                .color(p.accent),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_text("Jump to parent process")
                                        .pointer()
                                        .clicked()
                                    {
                                        dlg.selected_pid = Some(info.ppid);
                                    }
                                }

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if sel_pid != 4 && sel_pid != std::process::id() {
                                            if widgets::filled_button(
                                                ui,
                                                Some(Icon::Trash),
                                                &format!("Kill Tree ({})", desc_count + 1),
                                                p.deleted,
                                            )
                                            .clicked()
                                            {
                                                actions.push(ProcessExplorerAction::KillTree(
                                                    sel_pid,
                                                ));
                                            }
                                            if widgets::icon_text_button(
                                                ui,
                                                Icon::Kill,
                                                "Kill Process",
                                                false,
                                            )
                                            .clicked()
                                            {
                                                actions
                                                    .push(ProcessExplorerAction::KillPid(sel_pid));
                                            }
                                        }
                                    },
                                );
                            });

                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                let meta = format!(
                                    "RAM: {}   •   CPU: {:.1}%   •   Threads: {}   •   Uptime: {}   •   User: {}",
                                    format_ram(info.memory_mb),
                                    info.cpu_percent,
                                    info.thread_count,
                                    info.uptime_display(now_secs),
                                    if info.user.is_empty() { "—" } else { &info.user },
                                );
                                ui.label(
                                    RichText::new(meta)
                                        .font(FontId::monospace(TextSize::XS))
                                        .color(p.text_dim),
                                );
                            });

                            if let Some(pts) = pid_ports.get(&sel_pid) {
                                let pts_s: Vec<String> =
                                    pts.iter().map(|pt| format!(":{pt}")).collect();
                                ui.label(
                                    RichText::new(format!("Ports: {}", pts_s.join("  ")))
                                        .font(FontId::monospace(TextSize::XS))
                                        .color(p.accent),
                                );
                            }

                            let cmd_display = if !info.cmdline.is_empty() {
                                &info.cmdline
                            } else if !info.exe_path.is_empty() {
                                &info.exe_path
                            } else {
                                "—"
                            };
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Cmd:")
                                        .font(semibold(TextSize::XS))
                                        .color(p.text_dim),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(cmd_display)
                                            .font(FontId::monospace(TextSize::XS))
                                            .color(p.text),
                                    )
                                    .truncate(),
                                );
                                if cmd_display != "—"
                                    && widgets::icon_button(ui, Icon::Copy, "Copy command line")
                                        .clicked()
                                {
                                    ui.ctx().copy_text(cmd_display.to_string());
                                }
                            });
                        });
                }
            }
        });

    if let Some(r) = win_resp {
        let min = r.response.rect.min;
        dlg.window_pos = Some([min.x.round(), min.y.round()]);
    }
    if let Some(sz) = content_size {
        dlg.window_size = Some([sz.x.round(), sz.y.round()]);
    }

    if !open {
        actions.push(ProcessExplorerAction::Close);
    }

    actions
}
