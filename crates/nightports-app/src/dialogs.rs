//! Modals: Confirm Kill / Kill Tree dialog and Add/Edit Dev Service dialog.
use crate::fonts::semibold;
use crate::theme::{Palette, Radius, Space, TextSize};
use crate::widgets::{self, Icon, Pointer as _};
use egui::{Align2, Color32, Key, RichText, vec2};
use nightports_core::model::{DevServiceConfig, ServiceColor, new_id};

pub struct ConfirmKillDialog {
    pub pid: u32,
    pub process_name: String,
    pub port: Option<u16>,
    pub kill_tree: bool,
    pub descendant_count: usize,
    pub is_system: bool,
    pub is_elevated: bool,
    pub dont_ask_again: bool,
}

pub enum ConfirmKillResult {
    Cancel,
    Confirm { dont_ask_again: bool },
}

pub fn show_confirm_kill(
    ctx: &egui::Context,
    dlg: &mut ConfirmKillDialog,
) -> Option<ConfirmKillResult> {
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        return Some(ConfirmKillResult::Cancel);
    }

    let p = Palette::for_ctx(ctx);
    let rect = ctx.content_rect();
    egui::Area::new(egui::Id::unique("kill-backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let _ = ui.allocate_response(rect.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_black_alpha(130));
        });

    let title = if dlg.kill_tree {
        "Kill Process Tree"
    } else {
        "Kill Process"
    };
    let mut result = None;

    egui::Window::new(title)
        .id(egui::Id::unique("confirm-kill-window"))
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .max_width(430.0)
        .show(ctx, |ui| {
            ui.set_width(410.0);
            ui.spacing_mut().item_spacing.y = Space::SM;

            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover());
                widgets::paint_icon(ui.painter(), ir, Icon::Kill, p.deleted);
                ui.label(
                    RichText::new(format!("{} (PID {})", dlg.process_name, dlg.pid))
                        .font(semibold(TextSize::MD))
                        .color(p.text),
                );
            });

            if let Some(port) = dlg.port {
                ui.label(
                    RichText::new(format!("Currently bound to port :{port}"))
                        .size(TextSize::SM)
                        .color(p.text_dim),
                );
            }

            if dlg.kill_tree && dlg.descendant_count > 0 {
                ui.label(
                    RichText::new(format!(
                        "This will terminate this process and {} child/descendant process{}.",
                        dlg.descendant_count,
                        if dlg.descendant_count == 1 { "" } else { "es" }
                    ))
                    .size(TextSize::SM)
                    .color(p.modified),
                );
            }

            if dlg.is_system || dlg.is_elevated {
                let warn = match (dlg.is_system, dlg.is_elevated) {
                    (true, true) => "⚠ WARNING: This is an elevated Windows SYSTEM process. Terminating it may crash Windows or cause data loss.",
                    (true, false) => "⚠ WARNING: This looks like a Windows system process. Terminating it may destabilize your session.",
                    (false, true) => "⚠ NOTE: This process is running with Administrator privileges. NightPorts may need elevation to kill it.",
                    _ => "",
                };
                egui::Frame::new()
                    .fill(p.diff_removed_bg)
                    .stroke(egui::Stroke::new(1.0, p.deleted.gamma_multiply(0.6)))
                    .corner_radius(Radius::MD)
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.label(RichText::new(warn).size(TextSize::SM).color(p.deleted));
                    });
            } else {
                ui.checkbox(
                    &mut dlg.dont_ask_again,
                    "Don't ask again for non-system processes",
                );
            }

            ui.add_space(Space::XS);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn_text = if dlg.kill_tree { "Kill Tree" } else { "Kill Process" };
                    if widgets::filled_button(ui, Some(Icon::Kill), btn_text, p.danger_fill)
                        .clicked()
                    {
                        result = Some(ConfirmKillResult::Confirm {
                            dont_ask_again: dlg.dont_ask_again,
                        });
                    }
                    if ui.button("Cancel").pointer().clicked() {
                        result = Some(ConfirmKillResult::Cancel);
                    }
                });
            });
        });

    result
}

pub struct ServiceDialog {
    pub is_new: bool,
    pub id: String,
    pub name: String,
    pub command: String,
    pub working_dir: String,
    pub expected_port_text: String,
    pub auto_restart: bool,
    pub group: String,
    pub color: ServiceColor,
    pub error: Option<String>,
}

impl ServiceDialog {
    pub fn new_empty() -> Self {
        Self {
            is_new: true,
            id: new_id("svc"),
            name: String::new(),
            command: String::new(),
            working_dir: String::new(),
            expected_port_text: String::new(),
            auto_restart: false,
            group: "Local".to_string(),
            color: ServiceColor::Blue,
            error: None,
        }
    }

    pub fn from_config(cfg: &DevServiceConfig) -> Self {
        Self {
            is_new: false,
            id: cfg.id.clone(),
            name: cfg.name.clone(),
            command: cfg.command.clone(),
            working_dir: cfg.working_dir.clone(),
            expected_port_text: cfg.expected_port.map(|p| p.to_string()).unwrap_or_default(),
            auto_restart: cfg.auto_restart,
            group: cfg.group.clone(),
            color: cfg.color,
            error: None,
        }
    }

