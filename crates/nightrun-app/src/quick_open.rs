//! Launcher (`Ctrl+P`): run any service or script of any project, or jump to a port.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use egui::{
    Align2, Color32, FontId, Frame, Key, Margin, Modifiers, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, pos2, vec2,
};
use nightrun_core::config;
use nightrun_core::launcher::{self, Haystack, ScriptEntry, ScriptKind};
use nightrun_core::model::{DevServiceConfig, PortKey, PortSnapshot, ServiceRunner};
use nightrun_core::quick_scan::script_key;
use nightrun_core::services::{effective_runner, split_script_and_args};

use crate::fonts::semibold;
use crate::theme::{Palette, Radius, TextSize};
use crate::widgets::{self, Icon, marked};

const INDEX_FILE: &str = "launcher_index.json";
const RECENT_FILE: &str = "launcher_recent.json";
const RECENT_LIMIT: usize = 30;
const RECENT_SHOWN: usize = 6;
const RESCAN_AFTER: Duration = Duration::from_secs(10);
const ROW_H: f32 = 46.0;
const HEADER_H: f32 = 28.0;

/// Script index kept by the app: loaded from disk at once, rescanned in the background.
pub struct LauncherIndex {
    entries: Arc<Vec<ScriptEntry>>,
    recent: Vec<String>,
    generation: u64,
    rx: Option<Receiver<Vec<ScriptEntry>>>,
    scanned: Option<Instant>,
}

impl LauncherIndex {
    pub fn load() -> Self {
        Self {
            entries: Arc::new(config::read_json(INDEX_FILE).unwrap_or_default()),
            recent: config::read_json(RECENT_FILE).unwrap_or_default(),
            generation: 0,
            rx: None,
            scanned: None,
        }
    }

    pub fn refresh(&mut self, ctx: &egui::Context, services: &[DevServiceConfig]) {
        if self.rx.is_some() || self.scanned.is_some_and(|t| t.elapsed() < RESCAN_AFTER) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let services = services.to_vec();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let entries = launcher::build_index(&launcher::project_roots(&services));
            let _ = config::write_json(INDEX_FILE, &entries);
            let _ = tx.send(entries);
            ctx.request_repaint();
        });
    }

    pub fn poll(&mut self) {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(entries) => {
                    self.entries = Arc::new(entries);
                    self.generation += 1;
                    self.scanned = Some(Instant::now());
                    self.rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.rx = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    /// Remember a launched item so it is offered first next time.
    pub fn remember(&mut self, key: String) {
        self.recent.retain(|k| k != &key);
        self.recent.insert(0, key);
        self.recent.truncate(RECENT_LIMIT);
        let _ = config::write_json(RECENT_FILE, &self.recent);
    }
}

pub fn service_recent_key(id: &str) -> String {
    format!("svc:{id}")
}

pub fn script_recent_key(entry_key: &str) -> String {
    format!("script:{entry_key}")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    All,
    Services,
    Scripts,
    Npm,
    Build,
    Ports,
}

impl Tab {
    const ALL: [Tab; 6] = [Tab::All, Tab::Services, Tab::Scripts, Tab::Npm, Tab::Build, Tab::Ports];

    fn label(self) -> &'static str {
        match self {
            Tab::All => "All",
            Tab::Services => "Services",
            Tab::Scripts => "Scripts",
            Tab::Npm => "npm",
            Tab::Build => "Cargo & Docker",
            Tab::Ports => "Ports",
        }
    }
}

#[derive(Clone, Copy)]
enum Badge {
    /// A service whose command is not a recognised script type.
    Service,
    Script(ScriptKind),
    Port,
}

/// Script type of a configured service, so it looks and filters like its file.
fn service_badge(svc: &DevServiceConfig) -> Badge {
    let command = svc.command.trim().to_ascii_lowercase();
    let script = split_script_and_args(&command).0;
    let kind = if command.starts_with("docker compose") || command.starts_with("docker-compose") {
        ScriptKind::Compose
    } else if command.starts_with("cargo ") {
        ScriptKind::Cargo
    } else if command.starts_with("bash ") || script.ends_with(".sh") {
        ScriptKind::Shell
    } else {
        match effective_runner(svc) {
            ServiceRunner::Batch => ScriptKind::Batch,
            ServiceRunner::PowerShell => ScriptKind::PowerShell,
            ServiceRunner::Node => ScriptKind::Npm,
            _ => return Badge::Service,
        }
    };
    Badge::Script(kind)
}

