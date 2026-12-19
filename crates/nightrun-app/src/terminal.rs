//! Embedded interactive terminal powered by native Windows ConPTY (`portable-pty`)
//! and VT100/ANSI screen emulation (`vt100`).
use std::collections::HashMap;
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use egui::{
    Align, Color32, CursorIcon, Event, EventFilter, FontId, Frame, Key, Layout, Margin,
    Modifiers, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::fonts::semibold;
use crate::theme::{Palette, Radius};
use crate::widgets::{self, Icon};

const SCROLLBACK_LINES: usize = 2000;
const MIN_DRAWER_H: f32 = 120.0;
const DEFAULT_DRAWER_H: f32 = 260.0;
const DEFAULT_COLS: u16 = 100;
const DEFAULT_ROWS: u16 = 24;
const TERM_FONT_SIZE: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalShell {
    PowerShell,
    Pwsh,
    Cmd,
}

impl TerminalShell {
    pub fn label(self) -> &'static str {
        match self {
            TerminalShell::PowerShell => "PowerShell",
            TerminalShell::Pwsh => "pwsh",
            TerminalShell::Cmd => "cmd",
        }
    }

    pub fn program(self) -> &'static str {
        match self {
            TerminalShell::PowerShell => "powershell.exe",
            TerminalShell::Pwsh => "pwsh.exe",
            TerminalShell::Cmd => "cmd.exe",
        }
    }

    pub fn args(self) -> &'static [&'static str] {
        match self {
            TerminalShell::PowerShell | TerminalShell::Pwsh => &["-NoLogo"],
            TerminalShell::Cmd => &[],
        }
    }

    pub fn clear_command(self) -> &'static [u8] {
        match self {
            TerminalShell::PowerShell | TerminalShell::Pwsh => b"Clear-Host\r",
            TerminalShell::Cmd => b"cls\r",
        }
    }

    pub fn available_shells() -> Vec<TerminalShell> {
        let mut out = Vec::with_capacity(3);
        if executable_exists("pwsh.exe") {
            out.push(TerminalShell::Pwsh);
        }
        out.push(TerminalShell::PowerShell);
        out.push(TerminalShell::Cmd);
        out
    }

    pub fn default_shell() -> TerminalShell {
        if executable_exists("pwsh.exe") {
            TerminalShell::Pwsh
        } else {
            TerminalShell::PowerShell
        }
    }
}

fn executable_exists(name: &str) -> bool {
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            if dir.join(name).is_file() {
                return true;
            }
        }
    }
    false
}

fn nz(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v.max(1)).unwrap()
}

