//! Main application shell: NightDB-style top bar, activity bar, central workspace,
//! right Process Inspector panel, status bar, shortcuts, modals, and toasts.
use std::collections::HashSet;
use std::time::{Duration, Instant};

use egui::{Align2, Color32, Frame, Key, Margin, Modifiers, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use nightrun_core::config;
use nightrun_core::export;
use nightrun_core::filter;
use nightrun_core::model::{DevServiceConfig, 
    PortEntry, PortKey, ProtoFilter, RefreshInterval, ServiceGroupMeta, new_id,
};
use nightrun_core::tree;

use crate::button_bar::BarAction;
use crate::command_palette::{self, CommandAction, CommandPalette, PaletteResult};
use crate::dialogs::{
    self, ConfirmKillDialog, ConfirmKillResult, GroupDialog, GroupDialogResult, ServiceDialog,
    ServiceDialogResult,
};
use crate::import_dialog::{self, ImportDialog, ImportDialogResult};
use crate::inspector::{self, InspectorAction};
use crate::mini_hud::{self, MiniHudAction};
use crate::ports_view::{self, PortsAction};
use crate::process_explorer::{self, ProcessExplorerAction, ProcessExplorerDialog};
use crate::quick_open::{self, QuickOpen, QuickPick};
use crate::ram_view::{self, RamAction};
use crate::services_view::{self, ServicesAction};
use crate::settings::{apply_current_theme, render_settings_modal};
use crate::theme::{Palette, Radius, Space, TextSize, ThemeMode};
use crate::theme_picker::{self, ThemePicker, ThemePickerAction};
use crate::widgets::{self, Icon, Pointer as _};
use crate::{ActiveView, NightRunApp};

const ACTIVITY_W: f32 = 44.0;
const TOAST_TTL: Duration = Duration::from_secs(4);

fn bar(p: Palette, x: i8, y: i8) -> Frame {
    Frame::new()
        .fill(p.panel_bg)
        .inner_margin(Margin::symmetric(x, y))
        .stroke(Stroke::new(1.0, p.border))
}

impl NightRunApp {
    fn is_ports_visible(&self) -> bool {
        self.active_view == ActiveView::Ports
            || (self.active_view == ActiveView::Services
                && self.services_ui.ports_tab_open
                && self.services_ui.ports_tab_active)
    }

    fn is_ram_visible(&self) -> bool {
        self.active_view == ActiveView::Ram
            || (self.active_view == ActiveView::Services
                && self.services_ui.ram_tab_open
                && self.services_ui.ram_tab_active
                && !self.services_ui.ports_tab_active)
    }

    fn open_ports_tab(&mut self) {
        self.active_view = ActiveView::Services;
        self.services_ui.ports_tab_open = true;
        self.services_ui.ports_tab_active = true;
        self.services_ui.ram_tab_active = false;
    }

    fn open_ram_tab(&mut self) {
        self.active_view = ActiveView::Services;
        self.services_ui.ram_tab_open = true;
        self.services_ui.ram_tab_active = true;
        self.services_ui.ports_tab_active = false;
    }

    fn dispatch_ram(&mut self, actions: Vec<RamAction>) {
        for act in actions {
            match act {
                RamAction::OpenProcessExplorer { label, pids } => {
                    self.process_explorer = Some(match label {
                        Some(lbl) => ProcessExplorerDialog::open_scoped(
                            &self.settings.process_explorer,
                            lbl,
                            pids,
                        ),
                        None => ProcessExplorerDialog::open_all(&self.settings.process_explorer),
                    });
                }
                RamAction::KillPid(pid) => {
                    self.kill_pid_from_explorer(pid, false);
                }
            }
        }
    }

    fn kill_pid_from_explorer(&mut self, pid: u32, kill_tree: bool) {
        if let Some(entry) = self
            .snapshot
            .entries
            .iter()
            .find(|e| e.pid == pid)
            .cloned()
        {
            self.request_kill(entry, kill_tree);
        } else if let Some(info) = self.snapshot.processes.get(&pid).cloned() {
            self.request_kill_raw(
                pid,
                info.name,
                None,
                info.is_system,
                info.is_elevated,
                kill_tree,
            );
        }
    }

    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.poll_background(&ctx);
        if !self.mini_hud_applied {
            self.apply_mini_hud_viewport(&ctx);
        }

        let ports_active = !self.theme_browser.open
            && (self.settings.mini_hud_mode
                || self.auto_hud.is_visible()
                || self.is_ports_visible());
        self.set_ports_timer_active(ports_active);

        if self.settings.mini_hud_mode {
            if self.mini_hud_sync_frames > 0 {
                self.mini_hud_sync_frames -= 1;
                if let Some(sz) = self.mini_hud_state.last_applied_size {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        sz[0], sz[1],
                    )));
                }
                ctx.request_repaint();
            }
            let mut hud_actions = Vec::new();
            let running_now = if let Ok(mgr) = self.service_mgr.lock() {
                mini_hud::show(
                    ui,
                    &mut self.mini_hud_state,
                    &self.snapshot,
                    &self.services,
                    &*mgr,
                    &self.filter.pinned_ports,
                    &self.services_ui.view.group_meta,
                    &self.settings.hud_hidden_services,
                    &mut hud_actions,
                );
                mgr.running_count()
            } else {
                0
            };
            self.handle_mini_hud_actions(&ctx, hud_actions, false);
            if running_now > 0 {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
            return;
        }

        self.update_auto_hud(&ctx);

        self.handle_wheel_zoom(&ctx);
        self.handle_shortcuts(&ctx);
        self.handle_os_file_drops(&ctx);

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

        if self.settings.show_inspector && !self.theme_browser.open && self.is_ports_visible() {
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
                                self.settings.show_inspector,
                                self.settings.refresh_interval,
                                &mut actions,
                            );
                            self.dispatch_ports(actions, &ctx);
                        }
                        ActiveView::Services => {
                            let mut actions = Vec::new();
                            let mut ports_actions = Vec::new();
                            let mut ram_actions = Vec::new();
                            let filtered =
                                filter::filter_and_sort(&self.snapshot.entries, &self.filter);
                            let total = self.snapshot.entries.len();
                            let filter = &mut self.filter;
                            let selected_key = self.selected_key.as_ref();
                            let focus_search = &mut self.focus_search;
                            let compact = self.settings.compact_density;
                            let show_inspector = self.settings.show_inspector;
                            let refresh_interval = self.settings.refresh_interval;
                            let ram_ui = &mut self.ram_ui;
                            let snapshot = &self.snapshot;
                            let services = &self.services;
                            let mgr = self.service_mgr.lock().unwrap();
                            services_view::show(
                                ui,
                                services,
                                &mgr,
                                snapshot,
                                &mut self.services_ui,
                                &mut actions,
                                |ui| {
                                    ports_view::show(
                                        ui,
                                        &filtered,
                                        total,
                                        filter,
                                        selected_key,
                                        focus_search,
                                        compact,
                                        show_inspector,
                                        refresh_interval,
                                        &mut ports_actions,
                                    );
                                },
                                |ui| {
                                    ram_view::show(
                                        ui,
                                        snapshot,
                                        services,
                                        ram_ui,
                                        &mut ram_actions,
                                    );
                                },
                            );
                            drop(mgr);
                            self.dispatch_services(actions, &ctx);
                            self.dispatch_ports(ports_actions, &ctx);
                            self.dispatch_ram(ram_actions);
                        }
                        ActiveView::Ram => {
                            let mut ram_actions = Vec::new();
                            ram_view::show(
                                ui,
                                &self.snapshot,
                                &self.services,
                                &mut self.ram_ui,
                                &mut ram_actions,
                            );
                            self.dispatch_ram(ram_actions);
                        }
                    }
                }
            });

        self.show_modals(&ctx);
        self.update_quick_scan(&ctx);
        self.show_toasts(&ctx);

        // Keep window geometry saved lazily.
        if self.last_geom_save.elapsed() > Duration::from_secs(2) {
            self.capture_window_geometry(&ctx);
            self.last_geom_save = Instant::now();
        }

        // Gentle repaint cadence when services are active or scan interval is running.
        if self.service_mgr.lock().is_ok_and(|m| m.running_count() > 0) {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();

        ui.horizontal(|ui| {
            // Brand icon
            if let Some(tex) = &self.brand_icon {
                ui.image((tex.id(), vec2(22.0, 22.0)));
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;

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

                let auto_hud_on = self.settings.auto_mini_hud;
                let hud_tip = if auto_hud_on {
                    "Auto Mini-HUD: ON (shows HUD when minimized or in background). Click to turn off; right-click to open Mini-HUD now."
                } else {
                    "Auto Mini-HUD: OFF (click to enable when minimized or in background; right-click to open Mini-HUD now)"
                };
                let hud_resp = widgets::icon_button_tinted(
                    ui,
                    Icon::MiniHud,
                    hud_tip,
                    None,
                    auto_hud_on,
                );
                if hud_resp.clicked() {
                    self.settings.auto_mini_hud = !self.settings.auto_mini_hud;
                    self.settings.save();
                    self.auto_hud.set_enabled(self.settings.auto_mini_hud);
                } else if hud_resp.secondary_clicked() {
                    self.auto_hud.set_enabled(false);
                    self.settings.mini_hud_mode = true;
                    self.settings.save();
                    self.apply_mini_hud_viewport(&ctx);
                }

                if widgets::icon_button(
                    ui,
                    Icon::Layers,
                    "Open Process Explorer (All Processes Tree)",
                )
                .clicked()
                {
                    self.process_explorer =
                        Some(ProcessExplorerDialog::open_all(&self.settings.process_explorer));
                }

                // The button bar takes what is left between the title and the icons.
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add_space(10.0);
                    self.button_bar_ui(ui, &ctx);
                });
            });
        });
    }

    fn button_bar_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let incoming = self.services_ui.dragged_services(&self.services);
        let mut actions = Vec::new();
        let saved = match self.service_mgr.lock() {
            Ok(mgr) => {
                self.button_bar
                    .show(ui, &self.services, &mgr, &incoming, &mut actions)
            }
            Err(_) => return,
        };
        if let Err(e) = saved {
            self.toast(true, format!("Failed to save the button bar: {e}"));
        }
        for action in actions {
            match action {
                BarAction::Service(act) => {
                    if matches!(
                        act,
                        ServicesAction::Start(_)
                            | ServicesAction::StartRun(_)
                            | ServicesAction::Restart(_)
                    ) {
                        self.active_view = ActiveView::Services;
                    }
                    self.dispatch_services(vec![act], ctx);
                }
                BarAction::Reveal(id) => {
                    self.show_services_view(ctx);
                    self.services_ui.reveal_service(&id);
                    let _ = config::save_services_view(&self.services_ui.view);
                }
                BarAction::Focus(id) => {
                    self.show_services_view(ctx);
                    let run = self
                        .service_mgr
                        .lock()
                        .ok()
                        .and_then(|m| m.latest_run_for_service(&id).map(|r| r.run_id));
                    self.services_ui.selected_id = Some(id);
                    self.services_ui.active_run_id = run;
                }
            }
        }
    }

    fn show_services_view(&mut self, ctx: &egui::Context) {
        if self.theme_browser.open {
            self.close_themes_browser(ctx);
        }
        self.active_view = ActiveView::Services;
        self.services_ui.ports_tab_active = false;
        self.services_ui.ram_tab_active = false;
    }

    fn activity_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let p = Palette::of(ui);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;

            let items = [
                (
                    ActiveView::Services,
                    Icon::Server,
                    "Dev Services (Ctrl+1) · click to toggle sidebar",
                ),
                (ActiveView::Ports, Icon::Network, "Ports Table in Tab (Ctrl+2)"),
                (ActiveView::Ram, Icon::Cpu, "RAM Usage in Tab (Ctrl+4)"),
            ];
            for (view, icon, tip) in items {
                let active = if self.theme_browser.open {
                    false
                } else {
                    match view {
                        ActiveView::Ports => self.is_ports_visible(),
                        ActiveView::Services => {
                            self.active_view == ActiveView::Services
                                && !self.is_ports_visible()
                                && !self.is_ram_visible()
                        }
                        ActiveView::Ram => self.is_ram_visible(),
                    }
                };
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
                    match view {
                        ActiveView::Services => {
                            if !self.theme_browser.open && self.active_view == ActiveView::Services
                            {
                                self.services_ui.sidebar_collapsed =
                                    !self.services_ui.sidebar_collapsed;
                            } else {
                                self.active_view = ActiveView::Services;
                            }
                        }
                        ActiveView::Ports => {
                            self.open_ports_tab();
                        }
                        ActiveView::Ram => {
                            self.open_ram_tab();
                        }
                    }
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
            let live_color = if self.settings.refresh_interval == RefreshInterval::Paused
                || !self.ports_timer_active
            {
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
                let run_svc = self.service_mgr.lock().map(|m| m.running_count()).unwrap_or(0);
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

    /// UI Zoom with Ctrl + MouseWheel (0.5% per step).
    fn handle_wheel_zoom(&mut self, ctx: &egui::Context) {
        let wheel_steps: f32 = ctx.input_mut(|i| {
            let mut steps = 0.0f32;
            i.events.retain(|ev| {
                if let egui::Event::MouseWheel {
                    delta, modifiers, ..
                } = ev
                    && modifiers.command
                    && delta.y != 0.0
                {
                    steps += delta.y.signum();
                    return false;
                }
                true
            });
            if steps != 0.0 {
                i.smooth_scroll_delta = egui::Vec2::ZERO;
            }
            steps
        });
        if wheel_steps != 0.0 {
            let next = (self.settings.ui_scale + wheel_steps * 0.005).clamp(0.80, 1.50);
            self.settings.set_ui_scale(next);
            ctx.set_zoom_factor(self.settings.ui_scale);
        }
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

        // Ctrl+` toggles integrated terminal in Services view.
        if self.active_view == ActiveView::Services
            && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Backtick))
        {
            if let Some(run_id) = self.services_ui.active_run_id
                && let Some((sid, dir)) = self
                    .service_mgr
                    .lock()
                    .ok()
                    .and_then(|m| m.run(run_id).map(|r| (r.service_id.clone(), r.working_dir.clone())))
            {
                self.services_ui.terminal.toggle(ctx, &sid, &dir);
            } else if let Some(sid) = self.services_ui.selected_id.clone()
                && let Some(svc) = self.services.iter().find(|s| s.id == sid)
            {
                let dir = svc.working_dir.clone();
                self.services_ui.terminal.toggle(ctx, &sid, &dir);
            }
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
            ctx.set_zoom_factor(self.settings.ui_scale);
        }
        if zoom_out {
            self.settings.set_ui_scale(self.settings.ui_scale - 0.05);
            ctx.set_zoom_factor(self.settings.ui_scale);
        }
        if zoom_reset {
            self.settings.set_ui_scale(1.0);
            ctx.set_zoom_factor(self.settings.ui_scale);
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
            if self.quick_open.is_some() {
                self.quick_open = None;
            } else {
                self.open_launcher(ctx);
            }
            return;
        }

        if self.modal_open() {
            return;
        }

        // Ctrl+W on the Ports / RAM Usage tab closes it (run tabs are handled by the tab bar).
        // Consumed here even while the filter field has focus, so it never reaches a hidden run.
        if self.active_view == ActiveView::Services
            && !self.theme_browser.open
            && (self.is_ports_visible() || self.is_ram_visible())
            && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::W))
        {
            if self.is_ports_visible() {
                self.services_ui.ports_tab_open = false;
                self.services_ui.ports_tab_active = false;
            } else {
                self.services_ui.ram_tab_open = false;
                self.services_ui.ram_tab_active = false;
            }
        }

        if self.active_view == ActiveView::Services
            && !self.theme_browser.open
            && !self.is_ports_visible()
            && !self.is_ram_visible()
        {
            let runs: Vec<u64> = self
                .service_mgr
                .lock()
                .map(|m| m.runs.iter().map(|r| r.run_id).collect())
                .unwrap_or_default();
            if self.services_ui.handle_type_to_search(ctx, &runs) {
                let _ = config::save_services_view(&self.services_ui.view);
            }
        }

        let (refresh, focus_f, toggle_insp, v1, v2, v4) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::F5) || i.consume_key(Modifiers::CTRL, Key::R),
                i.consume_key(Modifiers::CTRL, Key::F),
                i.consume_key(Modifiers::CTRL, Key::I),
                i.consume_key(Modifiers::CTRL, Key::Num1),
                i.consume_key(Modifiers::CTRL, Key::Num2),
                i.consume_key(Modifiers::CTRL, Key::Num4),
            )
        });
        if refresh {
            self.trigger_scan();
        }
        if focus_f {
            self.open_ports_tab();
            self.focus_search = true;
        }
        if toggle_insp {
            self.settings.show_inspector = !self.settings.show_inspector;
            self.settings.save();
        }
        if v1 {
            self.active_view = ActiveView::Services;
            self.services_ui.ports_tab_active = false;
            self.services_ui.ram_tab_active = false;
        }
        if v2 {
            self.open_ports_tab();
        }
        if v4 {
            self.open_ram_tab();
        }

        // Table keyboard navigation (when search input doesn't own focus)
        if self.is_ports_visible() && !ctx.egui_wants_keyboard_input() {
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

        // Ctrl+A / Delete in the Services sidebar (groups and services together).
        if self.active_view == ActiveView::Services
            && !self.services_ui.ports_tab_active
            && !self.services_ui.ram_tab_active
            && !ctx.egui_wants_keyboard_input()
        {
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::A)) {
                self.services_ui.select_all(&self.services);
            }
            if (self.services_ui.has_multi_selection() || self.services_ui.selected_id.is_some())
                && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete))
            {
                let mut actions = Vec::new();
                if !self.services_ui.has_multi_selection() {
                    let id = self.services_ui.selected_id.clone().unwrap_or_default();
                    actions.push(ServicesAction::Delete(id));
                } else {
                    let mut ids: Vec<String> =
                        self.services_ui.selected_services.iter().cloned().collect();
                    ids.sort();
                    let mut names: Vec<String> =
                        self.services_ui.selected_groups.iter().cloned().collect();
                    names.sort();
                    if !ids.is_empty() {
                        actions.push(ServicesAction::DeleteServices(ids));
                    }
                    if !names.is_empty() {
                        actions.push(ServicesAction::DeleteGroups(names));
                    }
                }
                let mut parts = Vec::new();
                for act in &actions {
                    match act {
                        ServicesAction::Delete(_) => parts.push("1 service".to_string()),
                        ServicesAction::DeleteServices(v) => parts.push(format!("{} services", v.len())),
                        ServicesAction::DeleteGroups(v) => parts.push(format!("{} groups", v.len())),
                        _ => {}
                    }
                }
                self.confirm_delete = Some((parts.join(" and "), actions));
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
                PortsAction::ToggleInspector => {
                    self.settings.show_inspector = !self.settings.show_inspector;
                    self.settings.save();
                }
                PortsAction::RefreshNow => self.trigger_scan(),
                PortsAction::TogglePause => self.toggle_pause(),
                PortsAction::SetRefreshInterval(interval) => self.set_refresh_interval(interval),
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
                            protocol: nightrun_core::model::Protocol::Tcp,
                            ip_version: nightrun_core::model::IpVersion::V4,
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
                ServicesAction::AddNewInGroup(group) => {
                    self.service_dialog = Some(ServiceDialog::new_in_group(&group));
                }
                ServicesAction::QuickScan { deep } => {
                    self.start_quick_scan(ctx, deep);
                }
                ServicesAction::ImportFolder => {
                    self.open_import_folder_picker(ctx);
                }
                ServicesAction::RescanGroup { group, ids } => {
                    self.open_group_rescan(ctx, group, &ids);
                }
                ServicesAction::Edit(id) => {
                    if let Some(svc) = self.service_config(&id) {
                        self.service_dialog = Some(ServiceDialog::from_config(&svc));
                    }
                }
                ServicesAction::Duplicate(id) => {
                    if let Some(orig) = self.services.iter().find(|s| s.id == id).cloned() {
                        let mut copy = orig;
                        copy.id = new_id("svc");
                        copy.name = format!("{} (copy)", copy.name);
                        let new_id_val = copy.id.clone();
                        self.services.push(copy);
                        self.services_ui.selected_id = Some(new_id_val);
                        if let Err(e) = config::save_services(&self.services) {
                            self.toast(true, format!("Failed to save: {e}"));
                        } else {
                            self.toast(false, "Duplicated service.");
                        }
                    }
                }
                ServicesAction::AddToButtonBar(ids) => {
                    if let Err(e) = self.button_bar.add(&ids) {
                        self.toast(true, format!("Failed to save the button bar: {e}"));
                    }
                }
                ServicesAction::TogglePin(id) => {
                    if let Some(svc) = self.services.iter_mut().find(|s| s.id == id) {
                        svc.pinned = !svc.pinned;
                        let _ = config::save_services(&self.services);
                    }
                }
                ServicesAction::MoveToGroup { id, group } => {
                    let target = if group.trim() == "Ungrouped" {
                        "Ungrouped".to_string()
                    } else {
                        nightrun_core::model::normalize_group_path(&group)
                    };
                    if let Some(svc) = self.services.iter_mut().find(|s| s.id == id) {
                        svc.group = if target == "Ungrouped" {
                            String::new()
                        } else {
                            target.clone()
                        };
                        if !self.services_ui.view.group_order.contains(&target) && target != "Ungrouped" {
                            self.services_ui.view.group_order.push(target.clone());
                            let _ = config::save_services_view(&self.services_ui.view);
                        }
                        if let Err(e) = config::save_services(&self.services) {
                            self.toast(true, format!("Failed to save: {e}"));
                        }
                    }
                }
                ServicesAction::MoveRelative {
                    id,
                    target_id,
                    after,
                    target_group,
                } => {
                    if let Some(from_idx) = self.services.iter().position(|s| s.id == id) {
                        let mut item = self.services.remove(from_idx);
                        if let Some(g) = target_group {
                            item.group = if g == "Ungrouped" { String::new() } else { g };
                        }
                        let to_idx = self
                            .services
                            .iter()
                            .position(|s| s.id == target_id)
                            .map(|i| if after { i + 1 } else { i })
                            .unwrap_or(self.services.len());
                        self.services.insert(to_idx.min(self.services.len()), item);
                        let _ = config::save_services(&self.services);
                    }
                }
                ServicesAction::Delete(id) => {
                    self.service_mgr.lock().unwrap().remove_service(&id, &self.snapshot);
                    self.ignore_scripts(|s| s.id == id);
                    self.services.retain(|s| s.id != id);
                    if self.services_ui.selected_id.as_deref() == Some(id.as_str()) {
                        self.services_ui.selected_id = self.services.first().map(|s| s.id.clone());
                    }
                    match config::save_services(&self.services) {
                        Ok(()) => self.toast(false, "Deleted dev service."),
                        Err(e) => self.toast(true, format!("Deleted in memory, failed to save: {e}")),
                    }
                }
                ServicesAction::Start(id) => {
                    if let Some(svc) = self.service_config(&id) {
                        let res = self.service_mgr.lock().unwrap().start_or_reuse_run(&svc, &self.snapshot);
                        match res {
                            Ok(run_id) => {
                                self.services_ui.active_run_id = Some(run_id);
                                self.services_ui.selected_id = Some(svc.id);
                                self.services_ui.ports_tab_active = false;
                                self.services_ui.ram_tab_active = false;
                                self.toast(false, format!("Started '{}'.", svc.name));
                            }
                            Err(e) => self.toast(true, e),
                        }
                    }
                }
                ServicesAction::StartRun(id) => {
                    if let Some(svc) = self.service_config(&id) {
                        let res = self.service_mgr.lock().unwrap().start_new_run(&svc);
                        match res {
                            Ok(run_id) => {
                                self.services_ui.active_run_id = Some(run_id);
                                self.services_ui.selected_id = Some(svc.id);
                                self.services_ui.ports_tab_active = false;
                                self.services_ui.ram_tab_active = false;
                                self.toast(false, format!("Started '{}' in new tab.", svc.name));
                            }
                            Err(e) => self.toast(true, e),
                        }
                    }
                }
                ServicesAction::Stop(id) => {
                    self.service_mgr.lock().unwrap().stop(&id, &self.snapshot);
                    self.toast(false, "Service stopped.");
                }
                ServicesAction::Restart(id) => {
                    if let Some(svc) = self.service_config(&id) {
                        let res = self.service_mgr.lock().unwrap().restart_latest_run(&svc, &self.snapshot);
                        match res {
                            Ok(run_id) => {
                                self.services_ui.active_run_id = Some(run_id);
                                self.services_ui.ports_tab_active = false;
                                self.services_ui.ram_tab_active = false;
                                self.toast(false, format!("Restarted '{}'.", svc.name));
                            }
                            Err(e) => self.toast(true, e),
                        }
                    }
                }
                ServicesAction::StopRun(run_id) => {
                    self.service_mgr.lock().unwrap().stop_run(run_id, &self.snapshot);
                    self.toast(false, "Stopped tab.");
                }
                ServicesAction::RestartRun(run_id) => {
                    let svc_id = self
                        .service_mgr
                        .lock()
                        .unwrap()
                        .run(run_id)
                        .map(|r| r.service_id.clone());
                    if let Some(svc_id) = svc_id
                        && let Some(svc) = self.service_config(&svc_id)
                    {
                        let res = self.service_mgr.lock().unwrap().restart_run(run_id, &svc, &self.snapshot);
                        match res {
                            Ok(()) => {
                                self.services_ui.active_run_id = Some(run_id);
                                self.services_ui.ports_tab_active = false;
                                self.services_ui.ram_tab_active = false;
                                self.toast(false, format!("Restarted '{}'.", svc.name));
                            }
                            Err(e) => self.toast(true, e),
                        }
                    }
                }
                ServicesAction::CloseRun(run_id) => {
                    let mut mgr = self.service_mgr.lock().unwrap();
                    if let Some(sid) = mgr.run(run_id).map(|r| r.service_id.clone()) {
                        let closed = &mut self.services_ui.closed_run_services;
                        closed.push(sid);
                        if closed.len() > 20 {
                            closed.remove(0);
                        }
                    }
                    mgr.close_run(run_id, &self.snapshot);
                    if self.services_ui.active_run_id == Some(run_id) {
                        self.services_ui.active_run_id = mgr.runs.last().map(|r| r.run_id);
                    }
                }
                ServicesAction::CloseAllEnded => {
                    let mut mgr = self.service_mgr.lock().unwrap();
                    let removed = mgr.close_all_ended();
                    if let Some(aid) = self.services_ui.active_run_id
                        && mgr.run(aid).is_none()
                    {
                        self.services_ui.active_run_id = mgr.runs.last().map(|r| r.run_id);
                    }
                    drop(mgr);
                    if removed > 0 {
                        self.toast(false, format!("Closed {removed} ended tab(s)."));
                    }
                }
                ServicesAction::CloseOtherRuns(keep_id) => {
                    self.service_mgr.lock().unwrap().close_others(keep_id, &self.snapshot);
                    self.services_ui.active_run_id = Some(keep_id);
                }
                ServicesAction::CloseRunsLeft(run_id) => {
                    self.service_mgr.lock().unwrap().close_left(run_id, &self.snapshot);
                }
                ServicesAction::CloseRunsRight(run_id) => {
                    self.service_mgr.lock().unwrap().close_right(run_id, &self.snapshot);
                }
                ServicesAction::TogglePinRun(run_id) => {
                    self.service_mgr.lock().unwrap().toggle_pin_run(run_id);
                }
                ServicesAction::SetRunColor(run_id, color) => {
                    self.service_mgr.lock().unwrap().set_run_color(run_id, color);
                }
                ServicesAction::SetRunIcon(run_id, icon) => {
                    self.service_mgr.lock().unwrap().set_run_icon(run_id, icon);
                }
                ServicesAction::MoveRun {
                    run_id,
                    target_run_id,
                    after,
                } => {
                    self.service_mgr.lock().unwrap().move_run(run_id, target_run_id, after);
                }
                ServicesAction::ClearRunLogs(run_id) => {
                    self.service_mgr.lock().unwrap().clear_run_logs(run_id);
                }
                ServicesAction::StartIds(ids) => {
                    let errs = self.service_mgr.lock().unwrap().start_ids(&self.services, &ids);
                    if errs.is_empty() {
                        self.toast(false, format!("Started {} service(s).", ids.len()));
                    } else {
                        self.toast(true, errs.join(" | "));
                    }
                }
                ServicesAction::StopIds(ids) => {
                    self.service_mgr.lock().unwrap().stop_ids(&ids, &self.snapshot);
                    self.toast(false, format!("Stopped {} service(s).", ids.len()));
                }
                ServicesAction::StartAll => {
                    let errs = self.service_mgr.lock().unwrap().start_all(&self.services);
                    if errs.is_empty() {
                        self.toast(false, "Started all dev services.");
                    } else {
                        self.toast(true, errs.join(" | "));
                    }
                }
                ServicesAction::StopAll => {
                    self.service_mgr.lock().unwrap().stop_all(&self.snapshot);
                    self.toast(false, "Stopped all dev services.");
                }
                ServicesAction::ClearLogs(id) => {
                    self.service_mgr.lock().unwrap().clear_logs(&id);
                }
                ServicesAction::OpenBrowser(url) => {
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                }
                ServicesAction::OpenFolder(path) => open_in_explorer(&path),
                ServicesAction::OpenTerminal(path) => open_terminal_in(&path),
                ServicesAction::OpenIntegratedTerminal {
                    service_id,
                    working_dir,
                } => {
                    self.services_ui
                        .terminal
                        .open_for(ctx, &service_id, &working_dir);
                }
                ServicesAction::JumpToPort(key) => {
                    self.open_ports_tab();
                    self.selected_key = Some(key);
                    self.settings.show_inspector = true;
                    self.settings.save();
                }
                ServicesAction::CopyText { label, text } => {
                    ctx.copy_text(text);
                    self.toast(false, format!("Copied {label} to clipboard."));
                }
                ServicesAction::NewGroup => {
                    self.group_dialog = Some(GroupDialog::new_empty());
                }
                ServicesAction::NewSubgroup(parent) => {
                    let color = self.services_ui.group_color(&parent);
                    self.group_dialog = Some(GroupDialog::new_subgroup(&parent, color));
                }
                ServicesAction::EditGroup(name) => {
                    let color = self.services_ui.group_color(&name);
                    let pinned = self.services_ui.group_pinned(&name);
                    self.group_dialog = Some(GroupDialog::rename(&name, color, pinned));
                }
                ServicesAction::MoveGroupIntoGroup {
                    group,
                    target_group,
                } => {
                    let leaf = nightrun_core::model::group_leaf_name(&group).to_string();
                    let target_norm = nightrun_core::model::normalize_group_path(&target_group);
                    if !leaf.is_empty()
                        && !target_norm.is_empty()
                        && target_norm != "Ungrouped"
                        && !nightrun_core::model::is_group_or_descendant(&target_norm, &group)
                    {
                        let new_prefix = format!("{target_norm} / {leaf}");
                        if new_prefix != group {
                            rename_group_subtree(
                                &mut self.services,
                                &mut self.services_ui.view,
                                &group,
                                &new_prefix,
                            );
                            let _ = config::save_services(&self.services);
                            let _ = config::save_services_view(&self.services_ui.view);
                            self.toast(false, format!("Moved '{group}' into '{target_norm}'."));
                        }
                    }
                }
                ServicesAction::ToggleGroupPin(name) => {
                    let actual_key = if name.starts_with("dir::")
                        && self.services_ui.view.dir_case_insensitive
                        && !self.services_ui.view.group_meta.contains_key(&name)
                    {
                        self.services_ui
                            .view
                            .group_meta
                            .keys()
                            .find(|k| k.starts_with("dir::") && k.eq_ignore_ascii_case(&name))
                            .cloned()
                            .unwrap_or_else(|| name.clone())
                    } else {
                        name.clone()
                    };
                    let meta = self
                        .services_ui
                        .view
                        .group_meta
                        .entry(actual_key.clone())
                        .or_insert_with(|| ServiceGroupMeta {
                            name: actual_key.clone(),
                            ..Default::default()
                        });
                    meta.pinned = !meta.pinned;
                    let now_pinned = meta.pinned;
                    if !now_pinned && services_view::is_scoped_group_meta_key(&actual_key) {
                        self.services_ui.view.group_meta.remove(&actual_key);
                    }
                    let _ = config::save_services_view(&self.services_ui.view);
                    let display_name = services_view::strip_group_pin_prefix(&actual_key);
                    self.toast(
                        false,
                        if now_pinned {
                            format!("Pinned '{display_name}' to top.")
                        } else {
                            format!("Unpinned '{display_name}'.")
                        },
                    );
                }
                ServicesAction::DeleteGroup(name) => {
                    self.services_ui
                        .view
                        .group_meta
                        .retain(|k, _| !nightrun_core::model::is_group_or_descendant(k, &name));
                    self.services_ui
                        .view
                        .group_order
                        .retain(|g| !nightrun_core::model::is_group_or_descendant(g, &name));
                    self.services_ui
                        .view
                        .collapsed_groups
                        .retain(|k| !nightrun_core::model::is_group_or_descendant(k, &name));
                    self.services_ui
                        .selected_groups
                        .retain(|k| !nightrun_core::model::is_group_or_descendant(k, &name));
                    let mut changed = false;
                    for s in &mut self.services {
                        if nightrun_core::model::is_group_or_descendant(&s.group, &name) {
                            s.group.clear();
                            changed = true;
                        }
                    }
                    if changed {
                        let _ = config::save_services(&self.services);
                    }
                    let _ = config::save_services_view(&self.services_ui.view);
                    self.toast(false, format!("Removed group '{name}'."));
                }
                ServicesAction::DeleteGroups(names) => {
                    let count = names.len();
                    let matches_any = |g: &str| {
                        names
                            .iter()
                            .any(|n| nightrun_core::model::is_group_or_descendant(g, n))
                    };
                    self.services_ui
                        .view
                        .group_meta
                        .retain(|k, _| !matches_any(k));
                    self.services_ui
                        .view
                        .collapsed_groups
                        .retain(|k| !matches_any(k));
                    self.services_ui
                        .selected_groups
                        .retain(|k| !matches_any(k));
                    self.services_ui
                        .view
                        .group_order
                        .retain(|g| !matches_any(g));
                    let mut changed = false;
                    for s in &mut self.services {
                        if matches_any(&s.group) {
                            s.group.clear();
                            changed = true;
                        }
                    }
                    if changed {
                        let _ = config::save_services(&self.services);
                    }
                    let _ = config::save_services_view(&self.services_ui.view);
                    self.services_ui.clear_multi_selection();
                    self.toast(false, format!("Removed {count} groups."));
                }
                ServicesAction::SetGroupsColor { groups, color } => {
                    let count = groups.len();
                    for name in groups {
                        let meta = self
                            .services_ui
                            .view
                            .group_meta
                            .entry(name.clone())
                            .or_insert_with(|| ServiceGroupMeta {
                                name,
                                ..Default::default()
                            });
                        meta.color = color;
                    }
                    let _ = config::save_services_view(&self.services_ui.view);
                    if count > 1 {
                        self.toast(
                            false,
                            format!("Set color {} for {count} groups.", color.label()),
                        );
                    }
                }
                ServicesAction::SetGroupsPinned { groups, pinned } => {
                    for name in groups {
                        let meta = self
                            .services_ui
                            .view
                            .group_meta
                            .entry(name.clone())
                            .or_insert_with(|| ServiceGroupMeta {
                                name,
                                ..Default::default()
                            });
                        meta.pinned = pinned;
                    }
                    let _ = config::save_services_view(&self.services_ui.view);
                }
                ServicesAction::StartGroups(groups) => {
                    let to_start: Vec<_> = self
                        .services
                        .iter()
                        .filter(|s| {
                            let g = nightrun_core::model::normalize_group_path(&s.group);
                            let key = if g.is_empty() { "Ungrouped" } else { g.as_str() };
                            groups.iter().any(|target| {
                                key == target
                                    || nightrun_core::model::is_group_or_descendant(key, target)
                            })
                        })
                        .cloned()
                        .collect();
                    let mut mgr = self.service_mgr.lock().unwrap();
                    for svc in to_start {
                        if !mgr.state(&svc.id).is_active() {
                            let _ = mgr.start(&svc);
                        }
                    }
                }
                ServicesAction::StopGroups(groups) => {
                    let mut mgr = self.service_mgr.lock().unwrap();
                    for svc in &self.services {
                        let g = nightrun_core::model::normalize_group_path(&svc.group);
                        let key = if g.is_empty() { "Ungrouped" } else { g.as_str() };
                        if groups.iter().any(|target| {
                            key == target
                                || nightrun_core::model::is_group_or_descendant(key, target)
                        }) {
                            mgr.stop(&svc.id, &self.snapshot);
                        }
                    }
                }
                ServicesAction::DeleteServices(ids) => {
                    let count = ids.len();
                    let id_set: std::collections::HashSet<&str> =
                        ids.iter().map(|s| s.as_str()).collect();
                    {
                        let mut mgr = self.service_mgr.lock().unwrap();
                        for id in &ids {
                            mgr.remove_service(id, &self.snapshot);
                        }
                    }
                    self.ignore_scripts(|s| id_set.contains(s.id.as_str()));
                    self.services.retain(|s| !id_set.contains(s.id.as_str()));
                    if self
                        .services_ui
                        .selected_id
                        .as_deref()
                        .is_some_and(|id| id_set.contains(id))
                    {
                        self.services_ui.selected_id = self.services.first().map(|s| s.id.clone());
                    }
                    self.services_ui.clear_multi_selection();
                    match config::save_services(&self.services) {
                        Ok(()) => self.toast(false, format!("Deleted {count} dev services.")),
                        Err(e) => self.toast(true, format!("Deleted in memory, failed to save: {e}")),
                    }
                }
                ServicesAction::SetServicesColor { ids, color } => {
                    let count = ids.len();
                    let id_set: std::collections::HashSet<&str> =
                        ids.iter().map(|s| s.as_str()).collect();
                    let mut changed = false;
                    for svc in &mut self.services {
                        if id_set.contains(svc.id.as_str()) {
                            svc.color = color;
                            changed = true;
                        }
                    }
                    if changed {
                        let _ = config::save_services(&self.services);
                        if count > 1 {
                            self.toast(
                                false,
                                format!("Set color {} for {count} services.", color.label()),
                            );
                        }
                    }
                }
                ServicesAction::SetServicesIcon { ids, icon } => {
                    let count = ids.len();
                    let id_set: std::collections::HashSet<&str> =
                        ids.iter().map(|s| s.as_str()).collect();
                    let mut changed = false;
                    for svc in &mut self.services {
                        if id_set.contains(svc.id.as_str()) {
                            svc.icon = icon;
                            changed = true;
                        }
                    }
                    for run in &mut self.service_mgr.lock().unwrap().runs {
                        if id_set.contains(run.service_id.as_str()) {
                            run.icon = icon;
                        }
                    }
                    if changed {
                        let _ = config::save_services(&self.services);
                        if count > 1 {
                            self.toast(
                                false,
                                format!("Set icon {} for {count} services.", icon.label()),
                            );
                        }
                    }
                }
                ServicesAction::SetServicesPinned { ids, pinned } => {
                    let id_set: std::collections::HashSet<&str> =
                        ids.iter().map(|s| s.as_str()).collect();
                    let mut changed = false;
                    for svc in &mut self.services {
                        if id_set.contains(svc.id.as_str()) {
                            svc.pinned = pinned;
                            changed = true;
                        }
                    }
                    if changed {
                        let _ = config::save_services(&self.services);
                    }
                }
                ServicesAction::MoveServicesToGroup { ids, group } => {
                    let target = if group.trim() == "Ungrouped" {
                        "Ungrouped".to_string()
                    } else {
                        nightrun_core::model::normalize_group_path(&group)
                    };
                    let id_set: std::collections::HashSet<&str> =
                        ids.iter().map(|s| s.as_str()).collect();
                    let mut changed = false;
                    for svc in &mut self.services {
                        if id_set.contains(svc.id.as_str()) {
                            svc.group = if target == "Ungrouped" {
                                String::new()
                            } else {
                                target.clone()
                            };
                            changed = true;
                        }
                    }
                    if changed {
                        if !self.services_ui.view.group_order.contains(&target)
                            && target != "Ungrouped"
                        {
                            self.services_ui.view.group_order.push(target.clone());
                            let _ = config::save_services_view(&self.services_ui.view);
                        }
                        if let Err(e) = config::save_services(&self.services) {
                            self.toast(true, format!("Failed to save: {e}"));
                        } else {
                            self.toast(
                                false,
                                format!("Moved {} services to '{target}'.", ids.len()),
                            );
                        }
                    }
                }
                ServicesAction::ReorderGroup {
                    group,
                    target_group,
                    after,
                } => {
                    let mut order = self.services_ui.existing_groups(&self.services);
                    if let Some(pos) = order.iter().position(|g| g == &group) {
                        let moved = order.remove(pos);
                        let insert_at = order
                            .iter()
                            .position(|g| g == &target_group)
                            .map(|i| if after { i + 1 } else { i })
                            .unwrap_or(order.len());
                        order.insert(insert_at.min(order.len()), moved);
                        self.services_ui.view.group_order = order;
                        let _ = config::save_services_view(&self.services_ui.view);
                    }
                }
                ServicesAction::ViewConfigChanged => {
                    let _ = config::save_services_view(&self.services_ui.view);
                }
            }
        }
    }

    fn show_modals(&mut self, ctx: &egui::Context) {
        if let Err(e) = self.button_bar.show_dialog(ctx, &self.services) {
            self.toast(true, format!("Failed to save the button bar: {e}"));
        }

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

        // Launcher (Ctrl+P)
        self.launcher.poll();
        if let Some(mut qo) = self.quick_open.take() {
            let running: HashSet<String> = self
                .service_mgr
                .lock()
                .map(|m| {
                    m.runs
                        .iter()
                        .filter(|r| r.is_active())
                        .map(|r| r.service_id.clone())
                        .collect()
                })
                .unwrap_or_default();
            match quick_open::show(
                ctx,
                &mut qo,
                &self.launcher,
                &self.snapshot,
                &self.services,
                &running,
            ) {
                Some(QuickPick::Close) => {}
                Some(QuickPick::Port(key)) => {
                    self.open_ports_tab();
                    self.selected_key = Some(key);
                    self.settings.show_inspector = true;
                }
                Some(QuickPick::Service { id, new_tab }) => {
                    self.launcher.remember(quick_open::service_recent_key(&id));
                    if let Some(cfg) = self.service_config(&id) {
                        self.launch(cfg, new_tab);
                    }
                }
                Some(QuickPick::Script { entry, new_tab }) => {
                    self.launcher
                        .remember(quick_open::script_recent_key(&entry.key()));
                    self.launch(entry.to_service_config(), new_tab);
                }
                Some(QuickPick::OpenFolder(path)) => open_in_explorer(&path),
                Some(QuickPick::Save(entry)) => {
                    let mut cfg = entry.to_service_config();
                    cfg.id = new_id("svc");
                    self.service_dialog = Some(ServiceDialog::from_config(&cfg));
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
        if let Some((summary, acts)) = self.confirm_delete.take() {
            match dialogs::show_confirm_delete(ctx, &summary) {
                Some(true) => self.dispatch_services(acts, ctx),
                Some(false) => {}
                None => self.confirm_delete = Some((summary, acts)),
            }
        }

        if let Some(mut dlg) = self.process_explorer.take() {
            let pe_actions = process_explorer::show(ctx, &self.snapshot, &mut dlg);
            // Remember filter, sort, column widths and window geometry (not mid-drag).
            let prefs = dlg.prefs();
            if prefs != self.settings.process_explorer && !ctx.input(|i| i.pointer.any_down()) {
                self.settings.process_explorer = prefs;
                self.settings.save();
            }
            let mut close = false;
            for act in pe_actions {
                match act {
                    ProcessExplorerAction::Close => close = true,
                    ProcessExplorerAction::KillPid(pid) => {
                        self.kill_pid_from_explorer(pid, false);
                    }
                    ProcessExplorerAction::KillTree(pid) => {
                        self.kill_pid_from_explorer(pid, true);
                    }
                    ProcessExplorerAction::Refresh => self.trigger_scan(),
                }
            }
            if !close {
                self.process_explorer = Some(dlg);
            }
        }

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
            let existing_groups = self.services_ui.existing_groups(&self.services);
            match dialogs::show_service_dialog(ctx, &mut dlg, &existing_groups) {
                Some(ServiceDialogResult::Cancel) => {}
                Some(ServiceDialogResult::Save(cfg)) => {
                    let saved_id = cfg.id.clone();
                    let grp = cfg.group.trim().to_string();
                    if !grp.is_empty() && !self.services_ui.view.group_order.contains(&grp) {
                        self.services_ui.view.group_order.push(grp);
                        let _ = config::save_services_view(&self.services_ui.view);
                    }
                    for run in &mut self.service_mgr.lock().unwrap().runs {
                        if run.service_id == cfg.id {
                            run.icon = cfg.icon;
                        }
                    }
                    self.ignore_scripts(|s| {
                        s.id == cfg.id
                            && (s.command != cfg.command || s.working_dir != cfg.working_dir)
                    });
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

        // New / Rename Group dialog
        if let Some(mut dlg) = self.group_dialog.take() {
            match dialogs::show_group_dialog(ctx, &mut dlg) {
                Some(GroupDialogResult::Cancel) => {}
                Some(GroupDialogResult::Save {
                    original_name,
                    name,
                    color,
                    pinned,
                }) => {
                    let name = nightrun_core::model::normalize_group_path(&name);
                    if name.is_empty() {
                        self.toast(true, "Group name cannot be empty.");
                    } else {
                        if let Some(orig) = original_name
                            && orig != name
                        {
                            rename_group_subtree(
                                &mut self.services,
                                &mut self.services_ui.view,
                                &orig,
                                &name,
                            );
                            let _ = config::save_services(&self.services);
                        }
                        self.services_ui.view.group_meta.insert(
                            name.clone(),
                            ServiceGroupMeta {
                                name: name.clone(),
                                color,
                                pinned,
                            },
                        );
                        if !self.services_ui.view.group_order.contains(&name) {
                            self.services_ui.view.group_order.push(name.clone());
                        }
                        let _ = config::save_services_view(&self.services_ui.view);
                        self.toast(false, format!("Saved group '{name}'."));
                    }
                }
                None => self.group_dialog = Some(dlg),
            }
        }

        // Import Services from folder / drag-and-drop dialog
        if let Some(mut dlg) = self.import_dialog.take() {
            match import_dialog::show_import_dialog(ctx, &mut dlg) {
                Some(ImportDialogResult::Cancel) => {}
                Some(ImportDialogResult::Import {
                    services: imported,
                    group_colors,
                    apply_group_meta,
                }) => {
                    let count = imported.len();
                    let group_count = group_colors.len();
                    let first_id = imported.first().map(|s| s.id.clone());

                    if apply_group_meta {
                        for (gname, col) in group_colors {
                            self.services_ui.view.group_meta.entry(gname.clone()).or_insert_with(
                                || ServiceGroupMeta {
                                    name: gname.clone(),
                                    color: col,
                                    pinned: false,
                                },
                            );
                            if !self.services_ui.view.group_order.contains(&gname) {
                                self.services_ui.view.group_order.push(gname);
                            }
                        }
                        let _ = config::save_services_view(&self.services_ui.view);
                    }

                    self.services.extend(imported);
                    match config::save_services(&self.services) {
                        Ok(()) => {
                            if let Some(id) = first_id {
                                self.services_ui.selected_id = Some(id);
                            }
                            self.active_view = ActiveView::Services;
                            let svc_word = if count == 1 { "service" } else { "services" };
                            let grp_word = if group_count == 1 { "group" } else { "groups" };
                            self.toast(
                                false,
                                format!("Imported {count} {svc_word} across {group_count} {grp_word}."),
                            );
                        }
                        Err(e) => self.toast(true, e),
                    }
                }
                None => self.import_dialog = Some(dlg),
            }
        }

        // Settings modal
        let fx = render_settings_modal(
            ctx,
            &mut self.settings_modal,
            &mut self.settings,
            self.hotkey_mgr.last_error.as_deref(),
            self.hotkey_mgr.active_shortcut(),
        );
        if fx.hotkey_changed {
            match self.hotkey_mgr.apply(
                ctx,
                self.settings.global_hotkey_enabled,
                &self.settings.global_hotkey,
            ) {
                Ok(()) => {
                    if let Some(active) = self.hotkey_mgr.active_shortcut() {
                        self.toast(false, format!("Global hotkey registered: {active}"));
                    } else {
                        self.toast(false, "Global hotkey disabled.");
                    }
                }
                Err(e) => self.toast(true, e),
            }
        }
        if fx.mini_hud_changed {
            self.apply_mini_hud_viewport(ctx);
        }
        if fx.open_themes_store {
            self.theme_browser.open = true;
        }
        if fx.open_theme_picker {
            let active_id = match ctx.theme() {
                egui::Theme::Dark => self.settings.dark_theme_id.clone(),
                egui::Theme::Light => self.settings.light_theme_id.clone(),
            };
            self.theme_picker = Some(ThemePicker::open(&self.theme_browser.installed, active_id));
        }
    }

    fn open_launcher(&mut self, ctx: &egui::Context) {
        self.launcher.refresh(ctx, &self.services);
        self.trigger_scan();
        self.quick_open = Some(QuickOpen::default());
    }

    fn service_config(&self, id: &str) -> Option<DevServiceConfig> {
        self.service_mgr.lock().ok()?.config_for(&self.services, id)
    }

    /// Run `cfg` and show its tab. An already running one is only brought up,
    /// unless a new tab is asked for.
    fn launch(&mut self, cfg: DevServiceConfig, new_tab: bool) {
        let res = {
            let mut mgr = self.service_mgr.lock().unwrap();
            let live = mgr
                .latest_run_for_service(&cfg.id)
                .filter(|r| r.is_active())
                .map(|r| r.run_id);
            match live {
                Some(run_id) if !new_tab => Ok((run_id, false)),
                _ if new_tab => mgr.start_new_run(&cfg).map(|id| (id, true)),
                _ => mgr
                    .start_or_reuse_run(&cfg, &self.snapshot)
                    .map(|id| (id, true)),
            }
        };
        match res {
            Ok((run_id, started)) => {
                self.active_view = ActiveView::Services;
                self.theme_browser.open = false;
                self.services_ui.active_run_id = Some(run_id);
                self.services_ui.selected_id = Some(cfg.id);
                self.services_ui.ports_tab_active = false;
                self.services_ui.ram_tab_active = false;
                if started {
                    self.toast(false, format!("Started '{}'.", cfg.name));
                }
            }
            Err(e) => self.toast(true, e),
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
                self.open_ports_tab();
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
            CommandAction::SwitchPorts => self.open_ports_tab(),
            CommandAction::SwitchServices => {
                self.active_view = ActiveView::Services;
                self.services_ui.ports_tab_active = false;
                self.services_ui.ram_tab_active = false;
            }
            CommandAction::ToggleInspector => {
                self.settings.show_inspector = !self.settings.show_inspector;
                self.settings.save();
            }
            CommandAction::QuickOpen => self.open_launcher(ctx),
            CommandAction::AddDevService => self.service_dialog = Some(ServiceDialog::new_empty()),
            CommandAction::ImportFolder => self.open_import_folder_picker(ctx),
            CommandAction::QuickRefresh => self.start_quick_scan(ctx, false),
            CommandAction::QuickAddNew => self.start_quick_scan(ctx, true),
            CommandAction::StartAllServices => {
                let errs = self.service_mgr.lock().unwrap().start_all(&self.services);
                if errs.is_empty() {
                    self.toast(false, "Started all dev services.");
                } else {
                    self.toast(true, errs.join(" | "));
                }
            }
            CommandAction::StopAllServices => {
                self.service_mgr.lock().unwrap().stop_all(&self.snapshot);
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
            "nightrun-snapshot.json"
        } else {
            "nightrun-snapshot.csv"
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
        egui::Area::new(egui::Id::unique("nightrun-toasts"))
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
        if self.settings.mini_hud_mode {
            return;
        }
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

    fn handle_os_file_drops(&mut self, ctx: &egui::Context) {
        let hovered_count = ctx.input(|i| i.raw.hovered_files.len());
        if hovered_count > 0 {
            import_dialog::show_drop_overlay(ctx, hovered_count);
        }
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            let existing_groups = self.services_ui.existing_groups(&self.services);
            self.import_dialog = Some(ImportDialog::start_scan(
                ctx,
                dropped,
                &self.services,
                &existing_groups,
            ));
        }
    }

    /// Rescan the folders used by a group's services and offer any new scripts/commands.
    fn open_group_rescan(&mut self, ctx: &egui::Context, group: String, ids: &[String]) {
        let mut dirs: Vec<std::path::PathBuf> = Vec::new();
        for svc in self.services.iter().filter(|s| ids.contains(&s.id)) {
            let wd = svc.working_dir.trim();
            if wd.is_empty() {
                continue;
            }
            let path = std::path::PathBuf::from(wd);
            if path.is_dir() && !dirs.contains(&path) {
                dirs.push(path);
            }
        }
        // Drop folders nested inside another scanned folder (the scan is recursive).
        let roots: Vec<std::path::PathBuf> = dirs
            .iter()
            .filter(|d| !dirs.iter().any(|o| o != *d && d.starts_with(o)))
            .cloned()
            .collect();
        if roots.is_empty() {
            self.toast(true, format!("Group '{group}' has no existing working folders to scan."));
            return;
        }
        let existing_groups = self.services_ui.existing_groups(&self.services);
        let color = self.services_ui.group_color(&group);
        self.import_dialog = Some(ImportDialog::start_rescan(
            ctx,
            roots,
            &self.services,
            &existing_groups,
            group,
            color,
        ));
    }

    fn open_import_folder_picker(&mut self, ctx: &egui::Context) {
        if let Some(folder) = rfd::FileDialog::new()
            .set_title("Select folder to scan & import services")
            .pick_folder()
        {
            let existing_groups = self.services_ui.existing_groups(&self.services);
            self.import_dialog = Some(ImportDialog::start_scan(
                ctx,
                vec![folder],
                &self.services,
                &existing_groups,
            ));
        }
    }

    fn update_auto_hud(&mut self, ctx: &egui::Context) {
        self.auto_hud.ensure_started(ctx);
        let enabled = self.settings.auto_mini_hud && !self.settings.mini_hud_mode;
        self.auto_hud.set_enabled(enabled);
        if !enabled {
            return;
        }

        let pending = self
            .auto_hud
            .shared
            .lock()
            .map(|mut s| std::mem::take(&mut s.pending_actions))
            .unwrap_or_default();
        if !pending.is_empty() {
            self.handle_mini_hud_actions(ctx, pending, true);
        }

        let initial_visible = if let Ok(mut s) = self.auto_hud.shared.lock() {
            s.snapshot = self.snapshot.clone();
            s.services = self.services.clone();
            s.pinned_ports = self.filter.pinned_ports.clone();
            s.hidden_services = self.settings.hud_hidden_services.clone();
            s.group_meta = self.services_ui.view.group_meta.clone();
            // An open HUD stays while the user is in it, even after hiding its last service.
            let in_use = s.visible && s.hud_state.expanded;
            let (running_count, has_content) = self
                .service_mgr
                .lock()
                .map(|m| {
                    let runs = m.runs.iter().map(|r| (r.runtime.state, r.service_id.as_str()));
                    let has_pill = mini_hud::has_pill_content(runs, &s.hidden_services);
                    (m.running_count(), has_pill || (in_use && !m.runs.is_empty()))
                })
                .unwrap_or((0, false));
            s.running_count = running_count;
            s.has_content = has_content;
            if !has_content {
                s.visible = false;
            }
            s.visible
        } else {
            false
        };

        let hud_id = crate::auto_hud::auto_hud_viewport_id();
        let mut builder = egui::ViewportBuilder::default()
            .with_visible(initial_visible)
            .with_inner_size(mini_hud::MINI_HUD_ICON_SIZE)
            .with_min_inner_size(mini_hud::MINI_HUD_ICON_SIZE)
            .with_decorations(false)
            .with_resizable(false)
            .with_taskbar(false)
            .with_title("NightRun HUD");
        if self.settings.mini_hud_always_on_top {
            builder = builder.with_always_on_top();
        }

        let shared = std::sync::Arc::clone(&self.auto_hud.shared);
        let root_ctx = ctx.clone();

        ctx.show_viewport_deferred(hud_id, builder, move |hud_ctx, _class| {
            let mut local_actions = Vec::new();
            let mut is_visible = false;
            let mut running_count = 0;
            let mut has_content = false;
            let mut acted = false;

            if let Ok(mut s) = shared.lock() {
                if hud_ctx.input(|i| i.viewport().close_requested()) {
                    s.visible = false;
                    hud_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    return;
                }
                is_visible = s.visible;
                if !is_visible {
                    return;
                }

                if !s.has_content {
                    s.visible = false;
                    hud_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    return;
                }

                // Drain any port-scan snapshots that arrived while ROOT was minimized.
                let drained: Vec<_> = if let Some(rx_arc) = &s.scan_rx
                    && let Ok(rx) = rx_arc.lock()
                {
                    rx.try_iter().collect()
                } else {
                    Vec::new()
                };
                if let Some(last) = drained.into_iter().last() {
                    s.snapshot = last.clone();
                    s.hud_drained_snapshot = Some(last);
                }

                if s.sync_frames > 0 {
                    s.sync_frames -= 1;
                    if let Some(sz) = s.hud_state.last_applied_size {
                        hud_ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                            sz[0], sz[1],
                        )));
                    }
                    hud_ctx.request_repaint();
                }

                let crate::auto_hud::AutoHudShared {
                    hud_state,
                    snapshot,
                    services,
                    pinned_ports,
                    hidden_services,
                    group_meta,
                    service_mgr,
                    scan_tx,
                    ..
                } = &mut *s;

                let mut burst_dur: Option<std::time::Duration> = None;
                if let Some(mgr_arc) = service_mgr.as_ref()
                    && let Ok(mut mgr) = mgr_arc.lock()
                {
                    mgr.poll(services, snapshot);

                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(hud_ctx, |hud_ui| {
                            mini_hud::show(
                                hud_ui,
                                hud_state,
                                snapshot,
                                services,
                                &*mgr,
                                pinned_ports,
                                group_meta,
                                hidden_services,
                                &mut local_actions,
                            );
                        });

                    for act in &local_actions {
                        match act {
                            MiniHudAction::StartRun { run_id, service_id } => {
                                if let Some(cfg) = mgr.config_for(services, service_id) {
                                    let _ = mgr.restart_run(*run_id, &cfg, snapshot);
                                    burst_dur = Some(std::time::Duration::from_secs(12));
                                    acted = true;
                                }
                            }
                            MiniHudAction::StopRun(run_id) => {
                                mgr.stop_run(*run_id, snapshot);
                                burst_dur.get_or_insert(std::time::Duration::from_millis(1200));
                                acted = true;
                            }
                            MiniHudAction::StopAll => {
                                mgr.stop_all(snapshot);
                                burst_dur.get_or_insert(std::time::Duration::from_millis(1200));
                                acted = true;
                            }
                            MiniHudAction::RestartRun { run_id, service_id } => {
                                if let Some(cfg) = mgr.config_for(services, service_id) {
                                    let _ = mgr.restart_run(*run_id, &cfg, snapshot);
                                    burst_dur = Some(std::time::Duration::from_secs(12));
                                    acted = true;
                                }
                            }
                            MiniHudAction::CloseRun(run_id) => {
                                mgr.close_run(*run_id, snapshot);
                                acted = true;
                            }
                            MiniHudAction::OpenBrowser(url) => {
                                hud_ctx.open_url(egui::OpenUrl::new_tab(url));
                            }
                            MiniHudAction::SetCollapsedHidden { service_id, hidden } => {
                                // Apply to the HUD now; the root window persists it.
                                if *hidden {
                                    hidden_services.insert(service_id.clone());
                                } else {
                                    hidden_services.remove(service_id);
                                }
                                acted = true;
                            }
                            MiniHudAction::ExitMiniHud | MiniHudAction::OpenRun { .. } => {}
                        }
                    }

                    if acted {
                        mgr.poll(services, snapshot);
                        hud_ctx.request_repaint();
                    }
                    running_count = mgr.running_count();
                    let runs = mgr.runs.iter().map(|r| (r.runtime.state, r.service_id.as_str()));
                    has_content = mini_hud::has_pill_content(runs, hidden_services)
                        || (hud_state.expanded && !mgr.runs.is_empty());
                }

                if let (Some(dur), Some(tx)) = (burst_dur, scan_tx.as_ref()) {
                    let _ = tx.send(crate::ScanCmd::Burst(dur));
                }

                s.running_count = running_count;
                s.has_content = has_content;

                if !has_content {
                    s.visible = false;
                    is_visible = false;
                    hud_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    acted = true;
                }

                let mut should_restore_root = false;
                for act in local_actions {
                    match act {
                        MiniHudAction::ExitMiniHud => {
                            should_restore_root = true;
                        }
                        MiniHudAction::OpenRun { run_id, service_id } => {
                            should_restore_root = true;
                            s.pending_actions
                                .push(MiniHudAction::OpenRun { run_id, service_id });
                        }
                        act @ MiniHudAction::SetCollapsedHidden { .. } => {
                            s.pending_actions.push(act);
                        }
                        _ => {}
                    }
                }
                if should_restore_root {
                    s.visible = false;
                    let root_hwnd = s.root_hwnd;
                    hud_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    crate::auto_hud::restore_hwnd(root_hwnd);
                    hud_ctx.send_viewport_cmd_to(
                        egui::ViewportId::ROOT,
                        egui::ViewportCommand::Minimized(false),
                    );
                    hud_ctx.send_viewport_cmd_to(
                        egui::ViewportId::ROOT,
                        egui::ViewportCommand::Focus,
                    );
                    acted = true;
                }
            }

            if is_visible && running_count > 0 {
                hud_ctx.request_repaint_after(Duration::from_millis(250));
            }
            if !is_visible || acted {
                root_ctx.request_repaint();
            }
        });
    }

    fn handle_mini_hud_actions(
        &mut self,
        ctx: &egui::Context,
        actions: Vec<MiniHudAction>,
        is_auto_hud: bool,
    ) {
        for act in actions {
            match act {
                MiniHudAction::ExitMiniHud => {
                    if is_auto_hud {
                        self.auto_hud.restore_root_window();
                        ctx.send_viewport_cmd_to(
                            egui::ViewportId::ROOT,
                            egui::ViewportCommand::Minimized(false),
                        );
                        ctx.send_viewport_cmd_to(
                            egui::ViewportId::ROOT,
                            egui::ViewportCommand::Focus,
                        );
                    } else {
                        self.settings.mini_hud_mode = false;
                        self.settings.save();
                        self.apply_mini_hud_viewport(ctx);
                    }
                }
                MiniHudAction::StartRun { run_id, service_id } => {
                    if let Some(cfg) = self.service_config(&service_id) {
                        let res = self
                            .service_mgr
                            .lock()
                            .unwrap()
                            .restart_run(run_id, &cfg, &self.snapshot);
                        match res {
                            Ok(()) => {
                                self.services_ui.active_run_id = Some(run_id);
                                self.trigger_scan_burst(Duration::from_secs(12));
                                self.toast(false, format!("Started '{}'.", cfg.name));
                            }
                            Err(e) => self.toast(true, e),
                        }
                    }
                }
                MiniHudAction::OpenRun { run_id, service_id } => {
                    if is_auto_hud {
                        self.auto_hud.restore_root_window();
                        ctx.send_viewport_cmd_to(
                            egui::ViewportId::ROOT,
                            egui::ViewportCommand::Minimized(false),
                        );
                        ctx.send_viewport_cmd_to(
                            egui::ViewportId::ROOT,
                            egui::ViewportCommand::Focus,
                        );
                    } else {
                        self.settings.mini_hud_mode = false;
                        self.settings.save();
                        self.apply_mini_hud_viewport(ctx);
                    }
                    self.active_view = ActiveView::Services;
                    self.services_ui.ports_tab_active = false;
                    self.services_ui.ram_tab_active = false;
                    self.services_ui.selected_id = Some(service_id);
                    self.services_ui.active_run_id = Some(run_id);
                }
                MiniHudAction::StopRun(run_id) => {
                    self.service_mgr
                        .lock()
                        .unwrap()
                        .stop_run(run_id, &self.snapshot);
                    self.trigger_scan_burst(Duration::from_millis(1200));
                }
                MiniHudAction::StopAll => {
                    self.service_mgr.lock().unwrap().stop_all(&self.snapshot);
                    self.trigger_scan_burst(Duration::from_millis(1200));
                }
                MiniHudAction::RestartRun { run_id, service_id } => {
                    if let Some(cfg) = self.service_config(&service_id) {
                        let res = self
                            .service_mgr
                            .lock()
                            .unwrap()
                            .restart_run(run_id, &cfg, &self.snapshot);
                        match res {
                            Ok(()) => {
                                self.services_ui.active_run_id = Some(run_id);
                                self.trigger_scan_burst(Duration::from_secs(12));
                                self.toast(false, format!("Restarted '{}'.", cfg.name));
                            }
                            Err(e) => self.toast(true, e),
                        }
                    }
                }
                MiniHudAction::CloseRun(run_id) => {
                    self.service_mgr
                        .lock()
                        .unwrap()
                        .close_run(run_id, &self.snapshot);
                }
                MiniHudAction::OpenBrowser(url) => {
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                }
                MiniHudAction::SetCollapsedHidden { service_id, hidden } => {
                    if hidden {
                        self.settings.hud_hidden_services.insert(service_id);
                    } else {
                        self.settings.hud_hidden_services.remove(&service_id);
                    }
                    self.settings.save();
                    ctx.request_repaint();
                }
            }
        }
    }
}

#[cfg(windows)]
fn open_in_explorer(path: &str) {
    use std::os::windows::process::CommandExt;
    let p = std::path::Path::new(path);
    if p.is_file() {
        let escaped = path.replace('/', "\\");
        let _ = std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{escaped}\""))
            .spawn();
    } else {
        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
    }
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

fn rename_group_subtree(
    services: &mut [nightrun_core::model::DevServiceConfig],
    view: &mut nightrun_core::model::ServiceViewConfig,
    old_prefix: &str,
    new_prefix: &str,
) {
    let mut updated_meta = Vec::new();
    let old_keys: Vec<String> = view
        .group_meta
        .keys()
        .filter(|k| nightrun_core::model::is_group_or_descendant(k, old_prefix))
        .cloned()
        .collect();
    for k in old_keys {
        if let Some(mut meta) = view.group_meta.remove(&k)
            && let Some(new_k) = nightrun_core::model::replace_group_prefix(&k, old_prefix, new_prefix)
        {
            meta.name = new_k.clone();
            updated_meta.push((new_k, meta));
        }
    }
    for (k, meta) in updated_meta {
        view.group_meta.insert(k, meta);
    }

    for g in &mut view.group_order {
        if let Some(new_g) = nightrun_core::model::replace_group_prefix(g, old_prefix, new_prefix) {
            *g = new_g;
        }
    }
    if !new_prefix.is_empty() && !view.group_order.contains(&new_prefix.to_string()) {
        view.group_order.push(new_prefix.to_string());
    }

    let old_collapsed: Vec<String> = view
        .collapsed_groups
        .iter()
        .filter(|k| nightrun_core::model::is_group_or_descendant(k, old_prefix))
        .cloned()
        .collect();
    for k in old_collapsed {
        view.collapsed_groups.remove(&k);
        if let Some(new_k) = nightrun_core::model::replace_group_prefix(&k, old_prefix, new_prefix) {
            view.collapsed_groups.insert(new_k);
        }
    }

    for svc in services {
        if let Some(new_g) =
            nightrun_core::model::replace_group_prefix(&svc.group, old_prefix, new_prefix)
        {
            svc.group = new_g;
        }
    }
}
