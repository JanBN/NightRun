//! Modals: Confirm Kill / Kill Tree dialog and Add/Edit Dev Service dialog.
use crate::fonts::semibold;
use crate::theme::{Palette, Radius, Space, TextSize};
use crate::widgets::{self, Icon, Pointer as _};
use egui::{Align2, Color32, Key, RichText, vec2};
use nightrun_core::model::{DevServiceConfig, ServiceColor, ServiceIcon, ServiceRunner, new_id};
use nightrun_core::services::{self, PackageScript};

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
                    (false, true) => "⚠ NOTE: This process is running with Administrator privileges. NightRun may need elevation to kill it.",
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

/// Simple Delete confirmation. `Some(true)` = delete, `Some(false)` = cancel.
pub fn show_confirm_delete(ctx: &egui::Context, summary: &str) -> Option<bool> {
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        return Some(false);
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter)) {
        return Some(true);
    }

    let p = Palette::for_ctx(ctx);
    let rect = ctx.content_rect();
    egui::Area::new(egui::Id::unique("delete-backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let _ = ui.allocate_response(rect.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_black_alpha(130));
        });

    let mut result = None;
    egui::Window::new("Delete")
        .id(egui::Id::unique("confirm-delete-window"))
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .max_width(430.0)
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.spacing_mut().item_spacing.y = Space::SM;
            ui.label(
                RichText::new(format!("Delete {summary}?"))
                    .font(semibold(TextSize::MD))
                    .color(p.text),
            );
            ui.label(
                RichText::new("This cannot be undone.")
                    .size(TextSize::SM)
                    .color(p.text_dim),
            );
            ui.add_space(Space::XS);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::filled_button(ui, Some(Icon::Kill), "Delete", p.danger_fill)
                        .clicked()
                    {
                        result = Some(true);
                    }
                    if ui.button("Cancel").pointer().clicked() {
                        result = Some(false);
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
    pub pinned: bool,
    pub hud: bool,
    pub group: String,
    pub notes: String,
    pub color: ServiceColor,
    pub icon: ServiceIcon,
    pub runner: ServiceRunner,
    pub error: Option<String>,
    pub detected_dir: String,
    pub detected_pm: String,
    pub detected_scripts: Vec<PackageScript>,
}

impl ServiceDialog {
    pub fn new_empty() -> Self {
        Self::new_in_group("Local")
    }

    pub fn new_in_group(group: &str) -> Self {
        Self {
            is_new: true,
            id: new_id("svc"),
            name: String::new(),
            command: String::new(),
            working_dir: String::new(),
            expected_port_text: String::new(),
            auto_restart: false,
            pinned: false,
            hud: false,
            group: if group.trim().is_empty() {
                "Local".to_string()
            } else {
                group.trim().to_string()
            },
            notes: String::new(),
            color: ServiceColor::Blue,
            icon: ServiceIcon::None,
            runner: ServiceRunner::Auto,
            error: None,
            detected_dir: String::new(),
            detected_pm: "npm".to_string(),
            detected_scripts: Vec::new(),
        }
    }

    pub fn from_config(cfg: &DevServiceConfig) -> Self {
        let mut dlg = Self {
            is_new: false,
            id: cfg.id.clone(),
            name: cfg.name.clone(),
            command: cfg.command.clone(),
            working_dir: cfg.working_dir.clone(),
            expected_port_text: cfg.expected_port.map(|p| p.to_string()).unwrap_or_default(),
            auto_restart: cfg.auto_restart,
            pinned: cfg.pinned,
            hud: cfg.hud,
            group: cfg.group.clone(),
            notes: cfg.notes.clone(),
            color: cfg.color,
            icon: cfg.icon,
            runner: cfg.runner,
            error: None,
            detected_dir: String::new(),
            detected_pm: "npm".to_string(),
            detected_scripts: Vec::new(),
        };
        dlg.refresh_package_scripts();
        dlg
    }