#[derive(Clone)]
enum Target {
    Service(String),
    Script(usize),
    Port(PortKey),
}

struct Item {
    target: Target,
    badge: Badge,
    title: String,
    sub: String,
    project: String,
    folder: String,
    port: Option<u16>,
    bonus: i32,
    recent: Option<usize>,
    hay: Haystack,
}

impl Item {
    fn in_tab(&self, tab: Tab) -> bool {
        match tab {
            Tab::All => true,
            Tab::Services => matches!(self.target, Target::Service(_)),
            Tab::Scripts => matches!(
                self.badge,
                Badge::Script(ScriptKind::Batch | ScriptKind::PowerShell | ScriptKind::Shell)
            ),
            Tab::Npm => matches!(self.badge, Badge::Script(ScriptKind::Npm)),
            Tab::Build => matches!(
                self.badge,
                Badge::Script(ScriptKind::Cargo | ScriptKind::Compose)
            ),
            Tab::Ports => matches!(self.badge, Badge::Port),
        }
    }
}

enum Row {
    Header(String, usize),
    Item(usize, Vec<usize>),
}

pub struct QuickOpen {
    query: String,
    tab: Tab,
    selected: usize,
    just_opened: bool,
    scroll_to_selected: bool,
    scripts: Arc<Vec<ScriptEntry>>,
    /// Index generation and port scan the items were built from.
    built_for: Option<(u64, Option<chrono::DateTime<chrono::Local>>)>,
    items: Vec<Item>,
    rows: Vec<Row>,
    counts: [usize; 6],
}

impl Default for QuickOpen {
    fn default() -> Self {
        Self {
            query: String::new(),
            tab: Tab::All,
            selected: 0,
            just_opened: true,
            scroll_to_selected: true,
            scripts: Arc::default(),
            built_for: None,
            items: Vec::new(),
            rows: Vec::new(),
            counts: [0; 6],
        }
    }
}

pub enum QuickPick {
    Close,
    Port(PortKey),
    Service { id: String, new_tab: bool },
    Script { entry: ScriptEntry, new_tab: bool },
    OpenFolder(String),
    Save(ScriptEntry),
}

fn parent_name(dir: &str) -> String {
    dir.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(dir)
        .to_string()
}

/// Project folder of a service: the one its scripts were indexed under.
fn service_project(svc: &DevServiceConfig, by_dir: &HashMap<String, &str>) -> String {
    let dir = svc.working_dir.trim().replace('/', "\\").to_ascii_lowercase();
    let mut current = dir.trim_end_matches('\\');
    loop {
        if let Some(project) = by_dir.get(current) {
            return (*project).to_string();
        }
        match current.rsplit_once('\\') {
            Some((parent, _)) => current = parent,
            None => break,
        }
    }
    let group = svc.group.split('/').next().unwrap_or_default().trim();
    if group.is_empty() {
        parent_name(&svc.working_dir)
    } else {
        group.to_string()
    }
}

