//! Persistent user settings (`%APPDATA%\NightPorts\settings.json`) and Settings modal.
use crate::fonts::semibold;
use crate::theme::{Palette, Radius, Space, TextSize, ThemeMode, apply_density, apply_palettes};
use crate::vscode_theme::{load_theme_by_id, themes_dir};
use crate::widgets::{self, Pointer as _};
use egui::{Align2, Color32, Frame, Id, Key, Margin, RichText, Stroke, StrokeKind, vec2};
use nightports_core::config;
use nightports_core::model::RefreshInterval;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const SETTINGS_FILE: &str = "settings.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme_mode: ThemeMode,
    pub light_theme_id: String,
    pub dark_theme_id: String,
    pub ui_scale: f32,
    pub compact_density: bool,
    pub refresh_interval: RefreshInterval,
    pub default_dev_only: bool,
    pub default_listening_only: bool,
    pub confirm_kill_non_system: bool,
    pub show_inspector: bool,
    pub global_hotkey_enabled: bool,
    pub global_hotkey: String,
    pub mini_hud_mode: bool,
    #[serde(default)]
    pub auto_mini_hud: bool,
    pub mini_hud_always_on_top: bool,
    pub pinned_ports: HashSet<u16>,
    pub window_size: Option<[f32; 2]>,
    pub window_pos: Option<[f32; 2]>,
    pub window_maximized: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        let mut pinned_ports = HashSet::new();
        for p in [3000, 5000, 5173, 5432, 6379, 8080] {
            pinned_ports.insert(p);
        }
        Self {
            theme_mode: ThemeMode::Dark,
            light_theme_id: "builtin:light".to_string(),
            dark_theme_id: "builtin:dark".to_string(),
            ui_scale: 1.0,
            compact_density: false,
            refresh_interval: RefreshInterval::Normal2s,
            default_dev_only: false,
            default_listening_only: true,
            confirm_kill_non_system: true,
            show_inspector: true,
            global_hotkey_enabled: true,
            global_hotkey: "Ctrl+Alt+P".to_string(),
            mini_hud_mode: false,
            auto_mini_hud: false,
            mini_hud_always_on_top: true,
            pinned_ports,
            window_size: None,
            window_pos: None,
            window_maximized: false,
        }
    }
}

impl AppSettings {
    pub fn load() -> Self {
        config::read_json(SETTINGS_FILE).unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = config::write_json(SETTINGS_FILE, self);
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode) {
        self.theme_mode = mode;
        self.save();
    }

    pub fn set_dark_theme_id(&mut self, id: String) {
        self.dark_theme_id = id;
        self.save();
    }

    pub fn set_light_theme_id(&mut self, id: String) {
        self.light_theme_id = id;
        self.save();
    }

    pub fn set_ui_scale(&mut self, scale: f32) {
        let clamped = (scale.clamp(0.80, 1.50) * 200.0).round() / 200.0;
        self.ui_scale = clamped;
        self.save();
    }
}

#[derive(Default)]
pub struct SettingsModal {
    pub open: bool,
    pub recording_hotkey: bool,
}

pub struct SettingsEffects {
    pub open_themes_store: bool,
    pub open_theme_picker: bool,
    pub hotkey_changed: bool,
    pub mini_hud_changed: bool,
}

impl Default for SettingsEffects {
    fn default() -> Self {
        Self {
            open_themes_store: false,
            open_theme_picker: false,
            hotkey_changed: false,
            mini_hud_changed: false,
        }
    }
}

pub fn apply_current_theme(ctx: &egui::Context, settings: &AppSettings) {
    let dir = themes_dir().unwrap_or_default();
    let light = load_theme_by_id(&dir, &settings.light_theme_id)
        .or_else(|| load_theme_by_id(&dir, "builtin:light"))
        .expect("builtin:light theme must load");
    let dark = load_theme_by_id(&dir, &settings.dark_theme_id)
        .or_else(|| load_theme_by_id(&dir, "builtin:dark"))
        .expect("builtin:dark theme must load");
    apply_density(ctx, settings.compact_density);
    apply_palettes(ctx, light.palette, dark.palette);
    ctx.set_theme(settings.theme_mode.to_preference());
    ctx.set_zoom_factor(settings.ui_scale.clamp(0.80, 1.50));
}