    pub fn from_port_entry(name: &str, cmd: &str, cwd: &str, port: u16) -> Self {
        let mut dlg = Self {
            is_new: true,
            id: new_id("svc"),
            name: name.to_string(),
            command: cmd.to_string(),
            working_dir: cwd.to_string(),
            expected_port_text: port.to_string(),
            auto_restart: false,
            pinned: false,
            hud: false,
            group: "Local".to_string(),
            notes: String::new(),
            color: ServiceColor::Teal,
            icon: ServiceIcon::None,
            runner: ServiceRunner::Auto,
            error: None,
            detected_dir: String::new(),
            detected_pm: "npm".to_string(),
            detected_scripts: Vec::new(),
        };
        dlg.refresh_package_scripts();
        dlg
    }

    fn refresh_package_scripts(&mut self) {
        let dir = self.working_dir.trim();
        if dir == self.detected_dir {
            return;
        }
        self.detected_dir = dir.to_string();
        let (pm, scripts) = services::read_package_scripts(dir);
        self.detected_pm = pm;
        self.detected_scripts = scripts;
    }

    fn apply_picked_file(&mut self, path: &std::path::Path) {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let lower = file_name.to_ascii_lowercase();
        let parent = path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();

        if lower == "package.json" {
            self.working_dir = parent;
            self.runner = ServiceRunner::Node;
            self.refresh_package_scripts();
            if self.name.trim().is_empty()
                && let Some(folder) = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
            {
                self.name = folder.to_string();
            }
            if let Some(first) = self
                .detected_scripts
                .iter()
                .find(|s| s.name == "dev")
                .or_else(|| self.detected_scripts.iter().find(|s| s.name == "start"))
                .or_else(|| self.detected_scripts.first())
            {
                self.command = services::script_run_command(&self.detected_pm, &first.name);
            }
        } else if lower.ends_with(".ps1") {
            self.working_dir = parent;
            self.command = file_name.clone();
            self.runner = ServiceRunner::PowerShell;
            if self.name.trim().is_empty() {
                self.name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&file_name)
                    .to_string();
            }
        } else if lower.ends_with(".bat") || lower.ends_with(".cmd") {
            self.working_dir = parent;
            self.command = file_name.clone();
            self.runner = ServiceRunner::Batch;
            if self.name.trim().is_empty() {
                self.name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&file_name)
                    .to_string();
            }
        } else {
            if self.working_dir.trim().is_empty() {
                self.working_dir = parent;
            }
            self.command = file_name;
        }
        self.error = None;
    }
}

pub enum ServiceDialogResult {
    Cancel,
    Save(DevServiceConfig),
}

