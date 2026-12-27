//! Background watcher and shared state for Auto Mini-HUD.
//!
//! Uses a secondary deferred egui viewport so the HUD stays alive and
//! interactive even when the main window is minimized on Windows.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nightrun_core::model::{DevServiceConfig, PortSnapshot, ServiceGroupMeta};
use nightrun_core::services::ServiceManager;

use crate::mini_hud::{MiniHudAction, MiniHudState};

pub const AUTO_HUD_VIEWPORT_STR: &str = "nightrun_auto_hud";

pub fn auto_hud_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of(AUTO_HUD_VIEWPORT_STR)
}

#[derive(Default)]
pub struct AutoHudShared {
    pub visible: bool,
    pub root_hwnd: isize,
    pub sync_frames: u8,
    pub hud_state: MiniHudState,
    pub snapshot: PortSnapshot,
    pub hud_drained_snapshot: Option<PortSnapshot>,
    pub services: Vec<DevServiceConfig>,
    pub pinned_ports: HashSet<u16>,
    pub hidden_services: HashSet<String>,
    pub group_meta: HashMap<String, ServiceGroupMeta>,
    pub service_mgr: Option<Arc<Mutex<ServiceManager>>>,
    pub scan_rx: Option<Arc<Mutex<Receiver<PortSnapshot>>>>,
    pub(crate) scan_tx: Option<Sender<crate::ScanCmd>>,
    pub pending_actions: Vec<MiniHudAction>,
    pub running_count: usize,
    /// False when there is nothing to show; the HUD then stays off screen.
    pub has_content: bool,
}

pub struct AutoHudWatcher {
    pub shared: Arc<Mutex<AutoHudShared>>,
    enabled: Arc<AtomicBool>,
    root_hwnd: Arc<AtomicIsize>,
    started: bool,
}

impl AutoHudWatcher {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Mutex::new(AutoHudShared::default())),
            enabled: Arc::new(AtomicBool::new(false)),
            root_hwnd: Arc::new(AtomicIsize::new(0)),
            started: false,
        }
    }

    pub fn ensure_started(&mut self, ctx: &egui::Context) {
        if self.root_hwnd.load(Ordering::Relaxed) == 0 {
            let hwnd = find_root_hwnd();
            if hwnd != 0 {
                self.root_hwnd.store(hwnd, Ordering::Relaxed);
                if let Ok(mut s) = self.shared.lock() {
                    s.root_hwnd = hwnd;
                }
            }
        }
        if self.started {
            return;
        }
        self.started = true;

        let shared = Arc::clone(&self.shared);
        let enabled = Arc::clone(&self.enabled);
        let root_hwnd = Arc::clone(&self.root_hwnd);
        let bg_ctx = ctx.clone();

        std::thread::Builder::new()
            .name("nightrun-autohud".into())
            .spawn(move || watcher_loop(bg_ctx, shared, enabled, root_hwnd))
            .ok();
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
        if !on {
            if let Ok(mut s) = self.shared.lock() {
                s.visible = false;
            }
        }
    }

    pub fn is_visible(&self) -> bool {
        self.shared.lock().map(|s| s.visible).unwrap_or(false)
    }

    pub fn restore_root_window(&self) {
        let hwnd = self.root_hwnd.load(Ordering::Relaxed);
        if hwnd != 0 {
            restore_hwnd(hwnd);
        }
    }
}