/// Reply to VT100/ConPTY device queries (`\x1b[6n`, `\x1b[5n`, `\x1b[c`, `\x1b[0c`).
/// Without responding to `\x1b[6n`, Windows ConPTY blocks output indefinitely!
fn respond_to_terminal_queries(
    tail: &mut Vec<u8>,
    chunk: &[u8],
    cursor_pos: (u16, u16),
    writer: &Arc<Mutex<Box<dyn Write + Send>>>,
) {
    let tail_len = tail.len();
    let mut combined = Vec::with_capacity(tail_len + chunk.len());
    combined.extend_from_slice(tail);
    combined.extend_from_slice(chunk);

    let mut replies: Vec<Vec<u8>> = Vec::new();
    let mut i = 0;
    while i + 2 < combined.len() {
        if combined[i] == 0x1b && combined[i + 1] == b'[' {
            let rest = &combined[i + 2..];
            if rest.starts_with(b"6n") && i + 4 > tail_len {
                replies.push(format!("\x1b[{};{}R", cursor_pos.0 + 1, cursor_pos.1 + 1).into_bytes());
                i += 4;
                continue;
            }
            if rest.starts_with(b"5n") && i + 4 > tail_len {
                replies.push(b"\x1b[0n".to_vec());
                i += 4;
                continue;
            }
            if rest.starts_with(b"0c") && i + 4 > tail_len {
                replies.push(b"\x1b[?62;c".to_vec());
                i += 4;
                continue;
            }
            if rest.starts_with(b"c") && i + 3 > tail_len {
                replies.push(b"\x1b[?62;c".to_vec());
                i += 3;
                continue;
            }
        }
        i += 1;
    }

    tail.clear();
    let keep = combined.len().min(8);
    tail.extend_from_slice(&combined[combined.len() - keep..]);

    if !replies.is_empty()
        && let Ok(mut w) = writer.lock()
    {
        for r in replies {
            let _ = w.write_all(&r);
        }
        let _ = w.flush();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct CellPos {
    row: u16,
    col: u16,
}

pub enum TerminalAction {
    OpenExternal(String),
}

pub struct TerminalSession {
    pub shell: TerminalShell,
    pub working_dir: String,
    parser: Arc<Mutex<vt100::Parser>>,
    master: Box<dyn MasterPty + Send>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Box<dyn Child + Send + Sync>,
    cols: u16,
    rows: u16,
    exited: Arc<AtomicBool>,
    selection: Option<(CellPos, CellPos)>,
    scroll_accum: f32,
}

impl TerminalSession {
    pub fn spawn(
        ctx: &egui::Context,
        shell: TerminalShell,
        working_dir: &str,
    ) -> Result<Self, String> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: DEFAULT_ROWS,
                cols: DEFAULT_COLS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("Failed to open PTY: {e}"))?;

        let mut cmd = CommandBuilder::new(shell.program());
        for arg in shell.args() {
            cmd.arg(arg);
        }

        let trimmed = working_dir.trim();
        let cwd_path = if !trimmed.is_empty() && Path::new(trimmed).is_dir() {
            trimmed.to_string()
        } else {
            std::env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| ".".to_string())
        };
        cmd.cwd(&cwd_path);

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("Failed to launch {}: {e}", shell.label()))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("Failed to clone PTY reader: {e}"))?;
        let writer = Arc::new(Mutex::new(
            pair.master
                .take_writer()
                .map_err(|e| format!("Failed to open PTY writer: {e}"))?,
        ));

        let parser = Arc::new(Mutex::new(vt100::Parser::new(
            nz(DEFAULT_ROWS),
            nz(DEFAULT_COLS),
            SCROLLBACK_LINES,
        )));
        let exited = Arc::new(AtomicBool::new(false));

        let parser_bg = Arc::clone(&parser);
        let writer_bg = Arc::clone(&writer);
        let exited_bg = Arc::clone(&exited);
        let ctx_bg = ctx.clone();

        thread::spawn(move || {
            let mut buf = [0u8; 8192];
            let mut tail: Vec<u8> = Vec::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let chunk = &buf[..n];
                        let cursor_pos = if let Ok(mut p) = parser_bg.lock() {
                            p.process(chunk);
                            p.screen().cursor_position()
                        } else {
                            (0, 0)
                        };
                        respond_to_terminal_queries(&mut tail, chunk, cursor_pos, &writer_bg);
                        ctx_bg.request_repaint();
                    }
                    Err(_) => break,
                }
            }
            exited_bg.store(true, Ordering::Relaxed);
            ctx_bg.request_repaint();
        });

        Ok(Self {
            shell,
            working_dir: cwd_path,
            parser,
            master: pair.master,
            writer,
            child,
            cols: DEFAULT_COLS,
            rows: DEFAULT_ROWS,
            exited,
            selection: None,
            scroll_accum: 0.0,
        })
    }

    pub fn is_alive(&self) -> bool {
        !self.exited.load(Ordering::Relaxed)
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(10);
        let rows = rows.max(2);
        if self.cols == cols && self.rows == rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        if let Ok(mut p) = self.parser.lock() {
            p.set_size(nz(rows), nz(cols));
        }
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        if !self.is_alive() || bytes.is_empty() {
            return;
        }
        if let Ok(mut w) = self.writer.lock()
            && w.write_all(bytes).is_ok()
        {
            let _ = w.flush();
        }
        if let Ok(mut p) = self.parser.lock() {
            p.screen_mut().set_scrollback(0);
        }
    }

    pub fn scroll_by_lines(&mut self, delta_lines: i32) {
        if let Ok(mut p) = self.parser.lock() {
            let cur = p.screen().scrollback();
            let next = if delta_lines > 0 {
                cur.saturating_add(delta_lines as usize)
                    .min(SCROLLBACK_LINES)
            } else {
                cur.saturating_sub(delta_lines.unsigned_abs() as usize)
            };
            p.screen_mut().set_scrollback(next);
        }
    }

    pub fn clear(&mut self) {
        self.selection = None;
        if let Ok(mut p) = self.parser.lock() {
            p.screen_mut().set_scrollback(0);
        }
        self.write_bytes(self.shell.clear_command());
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
        self.exited.store(true, Ordering::Relaxed);
    }

    fn normalized_selection(&self) -> Option<(CellPos, CellPos)> {
        let (a, b) = self.selection?;
        if a == b {
            None
        } else if a < b {
            Some((a, b))
        } else {
            Some((b, a))
        }
    }

    fn selected_text(&self) -> Option<String> {
        let (start, end) = self.normalized_selection()?;
        let guard = self.parser.lock().ok()?;
        let screen = guard.screen();
        let mut out = String::new();
        for row in start.row..=end.row {
            let c_start = if row == start.row { start.col } else { 0 };
            let c_end = if row == end.row {
                end.col
            } else {
                self.cols.saturating_sub(1)
            };
            let mut line = String::new();
            for col in c_start..=c_end {
                if let Some(cell) = screen.cell(row, col) {
                    if cell.is_wide_continuation() {
                        continue;
                    }
                    let txt = cell.contents();
                    if txt.is_empty() {
                        line.push(' ');
                    } else {
                        line.push_str(txt);
                    }
                }
            }
            if row < end.row {
                out.push_str(line.trim_end());
                out.push('\n');
            } else {
                out.push_str(line.trim_end());
            }
        }
        if out.is_empty() { None } else { Some(out) }
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        self.kill();
    }
}