pub fn render_settings_modal(
    ctx: &egui::Context,
    modal: &mut SettingsModal,
    settings: &mut AppSettings,
    hotkey_error: Option<&str>,
    hotkey_active: Option<&str>,
) -> SettingsEffects {
    let mut effects = SettingsEffects::default();
    if !modal.open {
        modal.recording_hotkey = false;
        return effects;
    }

    if modal.recording_hotkey {
        let mut captured: Option<String> = None;
        let mut cancel = false;
        ctx.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, Key::Escape) {
                cancel = true;
                return;
            }
            for ev in &i.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } = ev
                {
                    if let Some(key_lbl) = crate::hotkey::egui_key_to_label(*key) {
                        let mut parts: Vec<&str> = Vec::new();
                        if modifiers.ctrl || modifiers.command {
                            parts.push("Ctrl");
                        }
                        if modifiers.alt {
                            parts.push("Alt");
                        }
                        if modifiers.shift {
                            parts.push("Shift");
                        }
                        parts.push(key_lbl);
                        captured = Some(parts.join("+"));
                        break;
                    }
                }
            }
        });
        if cancel {
            modal.recording_hotkey = false;
        } else if let Some(combo) = captured {
            settings.global_hotkey = combo;
            settings.global_hotkey_enabled = true;
            settings.save();
            effects.hotkey_changed = true;
            modal.recording_hotkey = false;
        }
    } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        modal.open = false;
        return effects;
    }

    let p = Palette::for_ctx(ctx);
    let rect = ctx.content_rect();
    egui::Area::new(Id::unique("settings-backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let r = ui.allocate_response(rect.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_black_alpha(120));
            if r.clicked() {
                modal.open = false;
            }
        });

    let mut open = modal.open;
    egui::Window::new("Settings")
        .id(Id::unique("settings-window"))
        .order(egui::Order::Foreground)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .fixed_size(vec2(520.0, 460.0))
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                section_card(ui, &p, "APPEARANCE", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Theme Mode");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let items: Vec<(ThemeMode, &str)> = ThemeMode::ALL
                                .iter()
                                .map(|&m| (m, m.label()))
                                .collect();
                            if let Some(m) = widgets::segmented(ui, settings.theme_mode, &items) {
                                settings.set_theme_mode(m);
                                apply_current_theme(ctx, settings);
                            }
                        });
                    });
                    ui.add_space(Space::XS);
                    ui.horizontal(|ui| {
                        ui.label("Color Themes");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Open VSX Store…").pointer().clicked() {
                                effects.open_themes_store = true;
                                modal.open = false;
                            }
                            if ui.button("Select Theme…").pointer().clicked() {
                                effects.open_theme_picker = true;
                                modal.open = false;
                            }
                        });
                    });
                    ui.add_space(Space::XS);
                    ui.horizontal(|ui| {
                        ui.label("Compact Density");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.checkbox(&mut settings.compact_density, "").changed() {
                                settings.save();
                                apply_current_theme(ctx, settings);
                            }
                        });
                    });
                    ui.add_space(Space::XS);
                    ui.horizontal(|ui| {
                        ui.label(format!("UI Zoom ({:.0}%)", settings.ui_scale * 100.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Reset").pointer().clicked() {
                                settings.set_ui_scale(1.0);
                                apply_current_theme(ctx, settings);
                            }
                            if ui.button("+").pointer().clicked() {
                                settings.set_ui_scale(settings.ui_scale + 0.05);
                                apply_current_theme(ctx, settings);
                            }
                            if ui.button("−").pointer().clicked() {
                                settings.set_ui_scale(settings.ui_scale - 0.05);
                                apply_current_theme(ctx, settings);
                            }
                        });
                    });
                });

                ui.add_space(Space::MD);
                section_card(ui, &p, "SCANNER & FILTERS", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Auto-Refresh Interval");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let items: Vec<(RefreshInterval, &str)> = RefreshInterval::ALL
                                .iter()
                                .map(|&i| (i, i.label()))
                                .collect();
                            if let Some(interval) =
                                widgets::segmented(ui, settings.refresh_interval, &items)
                            {
                                settings.refresh_interval = interval;
                                settings.save();
                            }
                        });
                    });
                    ui.add_space(Space::XS);
                    ui.horizontal(|ui| {
                        ui.label("Start with Dev Only filter enabled");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.checkbox(&mut settings.default_dev_only, "").changed() {
                                settings.save();
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.label("Start with Listening Only filter enabled");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .checkbox(&mut settings.default_listening_only, "")
                                .changed()
                            {
                                settings.save();
                            }
                        });
                    });
                });

                ui.add_space(Space::MD);
                section_card(ui, &p, "GLOBAL HOTKEY", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Enable global shortcut to show window");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .checkbox(&mut settings.global_hotkey_enabled, "")
                                .changed()
                            {
                                settings.save();
                                effects.hotkey_changed = true;
                            }
                        });
                    });
                    ui.add_space(Space::XS);
                    ui.horizontal(|ui| {
                        ui.label("Shortcut");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let rec_label = if modal.recording_hotkey {
                                "Press keys… (Esc cancel)"
                            } else {
                                "Record"
                            };
                            if ui.button(rec_label).pointer().clicked() {
                                modal.recording_hotkey = !modal.recording_hotkey;
                            }
                            let te = ui.add(
                                egui::TextEdit::singleline(&mut settings.global_hotkey)
                                    .desired_width(140.0)
                                    .hint_text("Ctrl+Alt+P"),
                            );
                            if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                settings.save();
                                effects.hotkey_changed = true;
                            }
                        });
                    });
                    ui.add_space(Space::XS);
                    ui.horizontal(|ui| {
                        if let Some(err) = hotkey_error {
                            ui.label(
                                RichText::new(err)
                                    .size(TextSize::XS)
                                    .color(p.deleted),
                            );
                        } else if let Some(active) = hotkey_active {
                            ui.label(
                                RichText::new(format!("Active: {active}"))
                                    .size(TextSize::XS)
                                    .color(p.added),
                            );
                        } else {
                            ui.label(
                                RichText::new("Disabled")
                                    .size(TextSize::XS)
                                    .color(p.text_dim),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Apply").pointer().clicked() {
                                settings.save();
                                effects.hotkey_changed = true;
                            }
                        });
                    });
                });

                ui.add_space(Space::MD);
                section_card(ui, &p, "MINI-HUD", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Compact Floating Mini-HUD mode");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.checkbox(&mut settings.mini_hud_mode, "").changed() {
                                settings.save();
                                effects.mini_hud_changed = true;
                                if settings.mini_hud_mode {
                                    modal.open = false;
                                }
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.label("Auto Mini-HUD when minimized or in background");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.checkbox(&mut settings.auto_mini_hud, "").changed() {
                                settings.save();
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.label("Always on top in Mini-HUD mode");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .checkbox(&mut settings.mini_hud_always_on_top, "")
                                .changed()
                            {
                                settings.save();
                                effects.mini_hud_changed = true;
                            }
                        });
                    });
                    ui.label(
                        RichText::new("Shrinks NightPorts into a tiny draggable status icon. Hover or click to expand and start/stop services; click \"Full\" or right-click to return.")
                            .size(TextSize::XS)
                            .color(p.text_dim),
                    );
                });

                ui.add_space(Space::MD);
                section_card(ui, &p, "SAFETY", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Confirm before killing non-system processes");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .checkbox(&mut settings.confirm_kill_non_system, "")
                                .changed()
                            {
                                settings.save();
                            }
                        });
                    });
                    ui.label(
                        RichText::new("System and elevated processes always require confirmation.")
                            .size(TextSize::XS)
                            .color(p.text_dim),
                    );
                });

                ui.add_space(Space::MD);
                section_card(ui, &p, "SHORTCUTS", |ui| {
                    for (keys, desc) in [
                        ("Ctrl+1 / 2 / 3 / 4", "Services / Ports / History / RAM"),
                        ("Ctrl+K / Ctrl+Shift+P", "Command Palette"),
                        ("Ctrl+P", "Quick Jump to Port / Process / Service"),
                        ("Ctrl+K Ctrl+T", "Select Color Theme"),
                        ("F5 / Ctrl+R", "Refresh Ports Now"),
                        ("Ctrl+F", "Focus Search Bar"),
                        ("Ctrl+I / Enter", "Inspect Selected Process"),
                        ("Delete", "Kill Selected Process"),
                        ("Ctrl+= / Ctrl+- / Ctrl+0", "Zoom In / Out / Reset"),
                    ] {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(keys)
                                    .font(egui::FontId::monospace(TextSize::XS))
                                    .color(p.accent),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(
                                    RichText::new(desc)
                                        .size(TextSize::XS)
                                        .color(p.text_dim),
                                );
                            });
                        });
                    }
                });

                ui.add_space(Space::MD);
                if let Some(dir) = config::config_dir() {
                    ui.label(
                        RichText::new(format!("Config folder: {}", dir.display()))
                            .size(TextSize::XS)
                            .color(p.text_dim),
                    );
                }
            });
        });

    if !open {
        modal.open = false;
        modal.recording_hotkey = false;
    }
    effects
}

fn section_card(ui: &mut egui::Ui, p: &Palette, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    ui.label(
        RichText::new(title)
            .font(semibold(TextSize::XS))
            .color(p.text_dim),
    );
    ui.add_space(2.0);
    Frame::new()
        .fill(p.panel_bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(Radius::MD)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            let _ = StrokeKind::Inside;
            ui.set_width(ui.available_width());
            body(ui);
        });
}
