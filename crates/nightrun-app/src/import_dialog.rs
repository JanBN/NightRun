//! Professional folder/script discovery & bulk import dialog for Dev Services.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use egui::{
    Align, Align2, Color32, CursorIcon, Frame, Key, Layout, Margin, RichText, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, vec2,
};
use nightrun_core::discovery::{self, DiscoveredService, DiscoveryReport, GroupStrategy};
use nightrun_core::model::{DevServiceConfig, ServiceColor, ServiceRunner};

use crate::fonts::semibold;
use crate::theme::{Palette, Radius, Space, TextSize};
use crate::widgets::{self, Icon, Pointer as _};

pub enum ImportDialogResult {
    Cancel,
    Import {
        services: Vec<DevServiceConfig>,
        group_colors: Vec<(String, ServiceColor)>,
        apply_group_meta: bool,
    },
}

pub struct ImportDialog {
    pub roots: Vec<PathBuf>,
    scan_rx: Option<Receiver<DiscoveryReport>>,
    pub report: Option<DiscoveryReport>,
    pub existing_groups: HashSet<String>,
    pub existing_services: Vec<DevServiceConfig>,
    pub strategy: GroupStrategy,
    pub single_group_name: String,
    pub group_colors: HashMap<String, ServiceColor>,
    pub collapsed_groups: HashSet<String>,
    pub renaming_group: Option<String>,
    pub rename_buf: String,
    pub search: String,
    pub runner_filter: Option<ServiceRunner>,
    pub hide_duplicates: bool,
    pub apply_group_meta: bool,
    pub editing_item: Option<usize>,
    /// Set when rescanning an existing group: new items are added into it.
    pub rescan_group: Option<(String, ServiceColor)>,
}

impl ImportDialog {
    /// Start scanning dropped/picked paths on a background thread and open the modal immediately.
    pub fn start_scan(
        ctx: &egui::Context,
        paths: Vec<PathBuf>,
        existing_services: &[DevServiceConfig],
        existing_groups: &[String],
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let bg_paths = paths.clone();
        let bg_ctx = ctx.clone();
        thread::spawn(move || {
            let report = discovery::scan_paths(&bg_paths);
            let _ = tx.send(report);
            bg_ctx.request_repaint();
        });

        let root_name = paths
            .first()
            .and_then(|p| {
                if p.is_dir() {
                    p.file_name()
                } else {
                    p.parent().and_then(|d| d.file_name())
                }
            })
            .and_then(|n| n.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Imported")
            .to_string();

        Self {
            roots: paths,
            scan_rx: Some(rx),
            report: None,
            existing_groups: existing_groups
                .iter()
                .map(|g| g.trim().to_ascii_lowercase())
                .collect(),
            existing_services: existing_services.to_vec(),
            strategy: GroupStrategy::ByFolder,
            single_group_name: root_name,
            group_colors: HashMap::new(),
            collapsed_groups: HashSet::new(),
            renaming_group: None,
            rename_buf: String::new(),
            search: String::new(),
            runner_filter: None,
            hide_duplicates: false,
            apply_group_meta: true,
            editing_item: None,
            rescan_group: None,
        }
    }

    /// Rescan an existing group's folders; only new items are shown. "Single Group"
    /// adds them into `group`.
    pub fn start_rescan(
        ctx: &egui::Context,
        paths: Vec<PathBuf>,
        existing_services: &[DevServiceConfig],
        existing_groups: &[String],
        group: String,
        color: ServiceColor,
    ) -> Self {
        let mut dlg = Self::start_scan(ctx, paths, existing_services, existing_groups);
        dlg.single_group_name = group.clone();
        dlg.hide_duplicates = true;
        dlg.apply_group_meta = false;
        dlg.rescan_group = Some((group, color));
        dlg
    }

    pub fn poll_scan(&mut self) {
        if let Some(rx) = &self.scan_rx
            && let Ok(mut report) = rx.try_recv()
        {
            report.mark_duplicates(&self.existing_services);
            if self.rescan_group.is_none() && !report.primary_root_name.trim().is_empty() {
                self.single_group_name = report.primary_root_name.clone();
            }
            report.apply_strategy(self.strategy, &self.single_group_name);
            self.sync_group_colors(&report);
            if let Some((group, color)) = &self.rescan_group {
                self.group_colors.insert(group.clone(), *color);
            }
            self.report = Some(report);
            self.scan_rx = None;
        }
    }

    fn sync_group_colors(&mut self, report: &DiscoveryReport) {
        for item in &report.items {
            self.group_colors
                .entry(item.group.clone())
                .or_insert(item.suggested_color);
        }
    }

    fn reapply_strategy(&mut self) {
        let strategy = self.strategy;
        let single_name = self.single_group_name.clone();
        if let Some(report) = self.report.as_mut() {
            report.apply_strategy(strategy, &single_name);
            let mut next_colors = HashMap::new();
            for item in &report.items {
                next_colors
                    .entry(item.group.clone())
                    .or_insert(item.suggested_color);
            }
            if let Some((group, color)) = &self.rescan_group {
                next_colors.insert(group.clone(), *color);
            }
            self.group_colors = next_colors;
            self.collapsed_groups.clear();
            self.renaming_group = None;
        }
    }

    fn all_group_names(&self) -> Vec<String> {
        let mut set: HashSet<String> = HashSet::new();
        let mut out: Vec<String> = Vec::new();
        if let Some(report) = &self.report {
            for item in &report.items {
                let g = item.group.trim();
                if !g.is_empty() && set.insert(g.to_string()) {
                    out.push(g.to_string());
                }
            }
        }
        out.sort_by_key(|g| g.to_ascii_lowercase());
        out
    }

    fn item_matches_filter(&self, item: &DiscoveredService) -> bool {
        if self.hide_duplicates && item.is_duplicate {
            return false;
        }
        if let Some(rf) = self.runner_filter
            && item.runner != rf
        {
            return false;
        }
        let q = self.search.trim().to_ascii_lowercase();
        if !q.is_empty() {
            let hay = format!(
                "{} {} {} {} {}",
                item.name, item.command, item.rel_dir, item.group, item.detail
            )
            .to_ascii_lowercase();
            if !hay.contains(&q) {
                return false;
            }
        }
        true
    }
}

fn color_rgb(col: ServiceColor) -> Color32 {
    let (r, g, b) = col.rgb();
    Color32::from_rgb(r, g, b)
}

fn cycle_color(col: ServiceColor) -> ServiceColor {
    let idx = ServiceColor::ALL
        .iter()
        .position(|c| *c == col)
        .unwrap_or(0);
    ServiceColor::ALL[(idx + 1) % ServiceColor::ALL.len()]
}

fn runner_accent(runner: ServiceRunner, p: &Palette) -> Color32 {
    match runner {
        ServiceRunner::Batch => p.modified,
        ServiceRunner::PowerShell => p.accent,
        ServiceRunner::Node => p.added,
        ServiceRunner::Cmd | ServiceRunner::Auto => p.text_dim,
    }
}

fn badge_pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    Frame::new()
        .fill(bg)
        .corner_radius(Radius::SM)
        .inner_margin(Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text)
                    .font(semibold(TextSize::XS))
                    .color(fg),
            );
        });
}

