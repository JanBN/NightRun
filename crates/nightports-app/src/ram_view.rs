//! Visual RAM consumption overview: squarified treemap + ranked top consumers list,
//! grouped by project/group hint or by individual process.
use std::collections::{HashMap, HashSet};

use egui::{Color32, FontId, Frame, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use nightports_core::model::{DevServiceConfig, PortSnapshot};

use crate::fonts::semibold;
use crate::theme::{Palette, Radius, Space, TextSize};
use crate::widgets::{self, Icon, Pointer as _};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RamGroupBy {
    #[default]
    Group,
    Process,
}

impl RamGroupBy {
    pub const ALL: [RamGroupBy; 2] = [RamGroupBy::Group, RamGroupBy::Process];

    pub fn label(self) -> &'static str {
        match self {
            RamGroupBy::Group => "By Project / Group",
            RamGroupBy::Process => "By Process",
        }
    }
}

#[derive(Default)]
pub struct RamUiState {
    pub group_by: RamGroupBy,
    pub dev_only: bool,
    pub listening_only: bool,
    pub query: String,
    pub selected_label: Option<String>,
}

pub enum RamAction {
    OpenProcessExplorer {
        label: Option<String>,
        pids: Vec<u32>,
    },
    KillPid(u32),
}

#[derive(Clone, Debug)]
struct RamBucket {
    label: String,
    subtitle: String,
    ram_mb: f32,
    cpu_percent: f32,
    pids: Vec<u32>,
    ports: Vec<u16>,
    is_dev: bool,
    color_idx: usize,
}

const MAX_TREEMAP_TILES: usize = 24;

pub fn format_ram(mb: f32) -> String {
    if mb >= 1024.0 {
        format!("{:.2} GB", mb / 1024.0)
    } else if mb >= 10.0 {
        format!("{:.0} MB", mb)
    } else {
        format!("{:.1} MB", mb)
    }
}

fn tile_color(idx: usize, is_dev: bool, is_other: bool, p: &Palette) -> Color32 {
    if is_other {
        return p.raised.gamma_multiply(1.15);
    }
    const PALETTE_DARK: [(u8, u8, u8); 10] = [
        (48, 122, 214),  // blue
        (46, 158, 102),  // emerald
        (140, 96, 224),  // violet
        (36, 158, 156),  // teal
        (206, 138, 42),  // amber
        (204, 86, 126),  // rose
        (82, 148, 226),  // sky
        (106, 168, 79),  // lime
        (186, 104, 200), // orchid
        (214, 110, 68),  // coral
    ];
    let (r, g, b) = PALETTE_DARK[idx % PALETTE_DARK.len()];
    let c = Color32::from_rgb(r, g, b);
    if is_dev {
        c
    } else {
        c.gamma_multiply(0.72)
    }
}

/// Simple slice-and-dice / balanced-split treemap layout (produces well-proportioned tiles).
fn layout_treemap(items: &[f32], rect: Rect) -> Vec<Rect> {
    let mut out = vec![Rect::NOTHING; items.len()];
    if items.is_empty() || rect.width() <= 1.0 || rect.height() <= 1.0 {
        return out;
    }
    let indices: Vec<usize> = (0..items.len()).collect();
    split_treemap(items, &indices, rect, &mut out);
    out
}

