//! Main application shell: NightDB-style top bar, activity bar, central workspace,
//! right Process Inspector panel, status bar, shortcuts, modals, and toasts.
use std::time::{Duration, Instant};

use egui::{Align2, Color32, Frame, Key, Margin, Modifiers, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use nightports_core::config;
use nightports_core::export;
use nightports_core::filter;
use nightports_core::model::{PortEntry, PortKey, ProtoFilter, RefreshInterval};
use nightports_core::tree;

use crate::command_palette::{self, CommandAction, CommandPalette, PaletteResult};
use crate::dialogs::{self, ConfirmKillDialog, ConfirmKillResult, ServiceDialog, ServiceDialogResult};
use crate::fonts::semibold;
use crate::history_view;
use crate::inspector::{self, InspectorAction};
use crate::ports_view::{self, PortsAction};
use crate::quick_open::{self, QuickOpen, QuickPick};
use crate::services_view::{self, ServicesAction};
use crate::settings::{apply_current_theme, render_settings_modal};
use crate::theme::{Palette, Radius, Space, TextSize, ThemeMode};
use crate::theme_picker::{self, ThemePicker, ThemePickerAction};
use crate::widgets::{self, Icon, Pointer as _};
use crate::{ActiveView, NightPortsApp};

const ACTIVITY_W: f32 = 44.0;
const TOAST_TTL: Duration = Duration::from_secs(4);

fn bar(p: Palette, x: i8, y: i8) -> Frame {
    Frame::new()
        .fill(p.panel_bg)
        .inner_margin(Margin::symmetric(x, y))
        .stroke(Stroke::new(1.0, p.border))
}

impl NightPortsApp {
    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.poll_background(&ctx);
        self.handle_shortcuts(&ctx);

        let p = Palette::of(ui);

        egui::Panel::top("top-bar")
            .frame(bar(p, 10, 6))
            .show(ui, |ui| self.top_bar(ui));

        egui::Panel::bottom("status-bar")
            .frame(bar(p, 10, 3))
            .show(ui, |ui| self.status_bar(ui));

        egui::Panel::left("activity-bar")
            .resizable(false)
            .exact_size(ACTIVITY_W)
            .frame(bar(p, 4, 6))
            .show(ui, |ui| self.activity_bar(ui));

        if self.theme_browser.open {
            egui::Panel::left("themes")
                .default_size(280.0)
                .size_range(220.0..=440.0)
                .frame(bar(p, 10, 10))
                .show(ui, |ui| self.themes_sidebar_ui(ui));
        }

        if self.settings.show_inspector && !self.theme_browser.open && self.active_view == ActiveView::Ports {
            egui::Panel::right("inspector")
                .resizable(true)
                .default_size(320.0)
                .size_range(250.0..=520.0)
                .frame(bar(p, 10, 10))
                .show(ui, |ui| {
                    let sel_pid = self.selected_key.as_ref().map(|k| k.pid);
                    let sel_port = self.selected_key.as_ref().map(|k| k.local_port);
                    let mut actions = Vec::new();
                    inspector::show(
                        ui,
                        &self.snapshot,
                        sel_pid,
                        sel_port,
                        &self.proc_history,
                        &mut actions,
                    );
                    self.dispatch_inspector(actions);
                });
        }

        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg))
            .show(ui, |ui| {
                if self.theme_browser.open {
                    self.theme_detail_ui(ui);
                } else {
                    match self.active_view {
                        ActiveView::Ports => {
                            let filtered = filter::filter_and_sort(&self.snapshot.entries, &self.filter);
                            let total = self.snapshot.entries.len();
                            let mut actions = Vec::new();
                            ports_view::show(
                                ui,
                                &filtered,
                                total,
                                &mut self.filter,
                                self.selected_key.as_ref(),
                                &mut self.focus_search,
                                self.settings.compact_density,
                                &mut actions,
                            );
                            self.dispatch_ports(actions, &ctx);
                        }
                        ActiveView::Services => {
                            let mut actions = Vec::new();
                            services_view::show(
                                ui,
                                &self.services,
                                &self.service_mgr,
                                &self.snapshot,
                                &mut self.services_ui,
                                &mut actions,
                            );
                            self.dispatch_services(actions, &ctx);
                        }
                        ActiveView::History => {
                            let mut clear = false;
                            history_view::show(
                                ui,
                                &self.port_history,
                                &mut self.history_filter,
                                &mut self.history_dev_only,
                                &mut clear,
                            );
                            if clear {
                                self.port_history.clear();
                                self.toast(false, "Cleared session port history.");
                            }
                        }
                    }
                }
            });

        self.show_modals(&ctx);
        self.show_toasts(&ctx);

        // Keep window geometry saved lazily.
        if self.last_geom_save.elapsed() > Duration::from_secs(2) {
            self.capture_window_geometry(&ctx);
            self.last_geom_save = Instant::now();
        }

        // Gentle repaint cadence when services are active or scan interval is running.
        if self.service_mgr.running_count() > 0 {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        let p = Palette::of(ui);
        let ctx = ui.ctx().clone();

        ui.horizontal(|ui| {
            // Brand icon + title
            if let Some(tex) = &self.brand_icon {
                ui.image((tex.id(), vec2(22.0, 22.0)));
            }
            ui.label(
                RichText::new("NightPorts")
                    .font(semibold(TextSize::LG))
                    .color(p.text),
            );
            ui.add_space(6.0);

            // View switcher pills
            let views = [
                (ActiveView::Ports, "Ports"),
                (ActiveView::Services, "Services"),
                (ActiveView::History, "History"),
            ];
            for (v, lbl) in views {
                let active = !self.theme_browser.open && self.active_view == v;
                let text = if v == ActiveView::Services {
                    let run = self.service_mgr.running_count();
                    if run > 0 {
                        format!("{lbl} ({run})")
                    } else {
                        lbl.to_string()
                    }
                } else {
                    lbl.to_string()
                };
                if widgets::filter_chip(ui, &text, active, Some(p.accent)).clicked() {
                    self.active_view = v;
                    if self.theme_browser.open {
                        self.close_themes_browser(&ctx);
                    }
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;

                if widgets::icon_button(ui, Icon::Settings, "Settings").clicked() {
                    self.settings_modal.open = !self.settings_modal.open;
                }
                if widgets::icon_button(ui, Icon::Command, "Command Palette (Ctrl+K)").clicked() {
                    self.command_palette = Some(CommandPalette::default());
                }
                if widgets::icon_button(ui, Icon::Theme, "Select Color Theme (Ctrl+K Ctrl+T)").clicked()
                {
                    let active_id = match ctx.theme() {
                        egui::Theme::Dark => self.settings.dark_theme_id.clone(),
                        egui::Theme::Light => self.settings.light_theme_id.clone(),
                    };
                    self.theme_picker = Some(ThemePicker::open(&self.theme_browser.installed, active_id));
                }
                let mode_icon = match self.settings.theme_mode {
                    ThemeMode::Dark => Icon::Moon,
                    ThemeMode::Light => Icon::Sun,
                    ThemeMode::System => Icon::ThemeSystem,
                };
                if widgets::icon_button(
                    ui,
                    mode_icon,
                    &format!("Theme: {} (click to cycle)", self.settings.theme_mode.label()),
                )
                .clicked()
                {
                    let next = self.settings.theme_mode.next();
                    self.settings.set_theme_mode(next);
                    apply_current_theme(&ctx, &self.settings);
                }

                ui.add_space(4.0);

                // Refresh interval selector
                egui::ComboBox::from_id_salt("refresh-interval-combo")
                    .width(74.0)
                    .selected_text(self.settings.refresh_interval.label())
                    .show_ui(ui, |ui| {
                        for interval in RefreshInterval::ALL {
                            if ui
                                .selectable_label(
                                    self.settings.refresh_interval == interval,
                                    interval.label(),
                                )
                                .pointer()
                                .clicked()
                            {
                                self.set_refresh_interval(interval);
                            }
                        }
                    });

                let paused = self.settings.refresh_interval == RefreshInterval::Paused;
                if widgets::icon_button_tinted(
                    ui,
                    if paused { Icon::Play } else { Icon::Pause },
                    if paused { "Resume auto-refresh" } else { "Pause auto-refresh" },
                    if paused { Some(p.modified) } else { None },
                    paused,
                )
                .clicked()
                {
                    self.toggle_pause();
                }

                if widgets::icon_button(ui, Icon::Refresh, "Refresh ports now (F5 / Ctrl+R)").clicked() {
                    self.trigger_scan();
                }

                if widgets::icon_button_tinted(
                    ui,
                    Icon::SidebarRight,
                    "Toggle Process Inspector (Ctrl+I)",
                    None,
                    self.settings.show_inspector,
                )
                .clicked()
                {
                    self.settings.show_inspector = !self.settings.show_inspector;
                    self.settings.save();
                }
            });
        });
    }

    fn activity_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let p = Palette::of(ui);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;

            let items = [
                (ActiveView::Ports, Icon::Network, "Ports Table (Ctrl+1)"),
                (ActiveView::Services, Icon::Server, "Dev Services (Ctrl+2)"),
                (ActiveView::History, Icon::History, "Session History (Ctrl+3)"),
            ];
            for (view, icon, tip) in items {
                let active = !self.theme_browser.open && self.active_view == view;
                let (rect, resp) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
                if active {
                    ui.painter().rect_filled(rect, Radius::MD, p.selected);
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(pos2(rect.left() - 4.0, rect.top() + 6.0), vec2(2.5, 22.0)),
                        1.0,
                        p.accent,
                    );
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, Radius::MD, p.hover);
                }
                widgets::paint_icon(
                    ui.painter(),
                    rect,
                    icon,
                    if active { p.accent } else { p.text_dim },
                );
                if resp.on_hover_text(tip).pointer().clicked() {
                    self.active_view = view;
                    if self.theme_browser.open {
                        self.close_themes_browser(&ctx);
                    }
                }
            }

            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                let (s_rect, s_resp) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
                if s_resp.hovered() {
                    ui.painter().rect_filled(s_rect, Radius::MD, p.hover);
                }
                widgets::paint_icon(ui.painter(), s_rect, Icon::Settings, p.text_dim);
                if s_resp.on_hover_text("Settings").pointer().clicked() {
                    self.settings_modal.open = !self.settings_modal.open;
                }

                let t_active = self.theme_browser.open;
                let (t_rect, t_resp) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
                if t_active {
                    ui.painter().rect_filled(t_rect, Radius::MD, p.selected);
                } else if t_resp.hovered() {
                    ui.painter().rect_filled(t_rect, Radius::MD, p.hover);
                }
                widgets::paint_icon(
                    ui.painter(),
                    t_rect,
                    Icon::Theme,
                    if t_active { p.accent } else { p.text_dim },
                );
                if t_resp
                    .on_hover_text("Themes & Open VSX Marketplace")
                    .pointer()
                    .clicked()
                {
                    self.open_theme_store(&ctx);
                }
            });
        });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let p = Palette::of(ui);
        ui.horizontal(|ui| {
            let listening = self.snapshot.listening_count();
            let dev = self.snapshot.dev_count();
            let ram = self.snapshot.total_ram_for_listening_mb();

            let (dot_r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            let live_color = if self.settings.refresh_interval == RefreshInterval::Paused {
                p.modified
            } else {
                p.added
            };
            ui.painter().circle_filled(dot_r.center(), 3.8, live_color);

            ui.label(
                RichText::new(format!("{listening} listening · {dev} dev · {} total", self.snapshot.entries.len()))
                    .size(TextSize::XS)
                    .color(p.statusbar_text),
            );
            ui.label(
                RichText::new(format!("· {:.0} MB listening RAM", ram))
                    .size(TextSize::XS)
                    .color(p.statusbar_text),
            );
            if let Some(err) = &self.snapshot.error {
                ui.label(
                    RichText::new(format!("· {err}"))
                        .size(TextSize::XS)
                        .color(p.deleted),
                );
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{:.0}%", self.settings.ui_scale * 100.0))
                        .size(TextSize::XS)
                        .color(p.statusbar_text),
                );
                if let Some(ts) = self.snapshot.scanned_at {
                    ui.label(
                        RichText::new(format!(
                            "Scanned {} ({} ms) ·",
                            ts.format("%H:%M:%S"),
                            self.snapshot.scan_duration_ms
                        ))
                        .size(TextSize::XS)
                        .color(p.statusbar_text),
                    );
                }
                let run_svc = self.service_mgr.running_count();
                if run_svc > 0 {
                    ui.label(
                        RichText::new(format!("{run_svc} service{} running ·", if run_svc == 1 { "" } else { "s" }))
                            .size(TextSize::XS)
                            .color(p.added),
                    );
                }
            });
        });
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // Expire Ctrl+K chord after 1.5s.
        if let Some(until) = self.chord_k_until
            && Instant::now() > until
        {
            self.chord_k_until = None;
        }

        if self.chord_k_until.is_some()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::T) || i.consume_key(Modifiers::CTRL, Key::T))
        {
            self.chord_k_until = None;
            let active_id = match ctx.theme() {
                egui::Theme::Dark => self.settings.dark_theme_id.clone(),
                egui::Theme::Light => self.settings.light_theme_id.clone(),
            };
            self.theme_picker = Some(ThemePicker::open(&self.theme_browser.installed, active_id));
            return;
        }

        // Global zoom shortcuts
        let (zoom_in, zoom_out, zoom_reset) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::CTRL, Key::Equals) || i.consume_key(Modifiers::CTRL, Key::Plus),
                i.consume_key(Modifiers::CTRL, Key::Minus),
                i.consume_key(Modifiers::CTRL, Key::Num0),
            )
        });
        if zoom_in {
            self.settings.set_ui_scale(self.settings.ui_scale + 0.05);
            apply_current_theme(ctx, &self.settings);
        }
        if zoom_out {
            self.settings.set_ui_scale(self.settings.ui_scale - 0.05);
            apply_current_theme(ctx, &self.settings);
        }
        if zoom_reset {
            self.settings.set_ui_scale(1.0);
            apply_current_theme(ctx, &self.settings);
        }

        // Command palette / Quick open
        if ctx.input_mut(|i| {
            i.consume_key(Modifiers::CTRL, Key::K)
                || i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::P)
                || i.consume_key(Modifiers::NONE, Key::F1)
        }) {
            self.chord_k_until = Some(Instant::now() + Duration::from_millis(1500));
            if self.command_palette.is_none() {
                self.command_palette = Some(CommandPalette::default());
            } else {
                self.command_palette = None;
            }
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::P)) {
            self.quick_open = Some(QuickOpen::default());
            return;
        }

        if self.modal_open() {
            return;
        }

        let (refresh, focus_f, toggle_insp, v1, v2, v3) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::F5) || i.consume_key(Modifiers::CTRL, Key::R),
                i.consume_key(Modifiers::CTRL, Key::F),
                i.consume_key(Modifiers::CTRL, Key::I),
                i.consume_key(Modifiers::CTRL, Key::Num1),
                i.consume_key(Modifiers::CTRL, Key::Num2),
                i.consume_key(Modifiers::CTRL, Key::Num3),
            )
        });
        if refresh {
            self.trigger_scan();
        }
        if focus_f {
            self.active_view = ActiveView::Ports;
            self.focus_search = true;
        }
        if toggle_insp {
            self.settings.show_inspector = !self.settings.show_inspector;
            self.settings.save();
        }
        if v1 {
            self.active_view = ActiveView::Ports;
        }
        if v2 {
            self.active_view = ActiveView::Services;
        }
        if v3 {
            self.active_view = ActiveView::History;
        }

        // Table keyboard navigation (when search input doesn't own focus)
        if self.active_view == ActiveView::Ports && !ctx.egui_wants_keyboard_input() {
            let (up, down, enter, del_tree, del) = ctx.input_mut(|i| {
                (
                    i.consume_key(Modifiers::NONE, Key::ArrowUp),
                    i.consume_key(Modifiers::NONE, Key::ArrowDown),
                    i.consume_key(Modifiers::NONE, Key::Enter),
                    i.consume_key(Modifiers::SHIFT, Key::Delete),
                    i.consume_key(Modifiers::NONE, Key::Delete),
                )
            });
            if up || down {
                let filtered = filter::filter_and_sort(&self.snapshot.entries, &self.filter);
                if !filtered.is_empty() {
                    let curr = self
                        .selected_key
                        .as_ref()
                        .and_then(|sel| filtered.iter().position(|e| &e.key() == sel));
                    let next = match (curr, down) {
                        (Some(i), true) => (i + 1).min(filtered.len() - 1),
                        (Some(i), false) => i.saturating_sub(1),
                        (None, _) => 0,
                    };
                    self.selected_key = Some(filtered[next].key());
                }
            }
            if enter && self.selected_key.is_some() {
                self.settings.show_inspector = true;
                self.settings.save();
            }
            if (del || del_tree)
                && let Some(key) = self.selected_key.clone()
                && let Some(entry) = self.snapshot.entries.iter().find(|e| e.key() == key).cloned()
            {
                self.request_kill(entry, del_tree);
            }
        }
    }

    fn dispatch_ports(&mut self, actions: Vec<PortsAction>, ctx: &egui::Context) {
        for act in actions {
            match act {
                PortsAction::Select(key) => {
                    self.selected_key = Some(key);
                }
                PortsAction::Inspect(key) => {
                    self.selected_key = Some(key);
                    self.settings.show_inspector = true;
                    self.settings.save();
                }
                PortsAction::Kill { entry, tree } => {
                    self.request_kill(entry, tree);
                }
                PortsAction::OpenBrowser(url) => {
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                }
                PortsAction::CopyText { label, text } => {
                    ctx.copy_text(text);
                    self.toast(false, format!("Copied {label} to clipboard."));
                }
                PortsAction::OpenFolder(path) => {
                    open_in_explorer(&path);
                }
                PortsAction::OpenTerminal(path) => {
                    open_terminal_in(&path);
                }
                PortsAction::TogglePin(port) => {
                    self.toggle_pin(port);
                }
                PortsAction::AddAsService(entry) => {
                    let name = if !entry.project_hint.is_empty() {
                        entry.project_hint.clone()
                    } else {
                        format!("{} (:{})", entry.process_name, entry.local_port)
                    };
                    self.service_dialog = Some(ServiceDialog::from_port_entry(
                        &name,
                        &entry.cmdline,
                        &entry.cwd,
                        entry.local_port,
                    ));
                }
                PortsAction::ExportCsv => self.export_filtered(false),
                PortsAction::ExportJson => self.export_filtered(true),
            }
        }
    }

    fn dispatch_inspector(&mut self, actions: Vec<InspectorAction>) {
        let ctx = self.ctx.clone();
        for act in actions {
            match act {
                InspectorAction::Close => {
                    self.settings.show_inspector = false;
                    self.settings.save();
                }
                InspectorAction::SelectPort(key) => {
                    self.selected_key = Some(key);
                }
                InspectorAction::JumpToPid(pid) => {
                    if let Some(entry) = self.snapshot.entries.iter().find(|e| e.pid == pid) {
                        self.selected_key = Some(entry.key());
                    } else {
                        self.selected_key = Some(PortKey {
                            protocol: nightports_core::model::Protocol::Tcp,
                            ip_version: nightports_core::model::IpVersion::V4,
                            local_addr: String::new(),
                            local_port: 0,
                            remote_addr: String::new(),
                            remote_port: 0,
                            pid,
                        });
                    }
                }
                InspectorAction::Kill {
                    pid,
                    name,
                    port,
                    is_system,
                    is_elevated,
                    tree,
                } => {
                    self.request_kill_raw(pid, name, port, is_system, is_elevated, tree);
                }
                InspectorAction::OpenBrowser(url) => {
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                }
                InspectorAction::CopyText { label, text } => {
                    ctx.copy_text(text);
                    self.toast(false, format!("Copied {label} to clipboard."));
                }
                InspectorAction::OpenFolder(path) => open_in_explorer(&path),
                InspectorAction::OpenTerminal(path) => open_terminal_in(&path),
            }
        }
    }

    fn dispatch_services(&mut self, actions: Vec<ServicesAction>, ctx: &egui::Context) {
        for act in actions {
            match act {
                ServicesAction::AddNew => {
                    self.service_dialog = Some(ServiceDialog::new_empty());
                }
                ServicesAction::Edit(id) => {
                    if let Some(svc) = self.services.iter().find(|s| s.id == id) {
                        self.service_dialog = Some(ServiceDialog::from_config(svc));
                    }
                }
                ServicesAction::Delete(id) => {
                    self.service_mgr.remove_service(&id, &self.snapshot);
                    self.services.retain(|s| s.id != id);
                    let _ = config::save_services(&self.services);
                    self.toast(false, "Deleted dev service.");
                }
                ServicesAction::Start(id) => {
                    if let Some(svc) = self.services.iter().find(|s| s.id == id).cloned() {
                        match self.service_mgr.start(&svc) {
                            Ok(()) => self.toast(false, format!("Started '{}'.", svc.name)),
                            Err(e) => self.toast(true, e),
                        }
                    }
                }
                ServicesAction::Stop(id) => {
                    self.service_mgr.stop(&id, &self.snapshot);
                    self.toast(false, "Service stopped.");
                }
                ServicesAction::Restart(id) => {
                    if let Some(svc) = self.services.iter().find(|s| s.id == id).cloned() {
                        match self.service_mgr.restart(&svc, &self.snapshot) {
                            Ok(()) => self.toast(false, format!("Restarted '{}'.", svc.name)),
                            Err(e) => self.toast(true, e),
                        }
                    }
                }
                ServicesAction::StartAll => {
                    let errs = self.service_mgr.start_all(&self.services);
                    if errs.is_empty() {
                        self.toast(false, "Started all dev services.");
                    } else {
                        self.toast(true, errs.join(" | "));
                    }
                }
                ServicesAction::StopAll => {
                    self.service_mgr.stop_all(&self.snapshot);
                    self.toast(false, "Stopped all dev services.");
                }
                ServicesAction::ClearLogs(id) => {
                    self.service_mgr.clear_logs(&id);
                }
                ServicesAction::OpenBrowser(url) => {
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                }
                ServicesAction::JumpToPort(key) => {
                    self.active_view = ActiveView::Ports;
                    self.selected_key = Some(key);
                    self.settings.show_inspector = true;
                    self.settings.save();
                }
                ServicesAction::CopyText { label, text } => {
                    ctx.copy_text(text);
                    self.toast(false, format!("Copied {label} to clipboard."));
                }
            }
        }
    }

    fn show_modals(&mut self, ctx: &egui::Context) {
        // Command Palette
        if let Some(mut pal) = self.command_palette.take() {
            let has_sel = self.selected_key.is_some();
            match command_palette::show(ctx, &mut pal, has_sel) {
                Some(PaletteResult::Close) => {}
                Some(PaletteResult::Run(action)) => {
                    self.chord_k_until = None;
                    self.run_command(action, ctx);
                }
                None => self.command_palette = Some(pal),
            }
        }

        // Quick Open
        if let Some(mut qo) = self.quick_open.take() {
            match quick_open::show(ctx, &mut qo, &self.snapshot, &self.services) {
                Some(QuickPick::Close) => {}
                Some(QuickPick::Port(key)) => {
                    self.active_view = ActiveView::Ports;
                    self.selected_key = Some(key);
                    self.settings.show_inspector = true;
                }
                Some(QuickPick::Service(id)) => {
                    self.active_view = ActiveView::Services;
                    self.services_ui.selected_id = Some(id);
                }
                None => self.quick_open = Some(qo),
            }
        }

        // Theme Picker
        if let Some(mut picker) = self.theme_picker.take() {
            let installed = &self.theme_browser.installed;
            match theme_picker::show(ctx, &mut picker, installed) {
                Some(ThemePickerAction::Preview(idx)) => {
                    if let Some(item) = installed.get(idx) {
                        let kind = item.kind;
                        let pal = item.palette;
                        let syn = item.syntect_theme.clone();
                        self.apply_live_preview_parts(ctx, kind, pal, syn);
                    }
                    self.theme_picker = Some(picker);
                }
                Some(ThemePickerAction::Confirm(idx)) => {
                    if let Some(item) = installed.get(idx) {
                        let id = item.id.clone();
                        let kind = item.kind;
                        self.apply_theme_now(ctx, id, kind);
                    }
                }
                Some(ThemePickerAction::Cancel) => {
                    self.theme_browser.live_preview_dirty = false;
                    self.apply_theme(ctx);
                }
                Some(ThemePickerAction::OpenMarketplace) => {
                    self.theme_browser.live_preview_dirty = false;
                    self.apply_theme(ctx);
                    self.theme_browser.open = true;
                }
                None => self.theme_picker = Some(picker),
            }
        }

        // Confirm Kill dialog
        if let Some(mut dlg) = self.confirm_kill.take() {
            match dialogs::show_confirm_kill(ctx, &mut dlg) {
                Some(ConfirmKillResult::Cancel) => {}
                Some(ConfirmKillResult::Confirm { dont_ask_again }) => {
                    if dont_ask_again {
                        self.settings.confirm_kill_non_system = false;
                        self.settings.save();
                    }
                    self.execute_kill(dlg.pid, &dlg.process_name, dlg.kill_tree);
                }
                None => self.confirm_kill = Some(dlg),
            }
        }

        // Add/Edit Dev Service dialog
        if let Some(mut dlg) = self.service_dialog.take() {
            match dialogs::show_service_dialog(ctx, &mut dlg) {
                Some(ServiceDialogResult::Cancel) => {}
                Some(ServiceDialogResult::Save(cfg)) => {
                    let saved_id = cfg.id.clone();
                    if let Some(existing) = self.services.iter_mut().find(|s| s.id == cfg.id) {
                        *existing = cfg;
                    } else {
                        self.services.push(cfg);
                    }
                    match config::save_services(&self.services) {
                        Ok(()) => {
                            self.services_ui.selected_id = Some(saved_id);
                            self.active_view = ActiveView::Services;
                            self.toast(false, "Saved dev service.");
                        }
                        Err(e) => self.toast(true, e),
                    }
                }
                None => self.service_dialog = Some(dlg),
            }
        }

        // Settings modal
        let mut open_store = false;
        let mut open_picker = false;
        render_settings_modal(
            ctx,
            &mut self.settings_modal,
            &mut self.settings,
            &mut open_store,
            &mut open_picker,
        );
        if open_store {
            self.theme_browser.open = true;
        }
        if open_picker {
            let active_id = match ctx.theme() {
                egui::Theme::Dark => self.settings.dark_theme_id.clone(),
                egui::Theme::Light => self.settings.light_theme_id.clone(),
            };
            self.theme_picker = Some(ThemePicker::open(&self.theme_browser.installed, active_id));
        }
    }

    fn run_command(&mut self, action: CommandAction, ctx: &egui::Context) {
        match action {
            CommandAction::Refresh => self.trigger_scan(),
            CommandAction::TogglePause => self.toggle_pause(),
            CommandAction::ToggleDevOnly => self.filter.dev_only = !self.filter.dev_only,
            CommandAction::ToggleListeningOnly => {
                self.filter.listening_only = !self.filter.listening_only;
            }
            CommandAction::TogglePinnedOnly => self.filter.pinned_only = !self.filter.pinned_only,
            CommandAction::FilterAllProto => self.filter.protocol = ProtoFilter::All,
            CommandAction::FilterTcp => self.filter.protocol = ProtoFilter::Tcp,
            CommandAction::FilterUdp => self.filter.protocol = ProtoFilter::Udp,
            CommandAction::FocusSearch => {
                self.active_view = ActiveView::Ports;
                self.focus_search = true;
            }
            CommandAction::KillSelected | CommandAction::KillSelectedTree => {
                if let Some(key) = self.selected_key.clone()
                    && let Some(e) = self.snapshot.entries.iter().find(|x| x.key() == key).cloned()
                {
                    self.request_kill(e, action == CommandAction::KillSelectedTree);
                }
            }
            CommandAction::OpenSelectedBrowser => {
                if let Some(key) = self.selected_key.as_ref()
                    && let Some(e) = self.snapshot.entries.iter().find(|x| &x.key() == key)
                {
                    ctx.open_url(egui::OpenUrl::new_tab(e.browser_url()));
                }
            }
            CommandAction::SwitchPorts => self.active_view = ActiveView::Ports,
            CommandAction::SwitchServices => self.active_view = ActiveView::Services,
            CommandAction::SwitchHistory => self.active_view = ActiveView::History,
            CommandAction::ToggleInspector => {
                self.settings.show_inspector = !self.settings.show_inspector;
                self.settings.save();
            }
            CommandAction::QuickOpen => self.quick_open = Some(QuickOpen::default()),
            CommandAction::AddDevService => self.service_dialog = Some(ServiceDialog::new_empty()),
            CommandAction::StartAllServices => {
                let errs = self.service_mgr.start_all(&self.services);
                if errs.is_empty() {
                    self.toast(false, "Started all dev services.");
                } else {
                    self.toast(true, errs.join(" | "));
                }
            }
            CommandAction::StopAllServices => {
                self.service_mgr.stop_all(&self.snapshot);
                self.toast(false, "Stopped all dev services.");
            }
            CommandAction::ExportCsv => self.export_filtered(false),
            CommandAction::ExportJson => self.export_filtered(true),
            CommandAction::SelectColorTheme => {
                let active_id = match ctx.theme() {
                    egui::Theme::Dark => self.settings.dark_theme_id.clone(),
                    egui::Theme::Light => self.settings.light_theme_id.clone(),
                };
                self.theme_picker = Some(ThemePicker::open(&self.theme_browser.installed, active_id));
            }
            CommandAction::OpenThemeBrowser => self.open_theme_store(ctx),
            CommandAction::ToggleThemeMode => {
                let next = self.settings.theme_mode.next();
                self.settings.set_theme_mode(next);
                apply_current_theme(ctx, &self.settings);
            }
            CommandAction::ToggleCompactMode => {
                self.settings.compact_density = !self.settings.compact_density;
                self.settings.save();
                apply_current_theme(ctx, &self.settings);
            }
            CommandAction::OpenSettings => self.settings_modal.open = true,
            CommandAction::ZoomIn => {
                self.settings.set_ui_scale(self.settings.ui_scale + 0.05);
                apply_current_theme(ctx, &self.settings);
            }
            CommandAction::ZoomOut => {
                self.settings.set_ui_scale(self.settings.ui_scale - 0.05);
                apply_current_theme(ctx, &self.settings);
            }
            CommandAction::ZoomReset => {
                self.settings.set_ui_scale(1.0);
                apply_current_theme(ctx, &self.settings);
            }
        }
    }

    fn request_kill(&mut self, entry: PortEntry, kill_tree: bool) {
        self.request_kill_raw(
            entry.pid,
            entry.process_name,
            Some(entry.local_port),
            entry.is_system,
            entry.is_elevated,
            kill_tree,
        );
    }

    fn request_kill_raw(
        &mut self,
        pid: u32,
        process_name: String,
        port: Option<u16>,
        is_system: bool,
        is_elevated: bool,
        kill_tree: bool,
    ) {
        let needs_confirm = is_system || is_elevated || self.settings.confirm_kill_non_system;
        if !needs_confirm {
            self.execute_kill(pid, &process_name, kill_tree);
            return;
        }
        let descendant_count = if kill_tree {
            tree::descendants_with_depth(pid, &self.snapshot.processes).len()
        } else {
            0
        };
        self.confirm_kill = Some(ConfirmKillDialog {
            pid,
            process_name,
            port,
            kill_tree,
            descendant_count,
            is_system,
            is_elevated,
            dont_ask_again: false,
        });
    }

    fn execute_kill(&mut self, pid: u32, name: &str, kill_tree: bool) {
        if kill_tree {
            let (killed, errs) = tree::kill_process_tree(pid, &self.snapshot.processes);
            if errs.is_empty() {
                self.toast(
                    false,
                    format!("Terminated '{name}' process tree ({killed} process{}).", if killed == 1 { "" } else { "es" }),
                );
            } else {
                self.toast(true, format!("Killed {killed}, errors: {}", errs.join("; ")));
            }
        } else {
            match tree::kill_process(pid) {
                Ok(()) => self.toast(false, format!("Terminated '{name}' (PID {pid}).")),
                Err(e) => self.toast(true, e),
            }
        }
        self.trigger_scan();
    }

    fn toggle_pin(&mut self, port: u16) {
        if !self.filter.pinned_ports.remove(&port) {
            self.filter.pinned_ports.insert(port);
            self.toast(false, format!("Pinned port :{port}."));
        } else {
            self.toast(false, format!("Unpinned port :{port}."));
        }
        self.settings.pinned_ports = self.filter.pinned_ports.clone();
        self.settings.save();
    }

    fn export_filtered(&mut self, as_json: bool) {
        let filtered = filter::filter_and_sort(&self.snapshot.entries, &self.filter);
        let default_name = if as_json {
            "nightports-snapshot.json"
        } else {
            "nightports-snapshot.csv"
        };
        let ext = if as_json { "json" } else { "csv" };
        let Some(path) = rfd::FileDialog::new()
            .add_filter(ext.to_uppercase(), &[ext])
            .set_file_name(default_name)
            .save_file()
        else {
            return;
        };
        let res = if as_json {
            export::write_json(&path, &filtered)
        } else {
            export::write_csv(&path, &filtered)
        };
        match res {
            Ok(()) => self.toast(false, format!("Exported {} rows to {}.", filtered.len(), path.display())),
            Err(e) => self.toast(true, e),
        }
    }

    fn show_toasts(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|(t, _, _)| t.elapsed() < TOAST_TTL);
        if self.toasts.is_empty() {
            return;
        }
        let p = Palette::for_ctx(ctx);
        egui::Area::new(egui::Id::unique("nightports-toasts"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -34.0))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = Space::XS;
                for (_, is_err, msg) in &self.toasts {
                    let accent = if *is_err { p.deleted } else { p.added };
                    Frame::new()
                        .fill(p.raised)
                        .stroke(Stroke::new(1.0, accent.gamma_multiply(0.7)))
                        .corner_radius(Radius::MD)
                        .inner_margin(Margin::symmetric(12, 8))
                        .shadow(egui::Shadow {
                            offset: [0, 4],
                            blur: 14,
                            spread: 0,
                            color: Color32::from_black_alpha(90),
                        })
                        .show(ui, |ui| {
                            ui.label(RichText::new(msg).size(TextSize::SM).color(p.text));
                        });
                }
            });
        let _ = StrokeKind::Inside;
    }

    fn capture_window_geometry(&mut self, ctx: &egui::Context) {
        let (max, size, pos) = ctx.input(|i| {
            let vp = i.viewport();
            (
                vp.maximized.unwrap_or(false),
                vp.inner_rect.map(|r| [r.width(), r.height()]),
                vp.outer_rect.map(|r| [r.left(), r.top()]),
            )
        });
        let mut changed = false;
        if self.settings.window_maximized != max {
            self.settings.window_maximized = max;
            changed = true;
        }
        if !max {
            if let Some(s) = size
                && self.settings.window_size != Some(s)
            {
                self.settings.window_size = Some(s);
                changed = true;
            }
            if let Some(p) = pos
                && self.settings.window_pos != Some(p)
            {
                self.settings.window_pos = Some(p);
                changed = true;
            }
        }
        if changed {
            self.settings.save();
        }
    }
}

#[cfg(windows)]
fn open_in_explorer(path: &str) {
    let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
}

#[cfg(not(windows))]
fn open_in_explorer(_path: &str) {}

#[cfg(windows)]
fn open_terminal_in(dir: &str) {
    let wt = std::process::Command::new("wt.exe")
        .args(["-d", dir])
        .spawn();
    if wt.is_err() {
        let _ = std::process::Command::new("cmd.exe")
            .args(["/C", "start", "powershell.exe", "-NoExit", "-Command"])
            .arg(format!("Set-Location -LiteralPath '{}'", dir.replace('\'', "''")))
            .spawn();
    }
}

#[cfg(not(windows))]
fn open_terminal_in(_dir: &str) {}
