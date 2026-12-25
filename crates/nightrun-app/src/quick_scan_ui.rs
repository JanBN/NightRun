//! "Quick Refresh" / "Quick Add New": background rescan that adds new scripts
//! without asking, plus a small result card with Undo.
use std::collections::{BTreeMap, HashSet};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use egui::{Align, Align2, Color32, Frame, Layout, Margin, RichText, ScrollArea, Stroke, vec2};
use nightrun_core::config;
use nightrun_core::model::{DevServiceConfig, ServiceGroupMeta};
use nightrun_core::quick_scan::{self, QuickScanResult, script_key};

use crate::NightRunApp;
use crate::fonts::semibold;
use crate::theme::{Palette, Radius, Space, TextSize};
use crate::widgets::Pointer as _;

pub struct QuickScanReport {
    /// Groups that did not exist before this scan.
    new_groups: Vec<String>,
    /// Group name → `(id, name, folder)` of the added services.
    lines: BTreeMap<String, Vec<(String, String, String)>>,
    skipped: usize,
}

#[derive(Default)]
pub struct QuickScanState {
    rx: Option<Receiver<QuickScanResult>>,
    report: Option<QuickScanReport>,
}

impl NightRunApp {
    pub fn start_quick_scan(&mut self, ctx: &egui::Context, deep: bool) {
        if self.quick_scan.rx.is_some() {
            return;
        }
        let services = self.services.clone();
        let ignored = self.services_ui.view.ignored_scripts.clone();
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(quick_scan::quick_scan(&services, &ignored, deep));
            ctx.request_repaint();
        });
        self.quick_scan.rx = Some(rx);
        self.services_ui.quick_scan_running = true;
    }

    /// Remember removed services so that a quick scan does not bring them back.
    pub fn ignore_scripts(&mut self, removed: impl Fn(&DevServiceConfig) -> bool) {
        let keys: Vec<String> = self
            .services
            .iter()
            .filter(|s| removed(s))
            .map(|s| script_key(&s.working_dir, &s.command))
            .collect();
        if !keys.is_empty() {
            self.services_ui.view.ignored_scripts.extend(keys);
            let _ = config::save_services_view(&self.services_ui.view);
        }
    }

    pub fn update_quick_scan(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.quick_scan.rx {
            match rx.try_recv() {
                Ok(result) => {
                    self.quick_scan.rx = None;
                    self.services_ui.quick_scan_running = false;
                    self.apply_quick_scan(result);
                }
                Err(TryRecvError::Disconnected) => {
                    self.quick_scan.rx = None;
                    self.services_ui.quick_scan_running = false;
                    self.toast(true, "Quick scan failed.");
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        self.show_quick_scan_report(ctx);
    }

    fn apply_quick_scan(&mut self, result: QuickScanResult) {
        // The list may have changed while the scan was running.
        let existing: HashSet<String> = self
            .services
            .iter()
            .map(|s| script_key(&s.working_dir, &s.command))
            .collect();
        let added: Vec<DevServiceConfig> = result
            .added
            .into_iter()
            .filter(|s| !existing.contains(&script_key(&s.working_dir, &s.command)))
            .collect();

        if added.is_empty() {
            self.toast(
                false,
                format!("Nothing new ({} folders checked).", result.scanned_dirs),
            );
            return;
        }

        let known_groups: HashSet<String> = self
            .services_ui
            .existing_groups(&self.services)
            .into_iter()
            .collect();
        let mut new_groups = Vec::new();
        let mut lines: BTreeMap<String, Vec<(String, String, String)>> = BTreeMap::new();
        for svc in &added {
            lines
                .entry(svc.group.clone())
                .or_default()
                .push((svc.id.clone(), svc.name.clone(), svc.working_dir.clone()));
            if svc.group.is_empty() || known_groups.contains(&svc.group) {
                continue;
            }
            let view = &mut self.services_ui.view;
            view.group_meta
                .entry(svc.group.clone())
                .or_insert_with(|| ServiceGroupMeta {
                    name: svc.group.clone(),
                    color: svc.color,
                    pinned: false,
                });
            if !view.group_order.contains(&svc.group) {
                view.group_order.push(svc.group.clone());
                new_groups.push(svc.group.clone());
            }
        }

        self.services.extend(added);
        let saved = config::save_services(&self.services)
            .and_then(|()| config::save_services_view(&self.services_ui.view));
        if let Err(e) = saved {
            self.toast(true, format!("Added in memory, failed to save: {e}"));
        }
        self.quick_scan.report = Some(QuickScanReport {
            new_groups,
            lines,
            skipped: result.skipped,
        });
    }

    /// Take back services added by a scan; they will not be added again.
    fn remove_added(&mut self, ids: &[String], new_groups: &[String]) {
        {
            let mut mgr = self.service_mgr.lock().unwrap();
            for id in ids {
                mgr.remove_service(id, &self.snapshot);
            }
        }
        self.ignore_scripts(|s| ids.contains(&s.id));
        self.services.retain(|s| !ids.contains(&s.id));
        let view = &mut self.services_ui.view;
        for group in new_groups {
            if !self.services.iter().any(|s| &s.group == group) {
                view.group_meta.remove(group);
                view.group_order.retain(|g| g != group);
            }
        }
        let saved = config::save_services(&self.services)
            .and_then(|()| config::save_services_view(&self.services_ui.view));
        if let Err(e) = saved {
            self.toast(true, format!("Removed in memory, failed to save: {e}"));
        }
    }

    fn show_quick_scan_report(&mut self, ctx: &egui::Context) {
        let Some(mut report) = self.quick_scan.report.take() else {
            return;
        };
        let p = Palette::for_ctx(ctx);
        let mut undo = false;
        let mut close = false;
        let mut removed: Option<String> = None;
        egui::Area::new(egui::Id::unique("nightrun-quick-scan"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -34.0))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(p.raised)
                    .stroke(Stroke::new(1.0, p.added.gamma_multiply(0.7)))
                    .corner_radius(Radius::MD)
                    .inner_margin(Margin::symmetric(14, 10))
                    .shadow(egui::Shadow {
                        offset: [0, 4],
                        blur: 14,
                        spread: 0,
                        color: Color32::from_black_alpha(90),
                    })
                    .show(ui, |ui| {
                        ui.set_width(320.0);
                        let count: usize = report.lines.values().map(Vec::len).sum();
                        let word = if count == 1 { "service" } else { "services" };
                        ui.label(
                            RichText::new(format!("Added {count} new {word}"))
                                .font(semibold(TextSize::MD))
                                .color(p.text),
                        );
                        ui.add_space(Space::XS);
                        ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for (group, names) in &report.lines {
                                let group = if group.is_empty() {
                                    "Ungrouped"
                                } else {
                                    group
                                };
                                ui.label(
                                    RichText::new(group)
                                        .font(semibold(TextSize::XS))
                                        .color(p.text_dim),
                                );
                                for (id, name, dir) in names {
                                    ui.horizontal(|ui| {
                                        if ui
                                            .small_button("✕")
                                            .pointer()
                                            .on_hover_text("Remove and never add again")
                                            .clicked()
                                        {
                                            removed = Some(id.clone());
                                        }
                                        ui.label(
                                            RichText::new(name).size(TextSize::SM).color(p.text),
                                        )
                                        .on_hover_text(dir);
                                    });
                                }
                            }
                        });
                        if report.skipped > 0 {
                            ui.add_space(Space::XS);
                            ui.label(
                                RichText::new(format!(
                                    "Skipped {} helper or removed scripts (use Import to add them).",
                                    report.skipped
                                ))
                                .size(TextSize::XS)
                                .color(p.text_dim),
                            );
                        }
                        ui.add_space(Space::XS);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            close = ui.button("OK").pointer().clicked();
                            undo = ui.button("Undo all").pointer().clicked();
                        });
                    });
            });

        if let Some(id) = removed {
            self.remove_added(std::slice::from_ref(&id), &report.new_groups);
            for names in report.lines.values_mut() {
                names.retain(|(other, _, _)| other != &id);
            }
            report.lines.retain(|_, names| !names.is_empty());
        }

        if undo {
            let ids: Vec<String> = report
                .lines
                .values()
                .flatten()
                .map(|(id, _, _)| id.clone())
                .collect();
            self.remove_added(&ids, &report.new_groups);
            self.toast(false, format!("Removed {} added services.", ids.len()));
        } else if !close && !report.lines.is_empty() {
            self.quick_scan.report = Some(report);
        }
    }
}