fn split_treemap(items: &[f32], indices: &[usize], rect: Rect, out: &mut [Rect]) {
    if indices.is_empty() || rect.width() <= 0.5 || rect.height() <= 0.5 {
        return;
    }
    if indices.len() == 1 {
        out[indices[0]] = rect;
        return;
    }
    let total: f32 = indices.iter().map(|&i| items[i].max(0.0)).sum();
    if total <= 0.0 {
        return;
    }

    // Find split point closest to half of total area.
    let mut acc = 0.0;
    let mut split = 1;
    let half = total * 0.5;
    for (pos, &idx) in indices.iter().enumerate() {
        let next = acc + items[idx].max(0.0);
        if pos > 0 && (next - half).abs() > (acc - half).abs() {
            split = pos;
            break;
        }
        acc = next;
        split = pos + 1;
    }
    split = split.clamp(1, indices.len() - 1);

    let (left_idx, right_idx) = indices.split_at(split);
    let left_sum: f32 = left_idx.iter().map(|&i| items[i].max(0.0)).sum();
    let ratio = (left_sum / total).clamp(0.01, 0.99);

    let (r1, r2) = if rect.width() >= rect.height() {
        let x_split = rect.left() + rect.width() * ratio;
        (
            Rect::from_min_max(rect.min, pos2(x_split, rect.bottom())),
            Rect::from_min_max(pos2(x_split, rect.top()), rect.max),
        )
    } else {
        let y_split = rect.top() + rect.height() * ratio;
        (
            Rect::from_min_max(rect.min, pos2(rect.right(), y_split)),
            Rect::from_min_max(pos2(rect.left(), y_split), rect.max),
        )
    };

    split_treemap(items, left_idx, r1, out);
    split_treemap(items, right_idx, r2, out);
}

fn build_buckets(
    snapshot: &PortSnapshot,
    services: &[DevServiceConfig],
    state: &RamUiState,
) -> Vec<RamBucket> {
    // Map expected ports -> service group name for richer grouping.
    let mut port_to_group: HashMap<u16, String> = HashMap::new();
    for svc in services {
        if let Some(port) = svc.expected_port {
            let grp = if svc.group.trim().is_empty() {
                svc.name.clone()
            } else {
                svc.group.clone()
            };
            port_to_group.insert(port, grp);
        }
    }

    // Aggregate unique PIDs from snapshot entries.
    let mut pid_ports: HashMap<u32, Vec<u16>> = HashMap::new();
    let mut pid_dev: HashMap<u32, bool> = HashMap::new();
    let mut pid_hint: HashMap<u32, String> = HashMap::new();
    let mut pid_name: HashMap<u32, String> = HashMap::new();
    let mut pid_listen: HashSet<u32> = HashSet::new();

    for entry in &snapshot.entries {
        if entry.state.is_listening() {
            pid_listen.insert(entry.pid);
        }
        if state.listening_only && !entry.state.is_listening() {
            continue;
        }
        let ports = pid_ports.entry(entry.pid).or_default();
        if !ports.contains(&entry.local_port) {
            ports.push(entry.local_port);
        }
        *pid_dev.entry(entry.pid).or_insert(false) |= entry.is_dev;
        pid_name
            .entry(entry.pid)
            .or_insert_with(|| entry.process_name.clone());
        if !entry.project_hint.trim().is_empty() {
            pid_hint
                .entry(entry.pid)
                .or_insert_with(|| entry.project_hint.clone());
        } else if let Some(grp) = port_to_group.get(&entry.local_port) {
            pid_hint.entry(entry.pid).or_insert_with(|| grp.clone());
        }
    }

    let q = state.query.trim().to_ascii_lowercase();
    let mut map: HashMap<String, RamBucket> = HashMap::new();

    for (pid, mut ports) in pid_ports {
        let is_dev = *pid_dev.get(&pid).unwrap_or(&false);
        if state.dev_only && !is_dev {
            continue;
        }
        let proc_info = snapshot.processes.get(&pid);
        let ram_mb = proc_info.map(|p| p.memory_mb).unwrap_or(0.0);
        let cpu = proc_info.map(|p| p.cpu_percent).unwrap_or(0.0);
        let pname = pid_name
            .get(&pid)
            .cloned()
            .or_else(|| proc_info.map(|p| p.name.clone()))
            .unwrap_or_else(|| format!("PID {pid}"));
        let hint = pid_hint.get(&pid).cloned().unwrap_or_default();

        ports.sort_unstable();

        let (key, subtitle) = match state.group_by {
            RamGroupBy::Group => {
                if !hint.is_empty() {
                    (hint.clone(), "project / group".to_string())
                } else {
                    (pname.clone(), "process".to_string())
                }
            }
            RamGroupBy::Process => (
                format!("{pname} ({pid})"),
                if hint.is_empty() {
                    format!("PID {pid}")
                } else {
                    hint.clone()
                },
            ),
        };

        if !q.is_empty() {
            let matches_key = key.to_ascii_lowercase().contains(&q);
            let matches_name = pname.to_ascii_lowercase().contains(&q);
            let matches_hint = hint.to_ascii_lowercase().contains(&q);
            let matches_port = ports.iter().any(|pt| pt.to_string().contains(&q));
            let matches_pid = pid.to_string().contains(&q);
            if !(matches_key || matches_name || matches_hint || matches_port || matches_pid) {
                continue;
            }
        }

        let bucket = map.entry(key.clone()).or_insert_with(|| RamBucket {
            label: key,
            subtitle,
            ram_mb: 0.0,
            cpu_percent: 0.0,
            pids: Vec::new(),
            ports: Vec::new(),
            is_dev: false,
            color_idx: 0,
        });
        bucket.ram_mb += ram_mb;
        bucket.cpu_percent += cpu;
        bucket.pids.push(pid);
        for pt in ports {
            if !bucket.ports.contains(&pt) {
                bucket.ports.push(pt);
            }
        }
        bucket.is_dev |= is_dev;
    }

    let mut buckets: Vec<RamBucket> = map.into_values().collect();
    buckets.sort_by(|a, b| {
        b.ram_mb
            .partial_cmp(&a.ram_mb)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.label.cmp(&b.label))
    });
    for (idx, b) in buckets.iter_mut().enumerate() {
        b.ports.sort_unstable();
        b.color_idx = idx;
    }
    buckets
}

