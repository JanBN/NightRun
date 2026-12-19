//! Dev Services Manager: define, start/stop/restart local dev commands,
//! automatic live port linking, and live stdout/stderr console log viewer.
use crate::fonts::semibold;
use crate::theme::{Palette, Radius, Space, TextSize};
use crate::widgets::{self, Icon, Pointer as _};
use egui::{Color32, FontId, Frame, Margin, RichText, Sense, Stroke, StrokeKind, Ui, vec2};
use nightports_core::model::{DevServiceConfig, DevServiceState, LogStream, PortKey, PortSnapshot};
use nightports_core::services::{self, ServiceManager};

pub enum ServicesAction {
    AddNew,
    Edit(String),
    Delete(String),
    Start(String),
    Stop(String),
    Restart(String),
    StartAll,
    StopAll,
    ClearLogs(String),
    OpenBrowser(String),
    JumpToPort(PortKey),
    CopyText { label: &'static str, text: String },
}

pub struct ServicesUiState {
    pub selected_id: Option<String>,
    pub log_filter: String,
    pub auto_scroll: bool,
}

impl Default for ServicesUiState {
    fn default() -> Self {
        Self {
            selected_id: None,
            log_filter: String::new(),
            auto_scroll: true,
        }
    }
}

pub fn show(
    ui: &mut Ui,
    services_list: &[DevServiceConfig],
    manager: &ServiceManager,
    snapshot: &PortSnapshot,
    state: &mut ServicesUiState,
    actions: &mut Vec<ServicesAction>,
) {
    let p = Palette::of(ui);

    // Top action bar
    Frame::new()
        .fill(p.panel_bg)
        .inner_margin(Margin::symmetric(12, 8))
        .stroke(Stroke::new(1.0, p.border))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if widgets::primary_button(ui, Some(Icon::Plus), "Add Service").clicked() {
                    actions.push(ServicesAction::AddNew);
                }
                if !services_list.is_empty() {
                    if widgets::icon_text_button(ui, Icon::Play, "Start All", false).clicked() {
                        actions.push(ServicesAction::StartAll);
                    }
                    if widgets::icon_text_button(ui, Icon::Stop, "Stop All", false).clicked() {
                        actions.push(ServicesAction::StopAll);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} running / {} configured",
                            manager.running_count(),
                            services_list.len()
                        ))
                        .size(TextSize::XS)
                        .color(p.text_dim),
                    );
                });
            });
        });

    if services_list.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(64.0);
            ui.label(
                RichText::new("No Dev Services configured yet")
                    .font(semibold(TextSize::LG))
                    .color(p.text),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new("Add local commands like `npm run dev`, `cargo run`, or `uvicorn` to start/stop them,\nwatch live stdout/stderr logs, and automatically link them to listening ports.")
                    .size(TextSize::SM)
                    .color(p.text_dim),
            );
            ui.add_space(16.0);
            if widgets::primary_button(ui, Some(Icon::Plus), "Add Your First Service").clicked() {
                actions.push(ServicesAction::AddNew);
            }
        });
        return;
    }

    if state.selected_id.is_none()
        || !services_list
            .iter()
            .any(|s| Some(&s.id) == state.selected_id.as_ref())
    {
        state.selected_id = services_list.first().map(|s| s.id.clone());
    }

    // Split: left service cards, right live log console
    let total_w = ui.available_width();
    let list_w = (total_w * 0.42).clamp(280.0, 440.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;

        // Left: Services list
        ui.vertical(|ui| {
            ui.set_width(list_w);
            ui.set_min_height(ui.available_height());
            Frame::new()
                .fill(p.bg)
                .inner_margin(Margin::same(10))
                .stroke(Stroke::new(1.0, p.border))
                .show(ui, |ui| {
                    ui.set_min_height(ui.available_height());
                    egui::ScrollArea::vertical()
                        .id_salt("services-list-scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = Space::SM;
                            for svc in services_list {
                                let rt = manager.runtime(&svc.id);
                                let status = manager.state(&svc.id);
                                let live_port = services::find_live_port(svc, rt, snapshot);
                                let is_sel = state.selected_id.as_deref() == Some(&svc.id);

                                let (r, g, b) = svc.color.rgb();
                                let dot_color = Color32::from_rgb(r, g, b);
                                let status_color = match status {
                                    DevServiceState::Running => p.added,
                                    DevServiceState::Starting | DevServiceState::Restarting => {
                                        p.modified
                                    }
                                    DevServiceState::Crashed => p.deleted,
                                    DevServiceState::Stopped => p.text_dim,
                                };

                                let resp = Frame::new()
                                    .fill(if is_sel { p.selected } else { p.panel_bg })
                                    .stroke(Stroke::new(
                                        1.0,
                                        if is_sel { p.accent } else { p.border },
                                    ))
                                    .corner_radius(Radius::MD)
                                    .inner_margin(Margin::same(10))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            let (dr, _) = ui.allocate_exact_size(
                                                vec2(10.0, 10.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().circle_filled(dr.center(), 4.5, dot_color);
                                            ui.label(
                                                RichText::new(&svc.name)
                                                    .font(semibold(TextSize::MD))
                                                    .color(p.text),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(status.label())
                                                            .font(semibold(10.5))
                                                            .color(status_color),
                                                    );
                                                },
                                            );
                                        });
                                        ui.label(
                                            RichText::new(&svc.command)
                                                .font(FontId::monospace(TextSize::XS))
                                                .color(p.text_dim),
                                        );

                                        ui.horizontal_wrapped(|ui| {
                                            if let Some(port_entry) = live_port {
                                                let chip_lbl =
                                                    format!("● :{} LIVE", port_entry.local_port);
                                                if widgets::filter_chip(
                                                    ui,
                                                    &chip_lbl,
                                                    true,
                                                    Some(p.added),
                                                )
                                                .on_hover_text("Click to jump to port in Ports table")
                                                .clicked()
                                                {
                                                    actions.push(ServicesAction::JumpToPort(
                                                        port_entry.key(),
                                                    ));
                                                }
                                                if widgets::icon_button_sized(
                                                    ui,
                                                    Icon::Globe,
                                                    "Open in browser",
                                                    22.0,
                                                )
                                                .clicked()
                                                {
                                                    actions.push(ServicesAction::OpenBrowser(
                                                        port_entry.browser_url(),
                                                    ));
                                                }
                                            } else if let Some(exp) = svc.expected_port {
                                                ui.label(
                                                    RichText::new(format!(":{exp} offline"))
                                                        .font(FontId::monospace(TextSize::XS))
                                                        .color(p.text_dim),
                                                );
                                            }
                                            if svc.auto_restart {
                                                ui.label(
                                                    RichText::new("↻ auto")
                                                        .size(TextSize::XS)
                                                        .color(p.modified),
                                                );
                                            }
                                        });

                                        ui.add_space(2.0);
                                        ui.horizontal(|ui| {
                                            if status.is_active() {
                                                if widgets::filled_button(
                                                    ui,
                                                    Some(Icon::Stop),
                                                    "Stop",
                                                    p.danger_fill,
                                                )
                                                .clicked()
                                                {
                                                    actions.push(ServicesAction::Stop(
                                                        svc.id.clone(),
                                                    ));
                                                }
                                                if widgets::icon_button(
                                                    ui,
                                                    Icon::Restart,
                                                    "Restart",
                                                )
                                                .clicked()
                                                {
                                                    actions.push(ServicesAction::Restart(
                                                        svc.id.clone(),
                                                    ));
                                                }
                                            } else if widgets::filled_button(
                                                ui,
                                                Some(Icon::Play),
                                                "Start",
                                                p.success_fill,
                                            )
                                            .clicked()
                                            {
                                                actions.push(ServicesAction::Start(svc.id.clone()));
                                            }
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if widgets::icon_button(
                                                        ui,
                                                        Icon::Trash,
                                                        "Delete service",
                                                    )
                                                    .clicked()
                                                    {
                                                        actions.push(ServicesAction::Delete(
                                                            svc.id.clone(),
                                                        ));
                                                    }
                                                    if widgets::icon_button(
                                                        ui,
                                                        Icon::Settings,
                                                        "Edit service",
                                                    )
                                                    .clicked()
                                                    {
                                                        actions.push(ServicesAction::Edit(
                                                            svc.id.clone(),
                                                        ));
                                                    }
                                                },
                                            );
                                        });
                                    })
                                    .response;

                                if resp.interact(Sense::click()).pointer().clicked() {
                                    state.selected_id = Some(svc.id.clone());
                                }
                            }
                        });
                });
        });

        // Right: Live Console Log Viewer
        let selected_svc = state
            .selected_id
            .as_deref()
            .and_then(|id| services_list.iter().find(|s| s.id == id));

        ui.vertical(|ui| {
            let log_w = ui.available_width();
            ui.set_width(log_w);
            ui.set_min_height(ui.available_height());

            if let Some(svc) = selected_svc {
                let logs = manager
                    .runtime(&svc.id)
                    .map(|r| r.snapshot_logs())
                    .unwrap_or_default();

                Frame::new()
                    .fill(p.panel_bg)
                    .inner_margin(Margin::symmetric(12, 6))
                    .stroke(Stroke::new(1.0, p.border))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{} — Logs", svc.name))
                                    .font(semibold(TextSize::SM))
                                    .color(p.text),
                            );
                            widgets::clearable_text_edit(
                                ui,
                                &mut state.log_filter,
                                Some(180.0),
                                |te| te.hint_text("Filter logs…"),
                            );
                            ui.checkbox(&mut state.auto_scroll, "Auto-scroll");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if widgets::icon_button(ui, Icon::Trash, "Clear logs").clicked()
                                    {
                                        actions.push(ServicesAction::ClearLogs(svc.id.clone()));
                                    }
                                    if widgets::icon_button(ui, Icon::Copy, "Copy all logs")
                                        .clicked()
                                    {
                                        let all: String = logs
                                            .iter()
                                            .map(|l| {
                                                format!(
                                                    "[{}] {}",
                                                    l.timestamp.format("%H:%M:%S"),
                                                    l.text
                                                )
                                            })
                                            .collect::<Vec<_>>()
                                            .join("\n");
                                        actions.push(ServicesAction::CopyText {
                                            label: "logs",
                                            text: all,
                                        });
                                    }
                                },
                            );
                        });
                    });

                let q = state.log_filter.trim().to_ascii_lowercase();
                let filtered_logs: Vec<_> = logs
                    .iter()
                    .filter(|l| q.is_empty() || l.text.to_ascii_lowercase().contains(&q))
                    .collect();

                Frame::new()
                    .fill(p.bg)
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        if filtered_logs.is_empty() {
                            ui.label(
                                RichText::new("No output yet. Start the service to stream stdout/stderr here.")
                                    .font(FontId::monospace(TextSize::SM))
                                    .color(p.text_dim),
                            );
                        } else {
                            egui::ScrollArea::both()
                                .id_salt(("svc-logs", &svc.id))
                                .stick_to_bottom(state.auto_scroll)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for line in filtered_logs {
                                        let fg = match line.stream {
                                            LogStream::Stdout => p.text,
                                            LogStream::Stderr => p.deleted,
                                            LogStream::System => p.accent,
                                        };
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(
                                                    line.timestamp.format("%H:%M:%S").to_string(),
                                                )
                                                .font(FontId::monospace(11.0))
                                                .color(p.text_dim),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&line.text)
                                                        .font(FontId::monospace(TextSize::XS))
                                                        .color(fg),
                                                )
                                                .selectable(true),
                                            );
                                        });
                                    }
                                });
                        }
                    });
            }
        });
    });

    let _ = StrokeKind::Inside;
}
