#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod button_bar;
mod button_icons;
mod command_palette;
mod auto_hud;
mod dialogs;
mod fonts;
mod hotkey;
mod import_dialog;
mod quick_scan_ui;
mod inspector;
mod markdown;
mod mini_hud;
mod open_vsx;
mod ports_view;
mod process_explorer;
mod quick_open;
mod ram_view;
mod services_view;
mod settings;
mod shell;
mod terminal;
mod theme;
mod theme_picker;
mod theme_store;
mod vscode_theme;
mod widgets;

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;
use nightrun_core::config;
use nightrun_core::filter;
use nightrun_core::model::{
    DevServiceConfig, FilterState, PortKey, PortSnapshot, ProcessSample, RefreshInterval,
};
use nightrun_core::scanner::PortScanner;
use nightrun_core::services::ServiceManager;

use crate::command_palette::CommandPalette;
use crate::dialogs::{ConfirmKillDialog, GroupDialog, ServiceDialog};
use crate::hotkey::GlobalHotkeyManager;
use crate::import_dialog::ImportDialog;
use crate::process_explorer::ProcessExplorerDialog;
use crate::quick_open::{LauncherIndex, QuickOpen};
use crate::ram_view::RamUiState;
use crate::services_view::ServicesUiState;
use crate::settings::{AppSettings, SettingsModal, apply_current_theme};
use crate::theme_picker::ThemePicker;
use crate::theme_store::ThemeBrowserState;

const SAMPLE_HISTORY_LIMIT: usize = 60;
const NEW_PORT_HIGHLIGHT_MS: i64 = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveView {
    Ports,
    Services,
    Ram,
}

pub(crate) enum ScanCmd {
    ScanNow,
    Burst(Duration),
    SetInterval(RefreshInterval),
    SetActive(bool),
    Shutdown,
}

pub struct NightRunApp {
    pub ctx: egui::Context,
    pub settings: AppSettings,
    pub settings_modal: SettingsModal,
    pub theme_browser: ThemeBrowserState,
    pub theme_picker: Option<ThemePicker>,
    pub command_palette: Option<CommandPalette>,
    pub quick_open: Option<QuickOpen>,
    pub launcher: LauncherIndex,
    pub confirm_kill: Option<ConfirmKillDialog>,
    pub confirm_delete: Option<(String, Vec<services_view::ServicesAction>)>,
    pub service_dialog: Option<ServiceDialog>,
    pub group_dialog: Option<GroupDialog>,
    pub import_dialog: Option<ImportDialog>,
    pub quick_scan: quick_scan_ui::QuickScanState,
    pub process_explorer: Option<ProcessExplorerDialog>,
    pub chord_k_until: Option<Instant>,
    pub active_view: ActiveView,
    pub snapshot: PortSnapshot,
    pub filter: FilterState,
    pub focus_search: bool,
    pub selected_key: Option<PortKey>,
    pub proc_history: HashMap<u32, VecDeque<ProcessSample>>,
    pub ram_ui: RamUiState,
    pub hotkey_mgr: GlobalHotkeyManager,
    pub saved_full_window_size: Option<[f32; 2]>,
    pub mini_hud_applied: bool,
    pub mini_hud_state: mini_hud::MiniHudState,
    pub mini_hud_sync_frames: u8,
    pub auto_hud: auto_hud::AutoHudWatcher,
    pub services: Vec<DevServiceConfig>,
    pub service_mgr: Arc<Mutex<ServiceManager>>,
    pub services_ui: ServicesUiState,
    pub button_bar: button_bar::ButtonBar,
    pub toasts: Vec<(Instant, bool, String)>,
    pub brand_icon: Option<egui::TextureHandle>,
    pub last_geom_save: Instant,
    pub ports_timer_active: bool,
    scan_tx: Sender<ScanCmd>,
    scan_rx: Arc<Mutex<Receiver<PortSnapshot>>>,
}