pub fn show_service_dialog(
    ctx: &egui::Context,
    dlg: &mut ServiceDialog,
    existing_groups: &[String],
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
        .max_width(540.0)
        .show(ctx, |ui| {
            ui.set_width(520.0);
            dlg.refresh_package_scripts();

            egui::Grid::new("svc-form-grid")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Name");
                    ui.add(
                        egui::TextEdit::singleline(&mut dlg.name)
                            .desired_width(380.0)
                            .hint_text("e.g. Frontend (Vite) or Start API"),
                    );
                    ui.end_row();

                    ui.label("Type");
                    egui::ComboBox::from_id_salt("svc-runner-combo")
                        .width(220.0)
                        .selected_text(dlg.runner.label())
                        .show_ui(ui, |ui| {
                            for runner in ServiceRunner::ALL {
                                if ui
                                    .selectable_label(dlg.runner == runner, runner.label())
                                    .pointer()
                                    .clicked()
                                {
                                    dlg.runner = runner;
                                }
                            }
                        });
                    ui.end_row();

                    ui.label("Command / Script");
                    ui.horizontal(|ui| {
                        let hint = match dlg.runner {
                            ServiceRunner::Batch => "e.g. start.bat or C:\\app\\start.bat --dev",
                            ServiceRunner::PowerShell => "e.g. run.ps1 -Port 3000",
                            ServiceRunner::Node => "e.g. npm run dev / pnpm dev / yarn start",
                            ServiceRunner::Cmd => "e.g. cargo run --release",
                            ServiceRunner::Auto => {
                                "e.g. start.bat, run.ps1, npm run dev, cargo run"
                            }
                        };
                        ui.add(
                            egui::TextEdit::singleline(&mut dlg.command)
                                .desired_width(288.0)
                                .font(egui::FontId::monospace(TextSize::SM))
                                .hint_text(hint),
                        );
                        if ui
                            .button("Pick File…")
                            .on_hover_text("Select a .bat, .cmd, .ps1, or package.json file")
                            .pointer()
                            .clicked()
                        {
                            let mut fd = rfd::FileDialog::new()
                                .add_filter("Scripts & package.json", &["bat", "cmd", "ps1", "json"])
                                .add_filter("Batch scripts", &["bat", "cmd"])
                                .add_filter("PowerShell scripts", &["ps1"])
                                .add_filter("All files", &["*"]);
                            if !dlg.working_dir.trim().is_empty() {
                                fd = fd.set_directory(dlg.working_dir.trim());
                            }
                            if let Some(file) = fd.pick_file() {
                                dlg.apply_picked_file(&file);
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("Working Dir");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut dlg.working_dir)
                                .desired_width(288.0)
                                .hint_text(r"C:\projects\myapp"),
                        );
                        if ui.button("Browse…").pointer().clicked()
                            && let Some(folder) = rfd::FileDialog::new().pick_folder()
                        {
                            dlg.working_dir = folder.display().to_string();
                            dlg.refresh_package_scripts();
                        }
                    });
                    ui.end_row();

                    if !dlg.detected_scripts.is_empty() {
                        ui.label(
                            RichText::new(format!("{} scripts", dlg.detected_pm))
                                .size(TextSize::XS)
                                .color(p.text_dim),
                        );
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                            for script in &dlg.detected_scripts {
                                let run_cmd =
                                    services::script_run_command(&dlg.detected_pm, &script.name);
                                let selected = dlg.command.trim() == run_cmd;
                                if widgets::filter_chip(ui, &script.name, selected, Some(p.accent))
                                    .on_hover_text(format!("{run_cmd}\n{}", script.command))
                                    .clicked()
                                {
                                    dlg.command = run_cmd;
                                    dlg.runner = ServiceRunner::Node;
                                }
                            }
                        });
                        ui.end_row();
                    }

                    ui.label("Expected Port");
                    ui.add(
                        egui::TextEdit::singleline(&mut dlg.expected_port_text)
                            .desired_width(120.0)
                            .hint_text("e.g. 5173 (optional)"),
                    );
                    ui.end_row();

                    ui.label("Group");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut dlg.group)
                                .desired_width(180.0)
                                .hint_text("Local / Web / API / DB"),
                        );
                        if !existing_groups.is_empty() {
                            egui::ComboBox::from_id_salt("svc-group-pick")
                                .width(120.0)
                                .selected_text("Existing…")
                                .show_ui(ui, |ui| {
                                    for g in existing_groups {
                                        if ui
                                            .selectable_label(dlg.group.trim() == g.as_str(), g)
                                            .pointer()
                                            .clicked()
                                        {
                                            dlg.group = g.clone();
                                        }
                                    }
                                });
                        }
                    });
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

                    ui.label("Icon");
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for ic in ServiceIcon::ALL {
                            let active = dlg.icon == ic;
                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(24.0, 24.0), egui::Sense::click());
                            let bg = if active {
                                p.accent.gamma_multiply(0.22)
                            } else if resp.hovered() {
                                p.hover
                            } else {
                                p.control
                            };
                            let border = if active { p.accent } else { p.border };
                            ui.painter().rect_filled(rect, 4.0, bg);
                            ui.painter().rect_stroke(
                                rect,
                                4.0,
                                egui::Stroke::new(if active { 1.4 } else { 1.0 }, border),
                                egui::StrokeKind::Inside,
                            );
                            if let Some(vec_icon) = widgets::service_icon_to_icon(ic) {
                                let fg = if active { p.accent } else { p.text };
                                widgets::paint_icon(ui.painter(), rect.shrink(5.0), vec_icon, fg);
                            } else {
                                ui.painter().circle_stroke(
                                    rect.center(),
                                    4.0,
                                    egui::Stroke::new(
                                        1.1,
                                        if active { p.accent } else { p.text_dim },
                                    ),
                                );
                            }
                            if resp.on_hover_text(ic.label()).pointer().clicked() {
                                dlg.icon = ic;
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("Options");
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut dlg.auto_restart, "Auto-restart on exit");
                        ui.add_space(8.0);
                        ui.checkbox(&mut dlg.pinned, "Pin to top");
                        ui.checkbox(&mut dlg.hud, "Show in Mini-HUD");
                    });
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
                                icon: dlg.icon,
                                runner: dlg.runner,
                                pinned: dlg.pinned,
                                hud: dlg.hud,
                                notes: dlg.notes.trim().to_string(),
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