fn build_items(
    scripts: &[ScriptEntry],
    services: &[DevServiceConfig],
    snapshot: &PortSnapshot,
    recent: &[String],
) -> Vec<Item> {
    let recent: HashMap<&str, usize> = recent
        .iter()
        .enumerate()
        .map(|(i, k)| (k.as_str(), i))
        .collect();
    let by_dir: HashMap<String, &str> = scripts
        .iter()
        .map(|e| (e.working_dir.to_ascii_lowercase(), e.project.as_str()))
        .collect();
    let mut configured = HashSet::new();
    let mut items = Vec::with_capacity(services.len() + scripts.len());

    for svc in services {
        configured.insert(script_key(&svc.working_dir, &svc.command));
        let project = service_project(svc, &by_dir);
        let runner = match effective_runner(svc) {
            ServiceRunner::PowerShell => "powershell",
            ServiceRunner::Node => "node",
            _ => "",
        };
        let rest = format!("{} {} {} {runner}", svc.command, svc.working_dir, svc.group);
        items.push(Item {
            target: Target::Service(svc.id.clone()),
            badge: service_badge(svc),
            title: svc.name.clone(),
            sub: format!("{}  ·  {}", svc.command, svc.working_dir),
            hay: Haystack::new(&svc.name, &project, &rest),
            project,
            folder: svc.working_dir.clone(),
            port: svc.expected_port,
            bonus: if svc.pinned { 90 } else { 60 },
            recent: recent.get(service_recent_key(&svc.id).as_str()).copied(),
        });
    }

    for (index, e) in scripts.iter().enumerate() {
        let key = e.key();
        if configured.contains(&key) {
            continue;
        }
        let depth = e.rel_dir.split('\\').filter(|s| !s.is_empty()).count() as i32;
        let place = if e.rel_dir.is_empty() {
            e.command.clone()
        } else {
            format!("{}  ·  {}", e.command, e.rel_dir)
        };
        let rest = format!("{} {}", e.command, e.rel_dir);
        items.push(Item {
            target: Target::Script(index),
            badge: Badge::Script(e.kind),
            title: e.name.clone(),
            sub: place,
            hay: Haystack::new(&e.name, &e.project, &rest),
            project: e.project.clone(),
            folder: e.working_dir.clone(),
            port: e.port,
            bonus: if e.primary { 10 } else { -30 } - depth * 5,
            recent: recent.get(script_recent_key(&key).as_str()).copied(),
        });
    }

    for p in snapshot.entries.iter().filter(|p| p.state.is_listening()) {
        let title = format!(":{}  {}", p.local_port, p.process_name);
        let sub = if p.project_hint.is_empty() {
            format!("PID {}  ·  {}", p.pid, p.local_display())
        } else {
            format!("PID {}  ·  {}", p.pid, p.project_hint)
        };
        items.push(Item {
            target: Target::Port(p.key()),
            badge: Badge::Port,
            hay: Haystack::new(&title, "", &sub),
            title,
            sub,
            project: String::new(),
            folder: String::new(),
            port: None,
            bonus: if p.is_dev { 10 } else { 0 },
            recent: None,
        });
    }
    items
}

/// Rows to show and the number of matches per tab. Results are sectioned by project,
/// the best matching project first.
fn build_rows(items: &[Item], query: &str, tab: Tab) -> (Vec<Row>, [usize; 6]) {
    let words = launcher::tokens(query);
    let browsing = words.is_empty();
    let mut counts = [0usize; 6];
    let mut hits: Vec<(i32, usize, Vec<usize>)> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        // Ports are only listed when asked for, so they do not bury the scripts.
        if browsing && tab != Tab::Ports && matches!(item.badge, Badge::Port) {
            counts[Tab::Ports as usize] += 1;
            continue;
        }
        let Some((score, marks)) = item.hay.score(&words) else {
            continue;
        };
        for t in Tab::ALL {
            if item.in_tab(t) {
                counts[t as usize] += 1;
            }
        }
        if item.in_tab(tab) {
            let recent = item.recent.map_or(0, |r| 80 - r as i32);
            hits.push((score + item.bonus + if browsing { 0 } else { recent }, i, marks));
        }
    }

    let section = |item: &Item| -> String {
        if matches!(item.badge, Badge::Port) {
            "Listening ports".to_string()
        } else {
            item.project.clone()
        }
    };

    let mut rows = Vec::new();
    if browsing {
        let mut recent: Vec<(usize, usize)> = hits
            .iter()
            .filter_map(|&(_, i, _)| items[i].recent.map(|r| (r, i)))
            .collect();
        recent.sort_unstable();
        recent.truncate(RECENT_SHOWN);
        if !recent.is_empty() {
            rows.push(Row::Header("Recent".to_string(), recent.len()));
            rows.extend(recent.into_iter().map(|(_, i)| Row::Item(i, Vec::new())));
        }
    }

    // Best score (and size) of each project.
    let mut groups: HashMap<String, (i32, usize)> = HashMap::new();
    for (score, i, _) in &hits {
        let best = if browsing { 0 } else { *score };
        let g = groups.entry(section(&items[*i])).or_insert((best, 0));
        g.0 = g.0.max(best);
        g.1 += 1;
    }
    hits.sort_by_cached_key(|(score, i, _)| {
        let item = &items[*i];
        let name = section(item);
        let is_port = matches!(item.badge, Badge::Port);
        (
            std::cmp::Reverse(groups[&name].0),
            is_port,
            name.to_lowercase(),
            std::cmp::Reverse(*score),
            item.title.to_lowercase(),
        )
    });
    let mut current: Option<String> = None;
    for (_, i, marks) in hits {
        let name = section(&items[i]);
        if current.as_ref() != Some(&name) {
            rows.push(Row::Header(name.clone(), groups[&name].1));
            current = Some(name);
        }
        rows.push(Row::Item(i, marks));
    }
    (rows, counts)
}