pub fn show(
    ui: &mut Ui,
    snapshot: &PortSnapshot,
    services: &[DevServiceConfig],
    state: &mut RamUiState,
    actions: &mut Vec<RamAction>,
) {
    let p = Palette::of(ui);

    // Toolbar
    Frame::new()
        .fill(p.panel_bg)
        .inner_margin(Margin::symmetric(12, 8))
        .stroke(Stroke::new(1.0, p.border))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                widgets::clearable_text_edit(ui, &mut state.query, Some(220.0), |te| {
                    te.hint_text("Filter project, process, port…")
                });
                ui.add_space(4.0);
                let items: Vec<(RamGroupBy, &str)> =
                    RamGroupBy::ALL.iter().map(|&g| (g, g.label())).collect();
                if let Some(next) = widgets::segmented(ui, state.group_by, &items) {
                    state.group_by = next;
                    state.selected_label = None;
                }
                ui.add_space(4.0);
                if widgets::filter_chip(ui, "Dev Only", state.dev_only, Some(p.added)).clicked() {
                    state.dev_only = !state.dev_only;
                }
                if widgets::filter_chip(ui, "Listening", state.listening_only, Some(p.accent))
                    .clicked()
                {
                    state.listening_only = !state.listening_only;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::primary_button(ui, Some(Icon::Layers), "Process Explorer")
                        .on_hover_text("Open Sysinternals-style Process Tree Explorer for all processes")
                        .clicked()
                    {
                        actions.push(RamAction::OpenProcessExplorer {
                            label: None,
                            pids: Vec::new(),
                        });
                    }
                });
            });
        });

    let buckets = build_buckets(snapshot, services, state);
    let total_ram: f32 = buckets.iter().map(|b| b.ram_mb).sum();
    let dev_ram: f32 = buckets.iter().filter(|b| b.is_dev).map(|b| b.ram_mb).sum();
    let total_pids: usize = buckets.iter().map(|b| b.pids.len()).sum();

    if buckets.is_empty() || total_ram <= 0.0 {
        ui.vertical_centered(|ui| {
            ui.add_space(64.0);
            ui.label(
                RichText::new("No matching processes with memory usage data.")
                    .font(semibold(TextSize::MD))
                    .color(p.text_dim),
            );
            ui.label(
                RichText::new("Try clearing filters or waiting for the next port scan.")
                    .size(TextSize::SM)
                    .color(p.text_dim),
            );
        });
        return;
    }

    // Build treemap tiles (cap at MAX_TREEMAP_TILES, grouping tail into "Other").
    let mut tiles: Vec<(RamBucket, bool)> = Vec::new();
    if buckets.len() > MAX_TREEMAP_TILES {
        for b in buckets.iter().take(MAX_TREEMAP_TILES - 1) {
            tiles.push((b.clone(), false));
        }
        let mut other = RamBucket {
            label: format!("Other ({} items)", buckets.len() - (MAX_TREEMAP_TILES - 1)),
            subtitle: "small consumers".to_string(),
            ram_mb: 0.0,
            cpu_percent: 0.0,
            pids: Vec::new(),
            ports: Vec::new(),
            is_dev: false,
            color_idx: 0,
        };
        for b in buckets.iter().skip(MAX_TREEMAP_TILES - 1) {
            other.ram_mb += b.ram_mb;
            other.cpu_percent += b.cpu_percent;
            other.pids.extend(&b.pids);
        }
        tiles.push((other, true));
    } else {
        for b in &buckets {
            tiles.push((b.clone(), false));
        }
    }

    Frame::new()
        .fill(p.bg)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            // Summary KPI strip
            ui.horizontal(|ui| {
                kpi_badge(ui, &p, "TOTAL RAM", &format_ram(total_ram), p.accent);
                kpi_badge(
                    ui,
                    &p,
                    "DEV STACK",
                    &format!(
                        "{} ({:.0}%)",
                        format_ram(dev_ram),
                        if total_ram > 0.0 {
                            dev_ram / total_ram * 100.0
                        } else {
                            0.0
                        }
                    ),
                    p.added,
                );
                kpi_badge(ui, &p, "GROUPS", &buckets.len().to_string(), p.text);
                kpi_badge(ui, &p, "PROCESSES", &total_pids.to_string(), p.text_dim);
            });

            ui.add_space(Space::MD);

            // Squarified / balanced treemap panel
            let map_height = (ui.available_height() * 0.48).clamp(180.0, 420.0);
            let (map_rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), map_height), Sense::hover());
            ui.painter()
                .rect_filled(map_rect, Radius::MD, p.panel_bg);
            ui.painter().rect_stroke(
                map_rect,
                Radius::MD,
                Stroke::new(1.0, p.border),
                StrokeKind::Inside,
            );

            let values: Vec<f32> = tiles.iter().map(|(b, _)| b.ram_mb).collect();
            let inner_map = map_rect.shrink(4.0);
            let rects = layout_treemap(&values, inner_map);

            for (i, ((bucket, is_other), tile_rect)) in tiles.iter().zip(rects.iter()).enumerate() {
                let r = tile_rect.shrink(2.0);
                if r.width() < 3.0 || r.height() < 3.0 {
                    continue;
                }
                let resp = ui.interact(
                    r,
                    ui.scope_id().with(("ram-tile", i, &bucket.label)),
                    Sense::click(),
                );
                let selected = state.selected_label.as_deref() == Some(bucket.label.as_str());
                let base_color = tile_color(bucket.color_idx, bucket.is_dev, *is_other, &p);
                let fill = if resp.hovered() {
                    base_color.gamma_multiply(1.15)
                } else {
                    base_color
                };

                ui.painter().rect_filled(r, Radius::SM, fill);
                let stroke = if selected {
                    Stroke::new(2.0, Color32::WHITE)
                } else if resp.hovered() {
                    Stroke::new(1.5, Color32::from_white_alpha(200))
                } else {
                    Stroke::new(1.0, Color32::from_black_alpha(60))
                };
                ui.painter()
                    .rect_stroke(r, Radius::SM, stroke, StrokeKind::Inside);

                // Text inside tile if large enough.
                let text_col = if *is_other { p.text } else { Color32::WHITE };
                let pct = bucket.ram_mb / total_ram * 100.0;
                if r.width() >= 58.0 && r.height() >= 28.0 {
                    let clip = ui.painter().with_clip_rect(r.shrink(4.0));
                    let label_g = clip.layout_no_wrap(
                        bucket.label.clone(),
                        semibold(TextSize::SM),
                        text_col,
                    );
                    clip.galley(pos2(r.left() + 6.0, r.top() + 5.0), label_g, text_col);
                    if r.height() >= 44.0 {
                        let meta_g = clip.layout_no_wrap(
                            format!("{} · {:.1}%", format_ram(bucket.ram_mb), pct),
                            FontId::monospace(TextSize::XS),
                            text_col.gamma_multiply(0.88),
                        );
                        clip.galley(
                            pos2(r.left() + 6.0, r.top() + 23.0),
                            meta_g,
                            text_col.gamma_multiply(0.88),
                        );
                    }
                    if r.height() >= 62.0 && !bucket.ports.is_empty() {
                        let ports_str = bucket
                            .ports
                            .iter()
                            .take(4)
                            .map(|pt| format!(":{pt}"))
                            .collect::<Vec<_>>()
                            .join(" ");
                        let pg = clip.layout_no_wrap(
                            ports_str,
                            FontId::monospace(TextSize::XS),
                            text_col.gamma_multiply(0.75),
                        );
                        clip.galley(
                            pos2(r.left() + 6.0, r.top() + 39.0),
                            pg,
                            text_col.gamma_multiply(0.75),
                        );
                    }
                }

                let ports_tip = if bucket.ports.is_empty() {
                    "—".to_string()
                } else {
                    bucket
                        .ports
                        .iter()
                        .take(8)
                        .map(|pt| format!(":{pt}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let tip = format!(
                    "{}\nRAM: {} ({:.1}%)\nCPU: {:.1}%\nPIDs: {}\nPorts: {}",
                    bucket.label,
                    format_ram(bucket.ram_mb),
                    pct,
                    bucket.cpu_percent,
                    bucket.pids.len(),
                    ports_tip,
                );
                if resp.on_hover_text(tip).pointer().clicked() && !*is_other {
                    state.selected_label = Some(bucket.label.clone());
                    actions.push(RamAction::OpenProcessExplorer {
                        label: Some(bucket.label.clone()),
                        pids: bucket.pids.clone(),
                    });
                }
            }

            ui.add_space(Space::MD);

            // Top Consumers ranked table
            ui.label(
                RichText::new("TOP CONSUMERS")
                    .font(semibold(TextSize::XS))
                    .color(p.text_dim),
            );
            ui.add_space(4.0);

            let max_ram = buckets.first().map(|b| b.ram_mb).unwrap_or(1.0).max(1.0);
            egui::ScrollArea::vertical()
                .id_salt("ram-top-consumers")
                .auto_shrink([false, false])
                .show_rows(ui, 30.0, buckets.len(), |ui, range| {
                    for idx in range {
                        let b = &buckets[idx];
                        let selected = state.selected_label.as_deref() == Some(b.label.as_str());
                        let (row_rect, row_resp) = ui.allocate_exact_size(
                            vec2(ui.available_width(), 30.0),
                            Sense::click(),
                        );
                        if selected {
                            ui.painter().rect_filled(row_rect, Radius::SM, p.selected);
                        } else if row_resp.hovered() {
                            ui.painter().rect_filled(row_rect, Radius::SM, p.hover);
                        } else if idx % 2 == 1 {
                            ui.painter().rect_filled(row_rect, 0.0, p.row_alt);
                        }

                        let cy = row_rect.center().y;
                        let mut x = row_rect.left() + 8.0;

                        // Color dot
                        let c = tile_color(b.color_idx, b.is_dev, false, &p);
                        ui.painter().circle_filled(pos2(x + 4.0, cy), 4.5, c);
                        x += 16.0;

                        // Label
                        let name_g = ui.painter().layout(
                            b.label.clone(),
                            semibold(TextSize::SM),
                            p.text,
                            190.0,
                        );
                        ui.painter()
                            .galley(pos2(x, cy - name_g.size().y / 2.0), name_g, p.text);
                        x += 200.0;

                        // Usage bar
                        let bar_w = (row_rect.width() - 500.0).clamp(60.0, 260.0);
                        let bar_rect =
                            Rect::from_min_size(pos2(x, cy - 4.0), vec2(bar_w, 8.0));
                        ui.painter().rect_filled(bar_rect, 4.0, p.control);
                        let fill_w = (b.ram_mb / max_ram).clamp(0.02, 1.0) * bar_w;
                        ui.painter().rect_filled(
                            Rect::from_min_size(bar_rect.min, vec2(fill_w, 8.0)),
                            4.0,
                            c,
                        );
                        x += bar_w + 14.0;

                        // RAM MB + share
                        let pct = b.ram_mb / total_ram * 100.0;
                        let ram_g = ui.painter().layout_no_wrap(
                            format!("{:>8} ({:>4.1}%)", format_ram(b.ram_mb), pct),
                            FontId::monospace(TextSize::XS),
                            p.text,
                        );
                        ui.painter()
                            .galley(pos2(x, cy - ram_g.size().y / 2.0), ram_g, p.text);
                        x += 130.0;

                        // CPU%
                        let cpu_g = ui.painter().layout_no_wrap(
                            format!("{:.1}% CPU", b.cpu_percent),
                            FontId::monospace(TextSize::XS),
                            p.text_dim,
                        );
                        ui.painter()
                            .galley(pos2(x, cy - cpu_g.size().y / 2.0), cpu_g, p.text_dim);

                        // Right-aligned action button (kill single PID)
                        if b.pids.len() == 1 {
                            let pid = b.pids[0];
                            let btn_rect = Rect::from_min_size(
                                pos2(row_rect.right() - 30.0, cy - 11.0),
                                vec2(22.0, 22.0),
                            );
                            let k_resp = ui.interact(
                                btn_rect,
                                ui.scope_id().with(("ram-kill", pid)),
                                Sense::click(),
                            );
                            if k_resp.hovered() {
                                ui.painter().rect_filled(
                                    btn_rect,
                                    Radius::SM,
                                    p.deleted.gamma_multiply(0.2),
                                );
                            }
                            widgets::paint_icon(
                                ui.painter(),
                                btn_rect,
                                Icon::Kill,
                                if k_resp.hovered() {
                                    p.deleted
                                } else {
                                    p.text_dim
                                },
                            );
                            if k_resp
                                .on_hover_text(format!("Kill PID {pid}"))
                                .pointer()
                                .clicked()
                            {
                                actions.push(RamAction::KillPid(pid));
                            }
                        }

                        if row_resp.pointer().clicked() {
                            state.selected_label = Some(b.label.clone());
                            actions.push(RamAction::OpenProcessExplorer {
                                label: Some(b.label.clone()),
                                pids: b.pids.clone(),
                            });
                        }
                    }
                });
        });
}

fn kpi_badge(ui: &mut Ui, p: &Palette, title: &str, value: &str, color: Color32) {
    Frame::new()
        .fill(p.panel_bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(Radius::MD)
        .inner_margin(Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(title)
                        .font(semibold(TextSize::XS))
                        .color(p.text_dim),
                );
                ui.label(
                    RichText::new(value)
                        .font(FontId::monospace(TextSize::MD))
                        .color(color),
                );
            });
        });
}