pub struct TerminalManager {
    pub open: bool,
    pub height: f32,
    pub maximized: bool,
    pub preferred_shell: TerminalShell,
    pub pending_focus: bool,
    pub last_error: Option<String>,
    sessions: HashMap<String, TerminalSession>,
    available_shells: Vec<TerminalShell>,
}

impl Default for TerminalManager {
    fn default() -> Self {
        let available_shells = TerminalShell::available_shells();
        let preferred_shell = TerminalShell::default_shell();
        Self {
            open: false,
            height: DEFAULT_DRAWER_H,
            maximized: false,
            preferred_shell,
            pending_focus: false,
            last_error: None,
            sessions: HashMap::new(),
            available_shells,
        }
    }
}

impl TerminalManager {
    pub fn toggle(&mut self, ctx: &egui::Context, service_id: &str, working_dir: &str) {
        if self.open {
            self.open = false;
        } else {
            self.open_for(ctx, service_id, working_dir);
        }
    }

    pub fn open_for(&mut self, ctx: &egui::Context, service_id: &str, working_dir: &str) {
        self.open = true;
        self.pending_focus = true;
        self.ensure_session(ctx, service_id, working_dir);
    }

    pub fn ensure_session(&mut self, ctx: &egui::Context, service_id: &str, working_dir: &str) {
        if !self.sessions.contains_key(service_id) {
            self.spawn_session(ctx, service_id, working_dir, self.preferred_shell);
        }
    }

    pub fn restart_session(
        &mut self,
        ctx: &egui::Context,
        service_id: &str,
        working_dir: &str,
        shell: TerminalShell,
    ) {
        if let Some(mut old) = self.sessions.remove(service_id) {
            old.kill();
        }
        self.preferred_shell = shell;
        self.spawn_session(ctx, service_id, working_dir, shell);
        self.pending_focus = true;
    }

    fn spawn_session(
        &mut self,
        ctx: &egui::Context,
        service_id: &str,
        working_dir: &str,
        shell: TerminalShell,
    ) {
        match TerminalSession::spawn(ctx, shell, working_dir) {
            Ok(session) => {
                self.sessions.insert(service_id.to_string(), session);
                self.last_error = None;
            }
            Err(e) => {
                self.last_error = Some(e);
            }
        }
    }

    pub fn is_alive(&self, service_id: &str) -> bool {
        self.sessions
            .get(service_id)
            .is_some_and(|s| s.is_alive())
    }

    pub fn any_alive(&self) -> bool {
        self.sessions.values().any(|s| s.is_alive())
    }

    pub fn kill_all(&mut self) {
        for (_, mut s) in self.sessions.drain() {
            s.kill();
        }
    }
}

impl Drop for TerminalManager {
    fn drop(&mut self) {
        self.kill_all();
    }
}

fn ansi_color(idx: u8, dark: bool) -> Color32 {
    let palette: [(u8, u8, u8); 16] = if dark {
        [
            (30, 32, 38),    // 0 black
            (235, 97, 108),  // 1 red
            (114, 209, 134), // 2 green
            (232, 193, 112), // 3 yellow
            (103, 168, 248), // 4 blue
            (198, 134, 238), // 5 magenta
            (94, 207, 214),  // 6 cyan
            (204, 210, 218), // 7 white
            (112, 120, 134), // 8 bright black
            (248, 128, 138), // 9 bright red
            (142, 229, 158), // 10 bright green
            (247, 215, 140), // 11 bright yellow
            (136, 192, 255), // 12 bright blue
            (218, 164, 252), // 13 bright magenta
            (130, 229, 235), // 14 bright cyan
            (242, 245, 249), // 15 bright white
        ]
    } else {
        [
            (36, 41, 47),   // 0 black
            (207, 34, 46),  // 1 red
            (26, 127, 55),  // 2 green
            (154, 103, 0),  // 3 yellow
            (9, 105, 218),  // 4 blue
            (130, 80, 223), // 5 magenta
            (27, 124, 131), // 6 cyan
            (110, 119, 129),// 7 white
            (87, 96, 106),  // 8 bright black
            (218, 54, 51),  // 9 bright red
            (31, 136, 61),  // 10 bright green
            (191, 135, 0),  // 11 bright yellow
            (33, 139, 255), // 12 bright blue
            (164, 117, 249),// 13 bright magenta
            (49, 146, 175), // 14 bright cyan
            (31, 35, 40),   // 15 bright white
        ]
    };

    if idx < 16 {
        let (r, g, b) = palette[idx as usize];
        Color32::from_rgb(r, g, b)
    } else if idx < 232 {
        let i = idx - 16;
        let r = i / 36;
        let g = (i % 36) / 6;
        let b = i % 6;
        let chan = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
        Color32::from_rgb(chan(r), chan(g), chan(b))
    } else {
        let gray = 8 + (idx - 232) * 10;
        Color32::from_rgb(gray, gray, gray)
    }
}