pub struct GroupDialog {
    pub original_name: Option<String>,
    pub name: String,
    pub color: ServiceColor,
    pub pinned: bool,
    pub error: Option<String>,
}

impl GroupDialog {
    pub fn new_empty() -> Self {
        Self {
            original_name: None,
            name: String::new(),
            color: ServiceColor::Amber,
            pinned: false,
            error: None,
        }
    }

    pub fn new_subgroup(parent: &str, color: ServiceColor) -> Self {
        let norm = nightrun_core::model::normalize_group_path(parent);
        Self {
            original_name: None,
            name: if norm.is_empty() {
                String::new()
            } else {
                format!("{norm} / ")
            },
            color,
            pinned: false,
            error: None,
        }
    }

    pub fn rename(name: &str, color: ServiceColor, pinned: bool) -> Self {
        Self {
            original_name: Some(name.to_string()),
            name: name.to_string(),
            color,
            pinned,
            error: None,
        }
    }
}

pub enum GroupDialogResult {
    Cancel,
    Save {
        original_name: Option<String>,
        name: String,
        color: ServiceColor,
        pinned: bool,
    },
}

pub fn show_group_dialog(
    ctx: &egui::Context,
    dlg: &mut GroupDialog,
) -> Option<GroupDialogResult> {
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        return Some(GroupDialogResult::Cancel);
    }

    let rect = ctx.content_rect();
    egui::Area::new(egui::Id::unique("grp-dlg-backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let _ = ui.allocate_response(rect.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_black_alpha(120));
        });

    let p = Palette::for_ctx(ctx);
    let title = if dlg.original_name.is_some() {
        "Edit Group"
    } else {
        "New Group"
    };
    let mut result = None;

    egui::Window::new(title)
        .id(egui::Id::unique("grp-dlg-window"))
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .max_width(400.0)
        .show(ctx, |ui| {
            ui.set_width(360.0);
            egui::Grid::new("grp-form-grid")
                .num_columns(2)
                .spacing([12.0, 10.0])
                .show(ui, |ui| {
                    ui.label("Name");
                    let te = ui.add(
                        egui::TextEdit::singleline(&mut dlg.name)
                            .desired_width(250.0)
                            .hint_text("e.g. AI / Backend, Scripts"),
                    );
                    if dlg.name.is_empty() && dlg.original_name.is_none() {
                        te.request_focus();
                    }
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

                    ui.label("Pin");
                    ui.checkbox(&mut dlg.pinned, "Pin group to top");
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
                        let name = dlg.name.trim().to_string();
                        if name.is_empty() {
                            dlg.error = Some("Group name is required.".to_string());
                        } else {
                            result = Some(GroupDialogResult::Save {
                                original_name: dlg.original_name.clone(),
                                name,
                                color: dlg.color,
                                pinned: dlg.pinned,
                            });
                        }
                    }
                    if ui.button("Cancel").pointer().clicked() {
                        result = Some(GroupDialogResult::Cancel);
                    }
                });
            });
        });

    result
}