impl NightRunApp {
    pub fn new(ctx: &egui::Context) -> Self {
        fonts::install(ctx);
        theme::setup(ctx);
        let settings = AppSettings::load();
        apply_current_theme(ctx, &settings);

        let mut filter = FilterState::default();
        filter.dev_only = settings.default_dev_only;
        filter.listening_only = settings.default_listening_only;
        filter.pinned_ports = settings.pinned_ports.clone();

        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (snap_tx, snap_rx) = mpsc::channel();
        let initial_interval = settings.refresh_interval;
        let bg_ctx = ctx.clone();

        thread::spawn(move || {
            let mut scanner = PortScanner::new();
            let mut interval = initial_interval;
            let mut active = false;
            let mut burst_until: Option<Instant> = None;
            let wake = || {
                bg_ctx.request_repaint();
                bg_ctx.request_repaint_of(auto_hud::auto_hud_viewport_id());
            };
            // Perform initial scan immediately.
            let _ = snap_tx.send(scanner.scan());
            wake();

            loop {
                let burst_active = burst_until.is_some_and(|u| Instant::now() < u);
                if !burst_active {
                    burst_until = None;
                }
                let wait = if burst_active {
                    Duration::from_millis(300)
                } else if active {
                    interval
                        .millis()
                        .map(Duration::from_millis)
                        .unwrap_or(Duration::from_secs(3600))
                } else {
                    Duration::from_secs(3600)
                };
                match cmd_rx.recv_timeout(wait) {
                    Ok(ScanCmd::ScanNow) => {
                        let _ = snap_tx.send(scanner.scan());
                        wake();
                    }
                    Ok(ScanCmd::Burst(dur)) => {
                        let next_until = Instant::now() + dur;
                        burst_until = Some(match burst_until {
                            Some(prev) => prev.max(next_until),
                            None => next_until,
                        });
                        let _ = snap_tx.send(scanner.scan());
                        wake();
                    }
                    Ok(ScanCmd::SetInterval(next)) => {
                        interval = next;
                    }
                    Ok(ScanCmd::SetActive(next_active)) => {
                        let became_active = !active && next_active;
                        active = next_active;
                        if became_active && interval != RefreshInterval::Paused {
                            let _ = snap_tx.send(scanner.scan());
                            wake();
                        }
                    }
                    Ok(ScanCmd::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if burst_active || (active && interval != RefreshInterval::Paused) {
                            let _ = snap_tx.send(scanner.scan());
                            wake();
                        }
                    }
                }
            }
        });

        let services = config::load_services();
        let services_view_cfg = config::load_services_view();
        let mut hotkey_mgr = GlobalHotkeyManager::new();
        let _ = hotkey_mgr.apply(
            ctx,
            settings.global_hotkey_enabled,
            &settings.global_hotkey,
        );
        let saved_full_window_size = settings.window_size;
        let mini_hud_start = settings.mini_hud_mode;

        let service_mgr = Arc::new(Mutex::new(ServiceManager::new()));
        let scan_rx = Arc::new(Mutex::new(snap_rx));
        let auto_hud = auto_hud::AutoHudWatcher::new();
        if let Ok(mut s) = auto_hud.shared.lock() {
            s.service_mgr = Some(Arc::clone(&service_mgr));
            s.scan_rx = Some(Arc::clone(&scan_rx));
            s.scan_tx = Some(cmd_tx.clone());
        }

        let mut launcher = LauncherIndex::load();
        launcher.refresh(ctx, &services);

        Self {
            ctx: ctx.clone(),
            settings,
            settings_modal: SettingsModal::default(),
            theme_browser: ThemeBrowserState::new(),
            theme_picker: None,
            command_palette: None,
            quick_open: None,
            launcher,
            confirm_kill: None,
            confirm_delete: None,
            service_dialog: None,
            group_dialog: None,
            import_dialog: None,
            quick_scan: Default::default(),
            process_explorer: None,
            chord_k_until: None,
            active_view: ActiveView::Services,
            snapshot: PortSnapshot::default(),
            filter,
            focus_search: false,
            selected_key: None,
            proc_history: HashMap::new(),
            ram_ui: RamUiState::default(),
            hotkey_mgr,
            saved_full_window_size,
            mini_hud_applied: !mini_hud_start,
            mini_hud_state: mini_hud::MiniHudState::default(),
            mini_hud_sync_frames: 0,
            auto_hud,
            services,
            service_mgr,
            services_ui: ServicesUiState::with_view(services_view_cfg),
            button_bar: button_bar::ButtonBar::load(),
            toasts: Vec::new(),
            brand_icon: load_brand_texture(ctx),
            last_geom_save: Instant::now(),
            ports_timer_active: false,
            scan_tx: cmd_tx,
            scan_rx,
        }
    }