fn resolve_color(c: vt100::Color, default: Color32, dark: bool) -> Color32 {
    match c {
        vt100::Color::Default => default,
        vt100::Color::Idx(i) => ansi_color(i, dark),
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
    }
}

fn compact_dir(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.len() <= 42 {
        return trimmed.to_string();
    }
    let parts: Vec<&str> = trimmed.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    if parts.len() >= 3 {
        format!(
            "{}\\…\\{}\\{}",
            parts[0],
            parts[parts.len() - 2],
            parts[parts.len() - 1]
        )
    } else {
        format!("…{}", &trimmed[trimmed.len().saturating_sub(38)..])
    }
}

fn encode_key(key: Key, mods: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    if mods.ctrl && !mods.alt {
        let ctrl_byte = match key {
            Key::A => Some(1),
            Key::B => Some(2),
            Key::C => Some(3),
            Key::D => Some(4),
            Key::E => Some(5),
            Key::F => Some(6),
            Key::G => Some(7),
            Key::H => Some(8),
            Key::I => Some(9),
            Key::J => Some(10),
            Key::K => Some(11),
            Key::L => Some(12),
            Key::M => Some(13),
            Key::N => Some(14),
            Key::O => Some(15),
            Key::P => Some(16),
            Key::Q => Some(17),
            Key::R => Some(18),
            Key::S => Some(19),
            Key::T => Some(20),
            Key::U => Some(21),
            Key::V => Some(22),
            Key::W => Some(23),
            Key::X => Some(24),
            Key::Y => Some(25),
            Key::Z => Some(26),
            Key::OpenBracket => Some(27),
            Key::Backslash => Some(28),
            Key::CloseBracket => Some(29),
            _ => None,
        };
        if let Some(b) = ctrl_byte {
            return Some(vec![b]);
        }
    }

    let bytes: &[u8] = match key {
        Key::Enter => b"\r",
        Key::Backspace => b"\x7f",
        Key::Tab if mods.shift => b"\x1b[Z",
        Key::Tab => b"\t",
        Key::Escape => b"\x1b",
        Key::ArrowUp if app_cursor => b"\x1bOA",
        Key::ArrowUp => b"\x1b[A",
        Key::ArrowDown if app_cursor => b"\x1bOB",
        Key::ArrowDown => b"\x1b[B",
        Key::ArrowRight if app_cursor => b"\x1bOC",
        Key::ArrowRight => b"\x1b[C",
        Key::ArrowLeft if app_cursor => b"\x1bOD",
        Key::ArrowLeft => b"\x1b[D",
        Key::Home if app_cursor => b"\x1bOH",
        Key::Home => b"\x1b[H",
        Key::End if app_cursor => b"\x1bOF",
        Key::End => b"\x1b[F",
        Key::Insert => b"\x1b[2~",
        Key::Delete => b"\x1b[3~",
        Key::PageUp => b"\x1b[5~",
        Key::PageDown => b"\x1b[6~",
        Key::F1 => b"\x1bOP",
        Key::F2 => b"\x1bOQ",
        Key::F3 => b"\x1bOR",
        Key::F4 => b"\x1bOS",
        Key::F5 => b"\x1b[15~",
        Key::F6 => b"\x1b[17~",
        Key::F7 => b"\x1b[18~",
        Key::F8 => b"\x1b[19~",
        Key::F9 => b"\x1b[20~",
        Key::F10 => b"\x1b[21~",
        Key::F11 => b"\x1b[23~",
        Key::F12 => b"\x1b[24~",
        _ => return None,
    };
    Some(bytes.to_vec())
}

