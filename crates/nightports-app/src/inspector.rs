//! Process Inspector side panel: full process metadata, CPU/RAM sparklines,
//! interactive parent/child process tree, all ports opened by the PID, and kill actions.
use crate::fonts::semibold;
use crate::theme::{Palette, Radius, Space, TextSize};
use crate::widgets::{self, Icon, Pointer as _};
use egui::{FontId, Frame, Margin, RichText, Stroke, Ui};
use nightports_core::model::{PortKey, PortSnapshot, ProcessSample};
use nightports_core::tree;
use std::collections::{HashMap, VecDeque};

pub enum InspectorAction {
    Close,
    SelectPort(PortKey),
    JumpToPid(u32),
    Kill { pid: u32, name: String, port: Option<u16>, is_system: bool, is_elevated: bool, tree: bool },
    OpenBrowser(String),
    CopyText { label: &'static str, text: String },
    OpenFolder(String),
    OpenTerminal(String),
}

pub fn show(
    ui: &mut Ui,
    snapshot: &PortSnapshot,
    selected_pid: Option<u32>,
    selected_port: Option<u16>,
    history: &HashMap<u32, VecDeque<ProcessSample>>,
    actions: &mut Vec<InspectorAction>,
) {
    let p = Palette::of(ui);

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("PROCESS INSPECTOR")
                .font(semibold(TextSize::XS))
                .color(p.text_dim),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::icon_button(ui, Icon::Close, "Close Inspector (Ctrl+I)").clicked() {
                actions.push(InspectorAction::Close);
            }
        });
    });
    widgets::hline(ui);
    ui.add_space(Space::XS);

    let Some(pid) = selected_pid else {
        ui.add_space(28.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("Select a port row to inspect\nits owning process and tree.")
                    .size(TextSize::SM)
                    .color(p.text_dim),
            );
        });
        return;
    };

    let proc_info = snapshot.processes.get(&pid);
    let owned_ports = snapshot.ports_for_pid(pid);
    let proc_name = proc_info
        .map(|i| i.name.clone())
        .or_else(|| owned_ports.first().map(|e| e.process_name.clone()))
        .unwrap_or_else(|| format!("PID {pid}"));
    let is_system = proc_info.is_some_and(|i| i.is_system);
    let is_elevated = proc_info.is_some_and(|i| i.is_elevated);

    egui::ScrollArea::vertical()
        .id_salt("inspector-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = Space::SM;

            // Header card
            Frame::new()
                .fill(p.raised)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(Radius::MD)
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(&proc_name)
                            .font(semibold(TextSize::LG))
                            .color(p.text),
                    );
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("PID {pid}"))
                                .font(FontId::monospace(TextSize::XS))
                                .color(p.accent),
                        );
                        if let Some(info) = proc_info
                            && info.ppid > 0
                        {
                            ui.label(
                                RichText::new(format!("· PPID {}", info.ppid))
                                    .font(FontId::monospace(TextSize::XS))
                                    .color(p.text_dim),
                            );
                        }
                        if is_system {
                            ui.label(
                                RichText::new("SYSTEM")
                                    .font(semibold(10.0))
                                    .color(p.modified),
                            );
                        }
                        if is_elevated {
                            ui.label(
                                RichText::new("ADMIN")
                                    .font(semibold(10.0))
                                    .color(p.deleted),
                            );
                        }
                    });

                    ui.add_space(Space::XS);
                    ui.horizontal(|ui| {
                        if widgets::filled_button(ui, Some(Icon::Kill), "Kill", p.danger_fill)
                            .clicked()
                        {
                            actions.push(InspectorAction::Kill {
                                pid,
                                name: proc_name.clone(),
                                port: selected_port,
                                is_system,
                                is_elevated,
                                tree: false,
                            });
                        }
                        if ui.button("Kill Tree").pointer().clicked() {
                            actions.push(InspectorAction::Kill {
                                pid,
                                name: proc_name.clone(),
                                port: selected_port,
                                is_system,
                                is_elevated,
                                tree: true,
                            });
                        }
                        if let Some(port) = selected_port
                            && widgets::icon_button(ui, Icon::Globe, "Open selected port in browser")
                                .clicked()
                        {
                            actions.push(InspectorAction::OpenBrowser(format!(
                                "http://localhost:{port}"
                            )));
                        }
                    });
                });

            // CPU / RAM sparklines
            if let Some(info) = proc_info {
                let cpu_vals: Vec<f32> = history
                    .get(&pid)
                    .map(|h| h.iter().map(|s| s.cpu_percent).collect())
                    .unwrap_or_default();
                let mem_vals: Vec<f32> = history
                    .get(&pid)
                    .map(|h| h.iter().map(|s| s.memory_mb).collect())
                    .unwrap_or_default();

                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 8.0) / 2.0);
                        ui.label(
                            RichText::new(format!("CPU  {:.1}%", info.cpu_percent))
                                .font(semibold(TextSize::XS))
                                .color(p.accent),
                        );
                        widgets::sparkline(ui, &cpu_vals, 10.0, p.accent, 34.0);
                    });
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(format!("RAM  {:.0} MB", info.memory_mb))
                                .font(semibold(TextSize::XS))
                                .color(p.added),
                        );
                        widgets::sparkline(ui, &mem_vals, 128.0, p.added, 34.0);
                    });
                });
            }

            // Details section
            if let Some(info) = proc_info {
                let now_epoch = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);

                widgets::section_label(ui, "DETAILS");
                detail_row(ui, "Uptime", &info.uptime_display(now_epoch), false, None, actions);
                detail_row(
                    ui,
                    "Threads",
                    &info.thread_count.to_string(),
                    false,
                    None,
                    actions,
                );
                if !info.user.is_empty() {
                    detail_row(ui, "User", &info.user, false, None, actions);
                }
                if !info.exe_path.is_empty() {
                    detail_row(ui, "Exe", &info.exe_path, true, Some("exe path"), actions);
                }
                if !info.cwd.is_empty() {
                    detail_row(ui, "CWD", &info.cwd, true, Some("CWD"), actions);
                    ui.horizontal(|ui| {
                        if ui.button("Open Folder").pointer().clicked() {
                            actions.push(InspectorAction::OpenFolder(info.cwd.clone()));
                        }
                        if ui.button("Open Terminal").pointer().clicked() {
                            actions.push(InspectorAction::OpenTerminal(info.cwd.clone()));
                        }
                    });
                }
                if !info.cmdline.is_empty() {
                    detail_row(
                        ui,
                        "Cmdline",
                        &info.cmdline,
                        true,
                        Some("command line"),
                        actions,
                    );
                }
            }

            // All ports opened by this PID
            widgets::section_label(ui, &format!("OPEN PORTS ({})", owned_ports.len()));
            if owned_ports.is_empty() {
                ui.label(
                    RichText::new("No active sockets owned by this process.")
                        .size(TextSize::XS)
                        .color(p.text_dim),
                );
            } else {
                for entry in owned_ports {
                    let is_curr = selected_port == Some(entry.local_port);
                    Frame::new()
                        .fill(if is_curr { p.selected } else { p.bg })
                        .stroke(Stroke::new(1.0, if is_curr { p.accent.gamma_multiply(0.6) } else { p.border }))
                        .corner_radius(Radius::SM)
                        .inner_margin(Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let label = format!(":{} {}", entry.local_port, entry.protocol);
                                if ui
                                    .selectable_label(
                                        is_curr,
                                        RichText::new(label)
                                            .font(FontId::monospace(TextSize::XS))
                                            .color(p.accent),
                                    )
                                    .pointer()
                                    .clicked()
                                {
                                    actions.push(InspectorAction::SelectPort(entry.key()));
                                }
                                ui.label(
                                    RichText::new(entry.state.as_str())
                                        .size(TextSize::XS)
                                        .color(p.text_dim),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if entry.state.is_listening()
                                            && widgets::icon_button_sized(
                                                ui,
                                                Icon::Globe,
                                                "Open in browser",
                                                20.0,
                                            )
                                            .clicked()
                                        {
                                            actions.push(InspectorAction::OpenBrowser(
                                                entry.browser_url(),
                                            ));
                                        }
                                    },
                                );
                            });
                        });
                }
            }

            // Process Tree
            let anc = tree::ancestors(pid, &snapshot.processes);
            let desc = tree::descendants_with_depth(pid, &snapshot.processes);
            widgets::section_label(ui, "PROCESS TREE");
            Frame::new()
                .fill(p.bg)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(Radius::MD)
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (depth, &apid) in anc.iter().enumerate() {
                        let name = snapshot
                            .processes
                            .get(&apid)
                            .map(|i| i.name.as_str())
                            .unwrap_or("?");
                        tree_row(ui, depth, apid, name, false, actions);
                    }
                    tree_row(ui, anc.len(), pid, &proc_name, true, actions);
                    for (dpid, rel_depth) in desc.iter().take(40) {
                        let name = snapshot
                            .processes
                            .get(dpid)
                            .map(|i| i.name.as_str())
                            .unwrap_or("?");
                        tree_row(ui, anc.len() + rel_depth, *dpid, name, false, actions);
                    }
                    if desc.len() > 40 {
                        ui.label(
                            RichText::new(format!("… and {} more descendants", desc.len() - 40))
                                .size(TextSize::XS)
                                .color(p.text_dim),
                        );
                    }
                });
        });
}