fn filter_chip(ui: &mut Ui, label: &str, active: bool, p: &Palette) -> egui::Response {
    let fill = if active {
        p.accent.gamma_multiply(0.18)
    } else {
        Color32::TRANSPARENT
    };
    let stroke = Stroke::new(1.0, if active { p.accent } else { p.border });
    let fg = if active { p.accent } else { p.text_dim };
    let btn = egui::Button::new(RichText::new(label).font(semibold(TextSize::XS)).color(fg))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(Radius::SM);
    ui.add(btn).pointer()
}

pub fn show_import_dialog(
    ctx: &egui::Context,
    dlg: &mut ImportDialog,
) -> Option<ImportDialogResult> {
    dlg.poll_scan();

    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        if dlg.renaming_group.is_some() {
            dlg.renaming_group = None;
        } else if dlg.editing_item.is_some() {
            dlg.editing_item = None;
        } else {
            return Some(ImportDialogResult::Cancel);
        }
    }

    let p = Palette::for_ctx(ctx);
    let viewport = ctx.content_rect();

    // Backdrop
    egui::Area::new(egui::Id::unique("import-dlg-backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(viewport.min)
        .show(ctx, |ui| {
            let _ = ui.allocate_response(viewport.size(), Sense::click());
            ui.painter()
                .rect_filled(viewport, 0.0, Color32::from_black_alpha(140));
        });

    let win_w = (viewport.width() - 64.0).clamp(560.0, 900.0);
    let win_h = (viewport.height() - 80.0).clamp(420.0, 660.0);
    let mut result = None;

    egui::Window::new("Import Services")
        .id(egui::Id::unique("import-dlg-window"))
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(
            Frame::new()
                .fill(p.panel_bg)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(Radius::LG)
                .inner_margin(Margin::same(0)),
        )
        .show(ctx, |ui| {
            ui.set_width(win_w);
            ui.set_height(win_h);

            // Header
            Frame::new()
                .fill(p.raised)
                .inner_margin(Margin::symmetric(16, 12))
                .stroke(Stroke::new(1.0, p.border))
                .show(ui, |ui| {
                    ui.set_width(win_w - 32.0);
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                        widgets::paint_icon(ui.painter(), ir, Icon::FolderPlus, p.accent);
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(
                                RichText::new(match &dlg.rescan_group {
                                    Some((g, _)) => format!("New scripts for “{g}”"),
                                    None => "Import Services from Folder".to_string(),
                                })
                                    .font(semibold(TextSize::LG))
                                    .color(p.text),
                            );
                            let subtitle = if dlg.roots.len() == 1 {
                                dlg.roots[0].display().to_string()
                            } else {
                                format!("{} dropped locations", dlg.roots.len())
                            };
                            ui.label(
                                RichText::new(subtitle)
                                    .size(TextSize::XS)
                                    .color(p.text_dim),
                            );
                        });

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let close_resp = ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("✕").size(TextSize::MD).color(p.text_dim),
                                    )
                                    .frame(false),
                                )
                                .pointer()
                                .on_hover_text("Close (Esc)");
                            if close_resp.clicked() {
                                result = Some(ImportDialogResult::Cancel);
                            }

                            if let Some(report) = &dlg.report {
                                let selected_count =
                                    report.items.iter().filter(|i| i.selected).count();
                                let dup_count =
                                    report.items.iter().filter(|i| i.is_duplicate).count();
                                let group_count: usize = report
                                    .items
                                    .iter()
                                    .filter(|i| i.selected)
                                    .map(|i| i.group.as_str())
                                    .collect::<HashSet<_>>()
                                    .len();

                                if dup_count > 0 {
                                    badge_pill(
                                        ui,
                                        &format!("{dup_count} existing"),
                                        p.modified,
                                        p.modified.gamma_multiply(0.14),
                                    );
                                }
                                badge_pill(
                                    ui,
                                    &format!("{group_count} groups"),
                                    p.text_dim,
                                    p.bg,
                                );
                                badge_pill(
                                    ui,
                                    &format!("{selected_count} / {} selected", report.items.len()),
                                    p.accent,
                                    p.accent.gamma_multiply(0.14),
                                );
                            }
                        });
                    });
                });

            // Body
            let footer_h = 54.0;
            let header_approx_h = 62.0;

            if dlg.report.is_none() {
                // Scanning state
                let body_h = (win_h - header_approx_h - footer_h).max(160.0);
                ui.allocate_ui(vec2(win_w, body_h), |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(body_h * 0.34);
                        ui.spinner();
                        ui.add_space(Space::SM);
                        ui.label(
                            RichText::new("Scanning folders recursively…")
                                .font(semibold(TextSize::MD))
                                .color(p.text),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Looking for .bat, .cmd, .ps1, package.json, Cargo.toml & docker-compose files",
                            )
                            .size(TextSize::SM)
                            .color(p.text_dim),
                        );
                    });
                });
            } else {
                // Toolbar
                let mut strategy_changed = false;
                Frame::new()
                    .fill(p.panel_bg)
                    .inner_margin(Margin::symmetric(16, 10))
                    .stroke(Stroke::new(1.0, p.border))
                    .show(ui, |ui| {
                        ui.set_width(win_w - 32.0);
                        ui.spacing_mut().item_spacing.y = 8.0;

                        // Row 1: Search + type chips + hide duplicates
                        ui.horizontal(|ui| {
                            widgets::clearable_text_edit(
                                ui,
                                &mut dlg.search,
                                Some(210.0),
                                |te| te.hint_text("Filter name, path, command…"),
                            );
                            ui.add_space(4.0);
                            if filter_chip(ui, "All", dlg.runner_filter.is_none(), &p).clicked() {
                                dlg.runner_filter = None;
                            }
                            for (label, rf) in [
                                ("BAT", ServiceRunner::Batch),
                                ("PS1", ServiceRunner::PowerShell),
                                ("NODE", ServiceRunner::Node),
                                ("CMD", ServiceRunner::Cmd),
                            ] {
                                if filter_chip(ui, label, dlg.runner_filter == Some(rf), &p)
                                    .clicked()
                                {
                                    dlg.runner_filter = if dlg.runner_filter == Some(rf) {
                                        None
                                    } else {
                                        Some(rf)
                                    };
                                }
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.checkbox(&mut dlg.hide_duplicates, "Hide existing");
                                ui.add_space(8.0);
                                if ui
                                    .small_button("Collapse all")
                                    .pointer()
                                    .on_hover_text("Fold all groups")
                                    .clicked()
                                {
                                    dlg.collapsed_groups = dlg.all_group_names().into_iter().collect();
                                }
                                if ui
                                    .small_button("Expand all")
                                    .pointer()
                                    .on_hover_text("Unfold all groups")
                                    .clicked()
                                {
                                    dlg.collapsed_groups.clear();
                                }
                            });
                        });

                        // Row 2: Grouping strategy + quick selection actions
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Suggest groups:")
                                    .size(TextSize::XS)
                                    .color(p.text_dim),
                            );
                            for strat in GroupStrategy::ALL {
                                let resp =
                                    filter_chip(ui, strat.label(), dlg.strategy == strat, &p)
                                        .on_hover_text(strat.tooltip());
                                if resp.clicked() && dlg.strategy != strat {
                                    dlg.strategy = strat;
                                    strategy_changed = true;
                                }
                            }
                            if dlg.strategy == GroupStrategy::Single {
                                let te = ui.add(
                                    egui::TextEdit::singleline(&mut dlg.single_group_name)
                                        .desired_width(190.0)
                                        .hint_text("Group name"),
                                );
                                if te.changed() {
                                    strategy_changed = true;
                                }
                            }

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if ui
                                    .small_button("None")
                                    .pointer()
                                    .on_hover_text("Uncheck all visible items")
                                    .clicked()
                                {
                                    let visible: Vec<usize> = dlg
                                        .report
                                        .as_ref()
                                        .map(|r| {
                                            r.items
                                                .iter()
                                                .enumerate()
                                                .filter(|(_, i)| dlg.item_matches_filter(i))
                                                .map(|(idx, _)| idx)
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    if let Some(r) = dlg.report.as_mut() {
                                        for idx in visible {
                                            r.items[idx].selected = false;
                                        }
                                    }
                                }
                                if ui
                                    .small_button("All")
                                    .pointer()
                                    .on_hover_text("Check all visible items")
                                    .clicked()
                                {
                                    let visible: Vec<usize> = dlg
                                        .report
                                        .as_ref()
                                        .map(|r| {
                                            r.items
                                                .iter()
                                                .enumerate()
                                                .filter(|(_, i)| dlg.item_matches_filter(i))
                                                .map(|(idx, _)| idx)
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    if let Some(r) = dlg.report.as_mut() {
                                        for idx in visible {
                                            r.items[idx].selected = true;
                                        }
                                    }
                                }
                                if ui
                                    .small_button("Recommended")
                                    .pointer()
                                    .on_hover_text("Select recommended runnable services (skip helpers & duplicates)")
                                    .clicked()
                                {
                                    if let Some(r) = dlg.report.as_mut() {
                                        for item in &mut r.items {
                                            item.selected = item.recommended && !item.is_duplicate;
                                        }
                                    }
                                }
                            });
                        });
                    });

                if strategy_changed {
                    dlg.reapply_strategy();
                }

                // Candidate list area
                let toolbar_h = 76.0;
                let list_h = (win_h - header_approx_h - toolbar_h - footer_h).max(160.0);

                let all_groups = dlg.all_group_names();
                let (is_empty_report, grouped_indices, scanned_dirs, scanned_files) = {
                    let report = dlg.report.as_ref().unwrap();
                    let mut groups_map: HashMap<String, Vec<usize>> = HashMap::new();
                    for (idx, item) in report.items.iter().enumerate() {
                        if dlg.item_matches_filter(item) {
                            groups_map
                                .entry(item.group.clone())
                                .or_default()
                                .push(idx);
                        }
                    }
                    let mut grouped: Vec<(String, Vec<usize>)> = groups_map.into_iter().collect();
                    grouped.sort_by_key(|(name, _)| name.to_ascii_lowercase());
                    (
                        report.items.is_empty(),
                        grouped,
                        report.scanned_dirs,
                        report.scanned_files,
                    )
                };

                let (total_items, dup_items) = {
                    let r = dlg.report.as_ref().unwrap();
                    (r.items.len(), r.items.iter().filter(|i| i.is_duplicate).count())
                };
                let only_dups_hidden = dlg.hide_duplicates
                    && dup_items > 0
                    && dlg.search.trim().is_empty()
                    && dlg.runner_filter.is_none();
                let rescan_name = dlg.rescan_group.as_ref().map(|(g, _)| g.clone());

                ui.allocate_ui(vec2(win_w, list_h), |ui| {
                    // Reserve the full list height so the footer stays pinned to the bottom.
                    ui.set_min_size(vec2(win_w, list_h));
                    if is_empty_report {
                        ui.vertical_centered(|ui| {
                            ui.add_space(list_h * 0.30);
                            let (ir, _) =
                                ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
                            widgets::paint_icon(ui.painter(), ir, Icon::Search, p.text_dim);
                            ui.add_space(Space::SM);
                            ui.label(
                                RichText::new("No runnable scripts or projects found")
                                    .font(semibold(TextSize::MD))
                                    .color(p.text),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!(
                                    "Scanned {scanned_files} file(s) in {scanned_dirs} folder(s). Supported: .bat, .cmd, .ps1, package.json, Cargo.toml, docker-compose.yml."
                                ))
                                .size(TextSize::SM)
                                .color(p.text_dim),
                            );
                        });
                    } else if grouped_indices.is_empty() {
                        ui.vertical_centered(|ui| {
                            ui.add_space(list_h * 0.26);
                            let (ir, _) =
                                ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
                            let (icon, tint) = if only_dups_hidden {
                                (Icon::Check, p.accent)
                            } else {
                                (Icon::Search, p.text_dim)
                            };
                            widgets::paint_icon(ui.painter(), ir, icon, tint);
                            ui.add_space(Space::SM);
                            let (title, sub) = if only_dups_hidden {
                                match &rescan_name {
                                    Some(g) => (
                                        "No new scripts found".to_string(),
                                        format!(
                                            "Everything in “{g}” is already imported ({dup_items} existing)."
                                        ),
                                    ),
                                    None => (
                                        "Everything is already imported".to_string(),
                                        format!(
                                            "All {total_items} discovered item(s) already exist in your services."
                                        ),
                                    ),
                                }
                            } else {
                                (
                                    "No items match your filter".to_string(),
                                    "Try a different search term or clear the filters.".to_string(),
                                )
                            };
                            ui.label(
                                RichText::new(title)
                                    .font(semibold(TextSize::MD))
                                    .color(p.text),
                            );
                            ui.add_space(4.0);
                            ui.label(RichText::new(sub).size(TextSize::SM).color(p.text_dim));
                            ui.add_space(Space::MD);
                            if only_dups_hidden {
                                if ui.button("Show existing").pointer().clicked() {
                                    dlg.hide_duplicates = false;
                                }
                            } else if ui.button("Clear filters").pointer().clicked() {
                                dlg.search.clear();
                                dlg.runner_filter = None;
                                dlg.hide_duplicates = false;
                            }
                        });
                    } else {
                        ScrollArea::vertical()
                            .id_salt("import-dlg-scroll")
                            .max_height(list_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add_space(6.0);
                                let mut move_ops: Vec<(usize, String)> = Vec::new();
                                let mut rename_commit: Option<(String, String)> = None;

                                for (group_name, indices) in grouped_indices {
                                    let grp_color = dlg
                                        .group_colors
                                        .get(&group_name)
                                        .copied()
                                        .unwrap_or(ServiceColor::Amber);
                                    let grp_rgb = color_rgb(grp_color);
                                    let is_existing_grp = dlg
                                        .existing_groups
                                        .contains(&group_name.to_ascii_lowercase());
                                    let is_collapsed = dlg.collapsed_groups.contains(&group_name);
                                    let total_in_grp = indices.len();
                                    let selected_in_grp = indices
                                        .iter()
                                        .filter(|&&idx| {
                                            dlg.report
                                                .as_ref()
                                                .is_some_and(|r| r.items[idx].selected)
                                        })
                                        .count();
                                    let mut all_checked = selected_in_grp == total_in_grp && total_in_grp > 0;
                                    let partial = selected_in_grp > 0 && selected_in_grp < total_in_grp;

                                    // Group card header
                                    Frame::new()
                                        .fill(p.raised)
                                        .stroke(Stroke::new(1.0, p.border))
                                        .corner_radius(Radius::MD)
                                        .inner_margin(Margin::symmetric(10, 6))
                                        .outer_margin(Margin::symmetric(12, 3))
                                        .show(ui, |ui| {
                                            ui.set_width(win_w - 48.0);
                                            ui.horizontal(|ui| {
                                                // Collapse chevron
                                                let (cr, cresp) = ui.allocate_exact_size(
                                                    vec2(16.0, 16.0),
                                                    Sense::click(),
                                                );
                                                widgets::paint_icon(
                                                    ui.painter(),
                                                    cr,
                                                    if is_collapsed {
                                                        Icon::ChevronRight
                                                    } else {
                                                        Icon::ChevronDown
                                                    },
                                                    p.text_dim,
                                                );
                                                if cresp.pointer().clicked() {
                                                    if is_collapsed {
                                                        dlg.collapsed_groups.remove(&group_name);
                                                    } else {
                                                        dlg.collapsed_groups
                                                            .insert(group_name.clone());
                                                    }
                                                }

                                                // Group checkbox
                                                let mut cb_resp = ui.add(
                                                    egui::Checkbox::without_text(&mut all_checked)
                                                        .indeterminate(partial),
                                                );
                                                cb_resp = cb_resp.pointer();
                                                if cb_resp.changed()
                                                    && let Some(r) = dlg.report.as_mut()
                                                {
                                                    for &idx in &indices {
                                                        r.items[idx].selected = all_checked;
                                                    }
                                                }

                                                // Color dot (click to cycle)
                                                let (dr, dresp) = ui.allocate_exact_size(
                                                    vec2(16.0, 16.0),
                                                    Sense::click(),
                                                );
                                                ui.painter().circle_filled(dr.center(), 5.5, grp_rgb);
                                                if dresp
                                                    .on_hover_text("Click to change group color")
                                                    .pointer()
                                                    .clicked()
                                                {
                                                    dlg.group_colors
                                                        .insert(group_name.clone(), cycle_color(grp_color));
                                                }

                                                // Group name or inline rename
                                                if dlg.renaming_group.as_deref()
                                                    == Some(group_name.as_str())
                                                {
                                                    let te = ui.add(
                                                        egui::TextEdit::singleline(&mut dlg.rename_buf)
                                                            .desired_width(180.0),
                                                    );
                                                    te.request_focus();
                                                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                                                    if ui.small_button("OK").clicked()
                                                        || enter
                                                        || te.lost_focus()
                                                    {
                                                        let trimmed = dlg.rename_buf.trim().to_string();
                                                        if !trimmed.is_empty() && trimmed != group_name {
                                                            rename_commit =
                                                                Some((group_name.clone(), trimmed));
                                                        }
                                                        dlg.renaming_group = None;
                                                    }
                                                } else {
                                                    ui.label(
                                                        RichText::new(&group_name)
                                                            .font(semibold(TextSize::SM))
                                                            .color(p.text),
                                                    );
                                                    let edit_btn = ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new("✎")
                                                                    .size(TextSize::XS)
                                                                    .color(p.text_dim),
                                                            )
                                                            .frame(false),
                                                        )
                                                        .pointer()
                                                        .on_hover_text("Rename group");
                                                    if edit_btn.clicked() {
                                                        dlg.renaming_group = Some(group_name.clone());
                                                        dlg.rename_buf = group_name.clone();
                                                    }
                                                }

                                                if is_existing_grp {
                                                    badge_pill(
                                                        ui,
                                                        "Existing group",
                                                        p.text_dim,
                                                        p.bg,
                                                    );
                                                } else {
                                                    badge_pill(
                                                        ui,
                                                        "New group",
                                                        grp_rgb,
                                                        grp_rgb.gamma_multiply(0.14),
                                                    );
                                                }

                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        ui.label(
                                                            RichText::new(format!(
                                                                "{selected_in_grp} / {total_in_grp}"
                                                            ))
                                                            .size(TextSize::XS)
                                                            .color(p.text_dim),
                                                        );
                                                    },
                                                );
                                            });

                                            // Rows
                                            if !is_collapsed {
                                                ui.add_space(4.0);
                                                for idx in indices {
                                                    let (
                                                        mut selected,
                                                        runner,
                                                        mut name,
                                                        command,
                                                        rel_dir,
                                                        detail,
                                                        expected_port,
                                                        is_duplicate,
                                                        recommended,
                                                        current_group,
                                                    ) = {
                                                        let item = &dlg.report.as_ref().unwrap().items[idx];
                                                        (
                                                            item.selected,
                                                            item.runner,
                                                            item.name.clone(),
                                                            item.command.clone(),
                                                            item.rel_dir.clone(),
                                                            item.detail.clone(),
                                                            item.expected_port,
                                                            item.is_duplicate,
                                                            item.recommended,
                                                            item.group.clone(),
                                                        )
                                                    };

                                                    let row_bg = if selected {
                                                        p.accent.gamma_multiply(0.06)
                                                    } else {
                                                        Color32::TRANSPARENT
                                                    };
                                                    Frame::new()
                                                        .fill(row_bg)
                                                        .corner_radius(Radius::SM)
                                                        .inner_margin(Margin::symmetric(6, 4))
                                                        .show(ui, |ui| {
                                                            ui.horizontal(|ui| {
                                                                if ui
                                                                    .checkbox(&mut selected, "")
                                                                    .pointer()
                                                                    .changed()
                                                                {
                                                                    dlg.report
                                                                        .as_mut()
                                                                        .unwrap()
                                                                        .items[idx]
                                                                        .selected = selected;
                                                                }

                                                                let r_col = runner_accent(runner, &p);
                                                                badge_pill(
                                                                    ui,
                                                                    runner.badge(),
                                                                    r_col,
                                                                    r_col.gamma_multiply(0.14),
                                                                );

                                                                // Name + subtitle
                                                                let editing_this =
                                                                    dlg.editing_item == Some(idx);
                                                                ui.vertical(|ui| {
                                                                    ui.spacing_mut().item_spacing.y = 1.0;
                                                                    ui.horizontal(|ui| {
                                                                        if editing_this {
                                                                            let te = ui.add(
                                                                                egui::TextEdit::singleline(&mut name)
                                                                                    .desired_width(240.0),
                                                                            );
                                                                            if te.changed() {
                                                                                dlg.report
                                                                                    .as_mut()
                                                                                    .unwrap()
                                                                                    .items[idx]
                                                                                    .name = name.clone();
                                                                            }
                                                                            if ui.input(|i| i.key_pressed(Key::Enter))
                                                                                || te.lost_focus()
                                                                            {
                                                                                dlg.editing_item = None;
                                                                            }
                                                                        } else {
                                                                            let name_col = if selected {
                                                                                p.text
                                                                            } else {
                                                                                p.text_dim
                                                                            };
                                                                            let lbl = ui
                                                                                .add(
                                                                                    egui::Label::new(
                                                                                        RichText::new(&name)
                                                                                            .font(semibold(TextSize::SM))
                                                                                            .color(name_col),
                                                                                    )
                                                                                    .sense(Sense::click()),
                                                                                )
                                                                                .on_hover_text("Click to rename");
                                                                            if lbl.clicked() {
                                                                                dlg.editing_item = Some(idx);
                                                                            }
                                                                        }

                                                                        if let Some(port) = expected_port {
                                                                            badge_pill(
                                                                                ui,
                                                                                &format!(":{port}"),
                                                                                p.accent,
                                                                                p.accent.gamma_multiply(0.12),
                                                                            );
                                                                        }
                                                                        if is_duplicate {
                                                                            badge_pill(
                                                                                ui,
                                                                                "Duplicate",
                                                                                p.modified,
                                                                                p.modified.gamma_multiply(0.15),
                                                                            );
                                                                        } else if !recommended {
                                                                            badge_pill(
                                                                                ui,
                                                                                "Helper",
                                                                                p.text_dim,
                                                                                p.bg,
                                                                            );
                                                                        }
                                                                    });

                                                                    let mut sub = command.clone();
                                                                    if !rel_dir.is_empty() {
                                                                        sub.push_str("  •  ");
                                                                        sub.push_str(&rel_dir);
                                                                    }
                                                                    let sub_lbl = ui.label(
                                                                        RichText::new(sub)
                                                                            .size(TextSize::XS)
                                                                            .color(p.text_dim),
                                                                    );
                                                                    if !detail.is_empty() {
                                                                        sub_lbl.on_hover_text(&detail);
                                                                    }
                                                                });

                                                                // Right-side group reassignment dropdown
                                                                ui.with_layout(
                                                                    Layout::right_to_left(Align::Center),
                                                                    |ui| {
                                                                        let mut chosen = current_group.clone();
                                                                        egui::ComboBox::from_id_salt(("imp-grp", idx))
                                                                            .width(145.0)
                                                                            .selected_text(&chosen)
                                                                            .show_ui(ui, |ui| {
                                                                                for g in &all_groups {
                                                                                    if ui
                                                                                        .selectable_value(
                                                                                            &mut chosen,
                                                                                            g.clone(),
                                                                                            g,
                                                                                        )
                                                                                        .clicked()
                                                                                    {
                                                                                        move_ops.push((idx, g.clone()));
                                                                                    }
                                                                                }
                                                                            });
                                                                    },
                                                                );
                                                            });
                                                        });
                                                }
                                            }
                                        });
                                }

                                if let Some((old_name, new_name)) = rename_commit {
                                    let old_col = dlg
                                        .group_colors
                                        .remove(&old_name)
                                        .unwrap_or(ServiceColor::Amber);
                                    dlg.group_colors.entry(new_name.clone()).or_insert(old_col);
                                    if let Some(r) = dlg.report.as_mut() {
                                        for item in &mut r.items {
                                            if item.group == old_name {
                                                item.group = new_name.clone();
                                            }
                                        }
                                    }
                                    if dlg.collapsed_groups.remove(&old_name) {
                                        dlg.collapsed_groups.insert(new_name);
                                    }
                                }

                                if !move_ops.is_empty()
                                    && let Some(r) = dlg.report.as_mut()
                                {
                                    for (idx, new_grp) in move_ops {
                                        if let Some(item) = r.items.get_mut(idx) {
                                            item.group = new_grp;
                                        }
                                    }
                                }

                                ui.add_space(6.0);
                            });
                    }
                });
            }

            // Footer
            Frame::new()
                .fill(p.raised)
                .inner_margin(Margin::symmetric(16, 10))
                .stroke(Stroke::new(1.0, p.border))
                .show(ui, |ui| {
                    ui.set_width(win_w - 32.0);
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut dlg.apply_group_meta, "Save suggested group colors & order");
                        if dlg.report.as_ref().is_some_and(|r| r.truncated) {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new("(Limit reached: first 500 items shown)")
                                    .size(TextSize::XS)
                                    .color(p.modified),
                            );
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let selected_count = dlg
                                .report
                                .as_ref()
                                .map(|r| r.items.iter().filter(|i| i.selected).count())
                                .unwrap_or(0);
                            let import_label = if selected_count == 1 {
                                "Import 1 Service".to_string()
                            } else {
                                format!("Import {selected_count} Services")
                            };
                            let import_btn = ui.add_enabled_ui(selected_count > 0, |ui| {
                                widgets::primary_button(ui, Some(Icon::Download), &import_label)
                            });
                            if import_btn.inner.clicked()
                                && let Some(report) = &dlg.report
                            {
                                let mut services = Vec::new();
                                let mut used_groups: HashMap<String, ServiceColor> = HashMap::new();
                                for item in report.items.iter().filter(|i| i.selected) {
                                    let grp_col = dlg
                                        .group_colors
                                        .get(&item.group)
                                        .copied()
                                        .unwrap_or(item.suggested_color);
                                    used_groups.entry(item.group.clone()).or_insert(grp_col);
                                    services.push(item.to_service_config(grp_col));
                                }
                                let mut group_colors: Vec<(String, ServiceColor)> =
                                    used_groups.into_iter().collect();
                                group_colors.sort_by_key(|(g, _)| g.to_ascii_lowercase());
                                result = Some(ImportDialogResult::Import {
                                    services,
                                    group_colors,
                                    apply_group_meta: dlg.apply_group_meta,
                                });
                            }

                            if ui.button("Cancel").pointer().clicked() {
                                result = Some(ImportDialogResult::Cancel);
                            }
                        });
                    });
                });
        });

    result
}