fn badge_style(badge: Badge, p: &Palette) -> (&'static str, Color32) {
    match badge {
        Badge::Service => ("", p.added),
        Badge::Port => ("", p.accent),
        Badge::Script(ScriptKind::Batch) => ("BAT", p.modified),
        Badge::Script(ScriptKind::PowerShell) => ("PS1", p.accent),
        Badge::Script(ScriptKind::Shell) => ("SH", p.conflict),
        Badge::Script(ScriptKind::Npm) => ("NPM", p.deleted),
        Badge::Script(ScriptKind::Cargo) => ("RS", p.modified),
        Badge::Script(ScriptKind::Compose) => ("DC", p.accent),
    }
}

fn keycap(ui: &mut Ui, keys: &str, what: &str, p: &Palette) {
    let galley = ui.painter().layout_no_wrap(
        keys.to_string(),
        FontId::proportional(10.5),
        p.text,
    );
    let (rect, _) = ui.allocate_exact_size(vec2(galley.size().x + 10.0, 17.0), Sense::hover());
    ui.painter().rect(
        rect,
        Radius::SM,
        p.control,
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, p.text);
    ui.label(RichText::new(what).size(TextSize::XS).color(p.text_dim));
    ui.add_space(8.0);
}

/// Small right-aligned tag; returns the new right edge.
fn pill(ui: &Ui, right: f32, y: f32, text: &str, color: Color32) -> f32 {
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        FontId::proportional(TextSize::XS),
        color,
    );
    let rect = Rect::from_min_max(
        pos2(right - galley.size().x - 14.0, y - 10.0),
        pos2(right, y + 10.0),
    );
    ui.painter()
        .rect_filled(rect, 10.0, color.gamma_multiply(0.14));
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, color);
    rect.left() - 6.0
}

fn paint_row(
    ui: &Ui,
    rect: Rect,
    item: &Item,
    marks: &[usize],
    selected: bool,
    hovered: bool,
    running: bool,
    p: &Palette,
) {
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, 8.0, p.selected);
        let bar = Rect::from_min_size(rect.left_top() + vec2(0.0, 11.0), vec2(3.0, rect.height() - 22.0));
        painter.rect_filled(bar, 2.0, p.accent);
    } else if hovered {
        painter.rect_filled(rect, 8.0, p.hover);
    }

    let y = rect.center().y;
    let (label, color) = badge_style(item.badge, p);
    let tile = Rect::from_center_size(pos2(rect.left() + 26.0, y), vec2(30.0, 30.0));
    painter.rect_filled(tile, 8.0, color.gamma_multiply(0.16));
    match item.badge {
        Badge::Service => widgets::paint_icon(painter, tile, Icon::Play, color),
        Badge::Port => widgets::paint_icon(painter, tile, Icon::Network, color),
        Badge::Script(_) => {
            painter.text(tile.center(), Align2::CENTER_CENTER, label, semibold(9.5), color);
        }
    }

    let mut right = rect.right() - 10.0;
    if selected {
        let verb = if matches!(item.badge, Badge::Port) {
            "Enter  Show"
        } else if running {
            "Enter  Open tab"
        } else {
            "Enter  Run"
        };
        right = pill(ui, right, y, verb, p.accent);
    }
    if running {
        right = pill(ui, right, y, "● running", p.added);
    }
    if let Some(port) = item.port {
        right = pill(ui, right, y, &format!(":{port}"), p.text_dim);
    }
    if matches!(item.target, Target::Service(_)) {
        right = pill(ui, right, y, "service", p.text_dim);
    }

    let text_left = rect.left() + 50.0;
    let clip = Rect::from_min_max(pos2(text_left, rect.top()), pos2(right - 4.0, rect.bottom()));
    let painter = painter.with_clip_rect(clip.intersect(ui.clip_rect()));
    let title = painter.layout_job(marked(
        &item.title,
        marks,
        FontId::proportional(13.5),
        p,
    ));
    painter.galley(pos2(text_left, rect.top() + 6.0), title, p.text);
    painter.text(
        pos2(text_left, rect.bottom() - 6.0),
        Align2::LEFT_BOTTOM,
        &item.sub,
        FontId::proportional(TextSize::XS),
        p.text_dim,
    );
}