fn watcher_loop(
    ctx: egui::Context,
    shared: Arc<Mutex<AutoHudShared>>,
    enabled: Arc<AtomicBool>,
    root_hwnd: Arc<AtomicIsize>,
) {
    let hud_id = auto_hud_viewport_id();
    let mut unfocused_since: Option<Instant> = None;
    let mut last_visible = false;
    let mut last_repaint = Instant::now();

    loop {
        std::thread::sleep(Duration::from_millis(120));

        if !enabled.load(Ordering::Relaxed) {
            unfocused_since = None;
            if last_visible {
                last_visible = false;
                if let Ok(mut s) = shared.lock() {
                    s.visible = false;
                }
                ctx.send_viewport_cmd_to(hud_id, egui::ViewportCommand::Visible(false));
                ctx.request_repaint_of(hud_id);
            }
            continue;
        }

        let has_content = shared.lock().map(|s| s.has_content).unwrap_or(false);
        if !has_content {
            unfocused_since = None;
            if last_visible {
                last_visible = false;
                if let Ok(mut s) = shared.lock() {
                    s.visible = false;
                }
                ctx.send_viewport_cmd_to(hud_id, egui::ViewportCommand::Visible(false));
                ctx.request_repaint_of(hud_id);
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            continue;
        }

        let hwnd = root_hwnd.load(Ordering::Relaxed);
        if hwnd == 0 {
            continue;
        }

        let (minimized, root_focused, our_process_fg) = query_window_state(hwnd);

        let desired = if minimized {
            unfocused_since = None;
            true
        } else if !our_process_fg {
            if last_visible {
                true
            } else {
                let since = unfocused_since.get_or_insert_with(Instant::now);
                since.elapsed() >= Duration::from_millis(250)
            }
        } else if root_focused {
            unfocused_since = None;
            false
        } else {
            // Another NightRun window (e.g. the HUD itself) is focused.
            last_visible
        };

        if desired != last_visible {
            last_visible = desired;
            if let Ok(mut s) = shared.lock() {
                s.visible = desired;
                if desired {
                    s.sync_frames = 3;
                    s.hud_state.reset_collapsed();
                    if let Some(tx) = &s.scan_tx {
                        let _ = tx.send(crate::ScanCmd::SetActive(true));
                        let _ = tx.send(crate::ScanCmd::ScanNow);
                    }
                }
            }
            ctx.send_viewport_cmd_to(hud_id, egui::ViewportCommand::Visible(desired));
            ctx.request_repaint_of(hud_id);
            if !desired {
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            last_repaint = Instant::now();
        } else if desired {
            // Keep the HUD alive (spinner / uptime) even while ROOT is minimized.
            let interval = if minimized {
                Duration::from_millis(250)
            } else {
                Duration::from_millis(500)
            };
            if last_repaint.elapsed() >= interval {
                ctx.request_repaint_of(hud_id);
                last_repaint = Instant::now();
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn EnumThreadWindows(
            dw_thread_id: u32,
            lpfn: unsafe extern "system" fn(isize, isize) -> i32,
            l_param: isize,
        ) -> i32;
        pub fn IsWindowVisible(hwnd: isize) -> i32;
        pub fn GetWindowTextLengthW(hwnd: isize) -> i32;
        pub fn IsIconic(hwnd: isize) -> i32;
        pub fn GetForegroundWindow() -> isize;
        pub fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
        pub fn ShowWindow(hwnd: isize, n_cmd_show: i32) -> i32;
        pub fn SetForegroundWindow(hwnd: isize) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetCurrentThreadId() -> u32;
        pub fn GetCurrentProcessId() -> u32;
    }

    pub const SW_RESTORE: i32 = 9;
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn enum_thread_cb(hwnd: isize, l_param: isize) -> i32 {
    unsafe {
        if win32::IsWindowVisible(hwnd) != 0 && win32::GetWindowTextLengthW(hwnd) > 0 {
            let out = l_param as *mut isize;
            *out = hwnd;
            return 0;
        }
        1
    }
}

#[cfg(target_os = "windows")]
fn find_root_hwnd() -> isize {
    let mut found: isize = 0;
    unsafe {
        let tid = win32::GetCurrentThreadId();
        win32::EnumThreadWindows(tid, enum_thread_cb, (&raw mut found) as isize);
    }
    found
}

#[cfg(not(target_os = "windows"))]
fn find_root_hwnd() -> isize {
    0
}

#[cfg(target_os = "windows")]
fn query_window_state(root_hwnd: isize) -> (bool, bool, bool) {
    unsafe {
        let minimized = win32::IsIconic(root_hwnd) != 0;
        let fg = win32::GetForegroundWindow();
        let root_focused = fg == root_hwnd;
        let mut fg_pid: u32 = 0;
        if fg != 0 {
            win32::GetWindowThreadProcessId(fg, &raw mut fg_pid);
        }
        let our_pid = win32::GetCurrentProcessId();
        let our_process_fg = fg != 0 && fg_pid == our_pid;
        (minimized, root_focused, our_process_fg)
    }
}

#[cfg(not(target_os = "windows"))]
fn query_window_state(_root_hwnd: isize) -> (bool, bool, bool) {
    (false, true, true)
}

#[cfg(target_os = "windows")]
pub fn restore_hwnd(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        if win32::IsIconic(hwnd) != 0 {
            win32::ShowWindow(hwnd, win32::SW_RESTORE);
        }
        win32::SetForegroundWindow(hwnd);
    }
}

#[cfg(not(target_os = "windows"))]
pub fn restore_hwnd(_hwnd: isize) {}
