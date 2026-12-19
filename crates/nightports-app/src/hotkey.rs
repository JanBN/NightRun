//! Windows global hotkey registration and background message loop.
//! Allows summoning/focusing NightPorts from anywhere with a configurable shortcut
//! (e.g. `Ctrl+Alt+P`). Gracefully no-ops on non-Windows platforms.

use std::fmt;
use std::sync::mpsc::{self, Receiver, Sender};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeySpec {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Windows Virtual-Key code (`VK_*`).
    pub vk: u32,
    pub key_label: String,
}

impl HotkeySpec {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut win = false;
        let mut key_token: Option<&str> = None;

        for part in trimmed.split('+') {
            let tok = part.trim();
            if tok.is_empty() {
                continue;
            }
            match tok.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "alt" | "option" => alt = true,
                "shift" => shift = true,
                "win" | "super" | "meta" | "cmd" => win = true,
                _ => {
                    if key_token.is_some() {
                        return None;
                    }
                    key_token = Some(tok);
                }
            }
        }

        let key_str = key_token?;
        let (vk, key_label) = parse_vk(key_str)?;
        Some(Self {
            ctrl,
            alt,
            shift,
            win,
            vk,
            key_label,
        })
    }

    #[cfg(target_os = "windows")]
    pub fn win_modifiers(&self) -> u32 {
        const MOD_ALT: u32 = 0x0001;
        const MOD_CONTROL: u32 = 0x0002;
        const MOD_SHIFT: u32 = 0x0004;
        const MOD_WIN: u32 = 0x0008;
        const MOD_NOREPEAT: u32 = 0x4000;

        let mut mods = MOD_NOREPEAT;
        if self.alt {
            mods |= MOD_ALT;
        }
        if self.ctrl {
            mods |= MOD_CONTROL;
        }
        if self.shift {
            mods |= MOD_SHIFT;
        }
        if self.win {
            mods |= MOD_WIN;
        }
        mods
    }
}

impl fmt::Display for HotkeySpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts: Vec<&str> = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.win {
            parts.push("Win");
        }
        parts.push(&self.key_label);
        f.write_str(&parts.join("+"))
    }
}

fn parse_vk(raw: &str) -> Option<(u32, String)> {
    let upper = raw.to_ascii_uppercase();
    if upper.len() == 1 {
        let ch = upper.as_bytes()[0];
        if ch.is_ascii_uppercase() || ch.is_ascii_digit() {
            return Some((ch as u32, upper));
        }
    }
    if let Some(num_str) = upper.strip_prefix('F')
        && let Ok(n) = num_str.parse::<u32>()
        && (1..=12).contains(&n)
    {
        return Some((0x70 + (n - 1), format!("F{n}")));
    }
    match upper.as_str() {
        "SPACE" => Some((0x20, "Space".to_string())),
        "TAB" => Some((0x09, "Tab".to_string())),
        "ENTER" | "RETURN" => Some((0x0D, "Enter".to_string())),
        "ESC" | "ESCAPE" => Some((0x1B, "Esc".to_string())),
        "INSERT" | "INS" => Some((0x2D, "Insert".to_string())),
        "DELETE" | "DEL" => Some((0x2E, "Delete".to_string())),
        "HOME" => Some((0x24, "Home".to_string())),
        "END" => Some((0x23, "End".to_string())),
        "PAGEUP" | "PGUP" => Some((0x21, "PageUp".to_string())),
        "PAGEDOWN" | "PGDN" => Some((0x22, "PageDown".to_string())),
        _ => None,
    }
}