    pub fn poll_background(&mut self, _ctx: &egui::Context) {
        if let Ok(mut s) = self.auto_hud.shared.lock()
            && let Some(hud_snap) = s.hud_drained_snapshot.take()
        {
            self.snapshot = hud_snap;
        }
        let received: Vec<PortSnapshot> = if let Ok(rx) = self.scan_rx.lock() {
            rx.try_iter().collect()
        } else {
            Vec::new()
        };
        for mut next in received {
            let now_ms = chrono::Local::now().timestamp_millis();
            let prev = if self.snapshot.scanned_at.is_some() {
                Some(&self.snapshot)
            } else {
                None
            };
            filter::mark_new_ports(prev, &mut next, now_ms, NEW_PORT_HIGHLIGHT_MS);

            // Record CPU / RAM sparkline history for every process owning a socket or currently selected.
            let mut tracked = std::collections::HashSet::new();
            for e in &next.entries {
                tracked.insert(e.pid);
            }
            if let Some(sel) = &self.selected_key {
                tracked.insert(sel.pid);
            }
            self.proc_history.retain(|pid, _| next.processes.contains_key(pid));
            for pid in tracked {
                if let Some(info) = next.processes.get(&pid) {
                    let buf = self.proc_history.entry(pid).or_default();
                    if buf.len() >= SAMPLE_HISTORY_LIMIT {
                        buf.pop_front();
                    }
                    buf.push_back(ProcessSample {
                        cpu_percent: info.cpu_percent,
                        memory_mb: info.memory_mb,
                    });
                }
            }

            self.snapshot = next;
        }

        if let Ok(mut mgr) = self.service_mgr.lock() {
            mgr.poll(&self.services, &self.snapshot);
        }

        if self.hotkey_mgr.poll_triggered() {
            // In Mini-HUD mode the hotkey switches straight to the full view.
            if self.settings.mini_hud_mode {
                self.settings.mini_hud_mode = false;
                self.settings.save();
                self.apply_mini_hud_viewport(_ctx);
            }
            _ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            _ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            _ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    pub fn apply_mini_hud_viewport(&mut self, ctx: &egui::Context) {
        if self.settings.mini_hud_mode {
            let (is_max, outer_rect) = ctx.input(|i| {
                let vp = i.viewport();
                (vp.maximized.unwrap_or(false), vp.outer_rect)
            });
            if !is_max {
                if let Some(rect) = outer_rect
                    && rect.width() > 450.0
                {
                    self.saved_full_window_size = Some([rect.width(), rect.height()]);
                }
            }
            self.mini_hud_state.reset_collapsed();
            // Keep Mini-HUD at exact 1:1 scale so InnerSize and pointer hit-testing match cleanly.
            ctx.set_zoom_factor(1.0);
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
                mini_hud::MINI_HUD_ICON_SIZE[0],
                mini_hud::MINI_HUD_ICON_SIZE[1],
            )));
            ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                mini_hud::MINI_HUD_ICON_SIZE[0],
                mini_hud::MINI_HUD_ICON_SIZE[1],
            )));
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                if self.settings.mini_hud_always_on_top {
                    egui::WindowLevel::AlwaysOnTop
                } else {
                    egui::WindowLevel::Normal
                },
            ));
            // Re-sync InnerSize after Win32 removes the titlebar so client/pointer coords match.
            self.mini_hud_sync_frames = 3;
        } else {
            ctx.set_zoom_factor(self.settings.ui_scale.clamp(0.80, 1.50));
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
                860.0, 520.0,
            )));
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::Normal,
            ));
            let [w, h] = self.saved_full_window_size.unwrap_or([1280.0, 800.0]);
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
            if self.settings.window_maximized {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
            self.mini_hud_sync_frames = 0;
        }
        self.mini_hud_applied = true;
    }

    pub fn trigger_scan(&self) {
        let _ = self.scan_tx.send(ScanCmd::ScanNow);
    }

    pub fn trigger_scan_burst(&self, dur: Duration) {
        let _ = self.scan_tx.send(ScanCmd::Burst(dur));
    }

    pub fn set_ports_timer_active(&mut self, active: bool) {
        if self.ports_timer_active != active {
            self.ports_timer_active = active;
            let _ = self.scan_tx.send(ScanCmd::SetActive(active));
        }
    }

    pub fn set_refresh_interval(&mut self, interval: RefreshInterval) {
        self.settings.refresh_interval = interval;
        self.settings.save();
        let _ = self.scan_tx.send(ScanCmd::SetInterval(interval));
        if interval != RefreshInterval::Paused {
            self.trigger_scan();
        }
    }

    pub fn toggle_pause(&mut self) {
        let next = if self.settings.refresh_interval == RefreshInterval::Paused {
            RefreshInterval::Normal2s
        } else {
            RefreshInterval::Paused
        };
        self.set_refresh_interval(next);
    }

    pub fn apply_theme(&self, ctx: &egui::Context) {
        apply_current_theme(ctx, &self.settings);
    }

    pub fn open_theme_store(&mut self, ctx: &egui::Context) {
        if self.theme_browser.open {
            self.close_themes_browser(ctx);
        } else {
            self.theme_browser.open = true;
        }
    }

    pub fn close_themes_browser(&mut self, ctx: &egui::Context) {
        self.theme_browser.open = false;
        if self.theme_browser.live_preview && self.theme_browser.live_preview_dirty {
            self.theme_browser.live_preview_dirty = false;
            self.apply_theme(ctx);
        }
    }

    pub fn modal_open(&self) -> bool {
        self.settings_modal.open
            || self.command_palette.is_some()
            || self.quick_open.is_some()
            || self.theme_picker.is_some()
            || self.confirm_kill.is_some()
            || self.confirm_delete.is_some()
            || self.service_dialog.is_some()
            || self.group_dialog.is_some()
            || self.import_dialog.is_some()
            || self.process_explorer.is_some()
            || self.button_bar.editing()
    }

    pub fn toast(&mut self, is_err: bool, msg: impl Into<String>) {
        self.toasts.push((Instant::now(), is_err, msg.into()));
        if self.toasts.len() > 5 {
            self.toasts.remove(0);
        }
    }
}