/// Render the embedded terminal drawer for `service_id` occupying `drawer_h` pixels.
/// Returns any external action triggered (e.g. OpenExternal).
pub fn render_drawer(
    ui: &mut Ui,
    mgr: &mut TerminalManager,
    service_id: &str,
    working_dir: &str,
    drawer_h: f32,
    p: &Palette,
    actions: &mut Vec<TerminalAction>,
) {
    let ctx = ui.ctx().clone();
    mgr.ensure_session(&ctx, service_id, working_dir);

    let header_h = 30.0;
    let body_h = (drawer_h - header_h).max(40.0);
    let dark = ui.visuals().dark_mode;
    let term_bg = if dark {
        Color32::from_rgb(
            p.bg.r().saturating_sub(4),
            p.bg.g().saturating_sub(4),
            p.bg.b().saturating_sub(4),
        )
    } else {
        p.bg
    };

    let available_shells = mgr.available_shells.clone();
    let mut pending_restart: Option<TerminalShell> = None;
    let mut pending_clear = false;
    let mut should_close = false;

    // ── Header bar ──────────────────────────────────────────────────────────
    let header_resp = Frame::new()
        .fill(p.panel_bg)
        .inner_margin(Margin::symmetric(10, 0))
        .show(ui, |ui| {
            ui.set_min_size(vec2(ui.available_width(), header_h));
            ui.set_max_height(header_h);
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                let (icon_rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                widgets::paint_icon(ui.painter(), icon_rect, Icon::Terminal, p.accent);
                ui.label(RichText::new("Terminal").font(semibold(11.5)).color(p.text));

                let alive = mgr.is_alive(service_id);
                let dot_col = if alive { p.added } else { p.deleted };
                let (dr, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(dr.center(), 3.0, dot_col);

                // Shell selector dropdown
                let cur_shell = mgr
                    .sessions
                    .get(service_id)
                    .map(|s| s.shell)
                    .unwrap_or(mgr.preferred_shell);
                egui::ComboBox::from_id_salt(("term-shell-combo", service_id))
                    .selected_text(
                        RichText::new(cur_shell.label())
                            .font(FontId::monospace(10.5))
                            .color(p.text),
                    )
                    .width(90.0)
                    .show_ui(ui, |ui| {
                        for sh in &available_shells {
                            if ui.selectable_label(*sh == cur_shell, sh.label()).clicked()
                                && *sh != cur_shell
                            {
                                pending_restart = Some(*sh);
                            }
                        }
                    });

                if let Some(session) = mgr.sessions.get(service_id) {
                    ui.label(
                        RichText::new(compact_dir(&session.working_dir))
                            .font(FontId::monospace(10.5))
                            .color(p.text_dim),
                    )
                    .on_hover_text(&session.working_dir);
                    if !alive {
                        ui.label(
                            RichText::new("(exited)")
                                .font(semibold(10.0))
                                .color(p.deleted),
                        );
                    }
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;

                    if term_icon_btn(ui, Icon::Close, "Hide terminal (keeps session alive)", p)
                        .clicked()
                    {
                        should_close = true;
                    }
                    let max_icon = if mgr.maximized {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronUp
                    };
                    let max_tip = if mgr.maximized {
                        "Restore terminal height"
                    } else {
                        "Maximize terminal"
                    };
                    if term_icon_btn(ui, max_icon, max_tip, p).clicked() {
                        mgr.maximized = !mgr.maximized;
                    }
                    if term_icon_btn(ui, Icon::Trash, "Clear terminal", p).clicked() {
                        pending_clear = true;
                    }
                    if term_icon_btn(ui, Icon::Restart, "Restart shell in working dir", p)
                        .clicked()
                    {
                        pending_restart = Some(cur_shell);
                    }
                    let ext_dir = mgr
                        .sessions
                        .get(service_id)
                        .map(|s| s.working_dir.clone())
                        .unwrap_or_else(|| working_dir.to_string());
                    if term_icon_btn(
                        ui,
                        Icon::Link,
                        "Open external terminal (Windows Terminal)",
                        p,
                    )
                    .clicked()
                    {
                        actions.push(TerminalAction::OpenExternal(ext_dir));
                    }
                });
            });
        });

    let hr = header_resp.response.rect;
    ui.painter().line_segment(
        [pos2(hr.left(), hr.bottom()), pos2(hr.right(), hr.bottom())],
        Stroke::new(1.0, p.border),
    );

    if should_close {
        mgr.open = false;
        return;
    }
    if let Some(sh) = pending_restart {
        mgr.restart_session(&ctx, service_id, working_dir, sh);
    }

    // ── Terminal viewport ───────────────────────────────────────────────────
    let Some(session) = mgr.sessions.get_mut(service_id) else {
        Frame::new()
            .fill(term_bg)
            .inner_margin(Margin::symmetric(12, 12))
            .show(ui, |ui| {
                ui.set_min_size(vec2(ui.available_width(), body_h));
                let msg = mgr
                    .last_error
                    .as_deref()
                    .unwrap_or("Unable to start terminal session.");
                ui.label(RichText::new(msg).color(p.deleted));
                if ui.button("Retry").clicked() {
                    let sh = mgr.preferred_shell;
                    mgr.restart_session(&ctx, service_id, working_dir, sh);
                }
            });
        return;
    };

    if pending_clear {
        session.clear();
        mgr.pending_focus = true;
    }

    let term_id = ui.make_persistent_id(("embedded-term", service_id));
    let pad_x = 8.0;
    let pad_y = 6.0;
    let (outer_rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), body_h),
        Sense::hover(),
    );
    let resp = ui.interact(
        outer_rect,
        term_id,
        Sense::click_and_drag().union(Sense::focusable_noninteractive()),
    );
    ui.painter().rect_filled(outer_rect, 0.0, term_bg);

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Text);
    }
    if resp.clicked() || resp.drag_started() || mgr.pending_focus {
        ui.memory_mut(|m| m.request_focus(term_id));
        mgr.pending_focus = false;
    }

    let has_focus = ui.memory(|m| m.has_focus(term_id));
    if has_focus {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                term_id,
                EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
    }

    let font = FontId::monospace(TERM_FONT_SIZE);
    let (cell_w, cell_h) = ui.fonts_mut(|f| {
        let w = f.glyph_width(&font, 'W').max(5.0);
        let h = f.row_height(&font).max(12.0);
        (w, h)
    });

    let inner_rect = Rect::from_min_max(
        pos2(outer_rect.left() + pad_x, outer_rect.top() + pad_y),
        pos2(
            (outer_rect.right() - pad_x).max(outer_rect.left() + pad_x + cell_w * 10.0),
            (outer_rect.bottom() - pad_y).max(outer_rect.top() + pad_y + cell_h * 2.0),
        ),
    );
    let cols = (inner_rect.width() / cell_w).floor().max(10.0) as u16;
    let rows = (inner_rect.height() / cell_h).floor().max(2.0) as u16;
    session.resize(cols, rows);

    // Map pointer position to terminal cell coordinate
    let pos_to_cell = |pos: egui::Pos2| -> CellPos {
        let col = ((pos.x - inner_rect.left()) / cell_w)
            .floor()
            .clamp(0.0, cols.saturating_sub(1) as f32) as u16;
        let row = ((pos.y - inner_rect.top()) / cell_h)
            .floor()
            .clamp(0.0, rows.saturating_sub(1) as f32) as u16;
        CellPos { row, col }
    };

    if resp.drag_started()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let c = pos_to_cell(pos);
        session.selection = Some((c, c));
    } else if resp.dragged()
        && let Some(pos) = resp.interact_pointer_pos()
        && let Some((start, _)) = session.selection
    {
        session.selection = Some((start, pos_to_cell(pos)));
    } else if resp.clicked() {
        session.selection = None;
    }

    // Mouse wheel scrollback
    if resp.hovered() {
        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_y.abs() > 0.1 {
            session.scroll_accum += scroll_y / cell_h;
            let lines = session.scroll_accum.trunc() as i32;
            if lines != 0 {
                session.scroll_accum -= lines as f32;
                session.scroll_by_lines(lines);
            }
        }
    }

    // Context menu (Copy / Paste / Clear / Restart)
    let mut copy_clicked = false;
    let mut paste_clicked = false;
    let mut menu_clear = false;
    let mut menu_restart = false;
    resp.context_menu(|ui| {
        let has_sel = session.normalized_selection().is_some();
        if ui
            .add_enabled(has_sel, egui::Button::new("Copy"))
            .clicked()
        {
            copy_clicked = true;
            ui.close();
        }
        if ui.button("Paste").clicked() {
            paste_clicked = true;
            ui.close();
        }
        ui.separator();
        if ui.button("Clear").clicked() {
            menu_clear = true;
            ui.close();
        }
        if ui.button("Restart Shell").clicked() {
            menu_restart = true;
            ui.close();
        }
    });

    if copy_clicked && let Some(txt) = session.selected_text() {
        ui.ctx().copy_text(txt);
    }
    if paste_clicked {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
    }
    if menu_clear {
        session.clear();
    }
    if menu_restart {
        let sh = session.shell;
        mgr.restart_session(&ctx, service_id, working_dir, sh);
        return;
    }

    // Keyboard input when focused
    if has_focus {
        let app_cursor = session
            .parser
            .lock()
            .map(|p| p.screen().application_cursor())
            .unwrap_or(false);

        let events: Vec<Event> = ui.input(|i| i.events.clone());
        let mut to_send: Vec<u8> = Vec::new();
        let mut do_copy = false;

        for ev in events {
            match ev {
                Event::Text(text) => {
                    to_send.extend_from_slice(text.as_bytes());
                    session.selection = None;
                }
                Event::Paste(text) => {
                    let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
                    to_send.extend_from_slice(normalized.as_bytes());
                    session.selection = None;
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if key == Key::C
                        && modifiers.ctrl
                        && (modifiers.shift || session.normalized_selection().is_some())
                    {
                        do_copy = true;
                        continue;
                    }
                    if key == Key::V && modifiers.ctrl && modifiers.shift {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                        continue;
                    }
                    if let Some(bytes) = encode_key(key, modifiers, app_cursor) {
                        to_send.extend_from_slice(&bytes);
                        session.selection = None;
                    }
                }
                _ => {}
            }
        }

        if do_copy && let Some(txt) = session.selected_text() {
            ui.ctx().copy_text(txt);
            session.selection = None;
        }
        if !to_send.is_empty() {
            session.write_bytes(&to_send);
        }
    }

    // Subtle focus accent border at top
    if has_focus {
        ui.painter().line_segment(
            [
                pos2(outer_rect.left(), outer_rect.top()),
                pos2(outer_rect.right(), outer_rect.top()),
            ],
            Stroke::new(1.5, p.accent.gamma_multiply(0.7)),
        );
    }

    // ── Paint screen grid ───────────────────────────────────────────────────
    let painter = ui.painter().with_clip_rect(inner_rect);
    let default_fg = p.text;
    let sel_range = session.normalized_selection();
    let sel_bg = p.accent.gamma_multiply(if dark { 0.34 } else { 0.22 });

    let (cursor_pos, cursor_visible, scrollback_offset) = {
        let Ok(guard) = session.parser.lock() else {
            return;
        };
        let screen = guard.screen();
        let sb = screen.scrollback();
        let cursor = screen.cursor_position();
        let hide = screen.hide_cursor();

        for row in 0..rows {
            let y = inner_rect.top() + row as f32 * cell_h;

            // Group consecutive cells with matching style into spans for fast painting.
            let mut col = 0u16;
            while col < cols {
                let Some(cell) = screen.cell(row, col) else {
                    col += 1;
                    continue;
                };
                if cell.is_wide_continuation() {
                    col += 1;
                    continue;
                }

                let selected = sel_range.is_some_and(|(s, e)| {
                    let cur = CellPos { row, col };
                    cur >= s && cur <= e
                });

                let mut fg = resolve_color(cell.fgcolor(), default_fg, dark);
                let mut bg = resolve_color(cell.bgcolor(), term_bg, dark);
                if cell.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if cell.dim() {
                    fg = fg.gamma_multiply(0.65);
                }
                if selected {
                    bg = sel_bg;
                }
                let underline = cell.underline();

                let start_col = col;
                let mut text = String::new();
                let mut width_cols = 0u16;

                loop {
                    let Some(c) = screen.cell(row, col) else {
                        break;
                    };
                    if c.is_wide_continuation() {
                        col += 1;
                        width_cols += 1;
                        continue;
                    }
                    let c_sel = sel_range.is_some_and(|(s, e)| {
                        let cur = CellPos { row, col };
                        cur >= s && cur <= e
                    });
                    let mut c_fg = resolve_color(c.fgcolor(), default_fg, dark);
                    let mut c_bg = resolve_color(c.bgcolor(), term_bg, dark);
                    if c.inverse() {
                        std::mem::swap(&mut c_fg, &mut c_bg);
                    }
                    if c.dim() {
                        c_fg = c_fg.gamma_multiply(0.65);
                    }
                    if c_sel {
                        c_bg = sel_bg;
                    }
                    if c_fg != fg || c_bg != bg || c.underline() != underline {
                        break;
                    }
                    let s = c.contents();
                    if s.is_empty() {
                        text.push(' ');
                    } else {
                        text.push_str(s);
                    }
                    width_cols += if c.is_wide() { 2 } else { 1 };
                    col += if c.is_wide() { 2 } else { 1 };
                    if col >= cols {
                        break;
                    }
                }

                let x = inner_rect.left() + start_col as f32 * cell_w;
                let span_w = width_cols as f32 * cell_w;
                if bg != term_bg {
                    painter.rect_filled(
                        Rect::from_min_size(pos2(x, y), vec2(span_w + 0.5, cell_h + 0.5)),
                        0.0,
                        bg,
                    );
                }
                if !text.trim_end().is_empty() {
                    let galley = painter.layout_no_wrap(text, font.clone(), fg);
                    painter.galley(pos2(x, y), galley, fg);
                }
                if underline {
                    let uy = y + cell_h - 1.5;
                    painter.line_segment(
                        [pos2(x, uy), pos2(x + span_w, uy)],
                        Stroke::new(1.0, fg),
                    );
                }
            }
        }
        (cursor, !hide && sb == 0, sb)
    };

    // Cursor
    if cursor_visible && session.is_alive() {
        let (cr, cc) = cursor_pos;
        if cr < rows && cc < cols {
            let cx = inner_rect.left() + cc as f32 * cell_w;
            let cy = inner_rect.top() + cr as f32 * cell_h;
            let crect = Rect::from_min_size(pos2(cx, cy), vec2(cell_w, cell_h));
            if has_focus {
                let blink_on = ((ui.input(|i| i.time) * 1.8) as i64) % 2 == 0;
                if blink_on {
                    painter.rect_filled(
                        crect,
                        0.0,
                        p.accent.gamma_multiply(0.55),
                    );
                }
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(550));
            } else {
                painter.rect_stroke(
                    crect,
                    0.0,
                    Stroke::new(1.0, p.text_dim.gamma_multiply(0.6)),
                    StrokeKind::Inside,
                );
            }
        }
    }

    // Scrollback indicator pill when scrolled up
    if scrollback_offset > 0 {
        let badge = format!("↑ {scrollback_offset} lines");
        let bg = p.panel_bg.gamma_multiply(0.92);
        let galley = ui
            .painter()
            .layout_no_wrap(badge, semibold(10.0), p.accent);
        let bw = galley.size().x + 12.0;
        let br = Rect::from_min_size(
            pos2(outer_rect.right() - bw - 10.0, outer_rect.top() + 8.0),
            vec2(bw, 18.0),
        );
        ui.painter().rect_filled(br, Radius::SM, bg);
        ui.painter()
            .rect_stroke(br, Radius::SM, Stroke::new(1.0, p.border), StrokeKind::Inside);
        ui.painter()
            .galley(pos2(br.left() + 6.0, br.center().y - galley.size().y * 0.5), galley, p.accent);
    }
}