/// Convert an `egui::Key` (used when recording a shortcut in Settings) into a label string.
pub fn egui_key_to_label(key: egui::Key) -> Option<&'static str> {
    use egui::Key;
    match key {
        Key::A => Some("A"),
        Key::B => Some("B"),
        Key::C => Some("C"),
        Key::D => Some("D"),
        Key::E => Some("E"),
        Key::F => Some("F"),
        Key::G => Some("G"),
        Key::H => Some("H"),
        Key::I => Some("I"),
        Key::J => Some("J"),
        Key::K => Some("K"),
        Key::L => Some("L"),
        Key::M => Some("M"),
        Key::N => Some("N"),
        Key::O => Some("O"),
        Key::P => Some("P"),
        Key::Q => Some("Q"),
        Key::R => Some("R"),
        Key::S => Some("S"),
        Key::T => Some("T"),
        Key::U => Some("U"),
        Key::V => Some("V"),
        Key::W => Some("W"),
        Key::X => Some("X"),
        Key::Y => Some("Y"),
        Key::Z => Some("Z"),
        Key::Num0 => Some("0"),
        Key::Num1 => Some("1"),
        Key::Num2 => Some("2"),
        Key::Num3 => Some("3"),
        Key::Num4 => Some("4"),
        Key::Num5 => Some("5"),
        Key::Num6 => Some("6"),
        Key::Num7 => Some("7"),
        Key::Num8 => Some("8"),
        Key::Num9 => Some("9"),
        Key::F1 => Some("F1"),
        Key::F2 => Some("F2"),
        Key::F3 => Some("F3"),
        Key::F4 => Some("F4"),
        Key::F5 => Some("F5"),
        Key::F6 => Some("F6"),
        Key::F7 => Some("F7"),
        Key::F8 => Some("F8"),
        Key::F9 => Some("F9"),
        Key::F10 => Some("F10"),
        Key::F11 => Some("F11"),
        Key::F12 => Some("F12"),
        Key::Space => Some("Space"),
        Key::Tab => Some("Tab"),
        Key::Enter => Some("Enter"),
        Key::Home => Some("Home"),
        Key::End => Some("End"),
        Key::Insert => Some("Insert"),
        Key::Delete => Some("Delete"),
        Key::PageUp => Some("PageUp"),
        Key::PageDown => Some("PageDown"),
        _ => None,
    }
}

pub struct GlobalHotkeyManager {
    pressed_rx: Receiver<()>,
    pressed_tx: Sender<()>,
    #[cfg(target_os = "windows")]
    thread_id: Option<u32>,
    #[cfg(target_os = "windows")]
    join_handle: Option<std::thread::JoinHandle<()>>,
    pub last_error: Option<String>,
    active_shortcut: Option<String>,
}

impl GlobalHotkeyManager {
    pub fn new() -> Self {
        let (pressed_tx, pressed_rx) = mpsc::channel();
        Self {
            pressed_rx,
            pressed_tx,
            #[cfg(target_os = "windows")]
            thread_id: None,
            #[cfg(target_os = "windows")]
            join_handle: None,
            last_error: None,
            active_shortcut: None,
        }
    }

    /// Returns true if the global hotkey was pressed since the last call.
    pub fn poll_triggered(&self) -> bool {
        let mut fired = false;
        while self.pressed_rx.try_recv().is_ok() {
            fired = true;
        }
        fired
    }