fn detail_row(
    ui: &mut Ui,
    label: &str,
    value: &str,
    copyable: bool,
    copy_label: Option<&'static str>,
    actions: &mut Vec<InspectorAction>,
) {
    let p = Palette::of(ui);
    Frame::new()
        .fill(p.bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(Radius::SM)
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(label)
                        .font(semibold(10.5))
                        .color(p.text_dim),
                );
                if copyable {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::icon_button_sized(ui, Icon::Copy, "Copy", 18.0).clicked() {
                            actions.push(InspectorAction::CopyText {
                                label: copy_label.unwrap_or("value"),
                                text: value.to_string(),
                            });
                        }
                    });
                }
            });
            ui.add(
                egui::Label::new(
                    RichText::new(value)
                        .font(FontId::monospace(11.0))
                        .color(p.text),
                )
                .wrap()
                .selectable(true),
            );
        });
}

fn tree_row(
    ui: &mut Ui,
    depth: usize,
    pid: u32,
    name: &str,
    is_current: bool,
    actions: &mut Vec<InspectorAction>,
) {
    let p = Palette::of(ui);
    let indent = (depth.min(6) as f32) * 12.0;
    ui.horizontal(|ui| {
        ui.add_space(indent);
        if depth > 0 {
            ui.label(
                RichText::new("└")
                    .font(FontId::monospace(TextSize::XS))
                    .color(p.text_dim),
            );
        }
        let text = format!("{name} ({pid})");
        let resp = ui
            .selectable_label(
                is_current,
                RichText::new(text)
                    .font(if is_current {
                        semibold(TextSize::XS)
                    } else {
                        FontId::monospace(TextSize::XS)
                    })
                    .color(if is_current { p.accent } else { p.text }),
            )
            .pointer();
        if resp.clicked() && !is_current {
            actions.push(InspectorAction::JumpToPid(pid));
        }
    });
}