/// Full-window translucent overlay shown when the user drags files/folders over NightRun.
pub fn show_drop_overlay(ctx: &egui::Context, hovered_count: usize) {
    let p = Palette::for_ctx(ctx);
    let rect = ctx.content_rect();
    egui::Area::new(egui::Id::unique("os-drop-overlay"))
        .order(egui::Order::Tooltip)
        .fixed_pos(rect.min)
        .interactable(false)
        .show(ctx, |ui| {
            ui.set_min_size(rect.size());
            let painter = ui.painter();
            painter.rect_filled(rect, 0.0, p.bg.gamma_multiply(0.84));
            let inner = rect.shrink(28.0);
            painter.rect_stroke(
                inner,
                Radius::LG,
                Stroke::new(2.0, p.accent),
                StrokeKind::Inside,
            );
            let center = rect.center();
            let card = egui::Rect::from_center_size(center, vec2(440.0, 170.0));
            painter.rect_filled(card, Radius::LG, p.panel_bg);
            painter.rect_stroke(
                card,
                Radius::LG,
                Stroke::new(1.5, p.accent),
                StrokeKind::Inside,
            );

            let icon_rect = egui::Rect::from_center_size(center - vec2(0.0, 34.0), vec2(40.0, 40.0));
            widgets::paint_icon(painter, icon_rect, Icon::FolderPlus, p.accent);

            let title = if hovered_count > 1 {
                format!("Drop {hovered_count} items to scan & import")
            } else {
                "Drop folder or scripts to import".to_string()
            };
            painter.text(
                center + vec2(0.0, 12.0),
                Align2::CENTER_CENTER,
                title,
                semibold(TextSize::LG),
                p.text,
            );
            painter.text(
                center + vec2(0.0, 40.0),
                Align2::CENTER_CENTER,
                "Scans .bat, .cmd, .ps1, package.json, Cargo.toml & docker-compose recursively",
                egui::FontId::proportional(TextSize::SM),
                p.text_dim,
            );
            // Make sure cursor reflects drop intent while hovering.
            ui.ctx().set_cursor_icon(CursorIcon::Copy);
        });
}