    /// Apply desired hotkey state (register, re-register, or unregister).
    pub fn apply(&mut self, ctx: &egui::Context, enabled: bool, shortcut: &str) -> Result<(), String> {
        self.unregister();
        if !enabled || shortcut.trim().is_empty() {
            self.last_error = None;
            self.active_shortcut = None;
            return Ok(());
        }

        let spec = HotkeySpec::parse(shortcut)
            .ok_or_else(|| format!("Invalid hotkey format: '{shortcut}' (use e.g. Ctrl+Alt+P)"))?;
        let canonical = spec.to_string();

        #[cfg(target_os = "windows")]
        {
            let (status_tx, status_rx) = mpsc::channel::<Result<u32, String>>();
            let pressed_tx = self.pressed_tx.clone();
            let bg_ctx = ctx.clone();
            let handle = std::thread::Builder::new()
                .name("nightports-hotkey".to_string())
                .spawn(move || win32_hotkey_loop(spec, status_tx, pressed_tx, bg_ctx))
                .map_err(|e| format!("Failed to spawn hotkey thread: {e}"))?;

            match status_rx.recv() {
                Ok(Ok(tid)) => {
                    self.thread_id = Some(tid);
                    self.join_handle = Some(handle);
                    self.active_shortcut = Some(canonical);
                    self.last_error = None;
                    Ok(())
                }
                Ok(Err(err)) => {
                    let _ = handle.join();
                    self.last_error = Some(err.clone());
                    self.active_shortcut = None;
                    Err(err)
                }
                Err(_) => {
                    let _ = handle.join();
                    let err = "Hotkey thread exited unexpectedly.".to_string();
                    self.last_error = Some(err.clone());
                    self.active_shortcut = None;
                    Err(err)
                }
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = (ctx, spec);
            self.active_shortcut = Some(canonical);
            self.last_error = None;
            Ok(())
        }
    }

    pub fn unregister(&mut self) {
        #[cfg(target_os = "windows")]
        {
            if let Some(tid) = self.thread_id.take() {
                const WM_QUIT: u32 = 0x0012;
                unsafe {
                    win32::PostThreadMessageW(tid, WM_QUIT, 0, 0);
                }
            }
            if let Some(handle) = self.join_handle.take() {
                let _ = handle.join();
            }
        }
        self.active_shortcut = None;
    }

    pub fn active_shortcut(&self) -> Option<&str> {
        self.active_shortcut.as_deref()
    }
}

impl Drop for GlobalHotkeyManager {
    fn drop(&mut self) {
        self.unregister();
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    #[repr(C)]
    pub struct Point {
        pub x: i32,
        pub y: i32,
    }

    #[repr(C)]
    pub struct Msg {
        pub hwnd: isize,
        pub message: u32,
        pub w_param: usize,
        pub l_param: isize,
        pub time: u32,
        pub pt: Point,
        pub l_private: u32,
    }

    pub const WM_HOTKEY: u32 = 0x0312;

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn RegisterHotKey(h_wnd: isize, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        pub fn UnregisterHotKey(h_wnd: isize, id: i32) -> i32;
        pub fn GetMessageW(lp_msg: *mut Msg, h_wnd: isize, w_msg_filter_min: u32, w_msg_filter_max: u32) -> i32;
        pub fn PeekMessageW(
            lp_msg: *mut Msg,
            h_wnd: isize,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
            w_remove_msg: u32,
        ) -> i32;
        pub fn PostThreadMessageW(id_thread: u32, msg: u32, w_param: usize, l_param: isize) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetCurrentThreadId() -> u32;
        pub fn GetLastError() -> u32;
    }
}

#[cfg(target_os = "windows")]
fn win32_hotkey_loop(
    spec: HotkeySpec,
    status_tx: Sender<Result<u32, String>>,
    pressed_tx: Sender<()>,
    ctx: egui::Context,
) {
    const HOTKEY_ID: i32 = 0x4E50; // "NP"
    const PM_NOREMOVE: u32 = 0;

    unsafe {
        // Ensure a thread message queue exists before returning thread id.
        let mut msg: win32::Msg = std::mem::zeroed();
        win32::PeekMessageW(&mut msg, 0, 0, 0, PM_NOREMOVE);

        let tid = win32::GetCurrentThreadId();
        let ok = win32::RegisterHotKey(0, HOTKEY_ID, spec.win_modifiers(), spec.vk);
        if ok == 0 {
            let code = win32::GetLastError();
            let reason = if code == 1409 {
                format!("Hotkey '{spec}' is already registered by another app.")
            } else {
                format!("Failed to register '{spec}' (Win32 error {code}).")
            };
            let _ = status_tx.send(Err(reason));
            return;
        }

        let _ = status_tx.send(Ok(tid));

        loop {
            let ret = win32::GetMessageW(&mut msg, 0, 0, 0);
            if ret <= 0 {
                break;
            }
            if msg.message == win32::WM_HOTKEY && msg.w_param == HOTKEY_ID as usize {
                let _ = pressed_tx.send(());
                ctx.request_repaint();
            }
        }

        win32::UnregisterHotKey(0, HOTKEY_ID);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_hotkeys() {
        let s = HotkeySpec::parse("ctrl+alt+p").unwrap();
        assert!(s.ctrl && s.alt && !s.shift && !s.win);
        assert_eq!(s.vk, b'P' as u32);
        assert_eq!(s.to_string(), "Ctrl+Alt+P");

        let f = HotkeySpec::parse("Shift + F9").unwrap();
        assert!(f.shift && !f.ctrl && !f.alt && !f.win);
        assert_eq!(f.vk, 0x78);
        assert_eq!(f.to_string(), "Shift+F9");
    }

    #[test]
    fn rejects_invalid_hotkeys() {
        assert!(HotkeySpec::parse("").is_none());
        assert!(HotkeySpec::parse("Ctrl+Alt").is_none());
        assert!(HotkeySpec::parse("Ctrl+A+B").is_none());
    }
}
