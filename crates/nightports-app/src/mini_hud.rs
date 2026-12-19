//! Compact floating Mini-HUD mode (toggled exclusively from Settings).
//! Displays pinned/active dev services with status dots, quick Start/Stop/Restart,
//! live RAM/listening summary, and a button to restore the full NightPorts window.
use std::collections::HashSet;

use egui::{Color32, FontId, Frame, Margin, RichText, Sense, Stroke, StrokeKind, Ui, ViewportCommand, vec2};
use nightports_core::model::{DevServiceConfig, DevServiceState, PortSnapshot};
use nightports_core::services::ServiceManager;

use crate::fonts::semibold;
use crate::theme::{Palette, Radius, Space, TextSize};
use crate::widgets::{self, Icon, Pointer as _};

pub const MINI_HUD_SIZE: [f32; 2] = [330.0, 210.0];

pub enum MiniHudAction {
    ExitMiniHud,
    StartService(String),
    StopService(String),
    RestartService(String),
}

pub fn show(
    ui: &mut Ui,
    snapshot: &PortSnapshot,
    services: &[DevServiceConfig],
    service_mgr: &ServiceManager,
    pinned_ports: &HashSet<u16>,
    actions: &mut Vec<MiniHudAction>,
) {
    let p = Palette::of(ui);
    let ctx = ui.ctx().clone();

    egui::CentralPanel::default()
        .frame(
            Frame::new()
                .fill(p.panel_bg)
                .stroke(Stroke::new(1.0, p.border))
                .inner_margin(Margin::symmetric(10, 8)),
        )
        .show(ui, |ui| {
            // Draggable header bar
            let header_resp = ui.horizontal(|ui| {
                let (dot_r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                let active_runs = service_mgr.running_count();
                ui.painter().circle_filled(
                    dot_r.center(),
                    3.8,
                    if active_runs > 0 { p.added } else { p.accent },
                );
                ui.label(
                    RichText::new("NightPorts")
                        .font(semibold(TextSize::SM))
                        .color(p.text),
                );
                ui.label(
                    RichText::new(format!(
                        "{} listening · {:.0} MB",
                        snapshot.listening_count(),
                        snapshot.total_ram_for_listening_mb()
                    ))
                    .font(FontId::monospace(TextSize::XS))
                    .color(p.text_dim),
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::icon_button(ui, Icon::ExpandAll, "Return to full window").clicked()
                    {
                        actions.push(MiniHudAction::ExitMiniHud);
                    }
                });
            });
            // Allow dragging the floating window from the header area.
            let drag_resp = ui.interact(
                header_resp.response.rect,
                ui.scope_id().with("mini-hud-drag"),
                Sense::drag(),
            );
            if drag_resp.drag_started() {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }

            ui.add_space(Space::XS);
            let sep = ui.available_rect_before_wrap();
            ui.painter().line_segment(
                [sep.left_top(), egui::pos2(sep.right(), sep.top())],
                Stroke::new(1.0, p.border),
            );
            ui.add_space(Space::XS);

            // Pick services to display: pinned first, then running, then fallback up to 5.
            let mut shown_svcs: Vec<&DevServiceConfig> =
                services.iter().filter(|s| s.pinned).collect();
            if shown_svcs.is_empty() {
                shown_svcs = services
                    .iter()
                    .filter(|s| service_mgr.state(&s.id).is_active())
                    .collect();
            }
            if shown_svcs.is_empty() {
                shown_svcs = services.iter().take(5).collect();
            }

            if shown_svcs.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new("No dev services configured yet.")
                            .size(TextSize::XS)
                            .color(p.text_dim),
                    );
                });
            } else {
                egui::ScrollArea::vertical()
                    .id_salt("mini-hud-services")
                    .max_height(120.0)
                    .show(ui, |ui| {
                        for svc in shown_svcs.iter().take(8) {
                            let st = service_mgr.state(&svc.id);
                            let port_live = svc.expected_port.is_some_and(|port| {
                                snapshot
                                    .entries
                                    .iter()
                                    .any(|e| e.local_port == port && e.state.is_listening())
                            });
                            let dot_color = match st {
                                DevServiceState::Running => p.added,
                                DevServiceState::Starting | DevServiceState::Restarting => {
                                    p.modified
                                }
                                DevServiceState::Crashed => p.deleted,
                                DevServiceState::Stopped => {
                                    if port_live {
                                        p.accent
                                    } else {
                                        p.text_dim.gamma_multiply(0.45)
                                    }
                                }
                            };

                            Frame::new()
                                .fill(p.bg)
                                .stroke(Stroke::new(1.0, p.border))
                                .corner_radius(Radius::SM)
                                .inner_margin(Margin::symmetric(8, 4))
                                .show(ui, |ui| {
                                    let _ = StrokeKind::Inside;
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let (dr, _) =
                                            ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                                        ui.painter().circle_filled(dr.center(), 3.5, dot_color);

                                        ui.label(
                                            RichText::new(&svc.name)
                                                .font(semibold(TextSize::XS))
                                                .color(p.text),
                                        );
                                        if let Some(port) = svc.expected_port {
                                            ui.label(
                                                RichText::new(format!(":{port}"))
                                                    .font(FontId::monospace(TextSize::XS))
                                                    .color(if port_live {
                                                        p.accent
                                                    } else {
                                                        p.text_dim
                                                    }),
                                            );
                                        }

                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 2.0;
                                                if st.is_active() {
                                                    if widgets::icon_button(
                                                        ui,
                                                        Icon::Stop,
                                                        "Stop service",
                                                    )
                                                    .clicked()
                                                    {
                                                        actions.push(MiniHudAction::StopService(
                                                            svc.id.clone(),
                                                        ));
                                                    }
                                                    if widgets::icon_button(
                                                        ui,
                                                        Icon::Restart,
                                                        "Restart service",
                                                    )
                                                    .clicked()
                                                    {
                                                        actions.push(
                                                            MiniHudAction::RestartService(
                                                                svc.id.clone(),
                                                            ),
                                                        );
                                                    }
                                                } else if widgets::icon_button(
                                                    ui,
                                                    Icon::Play,
                                                    "Start service",
                                                )
                                                .clicked()
                                                {
                                                    actions.push(MiniHudAction::StartService(
                                                        svc.id.clone(),
                                                    ));
                                                }
                                            },
                                        );
                                    });
                                });
                            ui.add_space(3.0);
                        }
                    });
            }

            // Pinned ports quick strip at bottom
            if !pinned_ports.is_empty() {
                ui.add_space(4.0);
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
                    if ui
                        .small_button("Full UI")
                        .on_hover_text("Exit Mini-HUD mode")
                        .pointer()
                        .clicked()
                    {
                        actions.push(MiniHudAction::ExitMiniHud);
                    }
                });
            }
        });
}