    pub fn from_port_entry(name: &str, cmd: &str, cwd: &str, port: u16) -> Self {
        Self {
            is_new: true,
            id: new_id("svc"),
            name: name.to_string(),
            command: cmd.to_string(),
            working_dir: cwd.to_string(),
            expected_port_text: port.to_string(),
            auto_restart: false,
            group: "Local".to_string(),
            color: ServiceColor::Teal,
            error: None,
        }
    }
}

pub enum ServiceDialogResult {
    Cancel,
    Save(DevServiceConfig),
}

pub fn show_service_dialog(
    ctx: &egui::Context,
    dlg: &mut ServiceDialog,
) -> Option<ServiceDialogResult> {
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        return Some(ServiceDialogResult::Cancel);
    }

    let rect = ctx.content_rect();
    egui::Area::new(egui::Id::unique("svc-dlg-backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let _ = ui.allocate_response(rect.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_black_alpha(120));
        });

    let p = Palette::for_ctx(ctx);
    let title = if dlg.is_new {
        "Add Dev Service"
    } else {
        "Edit Dev Service"
    };
    let mut result = None;

    egui::Window::new(title)
        .id(egui::Id::unique("svc-dlg-window"))
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .max_width(480.0)
        .show(ctx, |ui| {
            ui.set_width(460.0);
            egui::Grid::new("svc-form-grid")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Name");
                    ui.add(
                        egui::TextEdit::singleline(&mut dlg.name)
                            .desired_width(320.0)
                            .hint_text("e.g. Frontend (Vite)"),
                    );
                    ui.end_row();

                    ui.label("Command");
                    ui.add(
                        egui::TextEdit::singleline(&mut dlg.command)
                            .desired_width(320.0)
                            .font(egui::FontId::monospace(TextSize::SM))
                            .hint_text("e.g. npm run dev"),
                    );
                    ui.end_row();

                    ui.label("Working Dir");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut dlg.working_dir)
                                .desired_width(250.0)
                                .hint_text(r"C:\projects\myapp"),
                        );
                        if ui.button("Browse…").pointer().clicked()
                            && let Some(folder) = rfd::FileDialog::new().pick_folder()
                        {
                            dlg.working_dir = folder.display().to_string();
                        }
                    });
                    ui.end_row();

                    ui.label("Expected Port");
                    ui.add(
                        egui::TextEdit::singleline(&mut dlg.expected_port_text)
                            .desired_width(120.0)
                            .hint_text("e.g. 5173 (optional)"),
                    );
                    ui.end_row();

                    ui.label("Group");
                    ui.add(
                        egui::TextEdit::singleline(&mut dlg.group)
                            .desired_width(180.0)
                            .hint_text("Local / Web / API / DB"),
                    );
                    ui.end_row();

                    ui.label("Color");
                    ui.horizontal(|ui| {
                        for col in ServiceColor::ALL {
                            let (r, g, b) = col.rgb();
                            let c = Color32::from_rgb(r, g, b);
                            let active = dlg.color == col;
                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::click());
                            ui.painter().circle_filled(rect.center(), 7.5, c);
                            if active {
                                ui.painter().circle_stroke(
                                    rect.center(),
                                    9.5,
                                    egui::Stroke::new(1.5, p.text),
                                );
                            }
                            if resp.on_hover_text(col.label()).pointer().clicked() {
                                dlg.color = col;
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("Auto-restart");
                    ui.checkbox(&mut dlg.auto_restart, "Restart automatically if process exits");
                    ui.end_row();
                });

            if let Some(err) = &dlg.error {
                ui.add_space(Space::XS);
                ui.label(RichText::new(err).size(TextSize::SM).color(p.deleted));
            }

            ui.add_space(Space::SM);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::primary_button(ui, Some(Icon::Check), "Save").clicked() {
                        if dlg.name.trim().is_empty() {
                            dlg.error = Some("Service name is required.".to_string());
                        } else if dlg.command.trim().is_empty() {
                            dlg.error = Some("Command is required.".to_string());
                        } else {
                            let port_str = dlg.expected_port_text.trim();
                            let expected_port = if port_str.is_empty() {
                                None
                            } else {
                                match port_str.parse::<u16>() {
                                    Ok(p) if p > 0 => Some(p),
                                    _ => {
                                        dlg.error =
                                            Some("Expected port must be between 1 and 65535.".into());
                                        return;
                                    }
                                }
                            };
                            result = Some(ServiceDialogResult::Save(DevServiceConfig {
                                id: dlg.id.clone(),
                                name: dlg.name.trim().to_string(),
                                command: dlg.command.trim().to_string(),
                                working_dir: dlg.working_dir.trim().to_string(),
                                expected_port,
                                auto_restart: dlg.auto_restart,
                                group: dlg.group.trim().to_string(),
                                color: dlg.color,
                            }));
                        }
                    }
                    if ui.button("Cancel").pointer().clicked() {
                        result = Some(ServiceDialogResult::Cancel);
                    }
                });
            });
        });

    result
}