impl eframe::App for NightRunApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }
}

impl Drop for NightRunApp {
    fn drop(&mut self) {
        let _ = self.scan_tx.send(ScanCmd::Shutdown);
        if let Ok(mut mgr) = self.service_mgr.lock() {
            mgr.stop_all(&self.snapshot);
        }
    }
}

fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn load_brand_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let icon = load_app_icon()?;
    let color_img = egui::ColorImage::from_rgba_unmultiplied(
        [icon.width as usize, icon.height as usize],
        &icon.rgba,
    );
    Some(ctx.load_texture("nightrun_brand_icon", color_img, egui::TextureOptions::LINEAR))
}

fn main() -> eframe::Result<()> {
    let settings = AppSettings::load();
    let mut viewport = if settings.mini_hud_mode {
        let mut vp = egui::ViewportBuilder::default()
            .with_inner_size(mini_hud::MINI_HUD_ICON_SIZE)
            .with_min_inner_size(mini_hud::MINI_HUD_ICON_SIZE)
            .with_decorations(false)
            .with_resizable(false)
            .with_title("NightRun");
        if settings.mini_hud_always_on_top {
            vp = vp.with_always_on_top();
        }
        vp
    } else {
        let initial_size = settings.window_size.unwrap_or([1380.0, 860.0]);
        let mut vp = egui::ViewportBuilder::default()
            .with_inner_size([initial_size[0].max(640.0), initial_size[1].max(420.0)])
            .with_min_inner_size([860.0, 520.0])
            .with_title("NightRun");
        if let Some(pos) = settings.window_pos {
            vp = vp.with_position([pos[0], pos[1]]);
        }
        if settings.window_maximized {
            vp = vp.with_maximized(true);
        }
        vp
    };
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "NightRun",
        options,
        Box::new(|cc| Ok(Box::new(NightRunApp::new(&cc.egui_ctx)))),
    )
}