fn term_icon_btn(ui: &mut Ui, icon: Icon, tooltip: &str, p: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 4.0, p.hover);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fg = if resp.hovered() { p.text } else { p.text_dim };
    widgets::paint_icon(ui.painter(), rect.shrink(4.5), icon, fg);
    resp.on_hover_text(tooltip)
}

/// Interactive horizontal drag handle separating console logs from the terminal drawer.
pub fn render_splitter(ui: &mut Ui, mgr: &mut TerminalManager, max_h: f32, p: &Palette) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::drag());
    let active = resp.hovered() || resp.dragged();
    let line_col = if active { p.accent } else { p.border };
    ui.painter().rect_filled(
        Rect::from_center_size(rect.center(), vec2(rect.width(), if active { 2.0 } else { 1.0 })),
        0.0,
        line_col,
    );
    if active {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
    }
    if resp.dragged() {
        mgr.maximized = false;
        mgr.height = (mgr.height - resp.drag_delta().y).clamp(MIN_DRAWER_H, max_h.max(MIN_DRAWER_H));
    }
}

pub fn effective_drawer_height(mgr: &TerminalManager, avail_h: f32) -> f32 {
    if mgr.maximized {
        (avail_h - 60.0).max(MIN_DRAWER_H)
    } else {
        mgr.height
            .clamp(MIN_DRAWER_H, (avail_h - 100.0).max(MIN_DRAWER_H))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn pty_cmd_produces_output_and_echoes() {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("openpty");

        let mut cmd = CommandBuilder::new("cmd.exe");
        cmd.cwd(std::env::current_dir().unwrap());
        let mut child = pair.slave.spawn_command(cmd).expect("spawn");
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().expect("reader");
        let writer = Arc::new(Mutex::new(pair.master.take_writer().expect("writer")));
        let writer_bg = Arc::clone(&writer);
        let parser = Arc::new(Mutex::new(vt100::Parser::new(
            nz(24),
            nz(80),
            SCROLLBACK_LINES,
        )));
        let parser_bg = Arc::clone(&parser);

        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut tail = Vec::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let chunk = &buf[..n];
                        let cursor_pos = {
                            let mut p = parser_bg.lock().unwrap();
                            p.process(chunk);
                            p.screen().cursor_position()
                        };
                        respond_to_terminal_queries(&mut tail, chunk, cursor_pos, &writer_bg);
                        let _ = tx.send(chunk.to_vec());
                    }
                    Err(_) => break,
                }
            }
        });

        let mut collected = Vec::new();
        let start = Instant::now();
        let mut sent = false;
        while start.elapsed() < Duration::from_secs(4) {
            if !sent && start.elapsed() > Duration::from_millis(600) {
                let mut w = writer.lock().unwrap();
                w.write_all(b"echo NP_TEST_OK\r").unwrap();
                w.flush().unwrap();
                sent = true;
            }
            if let Ok(chunk) = rx.recv_timeout(Duration::from_millis(100)) {
                collected.extend_from_slice(&chunk);
                if parser.lock().unwrap().screen().contents().contains("NP_TEST_OK") {
                    break;
                }
            }
        }
        let _ = child.kill();
        let screen_text = parser.lock().unwrap().screen().contents();
        assert!(
            screen_text.contains("NP_TEST_OK"),
            "expected cmd output to contain NP_TEST_OK, got {} raw bytes; screen:\n{}",
            collected.len(),
            screen_text
        );
    }
}