pub fn show(
    ctx: &egui::Context,
    state: &mut QuickOpen,
    index: &LauncherIndex,
    snapshot: &PortSnapshot,
    services: &[DevServiceConfig],
    running: &HashSet<String>,
) -> Option<QuickPick> {
    let mut rebuild_rows = false;
    let data = (index.generation, snapshot.scanned_at);
    if state.built_for != Some(data) {
        state.built_for = Some(data);
        state.scripts = Arc::clone(&index.entries);
        state.items = build_items(&state.scripts, services, snapshot, &index.recent);
        // Fresh data must not move the selection back to the top.
        (state.rows, state.counts) = build_rows(&state.items, &state.query, state.tab);
    }

    // Modified Enter first: a plain `consume_key` would swallow it too.
    let (esc, up, down, page_up, page_down, tab_back, tab_next, new_tab, folder, enter, save) = ctx
        .input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::Escape),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::PageUp),
                i.consume_key(Modifiers::NONE, Key::PageDown),
                i.consume_key(Modifiers::SHIFT, Key::Tab),
                i.consume_key(Modifiers::NONE, Key::Tab),
                i.consume_key(Modifiers::COMMAND, Key::Enter),
                i.consume_key(Modifiers::SHIFT, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::COMMAND, Key::S),
            )
        });
    if esc {
        return Some(QuickPick::Close);
    }
    if tab_next || tab_back {
        let step = if tab_back { Tab::ALL.len() - 1 } else { 1 };
        state.tab = Tab::ALL[(state.tab as usize + step) % Tab::ALL.len()];
        rebuild_rows = true;
    }

    let screen = ctx.content_rect();
    let mut picked: Option<QuickPick> = None;
    egui::Area::new(egui::Id::unique("quick-open-backdrop"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let r = ui.allocate_response(screen.size(), Sense::click());
            ui.painter()
                .rect_filled(screen, 0.0, Color32::from_black_alpha(130));
            if r.clicked() {
                picked = Some(QuickPick::Close);
            }
        });

    let width = 760.0_f32.min((screen.width() - 48.0).max(320.0));
    let top = (screen.height() * 0.08).clamp(16.0, 90.0);
    let list_h = (screen.height() - top - 190.0).clamp(120.0, 480.0);
    let area = egui::Area::new(egui::Id::unique("quick-open-popup"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_TOP, vec2(0.0, top))
        .show(ctx, |ui| {
            let p = Palette::of(ui);
            Frame::new()
                .fill(p.raised)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(14.0)
                .inner_margin(Margin::same(10))
                .shadow(egui::Shadow {
                    offset: [0, 18],
                    blur: 48,
                    spread: 2,
                    color: Color32::from_black_alpha(150),
                })
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 6.0;

                    let input = ui
                        .horizontal(|ui| {
                            ui.add_space(6.0);
                            let (icon, _) =
                                ui.allocate_exact_size(vec2(20.0, 34.0), Sense::hover());
                            widgets::paint_icon(ui.painter(), icon, Icon::Search, p.accent);
                            ui.add(
                                egui::TextEdit::singleline(&mut state.query)
                                    .font(FontId::proportional(18.0))
                                    .frame(Frame::NONE)
                                    .desired_width(f32::INFINITY)
                                    .align(egui::Align2::LEFT_CENTER)
                                    .min_size(vec2(0.0, 34.0))
                                    .hint_text("Run anything — project, script, service, port…"),
                            )
                        })
                        .inner;
                    if state.just_opened || !input.has_focus() {
                        input.request_focus();
                        state.just_opened = false;
                    }
                    if input.changed() {
                        rebuild_rows = true;
                    }
                    if rebuild_rows {
                        (state.rows, state.counts) =
                            build_rows(&state.items, &state.query, state.tab);
                        state.selected = 0;
                        state.scroll_to_selected = true;
                    }

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for tab in Tab::ALL {
                            let active = tab == state.tab;
                            let text = format!("{}  {}", tab.label(), state.counts[tab as usize]);
                            let button = egui::Button::new(
                                RichText::new(text)
                                    .size(TextSize::XS)
                                    .color(if active { p.accent_text } else { p.text_dim }),
                            )
                            .fill(if active { p.accent_fill } else { p.control })
                            .corner_radius(12.0);
                            if ui.add(button).clicked() {
                                state.tab = tab;
                                (state.rows, state.counts) =
                                    build_rows(&state.items, &state.query, tab);
                                state.selected = 0;
                                state.scroll_to_selected = true;
                            }
                        }
                    });
                    let (line, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().rect_filled(line, 0.0, p.border);

                    // Selection counts items only, never section headers.
                    let count = state
                        .rows
                        .iter()
                        .filter(|r| matches!(r, Row::Item(..)))
                        .count();
                    if count > 0 {
                        let moved = if down {
                            Some((state.selected + 1) % count)
                        } else if up {
                            Some((state.selected + count - 1) % count)
                        } else if page_down {
                            Some((state.selected + 8).min(count - 1))
                        } else if page_up {
                            Some(state.selected.saturating_sub(8))
                        } else {
                            None
                        };
                        if let Some(next) = moved {
                            state.selected = next;
                            state.scroll_to_selected = true;
                        }
                    }
                    state.selected = state.selected.min(count.saturating_sub(1));

                    let total: f32 = state
                        .rows
                        .iter()
                        .map(|r| if matches!(r, Row::Header(..)) { HEADER_H } else { ROW_H })
                        .sum();
                    let height = total.min(list_h).max(if count == 0 { 90.0 } else { 0.0 });
                    let mut chosen: Option<usize> = None;
                    ui.spacing_mut().item_spacing.y = 0.0;
                    egui::ScrollArea::vertical()
                        .max_height(height)
                        .min_scrolled_height(height)
                        .auto_shrink([false, false])
                        .show_viewport(ui, |ui, viewport| {
                            ui.set_height(total.max(height));
                            let origin = ui.max_rect().min;
                            let w = ui.available_width();
                            if count == 0 {
                                ui.painter().text(
                                    origin + vec2(w / 2.0, 45.0),
                                    Align2::CENTER_CENTER,
                                    "Nothing matches",
                                    FontId::proportional(TextSize::MD),
                                    p.text_dim,
                                );
                                return;
                            }
                            let mut y = 0.0;
                            let mut ordinal = 0;
                            let mut header_above = 0.0;
                            for row in &state.rows {
                                match row {
                                    Row::Header(name, n) => {
                                        if y + HEADER_H >= viewport.min.y && y <= viewport.max.y {
                                            let at = origin + vec2(10.0, y + HEADER_H - 7.0);
                                            let used = ui.painter().text(
                                                at,
                                                Align2::LEFT_BOTTOM,
                                                name.to_uppercase(),
                                                semibold(10.5),
                                                p.text_dim,
                                            );
                                            ui.painter().text(
                                                pos2(used.right() + 8.0, at.y),
                                                Align2::LEFT_BOTTOM,
                                                n.to_string(),
                                                FontId::proportional(10.5),
                                                p.text_dim.gamma_multiply(0.6),
                                            );
                                        }
                                        y += HEADER_H;
                                        header_above = HEADER_H;
                                    }
                                    Row::Item(i, marks) => {
                                        let rect = Rect::from_min_size(
                                            origin + vec2(0.0, y),
                                            vec2(w, ROW_H),
                                        );
                                        let selected = ordinal == state.selected;
                                        if selected && state.scroll_to_selected {
                                            let mut wanted = rect;
                                            wanted.min.y -= header_above;
                                            ui.scroll_to_rect(wanted, None);
                                        }
                                        if y + ROW_H >= viewport.min.y && y <= viewport.max.y {
                                            let item = &state.items[*i];
                                            let resp = ui.interact(
                                                rect,
                                                ui.scope_id().with(("launch", ordinal)),
                                                Sense::click(),
                                            );
                                            let live = matches!(&item.target, Target::Service(id) if running.contains(id))
                                                || matches!(item.target, Target::Script(s) if running.contains(&state.scripts[s].to_service_config().id));
                                            paint_row(
                                                ui,
                                                rect,
                                                item,
                                                marks,
                                                selected,
                                                resp.hovered(),
                                                live,
                                                &p,
                                            );
                                            if resp.clicked() {
                                                chosen = Some(*i);
                                            }
                                        }
                                        if selected && (enter || new_tab || folder || save) {
                                            chosen = Some(*i);
                                        }
                                        y += ROW_H;
                                        ordinal += 1;
                                        header_above = 0.0;
                                    }
                                }
                            }
                        });
                    state.scroll_to_selected = false;

                    if let Some(i) = chosen {
                        let item = &state.items[i];
                        let new_tab = new_tab || ctx.input(|i| i.modifiers.command);
                        picked = match &item.target {
                            _ if folder => (!item.folder.is_empty())
                                .then(|| QuickPick::OpenFolder(item.folder.clone())),
                            Target::Script(s) if save => {
                                Some(QuickPick::Save(state.scripts[*s].clone()))
                            }
                            _ if save => None,
                            Target::Service(id) => Some(QuickPick::Service {
                                id: id.clone(),
                                new_tab,
                            }),
                            Target::Script(s) => Some(QuickPick::Script {
                                entry: state.scripts[*s].clone(),
                                new_tab,
                            }),
                            Target::Port(key) => Some(QuickPick::Port(key.clone())),
                        };
                    }

                    ui.spacing_mut().item_spacing.y = 6.0;
                    let (line, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
                    ui.painter()
                        .hline(line.x_range(), line.center().y, Stroke::new(1.0, p.border));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        keycap(ui, "↑↓", "select", &p);
                        keycap(ui, "Enter", "run", &p);
                        keycap(ui, "Ctrl+Enter", "new tab", &p);
                        keycap(ui, "Shift+Enter", "folder", &p);
                        keycap(ui, "Ctrl+S", "save as service", &p);
                        keycap(ui, "Tab", "filter", &p);
                        if index.rx.is_some() {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new("indexing…")
                                            .size(TextSize::XS)
                                            .color(p.text_dim),
                                    );
                                },
                            );
                        }
                    });
                });
        });
    // Keep the popup above its own backdrop after a click on the latter.
    ctx.move_to_top(area.response.layer_id);

    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(project: &str, name: &str) -> ScriptEntry {
        ScriptEntry {
            kind: ScriptKind::Batch,
            name: name.to_string(),
            command: format!("{name}.bat"),
            working_dir: format!("C:\\p\\{project}"),
            project: project.to_string(),
            rel_dir: String::new(),
            port: None,
            primary: true,
        }
    }

    #[test]
    fn project_name_lists_its_services_and_scripts_without_duplicates() {
        let scripts = [
            script("STAVBARNIK", "build_and_run"),
            script("STAVBARNIK", "deploy"),
            script("Other", "run"),
        ];
        let services = [DevServiceConfig {
            id: "a".to_string(),
            name: "build_and_run".to_string(),
            command: "build_and_run.bat".to_string(),
            working_dir: "C:\\p\\STAVBARNIK".to_string(),
            ..Default::default()
        }];
        let items = build_items(&scripts, &services, &PortSnapshot::default(), &[]);
        assert_eq!(items.len(), 3);
        let (rows, counts) = build_rows(&items, "stavbar", Tab::All);
        assert_eq!(counts[Tab::All as usize], 2);
        assert!(matches!(&rows[0], Row::Header(name, 2) if name == "STAVBARNIK"));
        assert!(matches!(&rows[1], Row::Item(0, _)), "services come first");
    }
}
