//! NightDB-inspired Dev Services workbench: collapsible grouped tree sidebar with
//! search, runner/status filters, custom groups, drag-and-drop, and a live console.
use std::collections::{HashMap, HashSet};

use crate::fonts::semibold;
use crate::terminal::{self, TerminalAction, TerminalManager};
use crate::theme::{Palette, Radius, TextSize};
use crate::widgets::{self, Icon, Pointer as _};
use egui::{
    Align, Color32, CursorIcon, FontId, Frame, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, pos2, vec2,
};
use nightrun_core::model::{
    DEFAULT_LOG_FONT_SIZE, DevServiceConfig, DevServiceState, DirectoryPathMode, LogStream,
    MAX_LOG_FONT_SIZE, MIN_LOG_FONT_SIZE, PortKey, PortSnapshot, ServiceColor, ServiceGroupBy,
    ServiceGroupMeta, ServiceIcon, ServiceRunner, ServiceSortBy, ServiceViewConfig,
};
use nightrun_core::services::{self, ServiceManager};

const ROW_H: f32 = 26.0;
const INDENT: f32 = 14.0;

pub enum ServicesAction {
    AddNew,
    AddNewInGroup(String),
    ImportFolder,
    /// Add new scripts without asking; `deep` also looks into new folders.
    QuickScan { deep: bool },
    /// Rescan the folders of a group's services for new scripts/commands.
    RescanGroup { group: String, ids: Vec<String> },
    Edit(String),
    Duplicate(String),
    Delete(String),
    TogglePin(String),
    AddToButtonBar(Vec<String>),
    MoveToGroup { id: String, group: String },
    MoveRelative { id: String, target_id: String, after: bool, target_group: Option<String> },
    Start(String),
    Stop(String),
    Restart(String),
    // Multi-instance tab actions
    StartRun(String),
    StopRun(u64),
    RestartRun(u64),
    CloseRun(u64),
    CloseAllEnded,
    CloseOtherRuns(u64),
    CloseRunsLeft(u64),
    CloseRunsRight(u64),
    TogglePinRun(u64),
    SetRunColor(u64, ServiceColor),
    SetRunIcon(u64, ServiceIcon),
    MoveRun { run_id: u64, target_run_id: u64, after: bool },
    ClearRunLogs(u64),
    StartIds(Vec<String>),
    StopIds(Vec<String>),
    StartAll,
    StopAll,
    ClearLogs(String),
    OpenBrowser(String),
    OpenFolder(String),
    OpenTerminal(String),
    OpenIntegratedTerminal { service_id: String, working_dir: String },
    JumpToPort(PortKey),
    CopyText { label: &'static str, text: String },
    // Group management
    NewGroup,
    NewSubgroup(String),
    EditGroup(String),
    MoveGroupIntoGroup { group: String, target_group: String },
    ToggleGroupPin(String),
    DeleteGroup(String),
    DeleteGroups(Vec<String>),
    SetGroupsColor { groups: Vec<String>, color: ServiceColor },
    SetGroupsPinned { groups: Vec<String>, pinned: bool },
    StartGroups(Vec<String>),
    StopGroups(Vec<String>),
    DeleteServices(Vec<String>),
    SetServicesColor { ids: Vec<String>, color: ServiceColor },
    SetServicesIcon { ids: Vec<String>, icon: ServiceIcon },
    SetServicesPinned { ids: Vec<String>, pinned: bool },
    MoveServicesToGroup { ids: Vec<String>, group: String },
    ReorderGroup { group: String, target_group: String, after: bool },
    ViewConfigChanged,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LogStreamFilter {
    #[default]
    All,
    Stdout,
    Stderr,
    System,
    Errors,
}

impl LogStreamFilter {
    fn label(self) -> &'static str {
        match self {
            LogStreamFilter::All => "All",
            LogStreamFilter::Stdout => "Stdout",
            LogStreamFilter::Stderr => "Stderr",
            LogStreamFilter::System => "System",
            LogStreamFilter::Errors => "Errors",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TreeDrag {
    Service(String),
    Group(String),
}

#[derive(Clone, Debug)]
enum DropTarget {
    IntoGroup {
        group: String,
        rect: Rect,
    },
    GroupIntoGroup {
        target_group: String,
        rect: Rect,
    },
    ServiceSlot {
        target_id: String,
        target_group: Option<String>,
        after: bool,
        line_y: f32,
        left: f32,
        right: f32,
    },
    GroupSlot {
        target_group: String,
        after: bool,
        line_y: f32,
        left: f32,
        right: f32,
    },
}

pub struct ServicesUiState {
    pub selected_id: Option<String>,
    pub selected_groups: HashSet<String>,
    pub quick_scan_running: bool,
    group_selection_anchor: Option<String>,
    visible_groups_order: Vec<String>,
    prev_groups_order: Vec<String>,
    pub selected_services: HashSet<String>,
    service_selection_anchor: Option<String>,
    visible_services_order: Vec<String>,
    prev_services_order: Vec<String>,
    pub active_run_id: Option<u64>,
    pub search: String,
    /// Move keyboard focus to the sidebar search field on the next frame.
    focus_search: bool,
    pub log_filter: String,
    pub stream_filter: LogStreamFilter,
    pub auto_scroll: bool,
    pub copy_on_select: bool,
    pub last_copied_info: Option<(std::time::Instant, usize)>,
    last_copied_text: String,
    pub view: ServiceViewConfig,
    pub organizer_open: bool,
    pub ports_dialog_service_id: Option<String>,
    pub terminal: TerminalManager,
    pub sidebar_collapsed: bool,
    pub ports_tab_open: bool,
    pub ports_tab_active: bool,
    pub ram_tab_open: bool,
    pub ram_tab_active: bool,
    drag: Option<TreeDrag>,
    /// Service to expand to and scroll to on this frame.
    reveal_id: Option<String>,
    tab_drag: Option<u64>,
    /// Run-tab groups collapsed into a single chip (Chrome-style tab groups).
    collapsed_run_groups: HashSet<String>,
    /// Group path keys explicitly collapsed while a search filter is active.
    /// Cleared when the search query is emptied so normal `view.collapsed_groups`
    /// state is preserved.
    search_collapsed: HashSet<String>,
    /// Run shown in the right pane when the workbench is split in two.
    pub split_run_id: Option<u64>,
    /// Whether the right pane (instead of the left) receives tab clicks.
    pub split_focus_right: bool,
    split_ratio: f32,
    /// Content area of the previous frame (drop zone for "split by drag").
    last_content_rect: Option<Rect>,
    /// Services of recently closed run tabs (for Ctrl+Shift+T).
    pub closed_run_services: Vec<String>,
    last_tab_focus: Option<(Option<u64>, bool, bool, usize)>,
    /// Short-lived cache for `Path::exists()` checks when highlighting log paths.
    path_exists_cache: HashMap<String, (std::time::Instant, bool)>,
}

impl Default for ServicesUiState {
    fn default() -> Self {
        Self {
            selected_id: None,
            selected_groups: HashSet::new(),
            quick_scan_running: false,
            group_selection_anchor: None,
            visible_groups_order: Vec::new(),
            prev_groups_order: Vec::new(),
            selected_services: HashSet::new(),
            service_selection_anchor: None,
            visible_services_order: Vec::new(),
            prev_services_order: Vec::new(),
            active_run_id: None,
            search: String::new(),
            focus_search: false,
            log_filter: String::new(),
            stream_filter: LogStreamFilter::All,
            auto_scroll: true,
            copy_on_select: true,
            last_copied_info: None,
            last_copied_text: String::new(),
            view: ServiceViewConfig::default(),
            organizer_open: false,
            ports_dialog_service_id: None,
            terminal: TerminalManager::default(),
            sidebar_collapsed: false,
            ports_tab_open: false,
            ports_tab_active: false,
            ram_tab_open: false,
            ram_tab_active: false,
            drag: None,
            reveal_id: None,
            tab_drag: None,
            collapsed_run_groups: HashSet::new(),
            search_collapsed: HashSet::new(),
            split_run_id: None,
            split_focus_right: false,
            split_ratio: 0.5,
            last_content_rect: None,
            closed_run_services: Vec::new(),
            last_tab_focus: None,
            path_exists_cache: HashMap::new(),
        }
    }
}

impl ServicesUiState {
    pub fn with_view(view: ServiceViewConfig) -> Self {
        let search = view.search.clone();
        Self {
            search,
            view,
            ..Default::default()
        }
    }

    /// Services being dragged in the sidebar: the whole selection when one of it is.
    pub fn dragged_services(&self, services_list: &[DevServiceConfig]) -> Vec<String> {
        let Some(TreeDrag::Service(id)) = &self.drag else {
            return Vec::new();
        };
        if self.selected_services.len() > 1 && self.selected_services.contains(id) {
            services_list
                .iter()
                .filter(|s| self.selected_services.contains(&s.id))
                .map(|s| s.id.clone())
                .collect()
        } else {
            vec![id.clone()]
        }
    }

    /// Selects a service and makes its sidebar row visible: filters which might
    /// hide it are cleared, its groups expand and the list scrolls to it.
    pub fn reveal_service(&mut self, id: &str) {
        self.clear_filters();
        self.clear_multi_selection();
        self.sidebar_collapsed = false;
        self.selected_id = Some(id.to_string());
        self.reveal_id = Some(id.to_string());
    }

    /// Expands the group `path_key` when it holds the service being revealed.
    fn expand_for_reveal(&mut self, path_key: &str, items: &[&DevServiceConfig]) {
        if let Some(id) = &self.reveal_id
            && items.iter().any(|s| &s.id == id)
        {
            self.view.collapsed_groups.remove(path_key);
        }
    }

    pub fn clear_multi_selection(&mut self) {
        self.selected_groups.clear();
        self.group_selection_anchor = None;
        self.selected_services.clear();
        self.service_selection_anchor = None;
    }

    /// Ctrl+A: select every custom group and every service.
    pub fn select_all(&mut self, services_list: &[DevServiceConfig]) {
        self.selected_groups = self.existing_groups(services_list).into_iter().collect();
        self.selected_services = services_list.iter().map(|s| s.id.clone()).collect();
    }

    pub fn has_multi_selection(&self) -> bool {
        !self.selected_groups.is_empty() || self.selected_services.len() > 1
    }

    pub fn existing_groups(&self, services_list: &[DevServiceConfig]) -> Vec<String> {
        let mut set: HashSet<String> = HashSet::new();
        let mut out: Vec<String> = Vec::new();
        for g in &self.view.group_order {
            let t = g.trim();
            if !t.is_empty() && !is_scoped_group_meta_key(t) && set.insert(t.to_string()) {
                out.push(t.to_string());
            }
        }
        for k in self.view.group_meta.keys() {
            let t = k.trim();
            if !t.is_empty() && !is_scoped_group_meta_key(t) && set.insert(t.to_string()) {
                out.push(t.to_string());
            }
        }
        for s in services_list {
            let g = normalized_group(&s.group);
            if set.insert(g.clone()) {
                out.push(g);
            }
        }
        out
    }

    pub fn group_color(&self, name: &str) -> ServiceColor {
        self.view
            .group_meta
            .get(name)
            .map(|m| m.color)
            .unwrap_or(ServiceColor::Amber)
    }

    pub fn group_pinned(&self, name: &str) -> bool {
        self.view
            .group_meta
            .get(name)
            .is_some_and(|m| m.pinned)
    }

    pub fn is_dim_group_pinned(&self, dim: ServiceGroupBy, name: &str) -> bool {
        let key = group_pin_key(dim, name);
        if self.group_pinned(&key) {
            return true;
        }
        if dim == ServiceGroupBy::Directory && self.view.dir_case_insensitive {
            return self.view.group_meta.iter().any(|(k, m)| {
                m.pinned && k.starts_with("dir::") && k.eq_ignore_ascii_case(&key)
            });
        }
        false
    }

    /// Type-to-filter: text typed while no input field owns the keyboard goes to
    /// the sidebar search, and Esc clears it. Returns `true` when the query changed.
    pub fn handle_type_to_search(&mut self, ctx: &egui::Context, runs: &[u64]) -> bool {
        if self.sidebar_collapsed || egui::Popup::is_any_open(ctx) {
            return false;
        }
        // The read-only log view takes focus on click but has no use for typed text.
        let focused = ctx.memory(|m| m.focused());
        let other_input = focused.is_some_and(|id| {
            id != egui::Id::unique(SEARCH_ID)
                && !runs.iter().any(|&run| id == log_edit_id(run))
        });
        if other_input {
            return false;
        }

        // Esc first cancels a drag or multi-selection (handled in `show`).
        if self.drag.is_none()
            && self.tab_drag.is_none()
            && !self.has_multi_selection()
            && !self.search.is_empty()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.search.clear();
            self.view.search.clear();
            self.search_collapsed.clear();
            if let Some(id) = focused {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
            return true;
        }

        // The focused search field reads its own input.
        if focused == Some(egui::Id::unique(SEARCH_ID)) {
            return false;
        }
        let mut typed = String::new();
        let starts_empty = self.search.is_empty();
        ctx.input_mut(|i| {
            i.events.retain(|event| match event {
                egui::Event::Text(text)
                    if !(starts_empty && typed.is_empty() && text.trim().is_empty()) =>
                {
                    typed.push_str(text);
                    false
                }
                _ => true,
            });
        });
        if typed.is_empty() {
            return false;
        }
        self.search.push_str(&typed);
        self.view.search = self.search.clone();
        self.focus_search = true;
        true
    }

    fn has_active_filters(&self) -> bool {
        !self.search.trim().is_empty()
            || self.view.running_only
            || self.view.errors_only
            || self.view.runner_filter.is_some()
    }

    fn has_search_query(&self) -> bool {
        !self.search.trim().is_empty()
    }

    /// Whether a group row is expanded. When a search filter is active, groups
    /// start expanded unless the user explicitly collapsed them during the search.
    fn is_group_open(&self, path_key: &str, has_search: bool) -> bool {
        if has_search {
            !self.search_collapsed.contains(path_key)
        } else {
            !self.view.collapsed_groups.contains(path_key)
        }
    }

    /// Toggle a group's collapsed state. Returns `true` when the persisted
    /// `view.collapsed_groups` changed (i.e. no search filter is active).
    fn toggle_group_collapsed(&mut self, path_key: &str) -> bool {
        if self.has_search_query() {
            if !self.search_collapsed.remove(path_key) {
                self.search_collapsed.insert(path_key.to_string());
            }
            false
        } else {
            if !self.view.collapsed_groups.remove(path_key) {
                self.view.collapsed_groups.insert(path_key.to_string());
            }
            true
        }
    }

    /// Expand all groups. Returns `true` when persisted `view.collapsed_groups` changed.
    fn expand_all_groups(&mut self) -> bool {
        if self.has_search_query() {
            self.search_collapsed.clear();
            false
        } else {
            self.view.collapsed_groups.clear();
            true
        }
    }

    /// Collapse all given group keys. Returns `true` when persisted `view.collapsed_groups` changed.
    fn collapse_all_groups(&mut self, keys: impl IntoIterator<Item = String>) -> bool {
        if self.has_search_query() {
            self.search_collapsed.extend(keys);
            false
        } else {
            self.view.collapsed_groups.extend(keys);
            true
        }
    }

    fn clear_filters(&mut self) {
        self.search.clear();
        self.view.search.clear();
        self.search_collapsed.clear();
        self.view.running_only = false;
        self.view.errors_only = false;
        self.view.runner_filter = None;
    }
}

const SEARCH_ID: &str = "svc-sidebar-search";

fn log_edit_id(run_id: u64) -> egui::Id {
    egui::Id::unique(("svc-log-edit", run_id))
}

pub(crate) fn normalized_group(raw: &str) -> String {
    let t = nightrun_core::model::normalize_group_path(raw);
    if t.is_empty() {
        "Ungrouped".to_string()
    } else {
        t
    }
}

/// Two equal-width buttons that rescan the service folders without any dialog.
fn quick_scan_buttons(ui: &mut Ui, running: bool, actions: &mut Vec<ServicesAction>) {
    let gap = 6.0;
    let size = vec2((ui.available_width() - gap) * 0.5, 24.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (label, deep, tip) in [
            (
                "⟳  Quick refresh",
                false,
                "Add new scripts found in your service folders, without asking",
            ),
            (
                "➕  Quick add new",
                true,
                "Also search subfolders and neighboring projects, and add what is new",
            ),
        ] {
            let button = egui::Button::new(RichText::new(label).font(semibold(11.5))).min_size(size);
            if ui
                .add_enabled(!running, button)
                .pointer()
                .on_hover_text(tip)
                .on_disabled_hover_text("Scanning…")
                .clicked()
            {
                actions.push(ServicesAction::QuickScan { deep });
            }
        }
    });
}

pub(crate) fn runner_accent(runner: ServiceRunner, p: &Palette) -> Color32 {
    match runner {
        ServiceRunner::Batch => p.modified,
        ServiceRunner::PowerShell => p.accent,
        ServiceRunner::Node => p.added,
        ServiceRunner::Cmd | ServiceRunner::Auto => p.text_dim,
    }
}

pub(crate) fn color_rgb(col: ServiceColor) -> Color32 {
    let (r, g, b) = col.rgb();
    Color32::from_rgb(r, g, b)
}

fn layout_single_line_truncated(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_string(),
        egui::TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width: max_width.max(1.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    painter.layout_job(job)
}

fn color_swatch_menu_item(ui: &mut Ui, col: ServiceColor, selected: bool) -> egui::Response {
    let c = color_rgb(col);
    let label = format!("     {}", col.label());
    let resp = ui.selectable_label(selected, label);
    let dot_pos = pos2(resp.rect.left() + 9.0, resp.rect.center().y);
    ui.painter().circle_filled(dot_pos, 4.5, c);
    resp
}

fn icon_menu_item(ui: &mut Ui, icon: ServiceIcon, selected: bool, p: &Palette) -> egui::Response {
    let label = format!("     {}", icon.label());
    let resp = ui.selectable_label(selected, label);
    let icon_rect = Rect::from_center_size(
        pos2(resp.rect.left() + 10.0, resp.rect.center().y),
        vec2(12.0, 12.0),
    );
    if let Some(vec_icon) = widgets::service_icon_to_icon(icon) {
        let fg = if selected { p.accent } else { p.text_dim };
        widgets::paint_icon(ui.painter(), icon_rect, vec_icon, fg);
    } else {
        ui.painter().circle_stroke(
            icon_rect.center(),
            3.5,
            Stroke::new(1.0, p.text_dim.gamma_multiply(0.6)),
        );
    }
    resp
}

/// Paint a status dot. When `is_live` is true, pulses smoothly with a breathing halo
/// and schedules gentle repaints so the animation stays alive without wasting CPU when stopped.
fn paint_status_dot(ui: &Ui, center: Pos2, radius: f32, color: Color32, is_live: bool) {
    if is_live {
        let t = ui.ctx().input(|i| i.time);
        let pulse = ((t * 3.4).sin() * 0.5 + 0.5) as f32; // 0.0..=1.0
        let halo_r = radius * (1.45 + 0.85 * pulse);
        let halo_alpha = 0.38 * (1.0 - 0.62 * pulse);
        ui.painter()
            .circle_filled(center, halo_r, color.gamma_multiply(halo_alpha));
        let core_r = radius * (0.94 + 0.08 * pulse);
        ui.painter().circle_filled(center, core_r, color);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(40));
    } else {
        ui.painter().circle_filled(center, radius, color);
    }
}

fn select_range(order: &[String], anchor: Option<&str>, target: &str) -> Vec<String> {
    if let Some(anc) = anchor
        && let (Some(i1), Some(i2)) = (
            order.iter().position(|x| x == anc),
            order.iter().position(|x| x == target),
        )
    {
        let (lo, hi) = if i1 <= i2 { (i1, i2) } else { (i2, i1) };
        return order[lo..=hi].to_vec();
    }
    vec![target.to_string()]
}

fn status_color(status: DevServiceState, has_errors: bool, p: &Palette) -> Color32 {
    match status {
        DevServiceState::Running if has_errors => p.modified,
        DevServiceState::Running => p.added,
        DevServiceState::Starting | DevServiceState::Restarting => p.modified,
        DevServiceState::Crashed => p.deleted,
        DevServiceState::Stopped if has_errors => p.deleted.gamma_multiply(0.85),
        DevServiceState::Stopped => p.text_dim.gamma_multiply(0.65),
    }
}

fn blend(base: Color32, tint: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    Color32::from_rgb(
        (base.r() as f32 * inv + tint.r() as f32 * t).round() as u8,
        (base.g() as f32 * inv + tint.g() as f32 * t).round() as u8,
        (base.b() as f32 * inv + tint.b() as f32 * t).round() as u8,
    )
}

fn status_pill(ui: &mut Ui, status: DevServiceState, p: &Palette) {
    let dark = ui.visuals().dark_mode;
    let color = match status {
        DevServiceState::Running => p.added,
        DevServiceState::Starting | DevServiceState::Restarting => p.modified,
        DevServiceState::Crashed => p.deleted,
        DevServiceState::Stopped => p.text_dim,
    };
    let is_live = matches!(
        status,
        DevServiceState::Running | DevServiceState::Starting | DevServiceState::Restarting
    );
    let fill = blend(p.bg, color, if dark { 0.16 } else { 0.10 });
    let border = blend(p.border, color, if dark { 0.38 } else { 0.30 });
    let fg = if dark {
        color
    } else {
        blend(color, Color32::BLACK, 0.12)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(status.label().to_string(), semibold(10.5), fg);
    let h = 20.0;
    let w = 8.0 + 6.0 + 5.0 + galley.size().x + 9.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter().rect_filled(rect, h * 0.5, fill);
    ui.painter()
        .rect_stroke(rect, h * 0.5, Stroke::new(1.0, border), StrokeKind::Inside);

    let dot_center = pos2(rect.left() + 10.5, rect.center().y);
    paint_status_dot(ui, dot_center, 2.5, color, is_live);

    ui.painter().galley(
        pos2(
            dot_center.x + 8.0,
            rect.center().y - galley.size().y * 0.5 - 0.5,
        ),
        galley,
        fg,
    );
}

fn live_port_chip(ui: &mut Ui, port: u16, p: &Palette) -> egui::Response {
    let dark = ui.visuals().dark_mode;
    let label = format!(":{port}");
    let galley = ui
        .painter()
        .layout_no_wrap(label, FontId::monospace(10.5), p.text);
    let h = 20.0;
    let w = 7.0 + 5.0 + 5.0 + galley.size().x + 5.0 + 8.0 + 7.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let hovered = resp.hovered();

    let fill = if hovered {
        blend(p.bg, p.added, if dark { 0.16 } else { 0.09 })
    } else if dark {
        p.control
    } else {
        p.panel_bg
    };
    let border = if hovered {
        blend(p.border, p.added, if dark { 0.55 } else { 0.45 })
    } else {
        p.border
    };
    ui.painter().rect_filled(rect, 5.0, fill);
    ui.painter()
        .rect_stroke(rect, 5.0, Stroke::new(1.0, border), StrokeKind::Inside);

    let dot_c = pos2(rect.left() + 9.5, rect.center().y);
    ui.painter().circle_filled(dot_c, 2.3, p.added);

    let tx = dot_c.x + 6.5;
    let ty = rect.center().y - galley.size().y * 0.5 - 1.0;
    let text_col = if hovered && !dark {
        blend(p.added, Color32::BLACK, 0.25)
    } else if hovered {
        p.text
    } else {
        p.text
    };
    ui.painter().galley(pos2(tx, ty), galley, text_col);

    // Subtle external-link arrow (↗)
    let ax = rect.right() - 10.5;
    let ay = rect.center().y;
    let arrow_col = if hovered { p.added } else { p.text_dim };
    let st = Stroke::new(1.15, arrow_col);
    ui.painter()
        .line_segment([pos2(ax - 2.4, ay + 2.4), pos2(ax + 2.4, ay - 2.4)], st);
    ui.painter()
        .line_segment([pos2(ax - 0.6, ay - 2.4), pos2(ax + 2.4, ay - 2.4)], st);
    ui.painter()
        .line_segment([pos2(ax + 2.4, ay - 2.4), pos2(ax + 2.4, ay + 0.6)], st);

    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn header_divider(ui: &mut Ui, height: f32, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(1.0, height), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(rect.center().x, rect.top()),
            pos2(rect.center().x, rect.bottom()),
        ],
        Stroke::new(1.0, p.border),
    );
}

fn header_stop_button(ui: &mut Ui, p: &Palette) -> egui::Response {
    let dark = ui.visuals().dark_mode;
    let font = semibold(11.5);
    let fg_rest = if dark {
        p.deleted
    } else {
        blend(p.deleted, Color32::BLACK, 0.06)
    };
    let galley = ui
        .painter()
        .layout_no_wrap("Stop".to_string(), font.clone(), fg_rest);
    let h = 26.0;
    let w = (10.0 + 10.0 + 5.0 + galley.size().x + 12.0).max(66.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let hovered = resp.hovered();

    let (fill, border, fg) = if hovered {
        (p.danger_fill, p.danger_fill, Color32::WHITE)
    } else {
        (
            blend(p.bg, p.deleted, if dark { 0.16 } else { 0.08 }),
            blend(p.border, p.deleted, if dark { 0.42 } else { 0.34 }),
            fg_rest,
        )
    };
    ui.painter().rect_filled(rect, Radius::MD, fill);
    ui.painter()
        .rect_stroke(rect, Radius::MD, Stroke::new(1.0, border), StrokeKind::Inside);

    let icon_size = 7.5;
    let total_inner = icon_size + 6.0 + galley.size().x;
    let start_x = rect.center().x - total_inner * 0.5;
    ui.painter().rect_filled(
        Rect::from_center_size(
            pos2(start_x + icon_size * 0.5, rect.center().y),
            vec2(icon_size, icon_size),
        ),
        1.5,
        fg,
    );
    let galley = ui
        .painter()
        .layout_no_wrap("Stop".to_string(), font, fg);
    ui.painter().galley(
        pos2(
            start_x + icon_size + 6.0,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );

    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn header_play_button(ui: &mut Ui, p: &Palette) -> egui::Response {
    let font = semibold(11.5);
    let fg = Color32::WHITE;
    let galley = ui
        .painter()
        .layout_no_wrap("Play".to_string(), font.clone(), fg);
    let h = 26.0;
    let w = (10.0 + 13.0 + 5.0 + galley.size().x + 12.0).max(74.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let hovered = resp.hovered();

    let fill = if hovered {
        Color32::from_rgb(
            p.success_fill.r().saturating_add(12),
            p.success_fill.g().saturating_add(12),
            p.success_fill.b().saturating_add(12),
        )
    } else {
        p.success_fill
    };
    ui.painter().rect_filled(rect, Radius::MD, fill);
    ui.painter().rect_stroke(
        rect,
        Radius::MD,
        Stroke::new(1.0, Color32::from_black_alpha(28)),
        StrokeKind::Inside,
    );

    let icon_w = 13.0;
    let total_inner = icon_w + 5.0 + galley.size().x;
    let start_x = rect.center().x - total_inner * 0.5;
    widgets::paint_icon(
        ui.painter(),
        Rect::from_center_size(pos2(start_x + icon_w * 0.5, rect.center().y), vec2(13.0, 13.0)),
        Icon::Play,
        fg,
    );
    ui.painter().galley(
        pos2(start_x + icon_w + 5.0, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );

    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.on_hover_text("Start this service again")
}

fn header_toggle_icon_btn(
    ui: &mut Ui,
    icon: Icon,
    active: bool,
    tooltip: &str,
    p: &Palette,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 24.0), Sense::click());
    if active {
        ui.painter().rect_filled(rect, 4.5, p.accent.gamma_multiply(0.18));
        ui.painter().rect_stroke(
            rect,
            4.5,
            Stroke::new(1.0, p.accent.gamma_multiply(0.45)),
            StrokeKind::Inside,
        );
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 4.5, p.hover);
    }
    let fg = if active {
        p.accent
    } else if resp.hovered() {
        p.text
    } else {
        p.text_dim
    };
    widgets::paint_icon(ui.painter(), rect.shrink(5.0), icon, fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.on_hover_text(tooltip)
}

fn header_icon_btn(ui: &mut Ui, icon: Icon, tooltip: &str, p: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 24.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 4.5, p.hover);
    }
    let fg = if resp.hovered() { p.text } else { p.text_dim };
    widgets::paint_icon(ui.painter(), rect.shrink(5.0), icon, fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.on_hover_text(tooltip)
}

fn header_bordered_icon_btn(ui: &mut Ui, icon: Icon, tooltip: &str, p: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    let fill = if resp.hovered() { p.hover } else { p.control };
    ui.painter().rect_filled(rect, Radius::MD, fill);
    ui.painter()
        .rect_stroke(rect, Radius::MD, Stroke::new(1.0, p.border), StrokeKind::Inside);
    let fg = if resp.hovered() { p.text } else { p.text_dim };
    widgets::paint_icon(ui.painter(), rect.shrink(5.5), icon, fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.on_hover_text(tooltip)
}

fn bottom_border(painter: &egui::Painter, rect: Rect, color: Color32) {
    painter.line_segment(
        [
            pos2(rect.left(), rect.bottom()),
            pos2(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0, color),
    );
}

fn runner_badge(ui: &mut Ui, runner: ServiceRunner, p: &Palette) {
    let rc = runner_accent(runner, p);
    Frame::new()
        .fill(rc.gamma_multiply(0.14))
        .stroke(Stroke::new(1.0, rc.gamma_multiply(0.34)))
        .corner_radius(3.5)
        .inner_margin(Margin::symmetric(4, 0))
        .show(ui, |ui| {
            ui.label(
                RichText::new(runner.badge())
                    .font(semibold(9.0))
                    .color(rc),
            );
        });
}

/// Find `(start_byte, end_byte)` ranges of `http://` and `https://` URLs in `text`.
fn find_urls(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut search_from = 0;
    while search_from < text.len() {
        let rest = &text[search_from..];
        let next_http = rest.find("http://").map(|i| search_from + i);
        let next_https = rest.find("https://").map(|i| search_from + i);
        let Some(start) = (match (next_http, next_https) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) | (None, Some(a)) => Some(a),
            (None, None) => None,
        }) else {
            break;
        };
        let after = &text[start..];
        let raw_len = after
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
            .unwrap_or(after.len());
        let mut end = start + raw_len;
        while end > start {
            let ch = text[..end].chars().next_back().unwrap_or(' ');
            if matches!(ch, '.' | ',' | ';' | ')' | ']' | '}' | '!' | '?') {
                end -= ch.len_utf8();
            } else {
                break;
            }
        }
        if end > start + 8 {
            out.push((start, end));
        }
        search_from = (start + raw_len).max(start + 1);
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum LogLinkTarget {
    Url(String),
    Path(String),
}

fn is_windows_abs_path(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/')
}

fn is_unc_path(s: &str) -> bool {
    s.starts_with(r"\\") && s.len() > 3 && s[2..].contains('\\')
}

/// Strip trailing `:line` or `:line:col` suffixes (e.g. `foo.rs:335:4` -> `foo.rs`).
fn strip_line_col_suffix(s: &str) -> &str {
    // Strip at most two trailing `:digits` segments, being careful not to strip `C:`
    let mut cur = s;
    for _ in 0..2 {
        if let Some((head, tail)) = cur.rsplit_once(':')
            && !tail.is_empty()
            && tail.bytes().all(|b| b.is_ascii_digit())
            && !head.is_empty()
            && !(head.len() == 1 && head.as_bytes()[0].is_ascii_alphabetic())
        {
            cur = head;
        } else {
            break;
        }
    }
    cur
}

/// Clean up `.` / `..` segments and normalize slashes without adding Windows `\\?\` prefix.
fn normalize_path_for_explorer(path: &std::path::Path) -> String {
    use std::path::Component;
    let mut out = std::path::PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp);
                }
            }
            _ => out.push(comp),
        }
    }
    let s = out.to_string_lossy().into_owned();
    if cfg!(windows) {
        s.replace('/', "\\")
    } else {
        s
    }
}

fn cached_path_exists(
    path: &str,
    cache: &mut HashMap<String, (std::time::Instant, bool)>,
) -> bool {
    const TTL: std::time::Duration = std::time::Duration::from_secs(5);
    const MAX_ENTRIES: usize = 4096;
    let now = std::time::Instant::now();
    if let Some(&(ts, exists)) = cache.get(path)
        && now.duration_since(ts) < TTL
    {
        return exists;
    }
    if cache.len() >= MAX_ENTRIES {
        cache.clear();
    }
    let exists = std::path::Path::new(path).exists();
    cache.insert(path.to_string(), (now, exists));
    exists
}

fn is_path_delim(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '<' | '>' | '`' | '|' | '*' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | ';' | ','
        )
}

fn resolve_path_candidate<F>(candidate: &str, working_dir: &str, mut exists_fn: F) -> Option<String>
where
    F: FnMut(&str) -> bool,
{
    let cleaned = strip_line_col_suffix(candidate);
    if cleaned.is_empty() {
        return None;
    }

    if is_windows_abs_path(cleaned) || is_unc_path(cleaned) {
        let normalized = normalize_path_for_explorer(std::path::Path::new(cleaned));
        if exists_fn(&normalized) {
            return Some(normalized);
        }
        return None;
    }

    // Relative path: require at least one separator, non-empty working_dir, and not a URL/comment.
    let wd = working_dir.trim();
    if wd.is_empty()
        || !cleaned.contains(['\\', '/'])
        || cleaned.contains("://")
        || cleaned.starts_with("//")
    {
        return None;
    }
    // Reject bare separators or dot-only tokens like `/` or `./`
    if cleaned
        .bytes()
        .all(|b| matches!(b, b'\\' | b'/' | b'.'))
    {
        return None;
    }
    let rel_norm = if cfg!(windows) {
        cleaned.replace('/', "\\")
    } else {
        cleaned.to_string()
    };
    let joined = std::path::Path::new(wd).join(rel_norm);
    let normalized = normalize_path_for_explorer(&joined);
    if exists_fn(&normalized) {
        Some(normalized)
    } else {
        None
    }
}

/// Find sorted, non-overlapping `(start_byte, end_byte, LogLinkTarget)` spans in `text`.
/// URLs take precedence over file/folder paths.
fn find_log_links_with<F>(
    text: &str,
    working_dir: &str,
    mut exists_fn: F,
) -> Vec<(usize, usize, LogLinkTarget)>
where
    F: FnMut(&str) -> bool,
{
    let urls = find_urls(text);
    let mut links: Vec<(usize, usize, LogLinkTarget)> = urls
        .iter()
        .map(|&(s, e)| (s, e, LogLinkTarget::Url(text[s..e].to_string())))
        .collect();

    let overlaps_url = |s: usize, e: usize| urls.iter().any(|&(us, ue)| s < ue && e > us);

    // Scan whitespace/delimiter-separated tokens for absolute or relative paths.
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = text[i..].chars().next().unwrap_or(' ');
        if is_path_delim(ch) {
            i += ch.len_utf8();
            continue;
        }
        let tok_start = i;
        while i < bytes.len() {
            let c = text[i..].chars().next().unwrap_or(' ');
            if is_path_delim(c) {
                break;
            }
            i += c.len_utf8();
        }
        let mut tok_end = i;
        while tok_end > tok_start {
            let tail = text[..tok_end].chars().next_back().unwrap_or(' ');
            if matches!(tail, '.' | ',' | ';' | ':' | '!' | '?') {
                tok_end -= tail.len_utf8();
            } else {
                break;
            }
        }
        if tok_end <= tok_start + 1 || overlaps_url(tok_start, tok_end) {
            continue;
        }
        let tok = &text[tok_start..tok_end];
        if let Some(resolved) = resolve_path_candidate(tok, working_dir, &mut exists_fn) {
            links.push((tok_start, tok_end, LogLinkTarget::Path(resolved)));
        }
    }

    links.sort_by_key(|(s, e, _)| (*s, *e));
    links
}

/// Extract port number from a `http(s)://host:PORT...` URL if present.
fn port_from_url(url: &str) -> Option<u16> {
    let without_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let authority = without_scheme.split('/').next()?;
    let port_str = authority.rsplit_once(':')?.1;
    port_str.parse::<u16>().ok()
}

/// Find all unique listening ports owned by `rt` (or matching `svc.expected_port`).
fn find_all_live_ports<'a>(
    svc: &DevServiceConfig,
    rt: &nightrun_core::services::ServiceRuntime,
    snapshot: &'a PortSnapshot,
) -> Vec<&'a nightrun_core::model::PortEntry> {
    let mut out: Vec<&'a nightrun_core::model::PortEntry> = Vec::new();
    let mut seen_ports: HashSet<u16> = HashSet::new();

    if let Some(expected) = svc.expected_port
        && let Some(entry) = snapshot
            .entries
            .iter()
            .find(|e| e.state.is_listening() && e.local_port == expected)
        && seen_ports.insert(entry.local_port)
    {
        out.push(entry);
    }

    if let Some(pid) = rt.pid {
        let mut owned: HashSet<u32> = HashSet::new();
        owned.insert(pid);
        for (desc_pid, _) in nightrun_core::tree::descendants_with_depth(pid, &snapshot.processes)
        {
            owned.insert(desc_pid);
        }
        for entry in &snapshot.entries {
            if entry.state.is_listening()
                && owned.contains(&entry.pid)
                && seen_ports.insert(entry.local_port)
            {
                out.push(entry);
            }
        }
    }

    out.sort_by_key(|e| e.local_port);
    out
}

#[derive(Clone, Debug)]
struct ServicePortInfo {
    port: u16,
    url: String,
    run_id: u64,
    run_title: String,
    pid: Option<u32>,
    live_in_snapshot: bool,
}

/// Collect all listening / log-announced ports across all active runs of `svc`.
fn collect_service_ports(
    svc: &DevServiceConfig,
    manager: &ServiceManager,
    snapshot: &PortSnapshot,
) -> Vec<ServicePortInfo> {
    let mut out: Vec<ServicePortInfo> = Vec::new();
    let mut seen: HashSet<(u64, u16)> = HashSet::new();

    for run in manager.runs_for_service(&svc.id) {
        if !run.is_active() {
            continue;
        }
        let rt = &run.runtime;
        let run_title = run.tab_title();

        let mut log_url_by_port: HashMap<u16, String> = HashMap::new();
        for line in rt.snapshot_logs() {
            for (s, e) in find_urls(&line.text) {
                let u = &line.text[s..e];
                if let Some(port) = port_from_url(u) {
                    log_url_by_port
                        .entry(port)
                        .or_insert_with(|| u.to_string());
                }
            }
        }

        // Snapshot live ports owned by this run (preferring log URL scheme if present).
        for entry in find_all_live_ports(svc, rt, snapshot) {
            if seen.insert((run.run_id, entry.local_port)) {
                let url = log_url_by_port
                    .remove(&entry.local_port)
                    .unwrap_or_else(|| entry.browser_url());
                out.push(ServicePortInfo {
                    port: entry.local_port,
                    url,
                    run_id: run.run_id,
                    run_title: run_title.clone(),
                    pid: rt.pid,
                    live_in_snapshot: true,
                });
            }
        }

        // Any ports announced in logs that aren't in the latest snapshot yet.
        let mut remaining: Vec<(u16, String)> = log_url_by_port.into_iter().collect();
        remaining.sort_by_key(|(port, _)| *port);
        for (port, url) in remaining {
            if seen.insert((run.run_id, port)) {
                out.push(ServicePortInfo {
                    port,
                    url,
                    run_id: run.run_id,
                    run_title: run_title.clone(),
                    pid: rt.pid,
                    live_in_snapshot: false,
                });
            }
        }
    }

    out.sort_by_key(|info| (info.port, info.run_id));
    out
}

/// Format a compact label for the sidebar port badge.
fn format_ports_badge(ports: &[ServicePortInfo]) -> String {
    if ports.is_empty() {
        return String::new();
    }
    let mut unique: Vec<u16> = Vec::new();
    for info in ports {
        if !unique.contains(&info.port) {
            unique.push(info.port);
        }
    }
    if unique.len() == 1 {
        if ports.len() > 1 {
            format!(":{} ×{}", unique[0], ports.len())
        } else {
            format!(":{}", unique[0])
        }
    } else if unique.len() == 2 {
        format!(":{} :{}", unique[0], unique[1])
    } else {
        format!(":{} +{}", unique[0], unique.len() - 1)
    }
}

fn compact_dir(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.len() <= 40 {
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
        format!("…{}", &trimmed[trimmed.len().saturating_sub(36)..])
    }
}

fn paint_toolbar_icon_btn(
    ui: &mut Ui,
    icon: Icon,
    tooltip: &str,
    active: bool,
    tint: Option<Color32>,
) -> egui::Response {
    let p = Palette::of(ui);
    let size = vec2(24.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if active {
        p.accent.gamma_multiply(0.18)
    } else if resp.hovered() {
        p.hover
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, 4.0, bg);
    }
    let fg = tint.unwrap_or(if active || resp.hovered() {
        p.text
    } else {
        p.text_dim
    });
    widgets::paint_icon(ui.painter(), rect.shrink(4.5), icon, fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.on_hover_text(tooltip)
}

fn toggle_pill(
    ui: &mut Ui,
    label: &str,
    active: bool,
    dot_color: Option<Color32>,
    accent: Color32,
) -> egui::Response {
    let p = Palette::of(ui);
    let fill = if active {
        accent.gamma_multiply(0.16)
    } else {
        p.bg
    };
    let stroke = if active {
        Stroke::new(1.0, accent.gamma_multiply(0.55))
    } else {
        Stroke::new(1.0, p.border)
    };
    let text_col = if active { accent } else { p.text_dim };
    let font = semibold(10.0);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, text_col);
    let dot_w = if dot_color.is_some() { 10.0 } else { 0.0 };
    let desired = vec2(galley.size().x + dot_w + 12.0, 20.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let fill = if resp.hovered() && !active { p.hover } else { fill };
    ui.painter().rect_filled(rect, 10.0, fill);
    ui.painter().rect_stroke(rect, 10.0, stroke, StrokeKind::Inside);
    let mut x = rect.left() + 6.0;
    if let Some(dc) = dot_color {
        ui.painter().circle_filled(pos2(x + 3.0, rect.center().y), 2.8, dc);
        x += 10.0;
    }
    ui.painter().galley(
        pos2(x, rect.center().y - galley.size().y * 0.5 - 0.5),
        galley,
        text_col,
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn log_stream_segmented_filter(
    ui: &mut Ui,
    current: LogStreamFilter,
    stderr_count: usize,
    err_count: usize,
    p: &Palette,
) -> Option<LogStreamFilter> {
    let dark = ui.visuals().dark_mode;
    let track_fill = if dark { p.bg } else { p.control };
    let thumb_fill = if dark { p.control } else { p.raised };
    let thumb_stroke = if dark {
        Stroke::new(1.0, p.text_dim.gamma_multiply(0.28))
    } else {
        Stroke::new(1.0, p.border)
    };

    let items = [
        (LogStreamFilter::All, 0usize, "Show all log lines"),
        (LogStreamFilter::Stdout, 0usize, "Show stdout lines only"),
        (
            LogStreamFilter::Stderr,
            stderr_count,
            "Show stderr lines only",
        ),
        (
            LogStreamFilter::System,
            0usize,
            "Show system lifecycle messages",
        ),
        (
            LogStreamFilter::Errors,
            err_count,
            "Show error lines across all streams",
        ),
    ];

    let mut picked = None;
    Frame::new()
        .fill(track_fill)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(Radius::MD)
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (idx, (sf, count, tooltip)) in items.iter().copied().enumerate() {
                    let active = current == sf;
                    let is_alert = matches!(sf, LogStreamFilter::Stderr | LogStreamFilter::Errors);
                    let prev_active = idx > 0 && current == items[idx - 1].0;

                    let font = if active {
                        semibold(10.5)
                    } else {
                        FontId::proportional(10.5)
                    };
                    let base_fg = if active {
                        if is_alert {
                            p.deleted
                        } else {
                            p.text
                        }
                    } else {
                        p.text_dim
                    };
                    let measure_galley = ui.painter().layout_no_wrap(
                        sf.label().to_string(),
                        font.clone(),
                        base_fg,
                    );

                    let badge_galley = if count > 0 {
                        let badge_fg = if active { Color32::WHITE } else { p.deleted };
                        Some((
                            ui.painter().layout_no_wrap(
                                format!("{count}"),
                                semibold(9.5),
                                badge_fg,
                            ),
                            badge_fg,
                        ))
                    } else {
                        None
                    };

                    let badge_w = badge_galley
                        .as_ref()
                        .map(|(g, _)| (g.size().x + 8.0).max(15.0))
                        .unwrap_or(0.0);
                    let pad_left = 9.0;
                    let pad_right = if badge_galley.is_some() { 5.0 } else { 9.0 };
                    let gap = if badge_galley.is_some() { 5.0 } else { 0.0 };
                    let desired = vec2(
                        pad_left + measure_galley.size().x + gap + badge_w + pad_right,
                        22.0,
                    );
                    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
                    let hovered = resp.hovered();

                    if idx > 0 && !active && !prev_active {
                        let dx = rect.left() - 1.0;
                        ui.painter().line_segment(
                            [pos2(dx, rect.center().y - 6.0), pos2(dx, rect.center().y + 6.0)],
                            Stroke::new(1.0, p.border.gamma_multiply(0.8)),
                        );
                    }

                    let lbl_galley = if hovered && !active {
                        ui.painter()
                            .layout_no_wrap(sf.label().to_string(), font, p.text)
                    } else {
                        measure_galley
                    };
                    let lbl_fg = if hovered && !active { p.text } else { base_fg };

                    if active {
                        if !dark && !is_alert {
                            let shadow_rect = rect.translate(vec2(0.0, 1.0));
                            ui.painter().rect_filled(
                                shadow_rect,
                                Radius::SM,
                                Color32::from_black_alpha(12),
                            );
                        }
                        let (fill, stroke) = if is_alert {
                            (
                                p.deleted.gamma_multiply(if dark { 0.20 } else { 0.13 }),
                                Stroke::new(1.0, p.deleted.gamma_multiply(0.42)),
                            )
                        } else {
                            (thumb_fill, thumb_stroke)
                        };
                        ui.painter()
                            .rect(rect, Radius::SM, fill, stroke, StrokeKind::Inside);
                    } else if hovered {
                        ui.painter().rect_filled(
                            rect,
                            Radius::SM,
                            p.hover.gamma_multiply(0.75),
                        );
                    }

                    ui.painter().galley(
                        pos2(rect.left() + pad_left, rect.center().y - lbl_galley.size().y * 0.5),
                        lbl_galley,
                        lbl_fg,
                    );
                    if let Some((bg, bfg)) = badge_galley {
                        let brect = Rect::from_center_size(
                            pos2(rect.right() - pad_right - badge_w * 0.5, rect.center().y),
                            vec2(badge_w, 15.0),
                        );
                        let (bfill, bstroke) = if active {
                            (p.deleted, Stroke::NONE)
                        } else {
                            (
                                p.deleted.gamma_multiply(if dark { 0.20 } else { 0.13 }),
                                Stroke::new(1.0, p.deleted.gamma_multiply(0.28)),
                            )
                        };
                        ui.painter()
                            .rect(brect, 7.5, bfill, bstroke, StrokeKind::Inside);
                        ui.painter().galley(
                            pos2(
                                brect.center().x - bg.size().x * 0.5,
                                brect.center().y - bg.size().y * 0.5,
                            ),
                            bg,
                            bfg,
                        );
                    }

                    if hovered {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if resp.on_hover_text(tooltip).clicked() && !active {
                        picked = Some(sf);
                    }
                }
            });
        });
    picked
}

fn dismissible_chip(ui: &mut Ui, label: &str, color: Color32) -> bool {
    let font = semibold(10.0);
    let text = format!("{label}  ×");
    let galley = ui.painter().layout_no_wrap(text, font, color);
    let desired = vec2(galley.size().x + 12.0, 19.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let bg = if resp.hovered() {
        color.gamma_multiply(0.24)
    } else {
        color.gamma_multiply(0.14)
    };
    ui.painter().rect_filled(rect, 9.5, bg);
    ui.painter().rect_stroke(
        rect,
        9.5,
        Stroke::new(1.0, color.gamma_multiply(0.45)),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(rect.left() + 6.0, rect.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.clicked()
}

fn matches_service(
    svc: &DevServiceConfig,
    manager: &ServiceManager,
    snapshot: &PortSnapshot,
    state: &ServicesUiState,
    q: &str,
) -> bool {
    let rt = manager.runtime(&svc.id);
    let st = manager.state(&svc.id);
    let has_err = rt.is_some_and(|r| r.has_errors());
    if state.view.running_only && !st.is_active() {
        return false;
    }
    if state.view.errors_only && !has_err {
        return false;
    }
    if let Some(rf) = state.view.runner_filter {
        let eff = services::effective_runner(svc);
        if eff != rf {
            return false;
        }
    }
    if q.is_empty() {
        return true;
    }
    if state.view.search_groups_only {
        let levels = state.view.effective_levels();
        if levels.is_empty() {
            return normalized_group(&svc.group)
                .to_ascii_lowercase()
                .contains(q);
        }
        return levels.iter().any(|&dim| {
            group_key_for(svc, manager, dim, &state.view)
                .to_ascii_lowercase()
                .contains(q)
        });
    }
    let live_port = services::find_live_port(svc, rt, snapshot).map(|e| e.local_port.to_string());
    svc.name.to_ascii_lowercase().contains(q)
        || svc.command.to_ascii_lowercase().contains(q)
        || svc.working_dir.to_ascii_lowercase().contains(q)
        || svc.group.to_ascii_lowercase().contains(q)
        || services::effective_runner(svc)
            .badge()
            .to_ascii_lowercase()
            .contains(q)
        || svc.expected_port.is_some_and(|p| p.to_string().contains(q))
        || live_port.is_some_and(|p| p.contains(q))
}

fn compare_services(
    a: &DevServiceConfig,
    b: &DevServiceConfig,
    manager: &ServiceManager,
    sort_by: ServiceSortBy,
    sort_desc: bool,
    pin_favorites: bool,
    manual_idx: &HashMap<&str, usize>,
) -> std::cmp::Ordering {
    if pin_favorites && a.pinned != b.pinned {
        return b.pinned.cmp(&a.pinned);
    }
    let ord = match sort_by {
        ServiceSortBy::Manual => {
            let ia = manual_idx.get(a.id.as_str()).copied().unwrap_or(usize::MAX);
            let ib = manual_idx.get(b.id.as_str()).copied().unwrap_or(usize::MAX);
            ia.cmp(&ib)
        }
        ServiceSortBy::Name => a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()),
        ServiceSortBy::Status => {
            let rank = |id: &str| match manager.state(id) {
                DevServiceState::Running => 0,
                DevServiceState::Starting | DevServiceState::Restarting => 1,
                DevServiceState::Crashed => 2,
                DevServiceState::Stopped => 3,
            };
            rank(&a.id)
                .cmp(&rank(&b.id))
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        }
        ServiceSortBy::Runner => services::effective_runner(a)
            .badge()
            .cmp(services::effective_runner(b).badge())
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())),
        ServiceSortBy::Port => a
            .expected_port
            .unwrap_or(u16::MAX)
            .cmp(&b.expected_port.unwrap_or(u16::MAX))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())),
        ServiceSortBy::Group => normalized_group(&a.group)
            .to_ascii_lowercase()
            .cmp(&normalized_group(&b.group).to_ascii_lowercase())
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())),
    };
    if sort_desc { ord.reverse() } else { ord }
}

fn group_key_for(
    svc: &DevServiceConfig,
    manager: &ServiceManager,
    group_by: ServiceGroupBy,
    view: &ServiceViewConfig,
) -> String {
    match group_by {
        ServiceGroupBy::Group => normalized_group(&svc.group),
        ServiceGroupBy::Directory => view.format_directory(&svc.working_dir),
        ServiceGroupBy::Runner => match services::effective_runner(svc) {
            ServiceRunner::Batch => "Batch (.bat / .cmd)".to_string(),
            ServiceRunner::PowerShell => "PowerShell (.ps1)".to_string(),
            ServiceRunner::Node => "Node / Scripts".to_string(),
            ServiceRunner::Cmd | ServiceRunner::Auto => "Commands (CMD)".to_string(),
        },
        ServiceGroupBy::Status => match manager.state(&svc.id) {
            DevServiceState::Running
            | DevServiceState::Starting
            | DevServiceState::Restarting => "Running".to_string(),
            DevServiceState::Crashed => "Exited / Error".to_string(),
            DevServiceState::Stopped => "Stopped".to_string(),
        },
        ServiceGroupBy::Color => svc.color.label().to_string(),
        ServiceGroupBy::None => String::new(),
    }
}

pub(crate) fn is_scoped_group_meta_key(key: &str) -> bool {
    key.starts_with("dir::")
        || key.starts_with("runner::")
        || key.starts_with("status::")
        || key.starts_with("color::")
        || key.starts_with("none::")
}

pub(crate) fn strip_group_pin_prefix(key: &str) -> &str {
    for prefix in ["dir::", "runner::", "status::", "color::", "none::"] {
        if let Some(rest) = key.strip_prefix(prefix) {
            return rest;
        }
    }
    key
}

fn group_pin_key(dim: ServiceGroupBy, name: &str) -> String {
    match dim {
        ServiceGroupBy::Group => name.to_string(),
        ServiceGroupBy::Directory => format!("dir::{name}"),
        ServiceGroupBy::Runner => format!("runner::{name}"),
        ServiceGroupBy::Status => format!("status::{name}"),
        ServiceGroupBy::Color => format!("color::{name}"),
        ServiceGroupBy::None => format!("none::{name}"),
    }
}

fn group_order_rank(
    name: &str,
    state: &ServicesUiState,
    group_by: ServiceGroupBy,
) -> (bool, usize, String) {
    let pinned = state.is_dim_group_pinned(group_by, name);
    let idx = if group_by == ServiceGroupBy::Group {
        state
            .view
            .group_order
            .iter()
            .position(|g| g == name)
            .unwrap_or(if name == "Ungrouped" {
                usize::MAX
            } else {
                usize::MAX - 1
            })
    } else if group_by == ServiceGroupBy::Status {
        match name {
            "Running" => 0,
            "Exited / Error" => 1,
            _ => 2,
        }
    } else if group_by == ServiceGroupBy::Directory {
        if name == "(No Directory)" {
            1
        } else {
            0
        }
    } else {
        0
    };
    (!pinned, idx, name.to_ascii_lowercase())
}

fn group_folder_color(name: &str, state: &ServicesUiState, group_by: ServiceGroupBy, p: &Palette) -> Color32 {
    match group_by {
        ServiceGroupBy::Group => color_rgb(state.group_color(name)),
        ServiceGroupBy::Directory => {
            if name == "(No Directory)" {
                p.text_dim
            } else {
                p.accent.gamma_multiply(0.85)
            }
        }
        ServiceGroupBy::Runner => match name {
            s if s.starts_with("Batch") => p.modified,
            s if s.starts_with("PowerShell") => p.accent,
            s if s.starts_with("Node") => p.added,
            _ => p.text_dim,
        },
        ServiceGroupBy::Status => match name {
            "Running" => p.added,
            "Exited / Error" => p.deleted,
            _ => p.text_dim,
        },
        ServiceGroupBy::Color => ServiceColor::ALL
            .iter()
            .find(|c| c.label() == name)
            .map(|c| color_rgb(*c))
            .unwrap_or(p.accent),
        ServiceGroupBy::None => p.text_dim,
    }
}

fn paint_indent_guides(painter: &egui::Painter, rect: Rect, depth: usize, base_x: f32, p: &Palette) {
    let guide = Stroke::new(1.0, p.border.gamma_multiply(0.5));
    for d in 0..depth {
        let x = base_x + d as f32 * INDENT + 7.0;
        painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], guide);
    }
}

pub fn show(
    ui: &mut Ui,
    services_list: &[DevServiceConfig],
    manager: &ServiceManager,
    snapshot: &PortSnapshot,
    state: &mut ServicesUiState,
    actions: &mut Vec<ServicesAction>,
    render_ports: impl FnOnce(&mut Ui),
    render_ram: impl FnOnce(&mut Ui),
) {
    let p = Palette::of(ui);
    let total_w = ui.available_width();
    let min_sidebar_w = 210.0_f32;
    let max_sidebar_w = (total_w - 280.0).max(min_sidebar_w).min(640.0);
    let default_sidebar_w = (total_w * 0.30).clamp(290.0, 390.0);
    let sidebar_w = state
        .view
        .sidebar_width
        .unwrap_or(default_sidebar_w)
        .clamp(min_sidebar_w, max_sidebar_w);
    let sidebar_left_x = ui.cursor().left();

    // Cancel drag or clear multi-selection if Escape pressed
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        if state.drag.is_some() {
            state.drag = None;
        } else if state.has_multi_selection() {
            state.clear_multi_selection();
        }
    }

    // Track visible order during this frame for Shift+Click range selection
    state.prev_groups_order = std::mem::take(&mut state.visible_groups_order);
    state.prev_services_order = std::mem::take(&mut state.visible_services_order);

    if state.selected_id.is_none()
        || !services_list
            .iter()
            .any(|s| Some(&s.id) == state.selected_id.as_ref())
    {
        state.selected_id = services_list.first().map(|s| s.id.clone());
    }

    let running_total = manager.running_count();
    let error_total = manager.error_service_count();

    ui.horizontal_top(|ui| {
        let saved_spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing.x = 0.0;

        // ══════════════════════════════════════════════════════════════════════
        // LEFT: NightDB-style SERVICES explorer sidebar
        // ══════════════════════════════════════════════════════════════════════
        if !state.sidebar_collapsed {
        ui.vertical(|ui| {
            ui.set_width(sidebar_w);
            ui.set_min_height(ui.available_height());
            ui.spacing_mut().item_spacing = saved_spacing;

            Frame::new()
                .fill(p.panel_bg)
                .stroke(Stroke::new(1.0, p.border))
                .show(ui, |ui| {
                    ui.set_min_size(vec2(sidebar_w, ui.available_height()));

                    // ── Header bar: SERVICES + icon toolbar ───────────────────
                    Frame::new()
                        .inner_margin(Margin {
                            left: 12,
                            right: 8,
                            top: 8,
                            bottom: 4,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("SERVICES")
                                        .font(semibold(11.0))
                                        .color(p.text_dim),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;

                                    if paint_toolbar_icon_btn(
                                        ui,
                                        Icon::Plus,
                                        "Add Service",
                                        false,
                                        Some(p.accent),
                                    )
                                    .clicked()
                                    {
                                        actions.push(ServicesAction::AddNew);
                                    }

                                    if paint_toolbar_icon_btn(
                                        ui,
                                        Icon::FolderPlus,
                                        "Import Folder / Scripts… (or drag & drop a folder anywhere)",
                                        false,
                                        None,
                                    )
                                    .clicked()
                                    {
                                        actions.push(ServicesAction::ImportFolder);
                                    }

                                    // Separate Expand All & Collapse All buttons
                                    if paint_toolbar_icon_btn(
                                        ui,
                                        Icon::ExpandAll,
                                        "Expand all groups",
                                        false,
                                        None,
                                    )
                                    .clicked()
                                    {
                                        if state.expand_all_groups() {
                                            actions.push(ServicesAction::ViewConfigChanged);
                                        }
                                    }
                                    if paint_toolbar_icon_btn(
                                        ui,
                                        Icon::CollapseAll,
                                        "Collapse all groups",
                                        false,
                                        None,
                                    )
                                    .clicked()
                                    {
                                        let keys = collect_all_group_path_keys(
                                            services_list,
                                            manager,
                                            snapshot,
                                            state,
                                        );
                                        if state.collapse_all_groups(keys) {
                                            actions.push(ServicesAction::ViewConfigChanged);
                                        }
                                    }

                                    // More actions menu (⋯)
                                    let more_btn = paint_toolbar_icon_btn(
                                        ui,
                                        Icon::More,
                                        "More actions",
                                        false,
                                        None,
                                    );
                                    egui::Popup::menu(&more_btn).show(|ui| {
                                        ui.set_min_width(170.0);
                                        if ui.button("▶  Start All Services").clicked() {
                                            actions.push(ServicesAction::StartAll);
                                            ui.close();
                                        }
                                        if ui.button("■  Stop All Services").clicked() {
                                            actions.push(ServicesAction::StopAll);
                                            ui.close();
                                        }
                                        ui.separator();
                                        if ui.button("Expand All Groups").clicked() {
                                            if state.expand_all_groups() {
                                                actions.push(ServicesAction::ViewConfigChanged);
                                            }
                                            ui.close();
                                        }
                                        if ui.button("Collapse All Groups").clicked() {
                                            let keys = collect_all_group_path_keys(
                                                services_list,
                                                manager,
                                                snapshot,
                                                state,
                                            );
                                            if state.collapse_all_groups(keys) {
                                                actions.push(ServicesAction::ViewConfigChanged);
                                            }
                                            ui.close();
                                        }
                                        if state.has_active_filters() {
                                            ui.separator();
                                            if ui.button("Clear All Filters").clicked() {
                                                state.clear_filters();
                                                actions.push(ServicesAction::ViewConfigChanged);
                                                ui.close();
                                            }
                                        }
                                    });

                                    // Group & Sort menu (⇅)
                                    let eff_levels = state.view.effective_levels();
                                    let sort_btn = paint_toolbar_icon_btn(
                                        ui,
                                        Icon::Sort,
                                        "Group & Sort / Organize Hierarchy",
                                        eff_levels.as_slice() != [ServiceGroupBy::Group]
                                            || state.view.sort_by != ServiceSortBy::Manual,
                                        None,
                                    );
                                    egui::Popup::menu(&sort_btn).show(|ui| {
                                        ui.set_min_width(235.0);
                                        if ui
                                            .button(
                                                RichText::new("⊞  Organize Hierarchy…")
                                                    .font(semibold(11.5))
                                                    .color(p.accent),
                                            )
                                            .clicked()
                                        {
                                            state.organizer_open = true;
                                            ui.close();
                                        }
                                        ui.separator();
                                        ui.label(
                                            RichText::new("QUICK PRESETS")
                                                .font(semibold(10.0))
                                                .color(p.text_dim),
                                        );
                                        let presets: [(&str, &[ServiceGroupBy]); 5] = [
                                            ("Group", &[ServiceGroupBy::Group]),
                                            (
                                                "Group → Directory",
                                                &[ServiceGroupBy::Group, ServiceGroupBy::Directory],
                                            ),
                                            ("Directory", &[ServiceGroupBy::Directory]),
                                            (
                                                "Group → Type",
                                                &[ServiceGroupBy::Group, ServiceGroupBy::Runner],
                                            ),
                                            ("Flat (None)", &[]),
                                        ];
                                        for (label, preset) in presets {
                                            let selected = eff_levels.as_slice() == preset;
                                            if ui.selectable_label(selected, label).clicked() {
                                                state.view.set_levels(preset.to_vec());
                                                state.view.collapsed_groups.clear();
                                                actions.push(ServicesAction::ViewConfigChanged);
                                            }
                                        }
                                        if eff_levels.contains(&ServiceGroupBy::Directory) {
                                            ui.separator();
                                            ui.label(
                                                RichText::new("DIRECTORY DEPTH")
                                                    .font(semibold(10.0))
                                                    .color(p.text_dim),
                                            );
                                            ui.horizontal(|ui| {
                                                for n in [1u8, 2, 3] {
                                                    let active = state.view.dir_path_mode
                                                        == DirectoryPathMode::LastSegments
                                                        && state.view.dir_last_n == n;
                                                    if ui
                                                        .selectable_label(active, format!("Last {n}"))
                                                        .clicked()
                                                    {
                                                        state.view.dir_path_mode =
                                                            DirectoryPathMode::LastSegments;
                                                        state.view.dir_last_n = n;
                                                        state.view.collapsed_groups.clear();
                                                        actions.push(
                                                            ServicesAction::ViewConfigChanged,
                                                        );
                                                    }
                                                }
                                                let full_active = state.view.dir_path_mode
                                                    == DirectoryPathMode::FullPath;
                                                if ui
                                                    .selectable_label(full_active, "Full")
                                                    .clicked()
                                                {
                                                    state.view.dir_path_mode =
                                                        DirectoryPathMode::FullPath;
                                                    state.view.collapsed_groups.clear();
                                                    actions.push(ServicesAction::ViewConfigChanged);
                                                }
                                            });
                                        }
                                        ui.separator();
                                        ui.label(
                                            RichText::new("SINGLE GROUP BY")
                                                .font(semibold(10.0))
                                                .color(p.text_dim),
                                        );
                                        for gb in ServiceGroupBy::ALL {
                                            let selected = if gb == ServiceGroupBy::None {
                                                eff_levels.is_empty()
                                            } else {
                                                eff_levels.as_slice() == [gb]
                                            };
                                            if ui.selectable_label(selected, gb.label()).clicked() {
                                                if gb == ServiceGroupBy::None {
                                                    state.view.set_levels(Vec::new());
                                                } else {
                                                    state.view.set_levels(vec![gb]);
                                                }
                                                state.view.collapsed_groups.clear();
                                                actions.push(ServicesAction::ViewConfigChanged);
                                            }
                                        }
                                        ui.separator();
                                        ui.label(
                                            RichText::new("SORT BY")
                                                .font(semibold(10.0))
                                                .color(p.text_dim),
                                        );
                                        for sb in ServiceSortBy::ALL {
                                            let selected = state.view.sort_by == sb;
                                            if ui.selectable_label(selected, sb.label()).clicked() {
                                                state.view.sort_by = sb;
                                                actions.push(ServicesAction::ViewConfigChanged);
                                            }
                                        }
                                        ui.separator();
                                        if ui
                                            .checkbox(&mut state.view.sort_desc, "Descending")
                                            .changed()
                                        {
                                            actions.push(ServicesAction::ViewConfigChanged);
                                        }
                                        if ui
                                            .checkbox(
                                                &mut state.view.pin_favorites,
                                                "Pin favorites first",
                                            )
                                            .changed()
                                        {
                                            actions.push(ServicesAction::ViewConfigChanged);
                                        }
                                        if ui
                                            .checkbox(
                                                &mut state.view.hide_empty_groups,
                                                "Hide empty groups",
                                            )
                                            .changed()
                                        {
                                            actions.push(ServicesAction::ViewConfigChanged);
                                        }
                                    });

                                    // New Group / Folder button
                                    if paint_toolbar_icon_btn(
                                        ui,
                                        Icon::FolderPlus,
                                        "New Group / Folder",
                                        false,
                                        None,
                                    )
                                    .clicked()
                                    {
                                        actions.push(ServicesAction::NewGroup);
                                    }
                                });
                            });
                        });

                    // ── Quick refresh / quick add new ─────────────────────────
                    Frame::new()
                        .inner_margin(Margin::symmetric(10, 2))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            quick_scan_buttons(ui, state.quick_scan_running, actions);
                        });

                    // ── Search box ────────────────────────────────────────────
                    Frame::new()
                        .inner_margin(Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let has_query = !state.search.trim().is_empty();
                            let prev_search = state.search.clone();
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                let toggle_reserve = if has_query {
                                    24.0 + ui.spacing().item_spacing.x
                                } else {
                                    0.0
                                };
                                let input_w = (ui.available_width() - toggle_reserve).max(60.0);
                                let hint = if state.view.search_groups_only {
                                    "Search groups only…"
                                } else {
                                    "Search services, commands, ports…"
                                };
                                let search_resp = widgets::clearable_text_edit(
                                    ui,
                                    &mut state.search,
                                    Some(input_w),
                                    |te| te.id(egui::Id::unique(SEARCH_ID)).hint_text(hint),
                                );
                                if std::mem::take(&mut state.focus_search) {
                                    search_resp.request_focus();
                                    // Keep typing after the text already entered.
                                    let mut te_state =
                                        egui::TextEdit::load_state(ui.ctx(), search_resp.id)
                                            .unwrap_or_default();
                                    let end = egui::text::CCursor::new(state.search.chars().count());
                                    te_state
                                        .cursor
                                        .set_char_range(Some(egui::text::CCursorRange::one(end)));
                                    te_state.store(ui.ctx(), search_resp.id);
                                }
                                if has_query {
                                    let groups_only = state.view.search_groups_only;
                                    let tooltip = if groups_only {
                                        "Only search in groups (click to search all)"
                                    } else {
                                        "Search all (click to only search in groups)"
                                    };
                                    if paint_toolbar_icon_btn(
                                        ui,
                                        Icon::Folder,
                                        tooltip,
                                        groups_only,
                                        groups_only.then_some(p.accent),
                                    )
                                    .clicked()
                                    {
                                        state.view.search_groups_only =
                                            !state.view.search_groups_only;
                                        actions.push(ServicesAction::ViewConfigChanged);
                                    }
                                }
                            });
                            if state.search != prev_search {
                                state.view.search = state.search.clone();
                                if state.search.trim().is_empty() {
                                    state.search_collapsed.clear();
                                }
                                actions.push(ServicesAction::ViewConfigChanged);
                            }
                        });

                    // ── Filter pills row (Running / Errors / Type) ────────────
                    Frame::new()
                        .inner_margin(Margin {
                            left: 10,
                            right: 10,
                            top: 2,
                            bottom: 4,
                        })
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
                                let run_lbl = if running_total > 0 {
                                    format!("Running {running_total}")
                                } else {
                                    "Running".to_string()
                                };
                                if toggle_pill(
                                    ui,
                                    &run_lbl,
                                    state.view.running_only,
                                    Some(if running_total > 0 { p.added } else { p.text_dim }),
                                    p.added,
                                )
                                .on_hover_text("Show running services only")
                                .clicked()
                                {
                                    state.view.running_only = !state.view.running_only;
                                    actions.push(ServicesAction::ViewConfigChanged);
                                }

                                let err_lbl = if error_total > 0 {
                                    format!("Errors {error_total}")
                                } else {
                                    "Errors".to_string()
                                };
                                if toggle_pill(
                                    ui,
                                    &err_lbl,
                                    state.view.errors_only,
                                    Some(if error_total > 0 { p.deleted } else { p.text_dim }),
                                    p.deleted,
                                )
                                .on_hover_text("Show services with console errors or crashes")
                                .clicked()
                                {
                                    state.view.errors_only = !state.view.errors_only;
                                    actions.push(ServicesAction::ViewConfigChanged);
                                }

                                for runner in [
                                    ServiceRunner::Batch,
                                    ServiceRunner::PowerShell,
                                    ServiceRunner::Node,
                                    ServiceRunner::Cmd,
                                ] {
                                    let active = state.view.runner_filter == Some(runner);
                                    let rc = runner_accent(runner, &p);
                                    if toggle_pill(ui, runner.badge(), active, None, rc)
                                        .on_hover_text(format!("Filter: {}", runner.label()))
                                        .clicked()
                                    {
                                        state.view.runner_filter = if active {
                                            None
                                        } else {
                                            Some(runner)
                                        };
                                        actions.push(ServicesAction::ViewConfigChanged);
                                    }
                                }
                            });
                        });

                    // ── Active filter chips (NightDB style) ───────────────────
                    if state.view.running_only
                        || state.view.errors_only
                        || state.view.runner_filter.is_some()
                    {
                        Frame::new()
                            .inner_margin(Margin {
                                left: 10,
                                right: 10,
                                top: 0,
                                bottom: 4,
                            })
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
                                    if state.view.running_only
                                        && dismissible_chip(ui, "Running only", p.added)
                                    {
                                        state.view.running_only = false;
                                        actions.push(ServicesAction::ViewConfigChanged);
                                    }
                                    if state.view.errors_only
                                        && dismissible_chip(ui, "Has errors", p.deleted)
                                    {
                                        state.view.errors_only = false;
                                        actions.push(ServicesAction::ViewConfigChanged);
                                    }
                                    if let Some(rf) = state.view.runner_filter
                                        && dismissible_chip(
                                            ui,
                                            rf.label(),
                                            runner_accent(rf, &p),
                                        )
                                    {
                                        state.view.runner_filter = None;
                                        actions.push(ServicesAction::ViewConfigChanged);
                                    }
                                });
                            });
                    }

                    // Thin divider
                    let (div_r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().rect_filled(div_r, 0.0, p.border);

                    // ── Compact active hierarchy indicator (click to configure) ──
                    let levels = state.view.effective_levels();
                    let show_hierarchy_bar = levels.len() > 1
                        || levels.first() != Some(&ServiceGroupBy::Group);
                    if show_hierarchy_bar {
                        let summary = state.view.hierarchy_summary();
                        let (bar_r, bar_resp) = ui.allocate_exact_size(
                            vec2(ui.available_width(), 22.0),
                            Sense::click(),
                        );
                        ui.painter().rect_filled(
                            bar_r,
                            0.0,
                            if bar_resp.hovered() {
                                p.hover
                            } else {
                                p.accent.gamma_multiply(0.06)
                            },
                        );
                        ui.painter().line_segment(
                            [pos2(bar_r.left(), bar_r.bottom()), pos2(bar_r.right(), bar_r.bottom())],
                            Stroke::new(1.0, p.border.gamma_multiply(0.7)),
                        );
                        ui.painter().text(
                            pos2(bar_r.left() + 10.0, bar_r.center().y),
                            egui::Align2::LEFT_CENTER,
                            summary,
                            semibold(10.0),
                            p.accent,
                        );
                        ui.painter().text(
                            pos2(bar_r.right() - 10.0, bar_r.center().y),
                            egui::Align2::RIGHT_CENTER,
                            "Edit…",
                            FontId::proportional(10.0),
                            p.text_dim,
                        );
                        if bar_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if bar_resp
                            .on_hover_text("Click to open grouping hierarchy organizer")
                            .clicked()
                        {
                            state.organizer_open = true;
                        }
                    }

                    // ── Tree body ─────────────────────────────────────────────
                    let q = state.search.trim().to_ascii_lowercase();
                    let manual_idx: HashMap<&str, usize> = services_list
                        .iter()
                        .enumerate()
                        .map(|(i, s)| (s.id.as_str(), i))
                        .collect();
                    let existing_groups = state.existing_groups(services_list);

                    let mut filtered: Vec<&DevServiceConfig> = services_list
                        .iter()
                        .filter(|s| matches_service(s, manager, snapshot, state, &q))
                        .collect();
                    filtered.sort_by(|a, b| {
                        compare_services(
                            a,
                            b,
                            manager,
                            state.view.sort_by,
                            state.view.sort_desc,
                            state.view.pin_favorites,
                            &manual_idx,
                        )
                    });

                    let show_empty_top_groups = levels.first() == Some(&ServiceGroupBy::Group)
                        && !state.has_active_filters()
                        && !state.view.hide_empty_groups
                        && !existing_groups.is_empty();

                    let scroll_h = ui.available_height().max(100.0);
                    let pointer_pos = ui.input(|i| i.pointer.interact_pos());
                    let is_dragging = state.drag.is_some();
                    let drag_released = is_dragging && ui.input(|i| i.pointer.any_released());
                    let mut drop_target: Option<DropTarget> = None;

                    egui::ScrollArea::vertical()
                        .id_salt("services-tree-scroll")
                        .max_height(scroll_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;

                            if services_list.is_empty() {
                                ui.add_space(36.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new("No services yet")
                                            .font(semibold(TextSize::SM))
                                            .color(p.text_dim),
                                    );
                                    ui.add_space(8.0);
                                    if widgets::primary_button(ui, Some(Icon::Plus), "Add Service")
                                        .clicked()
                                    {
                                        actions.push(ServicesAction::AddNew);
                                    }
                                });
                            } else if filtered.is_empty() && !show_empty_top_groups {
                                ui.add_space(32.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new("No matching services")
                                            .size(TextSize::SM)
                                            .color(p.text_dim),
                                    );
                                    ui.add_space(6.0);
                                    if ui.button("Clear Filters").clicked() {
                                        state.clear_filters();
                                        actions.push(ServicesAction::ViewConfigChanged);
                                    }
                                });
                            } else {
                                let is_svc_or_group_pinned = |svc: &DevServiceConfig| -> bool {
                                    svc.pinned
                                        || levels.iter().any(|&dim| {
                                            let key = group_key_for(svc, manager, dim, &state.view);
                                            if state.is_dim_group_pinned(dim, &key) {
                                                return true;
                                            }
                                            if matches!(dim, ServiceGroupBy::Group | ServiceGroupBy::Directory) {
                                                let segs = split_hierarchical_segments(dim, &key);
                                                let mut prefix = String::new();
                                                for seg in segs.iter().take(segs.len().saturating_sub(1)) {
                                                    prefix = join_hierarchical_key(dim, &prefix, seg, &state.view);
                                                    if state.is_dim_group_pinned(dim, &prefix) {
                                                        return true;
                                                    }
                                                }
                                            }
                                            false
                                        })
                                };
                                let (pinned_svcs, unpinned_svcs): (
                                    Vec<&DevServiceConfig>,
                                    Vec<&DevServiceConfig>,
                                ) = if state.view.pin_favorites {
                                    filtered
                                        .iter()
                                        .copied()
                                        .partition(|s| is_svc_or_group_pinned(s))
                                } else {
                                    (Vec::new(), filtered.clone())
                                };
                                let (pinned_empty_groups, unpinned_existing_groups): (
                                    Vec<String>,
                                    Vec<String>,
                                ) = if state.view.pin_favorites {
                                    existing_groups
                                        .iter()
                                        .cloned()
                                        .partition(|g| state.group_pinned(g))
                                } else {
                                    (Vec::new(), existing_groups.clone())
                                };
                                let has_pinned_section = !pinned_svcs.is_empty()
                                    || (show_empty_top_groups && !pinned_empty_groups.is_empty());
                                let has_unpinned_section = !unpinned_svcs.is_empty()
                                    || (show_empty_top_groups
                                        && !unpinned_existing_groups.is_empty());

                                if has_pinned_section {
                                    // Clear "PINNED" section header
                                    let (hdr_rect, _) = ui.allocate_exact_size(
                                        vec2(ui.available_width(), 18.0),
                                        Sense::hover(),
                                    );
                                    widgets::paint_icon(
                                        ui.painter(),
                                        Rect::from_center_size(
                                            pos2(hdr_rect.left() + 14.0, hdr_rect.center().y),
                                            vec2(9.5, 9.5),
                                        ),
                                        Icon::PinFilled,
                                        p.modified,
                                    );
                                    let pin_lbl = ui.painter().layout_no_wrap(
                                        "PINNED".to_string(),
                                        semibold(9.5),
                                        p.text_dim,
                                    );
                                    ui.painter().galley(
                                        pos2(
                                            hdr_rect.left() + 23.0,
                                            hdr_rect.center().y - pin_lbl.size().y * 0.5,
                                        ),
                                        pin_lbl,
                                        p.text_dim,
                                    );

                                    if levels.is_empty() {
                                        for svc in &pinned_svcs {
                                            render_service_row(
                                                ui,
                                                svc,
                                                0,
                                                None,
                                                manager,
                                                snapshot,
                                                state,
                                                &existing_groups,
                                                &p,
                                                pointer_pos,
                                                &mut drop_target,
                                                actions,
                                            );
                                        }
                                    } else {
                                        let base_x = ui.cursor().left() + 8.0;
                                        ui.push_id("pinned-svcs-tree", |ui| {
                                            render_group_level(
                                                ui,
                                                &pinned_svcs,
                                                &levels,
                                                0,
                                                0,
                                                "__pinned__",
                                                None,
                                                base_x,
                                                &q,
                                                manager,
                                                snapshot,
                                                state,
                                                &pinned_empty_groups,
                                                &p,
                                                pointer_pos,
                                                &mut drop_target,
                                                actions,
                                            );
                                        });
                                    }
                                    if has_unpinned_section {
                                        let (sep_rect, _) = ui.allocate_exact_size(
                                            vec2(ui.available_width(), 14.0),
                                            Sense::hover(),
                                        );
                                        let line_y = sep_rect.center().y;
                                        ui.painter().line_segment(
                                            [
                                                pos2(sep_rect.left() + 8.0, line_y),
                                                pos2(sep_rect.right() - 8.0, line_y),
                                            ],
                                            Stroke::new(1.0, p.text_dim.gamma_multiply(0.35)),
                                        );
                                    }
                                }

                                if levels.is_empty() {
                                    for svc in &unpinned_svcs {
                                        render_service_row(
                                            ui,
                                            svc,
                                            0,
                                            None,
                                            manager,
                                            snapshot,
                                            state,
                                            &existing_groups,
                                            &p,
                                            pointer_pos,
                                            &mut drop_target,
                                            actions,
                                        );
                                    }
                                } else if has_unpinned_section {
                                    let base_x = ui.cursor().left() + 8.0;
                                    render_group_level(
                                        ui,
                                        &unpinned_svcs,
                                        &levels,
                                        0,
                                        0,
                                        "",
                                        None,
                                        base_x,
                                        &q,
                                        manager,
                                        snapshot,
                                        state,
                                        &unpinned_existing_groups,
                                        &p,
                                        pointer_pos,
                                        &mut drop_target,
                                        actions,
                                    );
                                }
                            }

                            // Nothing left to reveal when its row was not drawn.
                            state.reveal_id = None;

                            // Extra bottom space for comfortable scrolling
                            ui.add_space(16.0);
                        });

                    // Paint active drag indicator & handle drop
                    if let Some(target) = &drop_target {
                        match target {
                            DropTarget::IntoGroup { rect, .. }
                            | DropTarget::GroupIntoGroup { rect, .. } => {
                                ui.painter().rect_filled(
                                    *rect,
                                    4.0,
                                    p.accent.gamma_multiply(0.14),
                                );
                                ui.painter().rect_stroke(
                                    *rect,
                                    4.0,
                                    Stroke::new(1.5, p.accent),
                                    StrokeKind::Inside,
                                );
                            }
                            DropTarget::ServiceSlot {
                                line_y,
                                left,
                                right,
                                ..
                            }
                            | DropTarget::GroupSlot {
                                line_y,
                                left,
                                right,
                                ..
                            } => {
                                ui.painter().line_segment(
                                    [pos2(*left, *line_y), pos2(*right, *line_y)],
                                    Stroke::new(2.0, p.accent),
                                );
                                ui.painter().circle_filled(pos2(*left, *line_y), 3.0, p.accent);
                            }
                        }
                    }

                    if drag_released {
                        if let (Some(drag), Some(target)) = (state.drag.take(), drop_target) {
                            match (drag, target) {
                                (TreeDrag::Service(id), DropTarget::IntoGroup { group, .. }) => {
                                    actions.push(ServicesAction::MoveToGroup { id, group });
                                }
                                (
                                    TreeDrag::Service(id),
                                    DropTarget::ServiceSlot {
                                        target_id,
                                        target_group,
                                        after,
                                        ..
                                    },
                                ) => {
                                    if id != target_id {
                                        actions.push(ServicesAction::MoveRelative {
                                            id,
                                            target_id,
                                            after,
                                            target_group,
                                        });
                                    }
                                }
                                (
                                    TreeDrag::Group(group),
                                    DropTarget::GroupIntoGroup { target_group, .. },
                                ) => {
                                    if group != target_group
                                        && !nightrun_core::model::is_group_or_descendant(
                                            &target_group,
                                            &group,
                                        )
                                    {
                                        actions.push(ServicesAction::MoveGroupIntoGroup {
                                            group,
                                            target_group,
                                        });
                                    }
                                }
                                (
                                    TreeDrag::Group(group),
                                    DropTarget::GroupSlot {
                                        target_group,
                                        after,
                                        ..
                                    },
                                ) => {
                                    if group != target_group {
                                        actions.push(ServicesAction::ReorderGroup {
                                            group,
                                            target_group,
                                            after,
                                        });
                                    }
                                }
                                _ => {}
                            }
                        } else {
                            state.drag = None;
                        }
                    } else if let (Some(drag), Some(pos)) = (&state.drag, pointer_pos) {
                        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                        let label = match drag {
                            TreeDrag::Service(id) => services_list
                                .iter()
                                .find(|s| &s.id == id)
                                .map(|s| s.name.as_str())
                                .unwrap_or("Service"),
                            TreeDrag::Group(g) => g.as_str(),
                        };
                        let fg_layer = egui::LayerId::new(
                            egui::Order::Tooltip,
                            egui::Id::unique("svc-drag-ghost"),
                        );
                        let painter = ui.ctx().layer_painter(fg_layer);
                        let galley = painter.layout_no_wrap(
                            label.to_string(),
                            semibold(11.0),
                            p.text,
                        );
                        let gr = Rect::from_min_size(
                            pos + vec2(12.0, 6.0),
                            galley.size() + vec2(16.0, 8.0),
                        );
                        painter.rect_filled(gr, 6.0, p.panel_bg.gamma_multiply(0.95));
                        painter.rect_stroke(
                            gr,
                            6.0,
                            Stroke::new(1.0, p.accent),
                            StrokeKind::Inside,
                        );
                        painter.galley(gr.min + vec2(8.0, 4.0), galley, p.text);
                    }
                });
        });

        // ══════════════════════════════════════════════════════════════════════
        // SPLITTER: draggable vertical divider between SERVICES and workbench
        // ══════════════════════════════════════════════════════════════════════
        let splitter_w = 5.0_f32;
        let splitter_h = ui.available_height();
        let (splitter_rect, splitter_resp) = ui.allocate_exact_size(
            vec2(splitter_w, splitter_h),
            Sense::click_and_drag(),
        );
        let splitter_resp = splitter_resp
            .on_hover_cursor(CursorIcon::ResizeHorizontal)
            .on_hover_text("Drag to resize · Double-click to reset");
        if splitter_resp.hovered() || splitter_resp.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if splitter_resp.dragged() {
            let next_w = ui
                .input(|i| i.pointer.interact_pos())
                .map(|pos| pos.x - sidebar_left_x - splitter_w * 0.5)
                .unwrap_or(sidebar_w + splitter_resp.drag_delta().x);
            state.view.sidebar_width = Some(next_w.clamp(min_sidebar_w, max_sidebar_w));
        }
        if splitter_resp.drag_stopped() {
            actions.push(ServicesAction::ViewConfigChanged);
        }
        if splitter_resp.double_clicked() {
            state.view.sidebar_width = None;
            actions.push(ServicesAction::ViewConfigChanged);
        }
        let active = splitter_resp.hovered() || splitter_resp.dragged();
        let cx = splitter_rect.center().x;
        if active {
            ui.painter().rect_filled(
                splitter_rect,
                0.0,
                p.accent.gamma_multiply(if splitter_resp.dragged() { 0.16 } else { 0.08 }),
            );
            ui.painter().line_segment(
                [pos2(cx, splitter_rect.top()), pos2(cx, splitter_rect.bottom())],
                Stroke::new(2.0, p.accent),
            );
        } else {
            ui.painter().line_segment(
                [pos2(cx, splitter_rect.top()), pos2(cx, splitter_rect.bottom())],
                Stroke::new(1.0, p.border),
            );
        }
        } // !state.sidebar_collapsed

        // ══════════════════════════════════════════════════════════════════════
        // RIGHT: NightDB-style Tab Bar + LogCat Live Console Workbench
        // ══════════════════════════════════════════════════════════════════════
        // Keep active_run_id pointing to a valid open tab (or pick the latest one).
        if let Some(aid) = state.active_run_id {
            if !manager.runs.iter().any(|r| r.run_id == aid) {
                state.active_run_id = manager.runs.last().map(|r| r.run_id);
            }
        } else if !manager.runs.is_empty() {
            state.active_run_id = manager.runs.last().map(|r| r.run_id);
        }
        // Split pane only makes sense with two distinct open runs.
        if let Some(sid) = state.split_run_id
            && (manager.runs.len() < 2
                || !manager.runs.iter().any(|r| r.run_id == sid)
                || state.active_run_id == Some(sid))
        {
            state.split_run_id = None;
            state.split_focus_right = false;
        }

        ui.vertical(|ui| {
            let used = if state.sidebar_collapsed {
                0.0
            } else {
                sidebar_w + 5.0
            };
            let log_w = (total_w - used).max(240.0).min(ui.available_width());
            ui.set_width(log_w);
            ui.set_max_width(log_w);
            ui.set_min_height(ui.available_height());
            ui.spacing_mut().item_spacing = saved_spacing;

            // Render NightDB-style Run Tab Bar whenever at least 1 tab exists
            if !manager.runs.is_empty()
                || state.ports_tab_open
                || state.ram_tab_open
            {
                render_run_tab_bar(ui, services_list, manager, snapshot, state, &p, actions);
            }

            let ports_tab_active = state.ports_tab_open && state.ports_tab_active;
            let ram_tab_active = !ports_tab_active
                && state.ram_tab_open
                && state.ram_tab_active;
            let active_run = state.active_run_id.and_then(|id| manager.run(id));
            let selected_svc = active_run
                .and_then(|r| services_list.iter().find(|s| s.id == r.service_id))
                .or_else(|| {
                    state
                        .selected_id
                        .as_deref()
                        .and_then(|id| services_list.iter().find(|s| s.id == id))
                });

            if ports_tab_active {
                ui.vertical(|ui| {
                    render_ports(ui);
                });
            } else if ram_tab_active {
                ui.vertical(|ui| {
                    render_ram(ui);
                });
            } else if let Some(run) = active_run {
                let split_run = state
                    .split_run_id
                    .and_then(|id| manager.run(id))
                    .filter(|r| r.run_id != run.run_id);
                state.last_content_rect = Some(ui.available_rect_before_wrap());
                if let Some(run2) = split_run {
                    let full = ui.available_rect_before_wrap();
                    let gap = 5.0;
                    let ratio = state.split_ratio.clamp(0.2, 0.8);
                    let left_w = ((full.width() - gap) * ratio).round();
                    let left_rect = Rect::from_min_size(full.min, vec2(left_w, full.height()));
                    let split_x = left_rect.right();
                    let right_rect = Rect::from_min_max(pos2(split_x + gap, full.top()), full.max);
                    let svc2 = services_list.iter().find(|s| s.id == run2.service_id);

                    // Draggable divider between the two panes.
                    let div_rect = Rect::from_min_max(
                        pos2(split_x, full.top()),
                        pos2(split_x + gap, full.bottom()),
                    );
                    let div_resp = ui
                        .interact(div_rect, ui.id().with("run-split-divider"), Sense::drag())
                        .on_hover_cursor(CursorIcon::ResizeHorizontal);
                    if div_resp.dragged()
                        && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
                    {
                        state.split_ratio =
                            ((pos.x - full.left()) / full.width().max(1.0)).clamp(0.2, 0.8);
                    }
                    ui.painter().rect_filled(
                        div_rect,
                        0.0,
                        if div_resp.hovered() || div_resp.dragged() {
                            p.accent.gamma_multiply(0.6)
                        } else {
                            p.border
                        },
                    );

                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .id_salt("run-split-left")
                            .max_rect(left_rect),
                        |ui| {
                            ui.set_clip_rect(left_rect.intersect(ui.clip_rect()));
                            render_run_console_workbench(
                                ui, run, selected_svc, snapshot, state, &p, actions,
                            );
                        },
                    );
                    // Only the left pane hosts the integrated terminal drawer.
                    let term_was_open = state.terminal.open;
                    state.terminal.open = false;
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .id_salt("run-split-right")
                            .max_rect(right_rect),
                        |ui| {
                            ui.set_clip_rect(right_rect.intersect(ui.clip_rect()));
                            render_run_console_workbench(
                                ui, run2, svc2, snapshot, state, &p, actions,
                            );
                        },
                    );
                    state.terminal.open = term_was_open;
                    ui.allocate_rect(full, Sense::hover());

                    // Focus follows clicks; focused pane gets an accent line on top.
                    if ui.input(|i| i.pointer.any_pressed())
                        && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
                    {
                        if left_rect.contains(pos) {
                            state.split_focus_right = false;
                            state.selected_id = Some(run.service_id.clone());
                        } else if right_rect.contains(pos) {
                            state.split_focus_right = true;
                            state.selected_id = Some(run2.service_id.clone());
                        }
                    }
                    let focus_rect = if state.split_focus_right { right_rect } else { left_rect };
                    ui.painter().rect_filled(
                        Rect::from_min_size(focus_rect.min, vec2(focus_rect.width(), 2.0)),
                        0.0,
                        p.accent,
                    );
                } else {
                    state.split_focus_right = false;
                    render_run_console_workbench(
                        ui,
                        run,
                        selected_svc,
                        snapshot,
                        state,
                        &p,
                        actions,
                    );
                }
            } else if let Some(svc) = selected_svc {
                render_service_preview(ui, svc, state, &p, actions);
            } else {
                // Welcome empty state
                Frame::new()
                    .fill(p.bg)
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        ui.vertical_centered(|ui| {
                            ui.add_space(100.0);
                            let (ir, _) =
                                ui.allocate_exact_size(vec2(48.0, 48.0), Sense::hover());
                            ui.painter()
                                .rect_filled(ir, Radius::LG, p.accent.gamma_multiply(0.12));
                            widgets::paint_icon(
                                ui.painter(),
                                ir.shrink(12.0),
                                Icon::Terminal,
                                p.accent,
                            );
                            ui.add_space(14.0);
                            ui.label(
                                RichText::new("Dev Services Workbench")
                                    .font(semibold(TextSize::LG))
                                    .color(p.text),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(
                                    "Organize .bat, .cmd, .ps1, package.json scripts and CLI commands\ninto groups, launch projects in tabs, and inspect live logs.",
                                )
                                .size(TextSize::SM)
                                .color(p.text_dim),
                            );
                            ui.add_space(18.0);
                            let row_id = ui.make_persistent_id("welcome_empty_actions_w");
                            let cached_w =
                                ui.ctx().data(|d| d.get_temp::<f32>(row_id)).unwrap_or(290.0);
                            let pad = ((ui.available_width() - cached_w) * 0.5).max(0.0);
                            let resp = ui.horizontal(|ui| {
                                ui.add_space(pad);
                                let start_x = ui.cursor().left();
                                if widgets::primary_button(ui, Some(Icon::Plus), "Add Service")
                                    .clicked()
                                {
                                    actions.push(ServicesAction::AddNew);
                                }
                                if ui.button("Import Folder…").clicked() {
                                    actions.push(ServicesAction::ImportFolder);
                                }
                                if ui.button("New Group").clicked() {
                                    actions.push(ServicesAction::NewGroup);
                                }
                                (ui.cursor().left() - start_x - ui.spacing().item_spacing.x)
                                    .max(0.0)
                            });
                            let measured_w = resp.inner;
                            if (measured_w - cached_w).abs() > 0.5 {
                                ui.ctx().data_mut(|d| d.insert_temp(row_id, measured_w));
                                ui.ctx().request_repaint();
                            }
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new("Drag & drop folders or scripts here to import")
                                    .size(TextSize::XS)
                                    .color(p.text_dim),
                            );
                        });
                    });
            }
        });
    });

    if state.organizer_open {
        render_organizer_modal(ui.ctx(), state, services_list, actions);
    }

    if state.ports_dialog_service_id.is_some() {
        render_ports_modal(ui.ctx(), state, services_list, manager, snapshot, actions);
    }
}

fn split_hierarchical_segments(dim: ServiceGroupBy, key: &str) -> Vec<String> {
    match dim {
        ServiceGroupBy::Group => {
            if key.is_empty() || key == "Ungrouped" {
                vec!["Ungrouped".to_string()]
            } else {
                nightrun_core::model::group_segments(key)
                    .into_iter()
                    .map(|s| s.to_string())
                    .collect()
            }
        }
        ServiceGroupBy::Directory => {
            if key.is_empty() || key == "(No Directory)" {
                vec!["(No Directory)".to_string()]
            } else {
                let segs: Vec<String> = key
                    .split(['\\', '/'])
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .collect();
                if segs.is_empty() {
                    vec![key.to_string()]
                } else {
                    segs
                }
            }
        }
        _ => vec![key.to_string()],
    }
}

fn join_hierarchical_key(
    dim: ServiceGroupBy,
    prefix: &str,
    seg: &str,
    view: &ServiceViewConfig,
) -> String {
    if prefix.is_empty() {
        seg.to_string()
    } else if dim == ServiceGroupBy::Group {
        format!("{prefix} / {seg}")
    } else if dim == ServiceGroupBy::Directory {
        let sep = if view.dir_forward_slash { "/" } else { "\\" };
        format!("{prefix}{sep}{seg}")
    } else {
        format!("{prefix} / {seg}")
    }
}

/// Collects every `path_key` rendered by the group tree in the current view so
/// "Collapse all groups" collapses top-level, nested, directory, and multi-level groups.
fn collect_all_group_path_keys(
    services_list: &[DevServiceConfig],
    manager: &ServiceManager,
    snapshot: &PortSnapshot,
    state: &ServicesUiState,
) -> Vec<String> {
    let levels = state.view.effective_levels();
    if levels.is_empty() {
        return Vec::new();
    }

    let q = state.search.trim().to_ascii_lowercase();
    let existing_groups = state.existing_groups(services_list);
    let filtered: Vec<&DevServiceConfig> = services_list
        .iter()
        .filter(|s| matches_service(s, manager, snapshot, state, &q))
        .collect();

    let show_empty_top_groups = levels.first() == Some(&ServiceGroupBy::Group)
        && !state.has_active_filters()
        && !state.view.hide_empty_groups
        && !existing_groups.is_empty();

    let is_svc_or_group_pinned = |svc: &DevServiceConfig| -> bool {
        svc.pinned
            || levels.iter().any(|&dim| {
                let key = group_key_for(svc, manager, dim, &state.view);
                if state.is_dim_group_pinned(dim, &key) {
                    return true;
                }
                if matches!(dim, ServiceGroupBy::Group | ServiceGroupBy::Directory) {
                    let segs = split_hierarchical_segments(dim, &key);
                    let mut prefix = String::new();
                    for seg in segs.iter().take(segs.len().saturating_sub(1)) {
                        prefix = join_hierarchical_key(dim, &prefix, seg, &state.view);
                        if state.is_dim_group_pinned(dim, &prefix) {
                            return true;
                        }
                    }
                }
                false
            })
    };

    let (pinned_svcs, unpinned_svcs): (Vec<&DevServiceConfig>, Vec<&DevServiceConfig>) =
        if state.view.pin_favorites {
            filtered
                .iter()
                .copied()
                .partition(|s| is_svc_or_group_pinned(s))
        } else {
            (Vec::new(), filtered)
        };

    let (pinned_empty_groups, unpinned_existing_groups): (Vec<String>, Vec<String>) =
        if state.view.pin_favorites {
            existing_groups
                .iter()
                .cloned()
                .partition(|g| state.group_pinned(g))
        } else {
            (Vec::new(), existing_groups)
        };

    let mut out = Vec::new();
    if !pinned_svcs.is_empty() || (show_empty_top_groups && !pinned_empty_groups.is_empty()) {
        collect_group_path_keys_level(
            &pinned_svcs,
            &levels,
            0,
            "__pinned__",
            manager,
            state,
            &pinned_empty_groups,
            &mut out,
        );
    }
    if !unpinned_svcs.is_empty() || (show_empty_top_groups && !unpinned_existing_groups.is_empty()) {
        collect_group_path_keys_level(
            &unpinned_svcs,
            &levels,
            0,
            "",
            manager,
            state,
            &unpinned_existing_groups,
            &mut out,
        );
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn collect_group_path_keys_level<'a>(
    items: &[&'a DevServiceConfig],
    levels: &[ServiceGroupBy],
    level_idx: usize,
    parent_key: &str,
    manager: &ServiceManager,
    state: &ServicesUiState,
    existing_groups: &[String],
    out: &mut Vec<String>,
) {
    let dim = levels[level_idx];
    if matches!(dim, ServiceGroupBy::Group | ServiceGroupBy::Directory) {
        collect_hierarchical_group_path_keys(
            items,
            levels,
            level_idx,
            "",
            parent_key,
            manager,
            state,
            existing_groups,
            out,
        );
        return;
    }

    let mut grouped: HashMap<String, Vec<&'a DevServiceConfig>> = HashMap::new();
    for svc in items {
        let display = group_key_for(svc, manager, dim, &state.view);
        grouped.entry(display).or_default().push(*svc);
    }

    for (gname, sub_items) in grouped {
        let path_key = if parent_key.is_empty() {
            gname
        } else {
            format!("{parent_key}\u{1f}{gname}")
        };
        out.push(path_key.clone());
        if level_idx + 1 < levels.len() {
            collect_group_path_keys_level(
                &sub_items,
                levels,
                level_idx + 1,
                &path_key,
                manager,
                state,
                existing_groups,
                out,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_hierarchical_group_path_keys<'a>(
    items: &[&'a DevServiceConfig],
    levels: &[ServiceGroupBy],
    level_idx: usize,
    prefix: &str,
    parent_key: &str,
    manager: &ServiceManager,
    state: &ServicesUiState,
    existing_groups: &[String],
    out: &mut Vec<String>,
) {
    let dim = levels[level_idx];
    let prefix_segs: Vec<String> = if prefix.is_empty() {
        Vec::new()
    } else {
        split_hierarchical_segments(dim, prefix)
    };
    let prefix_len = prefix_segs.len();

    let segs_match_prefix = |segs: &[String]| -> bool {
        if segs.len() <= prefix_len {
            return false;
        }
        if dim == ServiceGroupBy::Directory && state.view.dir_case_insensitive {
            segs[..prefix_len]
                .iter()
                .zip(prefix_segs.iter())
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        } else {
            segs[..prefix_len] == prefix_segs[..]
        }
    };

    let mut grouped: HashMap<String, HierBucket<'a>> = HashMap::new();

    if dim == ServiceGroupBy::Group
        && !state.has_active_filters()
        && !state.view.hide_empty_groups
    {
        for g in existing_groups {
            let segs = split_hierarchical_segments(dim, g);
            if !segs_match_prefix(&segs) {
                continue;
            }
            let seg = &segs[prefix_len];
            let full_key = join_hierarchical_key(dim, prefix, seg, &state.view);
            let entry = grouped.entry(seg.clone()).or_insert_with(|| HierBucket {
                display_seg: seg.clone(),
                full_key,
                all_items: Vec::new(),
                direct_items: Vec::new(),
                has_children: false,
            });
            if segs.len() > prefix_len + 1 {
                entry.has_children = true;
            }
        }
    }

    for svc in items {
        let raw_key = group_key_for(svc, manager, dim, &state.view);
        let segs = split_hierarchical_segments(dim, &raw_key);
        if !segs_match_prefix(&segs) {
            continue;
        }
        let seg = &segs[prefix_len];
        let bucket_key = if dim == ServiceGroupBy::Directory && state.view.dir_case_insensitive {
            seg.to_ascii_lowercase()
        } else {
            seg.clone()
        };
        let full_key = join_hierarchical_key(dim, prefix, seg, &state.view);
        let entry = grouped.entry(bucket_key).or_insert_with(|| HierBucket {
            display_seg: seg.clone(),
            full_key,
            all_items: Vec::new(),
            direct_items: Vec::new(),
            has_children: false,
        });
        entry.all_items.push(*svc);
        if segs.len() == prefix_len + 1 {
            entry.direct_items.push(*svc);
        } else {
            entry.has_children = true;
        }
    }

    for b in grouped.into_values() {
        let path_key = if parent_key.is_empty() {
            b.full_key.clone()
        } else {
            format!("{parent_key}\u{1f}{}", b.display_seg)
        };
        out.push(path_key.clone());

        if b.has_children {
            collect_hierarchical_group_path_keys(
                &b.all_items,
                levels,
                level_idx,
                &b.full_key,
                &path_key,
                manager,
                state,
                existing_groups,
                out,
            );
        }
        if !b.direct_items.is_empty() && level_idx + 1 < levels.len() {
            collect_group_path_keys_level(
                &b.direct_items,
                levels,
                level_idx + 1,
                &path_key,
                manager,
                state,
                existing_groups,
                out,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_group_level<'a>(
    ui: &mut Ui,
    items: &[&'a DevServiceConfig],
    levels: &[ServiceGroupBy],
    level_idx: usize,
    depth: usize,
    parent_key: &str,
    parent_custom_group: Option<&str>,
    base_x: f32,
    q: &str,
    manager: &ServiceManager,
    snapshot: &PortSnapshot,
    state: &mut ServicesUiState,
    existing_groups: &[String],
    p: &Palette,
    pointer_pos: Option<Pos2>,
    drop_target: &mut Option<DropTarget>,
    actions: &mut Vec<ServicesAction>,
) {
    let dim = levels[level_idx];
    if matches!(dim, ServiceGroupBy::Group | ServiceGroupBy::Directory) {
        render_hierarchical_group_level(
            ui,
            items,
            levels,
            level_idx,
            depth,
            "",
            parent_key,
            parent_custom_group,
            base_x,
            q,
            manager,
            snapshot,
            state,
            existing_groups,
            p,
            pointer_pos,
            drop_target,
            actions,
        );
        return;
    }

    let mut grouped: HashMap<String, (String, Vec<&'a DevServiceConfig>)> = HashMap::new();

    for svc in items {
        let display = group_key_for(svc, manager, dim, &state.view);
        let bucket_key = display.clone();
        let entry = grouped
            .entry(bucket_key)
            .or_insert_with(|| (display, Vec::new()));
        entry.1.push(*svc);
    }

    let mut buckets: Vec<(String, Vec<&'a DevServiceConfig>)> = grouped.into_values().collect();
    buckets.sort_by(|a, b| group_order_rank(&a.0, state, dim).cmp(&group_order_rank(&b.0, state, dim)));

    // Split group lists into pinned (top) and unpinned (bottom) sections.
    let (pinned_buckets, unpinned_buckets): (
        Vec<(String, Vec<&'a DevServiceConfig>)>,
        Vec<(String, Vec<&'a DevServiceConfig>)>,
    ) = buckets
        .into_iter()
        .partition(|(gname, _)| state.is_dim_group_pinned(dim, gname));

    let has_pinned = !pinned_buckets.is_empty();
    let has_unpinned = !unpinned_buckets.is_empty();
    let sections = [pinned_buckets, unpinned_buckets];

    for (sec_idx, section_buckets) in sections.into_iter().enumerate() {
        if section_buckets.is_empty() {
            continue;
        }
        // Divider between pinned and unpinned lists (only shown when both exist).
        if sec_idx == 1 && has_pinned && has_unpinned {
            let (sep_rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
            let line_y = sep_rect.center().y;
            let inset = 8.0 + depth as f32 * INDENT;
            ui.painter().line_segment(
                [
                    pos2(sep_rect.left() + inset, line_y),
                    pos2(sep_rect.right() - 8.0, line_y),
                ],
                Stroke::new(1.0, p.border),
            );
        }

        for (gname, sub_items) in section_buckets {
            let path_key = if parent_key.is_empty() {
                gname.clone()
            } else {
                format!("{parent_key}\u{1f}{gname}")
            };
            let grp_running = sub_items
                .iter()
                .filter(|s| manager.state(&s.id).is_active())
                .count();
            let grp_errors = sub_items
                .iter()
                .filter(|s| manager.runtime(&s.id).is_some_and(|r| r.has_errors()))
                .count();
            let grp_ids: Vec<String> = sub_items.iter().map(|s| s.id.clone()).collect();
            state.expand_for_reveal(&path_key, &sub_items);
            let open = state.is_group_open(&path_key, !q.is_empty());
            let folder_color = group_folder_color(&gname, state, dim, p);

            // For Directory rows, capture a representative full path for tooltip / Open Folder
            let dir_full_path = if dim == ServiceGroupBy::Directory {
                sub_items
                    .iter()
                    .map(|s| s.working_dir.trim())
                    .find(|d| !d.is_empty())
                    .map(|s| s.to_string())
            } else {
                None
            };

            let _row_rect = render_group_row(
                ui,
                &gname,
                &gname,
                &path_key,
                dim,
                depth,
                base_x,
                folder_color,
                sub_items.len(),
                grp_running,
                grp_errors,
                open,
                &grp_ids,
                dir_full_path.as_deref(),
                state,
                p,
                actions,
            );

            if open {
                let next_custom_group = parent_custom_group;

                if level_idx + 1 < levels.len() {
                    if !sub_items.is_empty() {
                        render_group_level(
                            ui,
                            &sub_items,
                            levels,
                            level_idx + 1,
                            depth + 1,
                            &path_key,
                            next_custom_group,
                            base_x,
                            q,
                            manager,
                            snapshot,
                            state,
                            existing_groups,
                            p,
                            pointer_pos,
                            drop_target,
                            actions,
                        );
                    }
                } else {
                    for svc in sub_items {
                        render_service_row(
                            ui,
                            svc,
                            depth + 1,
                            next_custom_group,
                            manager,
                            snapshot,
                            state,
                            existing_groups,
                            p,
                            pointer_pos,
                            drop_target,
                            actions,
                        );
                    }
                }
            }
        }
    }
}

struct HierBucket<'a> {
    display_seg: String,
    full_key: String,
    all_items: Vec<&'a DevServiceConfig>,
    direct_items: Vec<&'a DevServiceConfig>,
    has_children: bool,
}

#[allow(clippy::too_many_arguments)]
fn render_hierarchical_group_level<'a>(
    ui: &mut Ui,
    items: &[&'a DevServiceConfig],
    levels: &[ServiceGroupBy],
    level_idx: usize,
    depth: usize,
    prefix: &str,
    parent_key: &str,
    parent_custom_group: Option<&str>,
    base_x: f32,
    q: &str,
    manager: &ServiceManager,
    snapshot: &PortSnapshot,
    state: &mut ServicesUiState,
    existing_groups: &[String],
    p: &Palette,
    pointer_pos: Option<Pos2>,
    drop_target: &mut Option<DropTarget>,
    actions: &mut Vec<ServicesAction>,
) {
    let dim = levels[level_idx];
    let prefix_segs: Vec<String> = if prefix.is_empty() {
        Vec::new()
    } else {
        split_hierarchical_segments(dim, prefix)
    };
    let prefix_len = prefix_segs.len();

    let segs_match_prefix = |segs: &[String]| -> bool {
        if segs.len() <= prefix_len {
            return false;
        }
        if dim == ServiceGroupBy::Directory && state.view.dir_case_insensitive {
            segs[..prefix_len]
                .iter()
                .zip(prefix_segs.iter())
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        } else {
            segs[..prefix_len] == prefix_segs[..]
        }
    };

    let mut grouped: HashMap<String, HierBucket<'a>> = HashMap::new();

    if dim == ServiceGroupBy::Group
        && !state.has_active_filters()
        && !state.view.hide_empty_groups
    {
        for g in existing_groups {
            let segs = split_hierarchical_segments(dim, g);
            if !segs_match_prefix(&segs) {
                continue;
            }
            let seg = &segs[prefix_len];
            let full_key = join_hierarchical_key(dim, prefix, seg, &state.view);
            let entry = grouped.entry(seg.clone()).or_insert_with(|| HierBucket {
                display_seg: seg.clone(),
                full_key,
                all_items: Vec::new(),
                direct_items: Vec::new(),
                has_children: false,
            });
            if segs.len() > prefix_len + 1 {
                entry.has_children = true;
            }
        }
    }

    for svc in items {
        let raw_key = group_key_for(svc, manager, dim, &state.view);
        let segs = split_hierarchical_segments(dim, &raw_key);
        if !segs_match_prefix(&segs) {
            continue;
        }
        let seg = &segs[prefix_len];
        let bucket_key = if dim == ServiceGroupBy::Directory && state.view.dir_case_insensitive {
            seg.to_ascii_lowercase()
        } else {
            seg.clone()
        };
        let full_key = join_hierarchical_key(dim, prefix, seg, &state.view);
        let entry = grouped.entry(bucket_key).or_insert_with(|| HierBucket {
            display_seg: seg.clone(),
            full_key,
            all_items: Vec::new(),
            direct_items: Vec::new(),
            has_children: false,
        });
        entry.all_items.push(*svc);
        if segs.len() == prefix_len + 1 {
            entry.direct_items.push(*svc);
        } else {
            entry.has_children = true;
        }
    }

    let mut buckets: Vec<HierBucket<'a>> = grouped.into_values().collect();
    buckets.sort_by(|a, b| {
        group_order_rank(&a.full_key, state, dim).cmp(&group_order_rank(&b.full_key, state, dim))
    });

    let (pinned_buckets, unpinned_buckets): (Vec<HierBucket<'a>>, Vec<HierBucket<'a>>) = buckets
        .into_iter()
        .partition(|b| state.is_dim_group_pinned(dim, &b.full_key));

    let has_pinned = !pinned_buckets.is_empty();
    let has_unpinned = !unpinned_buckets.is_empty();
    let sections = [pinned_buckets, unpinned_buckets];

    for (sec_idx, section_buckets) in sections.into_iter().enumerate() {
        if section_buckets.is_empty() {
            continue;
        }
        if sec_idx == 1 && has_pinned && has_unpinned {
            let (sep_rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
            let line_y = sep_rect.center().y;
            let inset = 8.0 + depth as f32 * INDENT;
            ui.painter().line_segment(
                [
                    pos2(sep_rect.left() + inset, line_y),
                    pos2(sep_rect.right() - 8.0, line_y),
                ],
                Stroke::new(1.0, p.border),
            );
        }

        for b in section_buckets {
            let path_key = if parent_key.is_empty() {
                b.full_key.clone()
            } else {
                format!("{parent_key}\u{1f}{}", b.display_seg)
            };
            let grp_running = b
                .all_items
                .iter()
                .filter(|s| manager.state(&s.id).is_active())
                .count();
            let grp_errors = b
                .all_items
                .iter()
                .filter(|s| manager.runtime(&s.id).is_some_and(|r| r.has_errors()))
                .count();
            let grp_ids: Vec<String> = b.all_items.iter().map(|s| s.id.clone()).collect();
            state.expand_for_reveal(&path_key, &b.all_items);
            let open = state.is_group_open(&path_key, !q.is_empty());
            let folder_color = group_folder_color(&b.full_key, state, dim, p);

            let dir_full_path = if dim == ServiceGroupBy::Directory {
                b.all_items
                    .iter()
                    .map(|s| s.working_dir.trim())
                    .find(|d| !d.is_empty())
                    .map(|s| s.to_string())
            } else {
                None
            };

            let row_rect = render_group_row(
                ui,
                &b.display_seg,
                &b.full_key,
                &path_key,
                dim,
                depth,
                base_x,
                folder_color,
                b.all_items.len(),
                grp_running,
                grp_errors,
                open,
                &grp_ids,
                dir_full_path.as_deref(),
                state,
                p,
                actions,
            );

            // Drag & drop targets for custom Group rows
            if let (Some(drag), Some(pos)) = (&state.drag, pointer_pos)
                && row_rect.contains(pos)
                && dim == ServiceGroupBy::Group
            {
                match drag {
                    TreeDrag::Service(_) => {
                        *drop_target = Some(DropTarget::IntoGroup {
                            group: b.full_key.clone(),
                            rect: row_rect,
                        });
                    }
                    TreeDrag::Group(src_g)
                        if src_g != &b.full_key
                            && !nightrun_core::model::is_group_or_descendant(
                                &b.full_key,
                                src_g,
                            ) =>
                    {
                        let edge_h = (row_rect.height() * 0.25).max(4.0);
                        let in_top_edge = pos.y < row_rect.top() + edge_h;
                        let in_bottom_edge = pos.y > row_rect.bottom() - edge_h;
                        if (in_top_edge || in_bottom_edge)
                            && state.group_pinned(src_g) == state.group_pinned(&b.full_key)
                        {
                            let after = in_bottom_edge;
                            *drop_target = Some(DropTarget::GroupSlot {
                                target_group: b.full_key.clone(),
                                after,
                                line_y: if after {
                                    row_rect.bottom()
                                } else {
                                    row_rect.top()
                                },
                                left: row_rect.left() + 8.0 + depth as f32 * INDENT,
                                right: row_rect.right() - 8.0,
                            });
                        } else if b.full_key != "Ungrouped" {
                            *drop_target = Some(DropTarget::GroupIntoGroup {
                                target_group: b.full_key.clone(),
                                rect: row_rect,
                            });
                        }
                    }
                    _ => {}
                }
            }

            if open {
                let next_custom_group = if dim == ServiceGroupBy::Group {
                    Some(b.full_key.as_str())
                } else {
                    parent_custom_group
                };

                if b.has_children {
                    render_hierarchical_group_level(
                        ui,
                        &b.all_items,
                        levels,
                        level_idx,
                        depth + 1,
                        &b.full_key,
                        &path_key,
                        next_custom_group,
                        base_x,
                        q,
                        manager,
                        snapshot,
                        state,
                        existing_groups,
                        p,
                        pointer_pos,
                        drop_target,
                        actions,
                    );
                }

                if !b.direct_items.is_empty() {
                    if level_idx + 1 < levels.len() {
                        render_group_level(
                            ui,
                            &b.direct_items,
                            levels,
                            level_idx + 1,
                            depth + 1,
                            &path_key,
                            next_custom_group,
                            base_x,
                            q,
                            manager,
                            snapshot,
                            state,
                            existing_groups,
                            p,
                            pointer_pos,
                            drop_target,
                            actions,
                        );
                    } else {
                        for svc in b.direct_items {
                            render_service_row(
                                ui,
                                svc,
                                depth + 1,
                                next_custom_group,
                                manager,
                                snapshot,
                                state,
                                existing_groups,
                                p,
                                pointer_pos,
                                drop_target,
                                actions,
                            );
                        }
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_group_row(
    ui: &mut Ui,
    display_name: &str,
    name: &str,
    path_key: &str,
    group_by: ServiceGroupBy,
    depth: usize,
    base_x: f32,
    folder_color: Color32,
    total_count: usize,
    running_count: usize,
    error_count: usize,
    open: bool,
    group_ids: &[String],
    dir_full_path: Option<&str>,
    state: &mut ServicesUiState,
    p: &Palette,
    actions: &mut Vec<ServicesAction>,
) -> Rect {
    let w = ui.available_width();
    let is_custom_group = group_by == ServiceGroupBy::Group;
    if is_custom_group {
        state.visible_groups_order.push(name.to_string());
    }
    let is_group_selected = is_custom_group && state.selected_groups.contains(name);
    let can_drag = is_custom_group && name != "Ungrouped";
    let sense = if can_drag {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let row_h = if depth == 0 { ROW_H } else { ROW_H - 2.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, row_h), sense);
    let hovered = (resp.hovered() || ui.rect_contains_pointer(rect)) && state.drag.is_none();
    if is_group_selected {
        ui.painter()
            .rect_filled(rect, 0.0, p.selected.gamma_multiply(if hovered { 0.9 } else { 0.75 }));
        let bar = Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
        ui.painter().rect_filled(bar, 0.0, folder_color);
    } else if hovered {
        ui.painter().rect_filled(rect, 0.0, p.hover);
    }

    if depth > 0 {
        paint_indent_guides(ui.painter(), rect, depth, base_x, p);
    }

    if resp.drag_started() && can_drag {
        state.drag = Some(TreeDrag::Group(name.to_string()));
    }

    // Chevron
    let x = rect.left() + 8.0 + depth as f32 * INDENT;
    widgets::paint_icon(
        ui.painter(),
        Rect::from_center_size(pos2(x + 6.0, rect.center().y), vec2(11.0, 11.0)),
        if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        },
        p.text_dim,
    );

    // Folder icon
    let icon_sz = if depth == 0 { 14.0 } else { 12.5 };
    widgets::paint_icon(
        ui.painter(),
        Rect::from_center_size(pos2(x + 22.0, rect.center().y), vec2(icon_sz, icon_sz)),
        Icon::Folder,
        folder_color,
    );

    // Name (+ pin indicator for pinned groups)
    let pin_key = group_pin_key(group_by, name);
    let is_pinned = state.is_dim_group_pinned(group_by, name);
    let name_x = x + 34.0;
    let can_rescan = is_custom_group && name != "Ungrouped" && !group_ids.is_empty();
    let right_reserve = if hovered {
        if group_ids.is_empty() {
            32.0
        } else if can_rescan {
            130.0
        } else {
            108.0
        }
    } else {
        54.0
    };
    let pin_reserve = if is_pinned { 16.0 } else { 0.0 };
    let max_name_w = (rect.right() - name_x - right_reserve - pin_reserve).max(40.0);
    let font_sz = if depth == 0 { 12.0 } else { 11.0 };
    let text_col = if group_by == ServiceGroupBy::Directory && depth > 0 {
        p.text.gamma_multiply(0.92)
    } else {
        p.text
    };
    let name_galley = layout_single_line_truncated(
        ui.painter(),
        display_name,
        semibold(font_sz),
        text_col,
        max_name_w,
    );
    let name_w = name_galley.size().x;
    ui.painter().galley(
        pos2(name_x, rect.center().y - name_galley.size().y * 0.5 - 0.5),
        name_galley,
        text_col,
    );
    if is_pinned {
        widgets::paint_icon(
            ui.painter(),
            Rect::from_center_size(
                pos2(name_x + name_w + 10.0, rect.center().y),
                vec2(10.5, 10.5),
            ),
            Icon::PinFilled,
            p.modified,
        );
    }

    // Right side: hover quick actions OR running/total counter
    if hovered {
        let pin_x = if group_ids.is_empty() {
            rect.right() - 16.0
        } else {
            rect.right() - 60.0
        };
        let pin_r = Rect::from_center_size(pos2(pin_x, rect.center().y), vec2(20.0, 20.0));
        let pin_resp = ui.interact(pin_r, ui.scope_id().with(("grp-pin", path_key)), Sense::click());
        if pin_resp.hovered() {
            ui.painter().rect_filled(pin_r, 3.0, p.modified.gamma_multiply(0.2));
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let alpha = if is_pinned || pin_resp.hovered() { 1.0 } else { 0.45 };
        widgets::paint_icon(
            ui.painter(),
            pin_r.shrink(4.0),
            if is_pinned { Icon::PinFilled } else { Icon::Pin },
            if is_pinned { p.modified } else { p.text_dim }.gamma_multiply(alpha),
        );
        if pin_resp
            .on_hover_text(if is_pinned { "Pinned to top · click to unpin" } else { "Pin group to top" })
            .clicked()
        {
            actions.push(ServicesAction::ToggleGroupPin(pin_key.clone()));
        }

        if !group_ids.is_empty() {
            let stop_r = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(20.0, 20.0));
            let play_r = Rect::from_center_size(pos2(rect.right() - 38.0, rect.center().y), vec2(20.0, 20.0));
            let play_resp = ui.interact(
                play_r,
                ui.scope_id().with(("grp-play", path_key)),
                Sense::click(),
            );
            let stop_resp = ui.interact(
                stop_r,
                ui.scope_id().with(("grp-stop", path_key)),
                Sense::click(),
            );
            if play_resp.hovered() {
                ui.painter().rect_filled(play_r, 3.0, p.added.gamma_multiply(0.2));
            }
            widgets::paint_icon(ui.painter(), play_r.shrink(4.0), Icon::Play, p.added);
            if stop_resp.hovered() {
                ui.painter().rect_filled(stop_r, 3.0, p.deleted.gamma_multiply(0.2));
            }
            widgets::paint_icon(ui.painter(), stop_r.shrink(4.0), Icon::Stop, p.deleted);
            if play_resp.on_hover_text("Start all in group").clicked() {
                actions.push(ServicesAction::StartIds(group_ids.to_vec()));
            } else if stop_resp.on_hover_text("Stop all in group").clicked() {
                actions.push(ServicesAction::StopIds(group_ids.to_vec()));
            }

            if can_rescan {
                let rescan_r =
                    Rect::from_center_size(pos2(rect.right() - 82.0, rect.center().y), vec2(20.0, 20.0));
                let rescan_resp = ui.interact(
                    rescan_r,
                    ui.scope_id().with(("grp-rescan", path_key)),
                    Sense::click(),
                );
                if rescan_resp.hovered() {
                    ui.painter().rect_filled(rescan_r, 3.0, p.accent.gamma_multiply(0.2));
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                let alpha = if rescan_resp.hovered() { 1.0 } else { 0.6 };
                widgets::paint_icon(
                    ui.painter(),
                    rescan_r.shrink(4.0),
                    Icon::Refresh,
                    p.accent.gamma_multiply(alpha),
                );
                if rescan_resp
                    .on_hover_text("Rescan folder for new scripts & commands")
                    .clicked()
                {
                    actions.push(ServicesAction::RescanGroup {
                        group: name.to_string(),
                        ids: group_ids.to_vec(),
                    });
                }
            }
        }
    } else {
        let count_text = format!("{running_count}/{total_count}");
        let rx = rect.right() - 10.0;
        let count_galley = ui.painter().layout_no_wrap(
            count_text,
            FontId::monospace(10.0),
            if running_count > 0 { p.added } else { p.text_dim },
        );
        let cw = count_galley.size().x;
        ui.painter().galley(
            pos2(rx - cw, rect.center().y - count_galley.size().y * 0.5 - 1.0),
            count_galley,
            if running_count > 0 { p.added } else { p.text_dim },
        );
        let mut dot_x = rx - cw - 8.0;
        if running_count > 0 {
            ui.painter()
                .circle_filled(pos2(dot_x, rect.center().y), 3.0, p.added);
            dot_x -= 9.0;
        }
        if error_count > 0 {
            ui.painter()
                .circle_filled(pos2(dot_x, rect.center().y), 3.0, p.deleted);
        }
    }

    let resp = if let Some(fp) = dir_full_path {
        resp.on_hover_text(fp)
    } else {
        resp
    };

    if resp.clicked() {
        let mods = ui.input(|i| i.modifiers);
        if is_custom_group && mods.shift {
            let range = select_range(
                &state.prev_groups_order,
                state.group_selection_anchor.as_deref(),
                name,
            );
            for g in range {
                state.selected_groups.insert(g);
            }
            if state.group_selection_anchor.is_none() {
                state.group_selection_anchor = Some(name.to_string());
            }
        } else if is_custom_group && (mods.ctrl || mods.command) {
            if !state.selected_groups.remove(name) {
                state.selected_groups.insert(name.to_string());
            }
            state.group_selection_anchor = Some(name.to_string());
        } else {
            if is_custom_group && !state.selected_groups.is_empty() {
                state.selected_groups.clear();
            }
            state.group_selection_anchor = if is_custom_group {
                Some(name.to_string())
            } else {
                None
            };
            if state.toggle_group_collapsed(path_key) {
                actions.push(ServicesAction::ViewConfigChanged);
            }
        }
    }

    if is_custom_group {
        let bulk_selected = state.selected_groups.len() > 1 && state.selected_groups.contains(name);
        if bulk_selected {
            let mut groups: Vec<String> = state.selected_groups.iter().cloned().collect();
            groups.sort();
            let count = groups.len();
            let all_pinned = groups.iter().all(|g| state.group_pinned(g));
            resp.context_menu(|ui| {
                ui.set_min_width(195.0);
                ui.label(
                    RichText::new(format!("{count} groups selected"))
                        .font(semibold(11.0))
                        .color(p.accent),
                );
                ui.separator();
                if ui.button("▶  Start All in Selected").clicked() {
                    actions.push(ServicesAction::StartGroups(groups.clone()));
                    ui.close();
                }
                if ui.button("■  Stop All in Selected").clicked() {
                    actions.push(ServicesAction::StopGroups(groups.clone()));
                    ui.close();
                }
                ui.separator();
                ui.menu_button("Set Color", |ui| {
                    for col in ServiceColor::ALL {
                        if color_swatch_menu_item(ui, col, false).clicked() {
                            actions.push(ServicesAction::SetGroupsColor {
                                groups: groups.clone(),
                                color: col,
                            });
                            ui.close();
                        }
                    }
                });
                if ui
                    .button(if all_pinned {
                        "Unpin Selected Groups"
                    } else {
                        "Pin Selected Groups to Top"
                    })
                    .clicked()
                {
                    actions.push(ServicesAction::SetGroupsPinned {
                        groups: groups.clone(),
                        pinned: !all_pinned,
                    });
                    ui.close();
                }
                ui.separator();
                if ui
                    .button(RichText::new(format!("Delete {count} Groups")).color(p.deleted))
                    .clicked()
                {
                    actions.push(ServicesAction::DeleteGroups(groups.clone()));
                    ui.close();
                }
                ui.separator();
                if ui.button("Clear Selection").clicked() {
                    state.clear_multi_selection();
                    ui.close();
                }
            });
        } else {
            let current_color = state.group_color(name);
            resp.context_menu(|ui| {
                ui.set_min_width(175.0);
                if ui.button("＋  New Service in Group").clicked() {
                    actions.push(ServicesAction::AddNewInGroup(name.to_string()));
                    ui.close();
                }
                if name != "Ungrouped" && ui.button("＋  New Subgroup…").clicked() {
                    actions.push(ServicesAction::NewSubgroup(name.to_string()));
                    ui.close();
                }
                if can_rescan {
                    if ui.button("⟳  Rescan for New Scripts…").clicked() {
                        actions.push(ServicesAction::RescanGroup {
                            group: name.to_string(),
                            ids: group_ids.to_vec(),
                        });
                        ui.close();
                    }
                }
                if !group_ids.is_empty() {
                    ui.separator();
                    if ui.button("▶  Start All in Group").clicked() {
                        actions.push(ServicesAction::StartIds(group_ids.to_vec()));
                        ui.close();
                    }
                    if ui.button("■  Stop All in Group").clicked() {
                        actions.push(ServicesAction::StopIds(group_ids.to_vec()));
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Edit / Rename Group…").clicked() {
                    actions.push(ServicesAction::EditGroup(name.to_string()));
                    ui.close();
                }
                ui.menu_button("Set Color", |ui| {
                    for col in ServiceColor::ALL {
                        if color_swatch_menu_item(ui, col, col == current_color).clicked() {
                            actions.push(ServicesAction::SetGroupsColor {
                                groups: vec![name.to_string()],
                                color: col,
                            });
                            ui.close();
                        }
                    }
                });
                let pinned = state.group_pinned(name);
                if ui
                    .button(if pinned { "Unpin Group" } else { "Pin Group to Top" })
                    .clicked()
                {
                    actions.push(ServicesAction::ToggleGroupPin(name.to_string()));
                    ui.close();
                }
                ui.separator();
                if ui
                    .button(RichText::new("Delete Group").color(p.deleted))
                    .clicked()
                {
                    actions.push(ServicesAction::DeleteGroup(name.to_string()));
                    ui.close();
                }
            });
        }
    } else if group_by == ServiceGroupBy::Directory {
        resp.context_menu(|ui| {
            ui.set_min_width(175.0);
            if !group_ids.is_empty() {
                if ui.button("▶  Start All in Folder").clicked() {
                    actions.push(ServicesAction::StartIds(group_ids.to_vec()));
                    ui.close();
                }
                if ui.button("■  Stop All in Folder").clicked() {
                    actions.push(ServicesAction::StopIds(group_ids.to_vec()));
                    ui.close();
                }
                ui.separator();
            }
            if let Some(fp) = dir_full_path {
                if let Some(first_id) = group_ids.first() {
                    if ui.button("Open Folder in Explorer").clicked() {
                        actions.push(ServicesAction::OpenFolder(first_id.clone()));
                        ui.close();
                    }
                }
                if ui.button("Copy Path").clicked() {
                    actions.push(ServicesAction::CopyText {
                        label: "path",
                        text: fp.to_string(),
                    });
                    ui.close();
                }
                ui.separator();
            }
            if ui
                .button(if is_pinned { "Unpin Folder" } else { "Pin Folder to Top" })
                .clicked()
            {
                actions.push(ServicesAction::ToggleGroupPin(pin_key.clone()));
                ui.close();
            }
            ui.separator();
            if ui.button("Configure Path Format…").clicked() {
                state.organizer_open = true;
                ui.close();
            }
        });
    } else {
        resp.context_menu(|ui| {
            if !group_ids.is_empty() {
                if ui.button("▶  Start All").clicked() {
                    actions.push(ServicesAction::StartIds(group_ids.to_vec()));
                    ui.close();
                }
                if ui.button("■  Stop All").clicked() {
                    actions.push(ServicesAction::StopIds(group_ids.to_vec()));
                    ui.close();
                }
                ui.separator();
            }
            if ui
                .button(if is_pinned { "Unpin Group" } else { "Pin Group to Top" })
                .clicked()
            {
                actions.push(ServicesAction::ToggleGroupPin(pin_key.clone()));
                ui.close();
            }
        });
    }

    rect
}

#[allow(clippy::too_many_arguments)]
fn render_service_row(
    ui: &mut Ui,
    svc: &DevServiceConfig,
    depth: usize,
    parent_group: Option<&str>,
    manager: &ServiceManager,
    snapshot: &PortSnapshot,
    state: &mut ServicesUiState,
    existing_groups: &[String],
    p: &Palette,
    pointer_pos: Option<Pos2>,
    drop_target: &mut Option<DropTarget>,
    actions: &mut Vec<ServicesAction>,
) {
    let rt = manager.runtime(&svc.id);
    let status = manager.state(&svc.id);
    let active_instances = manager.service_running_count(&svc.id);
    let has_errors = manager.service_has_errors(&svc.id);
    let err_count = manager.service_error_count(&svc.id);
    let live_port = services::find_live_port(svc, rt, snapshot);
    let service_ports = if status.is_active() {
        collect_service_ports(svc, manager, snapshot)
    } else {
        Vec::new()
    };
    state.visible_services_order.push(svc.id.clone());
    let is_sel = if state.selected_services.len() > 1 {
        state.selected_services.contains(&svc.id)
    } else {
        state.selected_id.as_deref() == Some(svc.id.as_str())
            || state.selected_services.contains(&svc.id)
    };
    let runner = services::effective_runner(svc);
    let sc = status_color(status, has_errors, p);

    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::click_and_drag());
    let hovered = resp.hovered() || ui.rect_contains_pointer(rect);
    if state.reveal_id.as_deref() == Some(svc.id.as_str()) {
        state.reveal_id = None;
        ui.scroll_to_rect(rect, Some(Align::Center));
    }

    if is_sel {
        ui.painter()
            .rect_filled(rect, 0.0, p.selected.gamma_multiply(0.75));
        let bar = Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
        ui.painter().rect_filled(bar, 0.0, color_rgb(svc.color));
    } else if hovered {
        ui.painter().rect_filled(rect, 0.0, p.hover);
    }

    let base_x = rect.left() + 8.0;
    paint_indent_guides(ui.painter(), rect, depth, base_x, p);

    if resp.drag_started() {
        state.drag = Some(TreeDrag::Service(svc.id.clone()));
    }

    // Drop target detection for reordering services
    if let (Some(TreeDrag::Service(src_id)), Some(pos)) = (&state.drag, pointer_pos)
        && rect.contains(pos)
        && src_id != &svc.id
    {
        let after = pos.y > rect.center().y;
        *drop_target = Some(DropTarget::ServiceSlot {
            target_id: svc.id.clone(),
            target_group: parent_group.map(|s| s.to_string()),
            after,
            line_y: if after { rect.bottom() } else { rect.top() },
            left: rect.left() + 8.0 + depth as f32 * INDENT,
            right: rect.right() - 8.0,
        });
    }

    // Left: status dot + optional custom icon or runner badge + name
    let mut x = base_x + depth as f32 * INDENT + 10.0;
    let cy = rect.center().y;
    paint_status_dot(ui, pos2(x, cy), 3.1, sc, status.is_active());
    x += 10.0;

    if let Some(vec_icon) = widgets::service_icon_to_icon(svc.icon) {
        let icon_col = if status.is_active() || status == DevServiceState::Crashed || has_errors {
            sc
        } else {
            p.text_dim.gamma_multiply(0.75)
        };
        let icon_rect = Rect::from_center_size(pos2(x + 6.5, cy), vec2(13.0, 13.0));
        widgets::paint_icon(ui.painter(), icon_rect, vec_icon, icon_col);
        x += 19.0;
    } else {
        // Compact runner badge
        let rc = runner_accent(runner, p);
        let badge_galley = ui
            .painter()
            .layout_no_wrap(runner.badge().to_string(), semibold(8.5), rc);
        let bw = badge_galley.size().x + 7.0;
        let br = Rect::from_min_size(pos2(x, cy - 7.0), vec2(bw, 14.0));
        ui.painter().rect_filled(br, 3.0, rc.gamma_multiply(0.14));
        ui.painter().galley(
            pos2(br.left() + 3.5, cy - badge_galley.size().y * 0.5),
            badge_galley,
            rc,
        );
        x += bw + 6.0;
    }

    // Right side reserve (account for multiple ports, error badge, and instance count)
    let right_reserve = if status.is_active() {
        let mut r = 93.0; // [HUD], [■], [↻], [+]
        if active_instances >= 2 {
            r += 24.0;
        }
        if has_errors {
            r += 24.0;
        }
        if !service_ports.is_empty() {
            r += (service_ports.len().min(2) as f32) * 38.0 + 14.0;
        } else {
            r += 48.0; // "running" label
        }
        r
    } else if hovered && state.drag.is_none() {
        36.0
    } else {
        84.0
    };
    let name_color = if is_sel || status.is_active() {
        p.text
    } else {
        p.text.gamma_multiply(0.88)
    };
    let name_font = if is_sel || status.is_active() {
        semibold(11.8)
    } else {
        FontId::proportional(11.8)
    };
    let max_name_w = (rect.right() - x - right_reserve).max(32.0);
    let name_galley =
        layout_single_line_truncated(ui.painter(), &svc.name, name_font, name_color, max_name_w);
    ui.painter().galley(
        pos2(x, cy - name_galley.size().y * 0.5 - 0.5),
        name_galley,
        name_color,
    );

    // Right side: for running services always show quick actions ([HUD] [Stop] [Restart] [+])
    // and clickable port badge(s) without shifting layout on hover.
    let mut handled_btn = false;
    if status.is_active() {
        let mut rx = rect.right() - 5.0;
        let btn_size = vec2(19.0, 19.0);
        let interactive = state.drag.is_none();

        // Far right: Launch another instance in a new tab (+)
        let new_tab_r = Rect::from_center_size(pos2(rx - 9.5, cy), btn_size);
        rx -= 21.0;
        let restart_r = Rect::from_center_size(pos2(rx - 9.5, cy), btn_size);
        rx -= 21.0;
        let stop_r = Rect::from_center_size(pos2(rx - 9.5, cy), btn_size);
        rx -= 24.0;

        let n_resp = ui.interact(
            new_tab_r,
            ui.scope_id().with(("svc-new-tab", &svc.id)),
            if interactive { Sense::click() } else { Sense::hover() },
        );
        let r_resp = ui.interact(
            restart_r,
            ui.scope_id().with(("svc-rst", &svc.id)),
            if interactive { Sense::click() } else { Sense::hover() },
        );
        let s_resp = ui.interact(
            stop_r,
            ui.scope_id().with(("svc-stp", &svc.id)),
            if interactive { Sense::click() } else { Sense::hover() },
        );

        let dim_alpha = if hovered { 1.0 } else { 0.45 };
        if s_resp.hovered() {
            ui.painter().rect_filled(stop_r, 3.0, p.deleted.gamma_multiply(0.2));
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        widgets::paint_icon(
            ui.painter(),
            stop_r.shrink(4.0),
            Icon::Stop,
            p.deleted.gamma_multiply(if s_resp.hovered() { 1.0 } else { dim_alpha }),
        );
        if r_resp.hovered() {
            ui.painter().rect_filled(restart_r, 3.0, p.accent.gamma_multiply(0.2));
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        widgets::paint_icon(
            ui.painter(),
            restart_r.shrink(4.0),
            Icon::Restart,
            p.accent.gamma_multiply(if r_resp.hovered() { 1.0 } else { dim_alpha }),
        );
        if n_resp.hovered() {
            ui.painter().rect_filled(new_tab_r, 3.0, p.added.gamma_multiply(0.22));
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        widgets::paint_icon(
            ui.painter(),
            new_tab_r.shrink(3.8),
            Icon::Plus,
            p.added.gamma_multiply(if n_resp.hovered() { 1.0 } else { 0.9 }),
        );

        if interactive {
            if n_resp
                .on_hover_text("Run another instance in new tab")
                .clicked()
            {
                actions.push(ServicesAction::StartRun(svc.id.clone()));
                handled_btn = true;
            } else if s_resp.on_hover_text("Stop service").clicked() {
                actions.push(ServicesAction::Stop(svc.id.clone()));
                handled_btn = true;
            } else if r_resp.on_hover_text("Restart service").clicked() {
                actions.push(ServicesAction::Restart(svc.id.clone()));
                handled_btn = true;
            }
        }

        // Instance count badge (×2, ×3, ...)
        if active_instances >= 2 {
            let lbl = format!("×{active_instances}");
            let ig = ui.painter().layout_no_wrap(lbl, semibold(9.5), p.added);
            let iw = ig.size().x + 6.0;
            let ir = Rect::from_min_size(pos2(rx - iw, cy - 7.0), vec2(iw, 14.0));
            ui.painter().rect_filled(ir, 4.0, p.added.gamma_multiply(0.16));
            ui.painter()
                .galley(pos2(ir.left() + 3.0, cy - ig.size().y * 0.5), ig, p.added);
            rx -= iw + 4.0;
        }

        // Error count badge (!7)
        if has_errors {
            let lbl = if err_count > 0 {
                format!("!{err_count}")
            } else {
                "!".to_string()
            };
            let eg = ui.painter().layout_no_wrap(lbl, semibold(9.5), p.deleted);
            let ew = eg.size().x + 6.0;
            let er = Rect::from_min_size(pos2(rx - ew, cy - 7.0), vec2(ew, 14.0));
            ui.painter().rect_filled(er, 4.0, p.deleted.gamma_multiply(0.16));
            ui.painter()
                .galley(pos2(er.left() + 3.0, cy - eg.size().y * 0.5), eg, p.deleted);
            rx -= ew + 4.0;
        }

        // Clickable ports badge(s) — clicking opens the Ports dialog
        if !service_ports.is_empty() {
            let badge_text = format_ports_badge(&service_ports);
            let pg = ui
                .painter()
                .layout_no_wrap(badge_text, FontId::monospace(9.8), p.added);
            let pw = pg.size().x + 8.0;
            let pr = Rect::from_min_size(pos2(rx - pw, cy - 7.5), vec2(pw, 15.0));
            let port_resp = ui.interact(
                pr,
                ui.scope_id().with(("svc-ports-pill", &svc.id)),
                if interactive { Sense::click() } else { Sense::hover() },
            );
            let bg = if port_resp.hovered() {
                p.added.gamma_multiply(0.26)
            } else {
                p.added.gamma_multiply(0.14)
            };
            ui.painter().rect_filled(pr, 4.0, bg);
            ui.painter().rect_stroke(
                pr,
                4.0,
                Stroke::new(
                    1.0,
                    p.added.gamma_multiply(if port_resp.hovered() { 0.65 } else { 0.35 }),
                ),
                StrokeKind::Inside,
            );
            ui.painter()
                .galley(pos2(pr.left() + 4.0, cy - pg.size().y * 0.5), pg, p.added);
            if port_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if interactive {
                let tip = service_ports
                    .iter()
                    .map(|info| {
                        if active_instances >= 2 {
                            format!("{} — {}", info.run_title, info.url)
                        } else {
                            info.url.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let tip = format!("{tip}\n\nClick to view ports & open in browser");
                if port_resp.on_hover_text(tip).clicked() {
                    state.ports_dialog_service_id = Some(svc.id.clone());
                    handled_btn = true;
                }
            }
        } else {
            let rg = ui
                .painter()
                .layout_no_wrap("running".to_string(), FontId::proportional(10.0), p.added);
            ui.painter()
                .galley(pos2(rx - rg.size().x, cy - rg.size().y * 0.5), rg, p.added);
        }
    } else if hovered && state.drag.is_none() {
        let rx = rect.right() - 6.0;
        let btn_size = vec2(20.0, 20.0);
        let play_r = Rect::from_center_size(pos2(rx - 10.0, cy), btn_size);
        let p_resp = ui.interact(
            play_r,
            ui.scope_id().with(("svc-ply", &svc.id)),
            Sense::click(),
        );
        if p_resp.hovered() {
            ui.painter().rect_filled(play_r, 3.0, p.added.gamma_multiply(0.22));
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        widgets::paint_icon(ui.painter(), play_r.shrink(4.0), Icon::Play, p.added);
        if p_resp.on_hover_text("Start in new tab").clicked() {
            actions.push(ServicesAction::StartRun(svc.id.clone()));
            handled_btn = true;
        }
        // One-click pin: faded until set / hovered. [Top] [Play]
        let top_r = Rect::from_center_size(pos2(play_r.left() - 12.0, cy), btn_size);
        let resp = ui.interact(top_r, ui.scope_id().with(("svc-top", &svc.id)), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(top_r, 3.0, p.modified.gamma_multiply(0.2));
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let alpha = if svc.pinned || resp.hovered() { 1.0 } else { 0.35 };
        widgets::paint_icon(
            ui.painter(),
            top_r.shrink(4.0),
            if svc.pinned { Icon::PinFilled } else { Icon::Pin },
            if svc.pinned { p.modified } else { p.text_dim }.gamma_multiply(alpha),
        );
        if resp
            .on_hover_text(if svc.pinned {
                "Pinned to top · click to unpin"
            } else {
                "Pin to top"
            })
            .clicked()
        {
            actions.push(ServicesAction::TogglePin(svc.id.clone()));
            handled_btn = true;
        }
    } else {
        let mut rx = rect.right() - 10.0;
        if has_errors {
            let lbl = if err_count > 0 {
                format!("!{err_count}")
            } else {
                "!".to_string()
            };
            let eg = ui.painter().layout_no_wrap(lbl, semibold(9.5), p.deleted);
            let ew = eg.size().x + 6.0;
            let er = Rect::from_min_size(pos2(rx - ew, cy - 7.0), vec2(ew, 14.0));
            ui.painter().rect_filled(er, 4.0, p.deleted.gamma_multiply(0.16));
            ui.painter()
                .galley(pos2(er.left() + 3.0, cy - eg.size().y * 0.5), eg, p.deleted);
            rx -= ew + 5.0;
        }
        if svc.pinned {
            widgets::paint_icon(
                ui.painter(),
                Rect::from_center_size(pos2(rx - 5.0, cy), vec2(10.0, 10.0)),
                Icon::PinFilled,
                p.modified,
            );
            rx -= 15.0;
        }
        if let Some(exp) = svc.expected_port {
            let pg = ui
                .painter()
                .layout_no_wrap(format!(":{exp}"), FontId::monospace(10.0), p.text_dim);
            ui.painter()
                .galley(pos2(rx - pg.size().x, cy - pg.size().y * 0.5), pg, p.text_dim);
        }
    }

    if !handled_btn && resp.clicked() {
        let mods = ui.input(|i| i.modifiers);
        if mods.shift {
            let anchor = state
                .service_selection_anchor
                .as_deref()
                .or(state.selected_id.as_deref());
            let range = select_range(&state.prev_services_order, anchor, &svc.id);
            for id in range {
                state.selected_services.insert(id);
            }
            if state.service_selection_anchor.is_none() {
                state.service_selection_anchor = anchor.map(|s| s.to_string()).or_else(|| Some(svc.id.clone()));
            }
            state.selected_id = Some(svc.id.clone());
        } else if mods.ctrl || mods.command {
            if state.selected_services.is_empty()
                && let Some(prev) = state.selected_id.clone()
                && prev != svc.id
            {
                state.selected_services.insert(prev);
            }
            if !state.selected_services.remove(&svc.id) {
                state.selected_services.insert(svc.id.clone());
            }
            state.service_selection_anchor = Some(svc.id.clone());
            state.selected_id = Some(svc.id.clone());
        } else {
            state.selected_groups.clear();
            state.group_selection_anchor = None;
            state.selected_services.clear();
            state.service_selection_anchor = Some(svc.id.clone());
            state.selected_id = Some(svc.id.clone());
            state.ports_tab_active = false;
            state.ram_tab_active = false;
            if let Some(latest) = manager.latest_run_for_service(&svc.id) {
                state.active_run_id = Some(latest.run_id);
            } else {
                state.active_run_id = None;
            }
        }
    }
    if !handled_btn && resp.double_clicked() {
        actions.push(ServicesAction::StartRun(svc.id.clone()));
    }

    let bulk_svc_selected =
        state.selected_services.len() > 1 && state.selected_services.contains(&svc.id);
    if bulk_svc_selected {
        let mut ids: Vec<String> = state.selected_services.iter().cloned().collect();
        ids.sort();
        let count = ids.len();
        resp.context_menu(|ui| {
            ui.set_min_width(195.0);
            ui.label(
                RichText::new(format!("{count} services selected"))
                    .font(semibold(11.0))
                    .color(p.accent),
            );
            ui.separator();
            if ui.button("▶  Start Selected").clicked() {
                actions.push(ServicesAction::StartIds(ids.clone()));
                ui.close();
            }
            if ui.button("■  Stop Selected").clicked() {
                actions.push(ServicesAction::StopIds(ids.clone()));
                ui.close();
            }
            if ui.button("Add to Button Bar").clicked() {
                actions.push(ServicesAction::AddToButtonBar(ids.clone()));
                ui.close();
            }
            ui.separator();
            ui.menu_button("Set Color", |ui| {
                for col in ServiceColor::ALL {
                    if color_swatch_menu_item(ui, col, false).clicked() {
                        actions.push(ServicesAction::SetServicesColor {
                            ids: ids.clone(),
                            color: col,
                        });
                        ui.close();
                    }
                }
            });
            ui.menu_button("Move to Group", |ui| {
                for g in existing_groups {
                    if ui.button(g).clicked() {
                        actions.push(ServicesAction::MoveServicesToGroup {
                            ids: ids.clone(),
                            group: g.clone(),
                        });
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("＋  New Group…").clicked() {
                    actions.push(ServicesAction::NewGroup);
                    ui.close();
                }
            });
            if ui.button("Pin Selected to Top").clicked() {
                actions.push(ServicesAction::SetServicesPinned {
                    ids: ids.clone(),
                    pinned: true,
                });
                ui.close();
            }
            if ui.button("Unpin Selected").clicked() {
                actions.push(ServicesAction::SetServicesPinned {
                    ids: ids.clone(),
                    pinned: false,
                });
                ui.close();
            }
            ui.separator();
            if ui
                .button(RichText::new(format!("Delete {count} Services")).color(p.deleted))
                .clicked()
            {
                actions.push(ServicesAction::DeleteServices(ids.clone()));
                ui.close();
            }
            ui.separator();
            if ui.button("Clear Selection").clicked() {
                state.clear_multi_selection();
                ui.close();
            }
        });
    } else {
        resp.context_menu(|ui| {
            ui.set_min_width(195.0);
            if ui.button("▶  Start in New Tab").clicked() {
                actions.push(ServicesAction::StartRun(svc.id.clone()));
                ui.close();
            }
            if status.is_active() {
                if ui.button("■  Stop All Instances").clicked() {
                    actions.push(ServicesAction::Stop(svc.id.clone()));
                    ui.close();
                }
                if ui.button("↻  Restart").clicked() {
                    actions.push(ServicesAction::Restart(svc.id.clone()));
                    ui.close();
                }
            }
            if let Some(pe) = live_port {
                ui.separator();
                if ui
                    .button(format!("🌐  Open :{} in Browser", pe.local_port))
                    .clicked()
                {
                    actions.push(ServicesAction::OpenBrowser(pe.browser_url()));
                    ui.close();
                }
                if ui.button("Jump to Port").clicked() {
                    actions.push(ServicesAction::JumpToPort(pe.key()));
                    ui.close();
                }
            }
            ui.separator();
            if ui.button("Edit…").clicked() {
                actions.push(ServicesAction::Edit(svc.id.clone()));
                ui.close();
            }
            if ui.button("Add to Button Bar").clicked() {
                actions.push(ServicesAction::AddToButtonBar(vec![svc.id.clone()]));
                ui.close();
            }
            if ui.button("Duplicate").clicked() {
                actions.push(ServicesAction::Duplicate(svc.id.clone()));
                ui.close();
            }
            ui.menu_button("Set Color", |ui| {
                for col in ServiceColor::ALL {
                    if color_swatch_menu_item(ui, col, col == svc.color).clicked() {
                        actions.push(ServicesAction::SetServicesColor {
                            ids: vec![svc.id.clone()],
                            color: col,
                        });
                        ui.close();
                    }
                }
            });
            ui.menu_button("Set Icon", |ui| {
                for ic in ServiceIcon::ALL {
                    if icon_menu_item(ui, ic, ic == svc.icon, p).clicked() {
                        actions.push(ServicesAction::SetServicesIcon {
                            ids: vec![svc.id.clone()],
                            icon: ic,
                        });
                        ui.close();
                    }
                }
            });
            if ui
                .button(if svc.pinned { "Unpin from Top" } else { "Pin to Top" })
                .clicked()
            {
                actions.push(ServicesAction::TogglePin(svc.id.clone()));
                ui.close();
            }
            ui.menu_button("Move to Group", |ui| {
                for g in existing_groups {
                    let current = normalized_group(&svc.group) == *g;
                    if ui.selectable_label(current, g).clicked() {
                        actions.push(ServicesAction::MoveToGroup {
                            id: svc.id.clone(),
                            group: g.clone(),
                        });
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("＋  New Group…").clicked() {
                    actions.push(ServicesAction::NewGroup);
                    ui.close();
                }
            });
            if !svc.working_dir.trim().is_empty() {
                ui.separator();
                if ui.button("Open Integrated Terminal").clicked() {
                    actions.push(ServicesAction::OpenIntegratedTerminal {
                        service_id: svc.id.clone(),
                        working_dir: svc.working_dir.clone(),
                    });
                    ui.close();
                }
                if ui.button("Open Folder").clicked() {
                    actions.push(ServicesAction::OpenFolder(svc.working_dir.clone()));
                    ui.close();
                }
                if ui.button("Open External Terminal").clicked() {
                    actions.push(ServicesAction::OpenTerminal(svc.working_dir.clone()));
                    ui.close();
                }
            }
            ui.separator();
            if ui.button("Clear Logs").clicked() {
                actions.push(ServicesAction::ClearLogs(svc.id.clone()));
                ui.close();
            }
            if ui
                .button(RichText::new("Delete").color(p.deleted))
                .clicked()
            {
                actions.push(ServicesAction::Delete(svc.id.clone()));
                ui.close();
            }
        });
    }
}

/// Render a workbench tab for built-in views (Ports, RAM Usage).
/// Returns `(clicked, closed)`.
fn render_special_tab(
    ui: &mut Ui,
    close_id: &'static str,
    label: &str,
    icon: Icon,
    is_active_tab: bool,
    tab_bar_h: f32,
    p: &Palette,
    scroll_to: bool,
) -> (bool, bool) {
    let font = if is_active_tab {
        semibold(11.5)
    } else {
        FontId::proportional(11.5)
    };
    let title_fg = if is_active_tab { p.text } else { p.text_dim };
    let title_galley = ui.painter().layout_no_wrap(label.to_string(), font, title_fg);
    let tab_w = (10.0 + 16.0 + title_galley.size().x + 20.0 + 8.0).clamp(86.0, 150.0);
    let tab_h = tab_bar_h - 6.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(tab_w, tab_h), Sense::click());
    if is_active_tab && scroll_to {
        ui.scroll_to_rect(rect.expand2(vec2(24.0, 0.0)), None);
    }
    let hovered = resp.hovered() || ui.rect_contains_pointer(rect);

    let bg = if is_active_tab {
        p.bg
    } else if hovered {
        p.hover
    } else {
        p.panel_bg
    };
    let corner = egui::CornerRadius {
        nw: 6,
        ne: 6,
        sw: 0,
        se: 0,
    };
    ui.painter().rect_filled(rect, corner, bg);
    let border_col = if is_active_tab {
        p.border
    } else {
        p.border.gamma_multiply(0.55)
    };
    ui.painter().rect_stroke(
        rect,
        corner,
        Stroke::new(1.0, border_col),
        StrokeKind::Inside,
    );
    if is_active_tab {
        let strip = Rect::from_min_size(
            rect.min + vec2(3.0, 0.0),
            vec2(rect.width() - 6.0, 2.5),
        );
        ui.painter().rect_filled(strip, 1.5, p.accent);
        let bot = Rect::from_min_size(
            pos2(rect.left() + 1.0, rect.bottom() - 1.5),
            vec2(rect.width() - 2.0, 2.5),
        );
        ui.painter().rect_filled(bot, 0.0, p.bg);
    }

    let cy = rect.center().y + 1.0;
    let icon_rect = Rect::from_center_size(pos2(rect.left() + 15.0, cy), vec2(13.0, 13.0));
    widgets::paint_icon(
        ui.painter(),
        icon_rect,
        icon,
        if is_active_tab { p.accent } else { p.text_dim },
    );
    ui.painter().galley(
        pos2(rect.left() + 26.0, cy - title_galley.size().y * 0.5),
        title_galley,
        title_fg,
    );

    let close_rect = Rect::from_center_size(pos2(rect.right() - 12.0, cy), vec2(16.0, 16.0));
    let close_resp = ui.interact(close_rect, ui.scope_id().with(close_id), Sense::click());
    let show_close = is_active_tab || hovered || close_resp.hovered();
    let close_clicked = close_resp.clicked();
    if show_close {
        if close_resp.hovered() {
            ui.painter().rect_filled(close_rect, 3.5, p.hover);
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        widgets::paint_icon(
            ui.painter(),
            close_rect.shrink(3.5),
            Icon::Close,
            if close_resp.hovered() { p.text } else { p.text_dim },
        );
    }

    if resp.hovered() && !close_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let closed = close_clicked || resp.middle_clicked();
    let clicked = !closed && resp.clicked();
    (clicked, closed)
}

#[allow(clippy::too_many_arguments)]
fn render_run_tab_bar(
    ui: &mut Ui,
    services_list: &[DevServiceConfig],
    manager: &ServiceManager,
    _snapshot: &PortSnapshot,
    state: &mut ServicesUiState,
    p: &Palette,
    actions: &mut Vec<ServicesAction>,
) {
    let tab_bar_h = 34.0;
    let ended_count = manager.ended_run_count();
    let pointer_pos = ui.input(|i| i.pointer.interact_pos());
    let drag_released = state.tab_drag.is_some() && ui.input(|i| i.pointer.any_released());
    let mut tab_drop: Option<(u64, bool, f32)> = None;

    if state.tab_drag.is_some() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.tab_drag = None;
    }

    // Keyboard shortcuts (Ctrl+Tab / Ctrl+Shift+Tab / Ctrl+W / Ctrl+Shift+T), like NightDB.
    // Skipped while a text field or the integrated terminal owns the keyboard.
    if !ui.ctx().egui_wants_keyboard_input() && !manager.runs.is_empty() {
        use egui::{Key, Modifiers};
        let (back, fwd, close, reopen) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Tab),
                i.consume_key(Modifiers::COMMAND, Key::Tab),
                i.consume_key(Modifiers::COMMAND, Key::W),
                i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::T),
            )
        });
        let focused = if state.split_run_id.is_some() && state.split_focus_right {
            state.split_run_id
        } else {
            state.active_run_id
        };
        if back || fwd {
            let ids: Vec<u64> = manager.runs.iter().map(|r| r.run_id).collect();
            let cur = focused.and_then(|f| ids.iter().position(|&i| i == f)).unwrap_or(0);
            let n = ids.len();
            let next = ids[if back { (cur + n - 1) % n } else { (cur + 1) % n }];
            let other = if state.split_focus_right {
                state.active_run_id
            } else {
                state.split_run_id
            };
            if Some(next) != other {
                if state.split_run_id.is_some() && state.split_focus_right {
                    state.split_run_id = Some(next);
                } else {
                    state.active_run_id = Some(next);
                }
                if let Some(r) = manager.run(next) {
                    state.selected_id = Some(r.service_id.clone());
                }
                state.ports_tab_active = false;
                state.ram_tab_active = false;
            }
        }
        if close
            && let Some(id) = focused
            && manager.run(id).is_some_and(|r| !r.pinned)
        {
            actions.push(ServicesAction::CloseRun(id));
        }
        if reopen && let Some(svc_id) = state.closed_run_services.last().cloned() {
            actions.push(ServicesAction::StartRun(svc_id));
        }
    }

    // Group runs by the service's environment/group (first-appearance order).
    let mut group_order: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, r) in manager.runs.iter().enumerate() {
        let g = services_list
            .iter()
            .find(|s| s.id == r.service_id)
            .map(|s| normalized_group(&s.group))
            .unwrap_or_else(|| "Ungrouped".to_string());
        if let Some(e) = group_order.iter_mut().find(|e| e.0 == g) {
            e.1.push(i);
        } else {
            group_order.push((g, vec![i]));
        }
    }
    let focus_key = (
        state.active_run_id,
        state.ports_tab_open && state.ports_tab_active,
        state.ram_tab_open && state.ram_tab_active,
        manager.runs.len(),
    );
    let scroll_active = state.last_tab_focus != Some(focus_key);
    state.last_tab_focus = Some(focus_key);

    Frame::new()
        .fill(p.panel_bg)
        .stroke(Stroke::new(1.0, p.border))
        .inner_margin(Margin {
            left: 6,
            right: 8,
            top: 4,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(tab_bar_h - 4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;

                // Right-pinned controls: Close Ended (N)
                let list_w = 60.0 + 34.0 + 34.0;
                let right_reserve = list_w + if ended_count > 0 { 132.0 } else { 8.0 };
                let tabs_avail_w = (ui.available_width() - right_reserve).max(80.0);

                ui.allocate_ui_with_layout(
                    vec2(tabs_avail_w, tab_bar_h - 4.0),
                    Layout::left_to_right(Align::TOP),
                    |ui| {
                        widgets::tab_strip(
                            ui,
                            "svc-run-tabs-scroll",
                            tabs_avail_w,
                            tab_bar_h - 4.0,
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 3.0;
                                let total_tabs = manager.runs.len();
                                let special_active = (state.ports_tab_open
                                    && state.ports_tab_active)
                                    || (state.ram_tab_open && state.ram_tab_active);
                                for (gname, gidx) in &group_order {
                                    let gcol = color_rgb(state.group_color(gname));
                                    let lum = 0.299 * gcol.r() as f32
                                        + 0.587 * gcol.g() as f32
                                        + 0.114 * gcol.b() as f32;
                                    let chip_fg = if lum > 155.0 {
                                        Color32::from_rgb(20, 24, 30)
                                    } else {
                                        Color32::from_rgb(248, 250, 252)
                                    };
                                    let is_collapsed = state.collapsed_run_groups.contains(gname);
                                    let chip_text = if is_collapsed {
                                        format!("{gname} ({})", gidx.len())
                                    } else {
                                        gname.clone()
                                    };
                                    let chip_galley = layout_single_line_truncated(
                                        ui.painter(),
                                        &chip_text,
                                        semibold(10.5),
                                        chip_fg,
                                        140.0,
                                    );
                                    let chip_w = chip_galley.size().x + 16.0;
                                    let (slot, _) = ui.allocate_exact_size(
                                        vec2(chip_w + 10.0, tab_bar_h - 6.0),
                                        Sense::hover(),
                                    );
                                    let chip_rect = Rect::from_center_size(
                                        slot.center(),
                                        vec2(chip_w, 20.0),
                                    );
                                    let chip_resp = ui
                                        .interact(
                                            chip_rect,
                                            ui.scope_id().with(("run-group-chip", gname)),
                                            Sense::click(),
                                        )
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(if is_collapsed {
                                            format!(
                                                "{gname} ({} tabs hidden) — click to expand, right-click for actions",
                                                gidx.len()
                                            )
                                        } else {
                                            format!("{gname} — click to collapse, right-click for actions")
                                        });
                                    let chip_bg = if chip_resp.hovered() {
                                        gcol.gamma_multiply(0.85)
                                    } else if is_collapsed {
                                        gcol.gamma_multiply(0.7)
                                    } else {
                                        gcol
                                    };
                                    ui.painter().rect_filled(chip_rect, 6.0, chip_bg);
                                    ui.painter().galley(
                                        pos2(
                                            chip_rect.center().x - chip_galley.size().x * 0.5,
                                            chip_rect.center().y - chip_galley.size().y * 0.5 - 0.5,
                                        ),
                                        chip_galley,
                                        chip_fg,
                                    );
                                    let closable: Vec<u64> = gidx
                                        .iter()
                                        .map(|&i| &manager.runs[i])
                                        .filter(|r| !r.pinned)
                                        .map(|r| r.run_id)
                                        .collect();
                                    let other_closable: Vec<u64> = manager
                                        .runs
                                        .iter()
                                        .enumerate()
                                        .filter(|(i, r)| !gidx.contains(i) && !r.pinned)
                                        .map(|(_, r)| r.run_id)
                                        .collect();
                                    let mut toggle_group = chip_resp.clicked();
                                    if chip_resp.middle_clicked() && !closable.is_empty() {
                                        for id in &closable {
                                            actions.push(ServicesAction::CloseRun(*id));
                                        }
                                        toggle_group = false;
                                    }
                                    chip_resp.context_menu(|ui| {
                                        ui.set_min_width(175.0);
                                        if ui
                                            .button(if is_collapsed {
                                                "Expand Group"
                                            } else {
                                                "Collapse Group"
                                            })
                                            .clicked()
                                        {
                                            toggle_group = true;
                                            ui.close();
                                        }
                                        ui.separator();
                                        if ui
                                            .add_enabled(
                                                !closable.is_empty(),
                                                egui::Button::new("Close Tabs in Group"),
                                            )
                                            .clicked()
                                        {
                                            for id in &closable {
                                                actions.push(ServicesAction::CloseRun(*id));
                                            }
                                            ui.close();
                                        }
                                        if ui
                                            .add_enabled(
                                                !other_closable.is_empty(),
                                                egui::Button::new("Close Other Groups"),
                                            )
                                            .clicked()
                                        {
                                            for id in &other_closable {
                                                actions.push(ServicesAction::CloseRun(*id));
                                            }
                                            ui.close();
                                        }
                                    });
                                    if toggle_group {
                                        if is_collapsed {
                                            state.collapsed_run_groups.remove(gname);
                                            if let Some(&first) = gidx.first() {
                                                let run = &manager.runs[first];
                                                state.active_run_id = Some(run.run_id);
                                                state.selected_id = Some(run.service_id.clone());
                                                state.ports_tab_active = false;
                                                state.ram_tab_active = false;
                                            }
                                        } else {
                                            state.collapsed_run_groups.insert(gname.clone());
                                            let active_in_group = state
                                                .active_run_id
                                                .is_some_and(|a| gidx.iter().any(|&i| manager.runs[i].run_id == a));
                                            if active_in_group
                                                && let Some(other) = manager
                                                    .runs
                                                    .iter()
                                                    .enumerate()
                                                    .find(|(i, _)| !gidx.contains(i))
                                                    .map(|(_, r)| r)
                                            {
                                                state.active_run_id = Some(other.run_id);
                                                state.selected_id = Some(other.service_id.clone());
                                            }
                                        }
                                    }
                                    // Dropping a tab on the chip puts it first in that group.
                                    if let (Some(drag_id), Some(pos)) = (state.tab_drag, pointer_pos)
                                        && chip_rect.expand2(vec2(5.0, 0.0)).contains(pos)
                                        && let Some(&first) = gidx.first()
                                        && manager.runs[first].run_id != drag_id
                                    {
                                        tab_drop = Some((
                                            manager.runs[first].run_id,
                                            false,
                                            chip_rect.right() + 5.0,
                                        ));
                                    }
                                    let g_x0 = chip_rect.left() + 2.0;
                                    let mut g_x1 = chip_rect.right();
                                    let g_bottom = slot.bottom();
                                    let mut g_active: Option<Rect> = None;
                                    for &idx in gidx.iter().filter(|_| !is_collapsed) {
                                    let run = &manager.runs[idx];
                                    let in_split = state.split_run_id.is_some();
                                    let is_left_run = state.active_run_id == Some(run.run_id);
                                    let is_right_run = state.split_run_id == Some(run.run_id);
                                    let is_active_tab =
                                        !special_active && (is_left_run || is_right_run);
                                    // The pane that does not have focus gets a dimmer outline.
                                    let unfocused_pane = in_split
                                        && ((is_left_run && state.split_focus_right)
                                            || (is_right_run && !state.split_focus_right));
                                    let is_live = run.is_active();
                                    let has_err = run.runtime.has_errors();
                                    let err_n = run.runtime.error_count();

                                    let title = run.tab_title();
                                    let font = if is_active_tab || is_live {
                                        semibold(11.5)
                                    } else {
                                        FontId::proportional(11.5)
                                    };
                                    let title_fg = if is_active_tab {
                                        p.text
                                    } else if is_live {
                                        p.text.gamma_multiply(0.92)
                                    } else {
                                        p.text_dim
                                    };
                                    let title_galley = ui.painter().layout_no_wrap(
                                        title.clone(),
                                        font.clone(),
                                        title_fg,
                                    );

                                    let timer_col = if is_live {
                                        if run.runtime.state == DevServiceState::Running {
                                            p.added
                                        } else {
                                            p.modified
                                        }
                                    } else {
                                        p.text_dim.gamma_multiply(0.85)
                                    };
                                    let timer_galley = run.runtime.timer_display().map(|t| {
                                        ui.painter().layout_no_wrap(
                                            t,
                                            FontId::monospace(9.8),
                                            timer_col,
                                        )
                                    });
                                    let timer_pill_w = timer_galley
                                        .as_ref()
                                        .map(|g| g.size().x + 8.0)
                                        .unwrap_or(0.0);
                                    let timer_reserve = if timer_pill_w > 0.0 {
                                        timer_pill_w + 5.0
                                    } else {
                                        0.0
                                    };
                                    if is_live {
                                        ui.ctx().request_repaint_after(
                                            std::time::Duration::from_millis(250),
                                        );
                                    }

                                    let pin_w = if run.pinned { 14.0 } else { 0.0 };
                                    let icon_w = if run.icon != ServiceIcon::None {
                                        16.0
                                    } else {
                                        0.0
                                    };
                                    let err_galley = if has_err {
                                        let lbl = if err_n > 0 {
                                            format!("!{err_n}")
                                        } else {
                                            "!".to_string()
                                        };
                                        Some(ui.painter().layout_no_wrap(
                                            lbl,
                                            semibold(9.0),
                                            p.deleted,
                                        ))
                                    } else {
                                        None
                                    };
                                    let err_w = err_galley
                                        .as_ref()
                                        .map(|g| g.size().x + 9.0)
                                        .unwrap_or(0.0);
                                    let close_w = if run.pinned { 0.0 } else { 20.0 };
                                    let tab_w = (12.0
                                        + 14.0
                                        + icon_w
                                        + pin_w
                                        + title_galley.size().x
                                        + timer_reserve
                                        + err_w
                                        + close_w
                                        + 8.0)
                                        .clamp(96.0, 310.0);
                                    let tab_h = tab_bar_h - 6.0;
                                    let (rect, resp) = ui.allocate_exact_size(
                                        vec2(tab_w, tab_h),
                                        Sense::click_and_drag(),
                                    );
                                    let hovered = resp.hovered() || ui.rect_contains_pointer(rect);
                                    g_x1 = rect.right();
                                    if is_active_tab {
                                        g_active = Some(rect);
                                        if scroll_active {
                                            ui.scroll_to_rect(rect.expand2(vec2(24.0, 0.0)), None);
                                        }
                                    }

                                    if resp.drag_started() {
                                        state.tab_drag = Some(run.run_id);
                                    }
                                    if let (Some(drag_id), Some(pos)) = (state.tab_drag, pointer_pos)
                                        && rect.contains(pos)
                                        && drag_id != run.run_id
                                    {
                                        let after = pos.x > rect.center().x;
                                        let lx = if after { rect.right() + 1.5 } else { rect.left() - 1.5 };
                                        tab_drop = Some((run.run_id, after, lx));
                                    }

                                    // NightDB-style tab background & top accent bar
                                    let bg = if is_active_tab {
                                        p.bg
                                    } else if is_live && hovered {
                                        gcol.gamma_multiply(0.14)
                                    } else if hovered {
                                        p.hover
                                    } else if is_live {
                                        gcol.gamma_multiply(0.08)
                                    } else {
                                        p.panel_bg
                                    };
                                    let corner = egui::CornerRadius {
                                        nw: 6,
                                        ne: 6,
                                        sw: 0,
                                        se: 0,
                                    };
                                    ui.painter().rect_filled(rect, corner, bg);

                                    let border_col = if is_active_tab && unfocused_pane {
                                        gcol.gamma_multiply(0.5)
                                    } else if is_active_tab {
                                        gcol
                                    } else if is_live {
                                        gcol.gamma_multiply(0.4)
                                    } else {
                                        p.border.gamma_multiply(0.55)
                                    };
                                    if is_active_tab {
                                        ui.painter().rect_stroke(
                                            rect,
                                            corner,
                                            Stroke::new(2.0, border_col),
                                            StrokeKind::Inside,
                                        );
                                    } else if !hovered {
                                        // Chrome-style: inactive tabs have no outline, only a thin divider.
                                        ui.painter().vline(
                                            rect.right() - 0.5,
                                            (rect.top() + 7.0)..=(rect.bottom() - 7.0),
                                            Stroke::new(1.0, p.border.gamma_multiply(0.7)),
                                        );
                                    }

                                    // Seamless bottom edge for active tab
                                    if is_active_tab {
                                        // Fully erase the outline along the bottom edge (only the
                                        // sides/top stay colored) so the tab merges with the content.
                                        let bot = Rect::from_min_max(
                                            pos2(rect.left() + 2.0, rect.bottom() - 3.0),
                                            pos2(rect.right() - 2.0, rect.bottom() + 2.0),
                                        );
                                        ui.painter().rect_filled(bot, 0.0, p.bg);
                                        let side_bot = Rect::from_min_max(
                                            pos2(rect.left(), rect.bottom() - 1.0),
                                            pos2(rect.right(), rect.bottom() + 2.0),
                                        );
                                        ui.painter().rect_filled(side_bot, 0.0, p.bg);
                                    }

                                    let mut x = rect.left() + 10.0;
                                    let cy = rect.center().y + 1.0;

                                    // Status dot (pulses smoothly when running)
                                    let dot_col = status_color(run.runtime.state, has_err, p);
                                    paint_status_dot(ui, pos2(x + 3.0, cy), 3.1, dot_col, is_live);
                                    x += 12.0;

                                    if let Some(vec_icon) = widgets::service_icon_to_icon(run.icon) {
                                        let icon_col = if is_live
                                            || run.runtime.state == DevServiceState::Crashed
                                            || has_err
                                        {
                                            dot_col
                                        } else {
                                            p.text_dim.gamma_multiply(0.8)
                                        };
                                        widgets::paint_icon(
                                            ui.painter(),
                                            Rect::from_center_size(
                                                pos2(x + 5.5, cy),
                                                vec2(12.0, 12.0),
                                            ),
                                            vec_icon,
                                            icon_col,
                                        );
                                        x += 16.0;
                                    }

                                    if run.pinned {
                                        widgets::paint_icon(
                                            ui.painter(),
                                            Rect::from_center_size(pos2(x + 4.0, cy), vec2(10.0, 10.0)),
                                            Icon::PinFilled,
                                            p.modified,
                                        );
                                        x += 13.0;
                                    }

                                    let mut rx = rect.right() - 6.0;
                                    // Close button (unpinned tabs only)
                                    let mut close_clicked = false;
                                    if !run.pinned {
                                        let cr = Rect::from_center_size(pos2(rx - 8.0, cy), vec2(16.0, 16.0));
                                        let c_resp = ui.interact(
                                            cr,
                                            ui.scope_id().with(("tab-close", run.run_id)),
                                            Sense::click(),
                                        );
                                        if hovered || is_active_tab {
                                            if c_resp.hovered() {
                                                ui.painter().rect_filled(cr, 3.0, p.hover);
                                            }
                                            widgets::paint_icon(
                                                ui.painter(),
                                                cr.shrink(3.5),
                                                Icon::Close,
                                                if c_resp.hovered() { p.text } else { p.text_dim },
                                            );
                                        }
                                        if c_resp
                                            .on_hover_text(if is_live {
                                                "Stop & close tab"
                                            } else {
                                                "Close tab"
                                            })
                                            .clicked()
                                        {
                                            close_clicked = true;
                                            actions.push(ServicesAction::CloseRun(run.run_id));
                                        }
                                        rx -= 19.0;
                                    }

                                    if let Some(eg) = err_galley {
                                        let ew = eg.size().x + 5.0;
                                        let er = Rect::from_min_size(pos2(rx - ew, cy - 6.5), vec2(ew, 13.0));
                                        ui.painter().rect_filled(er, 3.5, p.deleted.gamma_multiply(0.16));
                                        ui.painter().galley(
                                            pos2(er.left() + 2.5, cy - eg.size().y * 0.5 - 0.5),
                                            eg,
                                            p.deleted,
                                        );
                                        rx -= ew + 4.0;
                                    }

                                    if let Some(tg) = timer_galley {
                                        let tw = tg.size().x + 8.0;
                                        let tr = Rect::from_min_size(
                                            pos2(rx - tw, cy - 7.5),
                                            vec2(tw, 15.0),
                                        );
                                        let tbg = if is_live {
                                            timer_col.gamma_multiply(0.13)
                                        } else {
                                            p.border.gamma_multiply(0.28)
                                        };
                                        ui.painter().rect_filled(tr, 4.0, tbg);
                                        ui.painter().galley(
                                            pos2(tr.left() + 4.0, cy - tg.size().y * 0.5 - 1.0),
                                            tg,
                                            timer_col,
                                        );
                                        rx -= tw + 5.0;
                                    }

                                    // Title (single-line truncated to avoid overlapping timer/badges/close)
                                    let max_title_w = (rx - x - 2.0).max(16.0);
                                    let final_title_galley = if title_galley.size().x > max_title_w {
                                        layout_single_line_truncated(
                                            ui.painter(),
                                            &title,
                                            font,
                                            title_fg,
                                            max_title_w,
                                        )
                                    } else {
                                        title_galley
                                    };
                                    ui.painter().galley(
                                        pos2(x, cy - final_title_galley.size().y * 0.5 - 0.5),
                                        final_title_galley,
                                        title_fg,
                                    );

                                    if !close_clicked && resp.clicked() {
                                        if in_split && state.split_focus_right {
                                            // Right pane focused: tab goes there; swap if shown on the left.
                                            if is_left_run {
                                                state.active_run_id = state.split_run_id;
                                            }
                                            state.split_run_id = Some(run.run_id);
                                        } else {
                                            if is_right_run {
                                                state.split_run_id = state.active_run_id;
                                            }
                                            state.active_run_id = Some(run.run_id);
                                        }
                                        state.selected_id = Some(run.service_id.clone());
                                        state.ports_tab_active = false;
                                        state.ram_tab_active = false;
                                    }
                                    if !close_clicked && resp.middle_clicked() && !run.pinned {
                                        actions.push(ServicesAction::CloseRun(run.run_id));
                                    }

                                    if state.tab_drag.is_none() {
                                        resp.clone().on_hover_text(format!(
                                            "{}{}\n{}",
                                            title,
                                            if run.pinned { "  (Pinned)" } else { "" },
                                            gname
                                        ));
                                    }
                                    if hovered {
                                        ui.ctx().set_cursor_icon(if state.tab_drag.is_some() {
                                            CursorIcon::Grabbing
                                        } else {
                                            CursorIcon::PointingHand
                                        });
                                    }
                                    resp.context_menu(|ui| {
                                        ui.set_min_width(195.0);
                                        if ui.button("▶  Run Again in New Tab").clicked() {
                                            actions.push(ServicesAction::StartRun(run.service_id.clone()));
                                            ui.close();
                                        }
                                        if is_live {
                                            if ui.button("■  Stop").clicked() {
                                                actions.push(ServicesAction::StopRun(run.run_id));
                                                ui.close();
                                            }
                                            if ui.button("↻  Restart").clicked() {
                                                actions.push(ServicesAction::RestartRun(run.run_id));
                                                ui.close();
                                            }
                                        } else if ui.button("▶  Play in This Tab").clicked() {
                                            actions.push(ServicesAction::RestartRun(run.run_id));
                                            ui.close();
                                        }
                                        ui.separator();
                                        if total_tabs > 1 {
                                            if !is_right_run
                                                && ui.button("▥  Open in Split Right").clicked()
                                            {
                                                if is_left_run {
                                                    // Keep this run on the left, show another one on the right.
                                                    state.split_run_id = manager
                                                        .runs
                                                        .iter()
                                                        .map(|r| r.run_id)
                                                        .find(|&id| id != run.run_id);
                                                } else {
                                                    state.split_run_id = Some(run.run_id);
                                                    if state.active_run_id.is_none() {
                                                        state.active_run_id = manager
                                                            .runs
                                                            .iter()
                                                            .map(|r| r.run_id)
                                                            .find(|&id| id != run.run_id);
                                                    }
                                                }
                                                state.split_focus_right = true;
                                                ui.close();
                                            }
                                            if in_split && ui.button("▢  Merge Split Panes").clicked() {
                                                state.split_run_id = None;
                                                state.split_focus_right = false;
                                                ui.close();
                                            }
                                        }
                                        ui.separator();
                                        if ui
                                            .button(if run.pinned { "Unpin Tab" } else { "Pin Tab" })
                                            .clicked()
                                        {
                                            actions.push(ServicesAction::TogglePinRun(run.run_id));
                                            ui.close();
                                        }
                                        ui.menu_button("Tab Color", |ui| {
                                            ui.horizontal(|ui| {
                                                for col in ServiceColor::ALL {
                                                    let c = color_rgb(col);
                                                    let (sr, sresp) = ui.allocate_exact_size(
                                                        vec2(18.0, 18.0),
                                                        Sense::click(),
                                                    );
                                                    ui.painter().circle_filled(sr.center(), 7.0, c);
                                                    if run.color == col {
                                                        ui.painter().circle_stroke(
                                                            sr.center(),
                                                            8.5,
                                                            Stroke::new(1.5, p.text),
                                                        );
                                                    }
                                                    if sresp.on_hover_text(col.label()).clicked() {
                                                        actions.push(ServicesAction::SetRunColor(
                                                            run.run_id, col,
                                                        ));
                                                        ui.close();
                                                    }
                                                }
                                            });
                                        });
                                        ui.menu_button("Tab Icon", |ui| {
                                            for ic in ServiceIcon::ALL {
                                                if icon_menu_item(ui, ic, ic == run.icon, p).clicked()
                                                {
                                                    actions.push(ServicesAction::SetRunIcon(
                                                        run.run_id, ic,
                                                    ));
                                                    ui.close();
                                                }
                                            }
                                        });
                                        ui.separator();
                                        if !run.pinned
                                            && ui.button("Close").clicked()
                                        {
                                            actions.push(ServicesAction::CloseRun(run.run_id));
                                            ui.close();
                                        }
                                        if ended_count > 0
                                            && ui
                                                .button(format!("Close All Ended ({ended_count})"))
                                                .clicked()
                                        {
                                            actions.push(ServicesAction::CloseAllEnded);
                                            ui.close();
                                        }
                                        if total_tabs > 1
                                            && ui.button("Close Others").clicked()
                                        {
                                            actions.push(ServicesAction::CloseOtherRuns(run.run_id));
                                            ui.close();
                                        }
                                        if idx > 0
                                            && ui.button("Close to the Left").clicked()
                                        {
                                            actions.push(ServicesAction::CloseRunsLeft(run.run_id));
                                            ui.close();
                                        }
                                        if idx + 1 < total_tabs
                                            && ui.button("Close to the Right").clicked()
                                        {
                                            actions.push(ServicesAction::CloseRunsRight(run.run_id));
                                            ui.close();
                                        }
                                    });
                                    }

                                    // Group-colored continuous underline across the group.
                                    let (ly0, ly1) = (g_bottom - 3.0, g_bottom - 1.0);
                                    if is_collapsed {
                                    } else if let Some(act) = g_active {
                                        if act.left() + 2.0 > g_x0 {
                                            ui.painter().rect_filled(
                                                Rect::from_min_max(pos2(g_x0, ly0), pos2(act.left() + 2.0, ly1)),
                                                0.0,
                                                gcol,
                                            );
                                        }
                                        if g_x1 - 2.0 > act.right() - 2.0 {
                                            ui.painter().rect_filled(
                                                Rect::from_min_max(pos2(act.right() - 2.0, ly0), pos2(g_x1 - 2.0, ly1)),
                                                0.0,
                                                gcol,
                                            );
                                        }
                                    } else {
                                        ui.painter().rect_filled(
                                            Rect::from_min_max(pos2(g_x0, ly0), pos2(g_x1 - 2.0, ly1)),
                                            0.0,
                                            gcol,
                                        );
                                    }
                                    let (sep, _) = ui.allocate_exact_size(vec2(8.0, tab_bar_h - 6.0), Sense::hover());
                                    ui.painter().vline(
                                        sep.center().x,
                                        (sep.top() + 8.0)..=(sep.bottom() - 8.0),
                                        Stroke::new(1.0, p.border),
                                    );
                                }

                                // Ports tab (opened from activity bar / Ctrl+2 / Ctrl+F / JumpToPort)
                                if state.ports_tab_open {
                                    let (clicked, closed) = render_special_tab(
                                        ui,
                                        "ports-tab-close",
                                        "Ports",
                                        Icon::Network,
                                        state.ports_tab_active,
                                        tab_bar_h,
                                        p,
                                        scroll_active,
                                    );
                                    if closed {
                                        state.ports_tab_open = false;
                                        state.ports_tab_active = false;
                                    } else if clicked {
                                        state.ports_tab_active = true;
                                        state.ram_tab_active = false;
                                    }
                                }

                                // RAM Usage tab (opened from activity bar / Ctrl+4)
                                if state.ram_tab_open {
                                    let (clicked, closed) = render_special_tab(
                                        ui,
                                        "ram-tab-close",
                                        "RAM Usage",
                                        Icon::Cpu,
                                        state.ram_tab_active && !state.ports_tab_active,
                                        tab_bar_h,
                                        p,
                                        scroll_active,
                                    );
                                    if closed {
                                        state.ram_tab_open = false;
                                        state.ram_tab_active = false;
                                    } else if clicked {
                                        state.ram_tab_active = true;
                                        state.ports_tab_active = false;
                                    }
                                }
                            });
                    },
                );

                // Right-pinned toolbar actions on tab bar
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    // [≡ N] open-tabs list
                    let n_str = manager.runs.len().to_string();
                    let (lrect, lresp) =
                        ui.allocate_exact_size(vec2(60.0 - 8.0, 26.0), Sense::click());
                    let lresp = lresp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Open tabs");
                    ui.painter().rect_filled(
                        lrect,
                        Radius::MD,
                        if lresp.hovered() { p.hover } else { p.bg },
                    );
                    ui.painter().rect_stroke(
                        lrect,
                        Radius::MD,
                        Stroke::new(1.0, p.border),
                        StrokeKind::Inside,
                    );
                    widgets::paint_list_icon(
                        ui.painter(),
                        pos2(lrect.left() + 14.0, lrect.center().y),
                        if lresp.hovered() { p.text } else { p.text_dim },
                    );
                    ui.painter().text(
                        pos2(lrect.left() + 25.0, lrect.center().y),
                        egui::Align2::LEFT_CENTER,
                        &n_str,
                        semibold(11.0),
                        p.text,
                    );
                    egui::Popup::menu(&lresp).show(|ui| {
                        ui.set_min_width(240.0);
                        for (g_pos, (gname, gidx)) in group_order.iter().enumerate() {
                            if g_pos > 0 {
                                ui.separator();
                            }
                            let gcol = color_rgb(state.group_color(gname));
                            ui.horizontal(|ui| {
                                ui.add_space(4.0);
                                let (dot, _) = ui.allocate_exact_size(vec2(10.0, 14.0), Sense::hover());
                                ui.painter().rect_filled(
                                    Rect::from_center_size(dot.center(), vec2(8.0, 8.0)),
                                    2.0,
                                    gcol,
                                );
                                ui.label(RichText::new(gname).font(semibold(10.5)).color(p.text));
                            });
                            for &idx in gidx {
                                let run = &manager.runs[idx];
                                let is_act = state.active_run_id == Some(run.run_id);
                                let label = format!("   {}{}", if is_act { "● " } else { "" }, run.tab_title());
                                let rt = if is_act {
                                    RichText::new(label).strong().color(gcol)
                                } else {
                                    RichText::new(label)
                                };
                                if ui.button(rt).clicked() {
                                    state.active_run_id = Some(run.run_id);
                                    state.selected_id = Some(run.service_id.clone());
                                    state.ports_tab_active = false;
                                    state.ram_tab_active = false;
                                    ui.close();
                                }
                            }
                        }
                    });
                    // [▥] split the workbench into two panes
                    {
                        let is_split = state.split_run_id.is_some();
                        let (srect, sresp) =
                            ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
                        let sresp = sresp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(if is_split {
                                "Merge Split Panes"
                            } else {
                                "Split Right"
                            });
                        ui.painter().rect_filled(
                            srect,
                            Radius::MD,
                            if sresp.hovered() { p.hover } else { p.bg },
                        );
                        ui.painter().rect_stroke(
                            srect,
                            Radius::MD,
                            Stroke::new(
                                1.0,
                                if is_split {
                                    p.accent.gamma_multiply(0.55)
                                } else {
                                    p.border
                                },
                            ),
                            StrokeKind::Inside,
                        );
                        widgets::paint_split_icon(
                            ui.painter(),
                            srect.center(),
                            if is_split {
                                p.accent
                            } else if sresp.hovered() {
                                p.text
                            } else {
                                p.text_dim
                            },
                            is_split,
                        );
                        if sresp.clicked() {
                            if is_split {
                                state.split_run_id = None;
                                state.split_focus_right = false;
                            } else if manager.runs.len() > 1 {
                                state.split_run_id = manager
                                    .runs
                                    .iter()
                                    .map(|r| r.run_id)
                                    .find(|&id| Some(id) != state.active_run_id);
                                state.split_focus_right = true;
                            }
                        }
                    }
                    // [+] run another instance of the active/selected service in a new tab
                    let (arect, aresp) = ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
                    let aresp = aresp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("New tab — run another instance of the selected service");
                    ui.painter().rect_filled(
                        arect,
                        Radius::MD,
                        if aresp.hovered() { p.hover } else { p.bg },
                    );
                    ui.painter().rect_stroke(
                        arect,
                        Radius::MD,
                        Stroke::new(1.0, p.border),
                        StrokeKind::Inside,
                    );
                    widgets::paint_icon(
                        ui.painter(),
                        arect.shrink(7.0),
                        Icon::Plus,
                        if aresp.hovered() { p.text } else { p.text_dim },
                    );
                    if aresp.clicked() {
                        let svc_id = state
                            .active_run_id
                            .and_then(|id| manager.run(id))
                            .map(|r| r.service_id.clone())
                            .or_else(|| state.selected_id.clone());
                        match svc_id {
                            Some(id) => actions.push(ServicesAction::StartRun(id)),
                            None => actions.push(ServicesAction::AddNew),
                        }
                    }
                    if ended_count > 0 {
                        let lbl = format!("Close Ended ({ended_count})");
                        if toggle_pill(ui, &lbl, false, None, p.deleted)
                            .on_hover_text("Close all stopped / exited (unpinned) tabs")
                            .clicked()
                        {
                            actions.push(ServicesAction::CloseAllEnded);
                        }
                    }
                });
            });
        });

    // Drag ghost following the pointer (like NightDB / Chrome).
    if let (Some(drag_id), Some(pos)) = (state.tab_drag, pointer_pos)
        && !drag_released
        && let Some(run) = manager.run(drag_id)
    {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        egui::Area::new(egui::Id::unique("run-tab-drag-ghost"))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .fixed_pos(pos + vec2(12.0, 10.0))
            .show(ui.ctx(), |ui| {
                Frame::NONE
                    .fill(p.panel_bg)
                    .stroke(Stroke::new(1.0, p.accent))
                    .corner_radius(Radius::MD)
                    .inner_margin(Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(run.tab_title())
                                .strong()
                                .size(TextSize::SM)
                                .color(p.text),
                        );
                    });
            });
        ui.ctx().request_repaint();
    }

    // Paint vertical drop indicator line while dragging a tab
    if let Some((_target_id, _after, line_x)) = tab_drop {
        let bar_top = ui.cursor().top() - tab_bar_h;
        ui.painter().line_segment(
            [pos2(line_x, bar_top + 4.0), pos2(line_x, bar_top + tab_bar_h)],
            Stroke::new(2.5, p.accent),
        );
    }
    // Dragging onto the right 40% of the content area offers "Split Right".
    let split_zone = state.last_content_rect.filter(|_| manager.runs.len() > 1).map(|r| {
        Rect::from_min_max(pos2(r.left() + r.width() * 0.6, r.top()), r.max)
    });
    let over_split_zone = state.tab_drag.is_some()
        && pointer_pos.is_some_and(|pos| split_zone.is_some_and(|z| z.contains(pos)));
    if over_split_zone && !drag_released && let Some(z) = split_zone {
        let r = z.shrink(4.0);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("run-tab-split-overlay"),
        ));
        painter.rect_filled(r, Radius::MD, p.accent.gamma_multiply(0.14));
        painter.rect_stroke(
            r,
            Radius::MD,
            Stroke::new(2.0, p.accent.gamma_multiply(0.8)),
            StrokeKind::Inside,
        );
        painter.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            "Split Right",
            semibold(TextSize::SM),
            p.accent,
        );
    }
    if drag_released {
        let drag_id = state.tab_drag.take();
        if over_split_zone && let Some(drag_id) = drag_id {
            if state.active_run_id == Some(drag_id) {
                state.split_run_id = manager
                    .runs
                    .iter()
                    .map(|r| r.run_id)
                    .find(|&id| id != drag_id);
            } else {
                state.split_run_id = Some(drag_id);
            }
            state.split_focus_right = true;
        } else if let (Some(drag_id), Some((target_id, after, _))) = (drag_id, tab_drop) {
            // Dropping into another group moves the service into that group (Chrome-style).
            let group_of = |run_id: u64| -> Option<&String> {
                group_order
                    .iter()
                    .find(|(_, idxs)| idxs.iter().any(|&i| manager.runs[i].run_id == run_id))
                    .map(|(g, _)| g)
            };
            if let (Some(src_g), Some(dst_g)) = (group_of(drag_id), group_of(target_id))
                && src_g != dst_g
                && let Some(run) = manager.run(drag_id)
            {
                actions.push(ServicesAction::MoveToGroup {
                    id: run.service_id.clone(),
                    group: dst_g.clone(),
                });
            }
            actions.push(ServicesAction::MoveRun {
                run_id: drag_id,
                target_run_id: target_id,
                after,
            });
        }
    }
}

fn render_service_preview(
    ui: &mut Ui,
    svc: &DevServiceConfig,
    state: &mut ServicesUiState,
    p: &Palette,
    actions: &mut Vec<ServicesAction>,
) {
    let runner = services::effective_runner(svc);
    let avail_h = ui.available_height();
    let term_open = state.terminal.open;
    let term_h = if term_open {
        terminal::effective_drawer_height(&state.terminal, avail_h)
    } else {
        0.0
    };
    let top_h = (avail_h - if term_open { term_h + 5.0 } else { 0.0 }).max(80.0);

    Frame::new().fill(p.bg).show(ui, |ui| {
        ui.set_min_size(vec2(ui.available_width(), top_h));
        ui.set_max_height(top_h);
        ui.vertical_centered(|ui| {
            ui.add_space((top_h * 0.22).clamp(20.0, 92.0));
            let (ir, _) = ui.allocate_exact_size(vec2(46.0, 46.0), Sense::hover());
            ui.painter()
                .rect_filled(ir, Radius::LG, color_rgb(svc.color).gamma_multiply(0.14));
            widgets::paint_icon(
                ui.painter(),
                ir.shrink(11.0),
                Icon::Terminal,
                color_rgb(svc.color),
            );
            ui.add_space(12.0);
            ui.label(
                RichText::new(&svc.name)
                    .font(semibold(TextSize::LG))
                    .color(p.text),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 260.0).max(0.0) * 0.5);
                runner_badge(ui, runner, p);
                ui.label(
                    RichText::new(&svc.command)
                        .font(FontId::monospace(11.5))
                        .color(p.text_dim),
                );
            });
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 320.0).max(0.0) * 0.5);
                if widgets::filled_button(
                    ui,
                    Some(Icon::Play),
                    "Start in New Tab",
                    p.success_fill,
                )
                .clicked()
                {
                    actions.push(ServicesAction::StartRun(svc.id.clone()));
                }
                if ui.button("Terminal").on_hover_text("Toggle integrated terminal (Ctrl+`)").clicked() {
                    let ctx = ui.ctx().clone();
                    state.terminal.toggle(&ctx, &svc.id, &svc.working_dir);
                }
                if ui.button("Edit…").clicked() {
                    actions.push(ServicesAction::Edit(svc.id.clone()));
                }
            });
        });
    });

    if state.terminal.open {
        terminal::render_splitter(ui, &mut state.terminal, (avail_h - 100.0).max(120.0), p);
        let mut t_actions = Vec::new();
        terminal::render_drawer(
            ui,
            &mut state.terminal,
            &svc.id,
            &svc.working_dir,
            term_h,
            p,
            &mut t_actions,
        );
        for ta in t_actions {
            match ta {
                TerminalAction::OpenExternal(dir) => actions.push(ServicesAction::OpenTerminal(dir)),
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_run_console_workbench(
    ui: &mut Ui,
    run: &nightrun_core::services::ServiceRun,
    svc_opt: Option<&DevServiceConfig>,
    snapshot: &PortSnapshot,
    state: &mut ServicesUiState,
    p: &Palette,
    actions: &mut Vec<ServicesAction>,
) {
    let rt = &run.runtime;
    let status = rt.state;
    let all_live_ports = svc_opt
        .map(|svc| find_all_live_ports(svc, rt, snapshot))
        .unwrap_or_default();
    let live_port = all_live_ports.first().copied();
    let runner = run.runner;
    let logs = rt.snapshot_logs();

    // Collect URLs announced in logs so port chips prefer the exact scheme (http vs https).
    let mut log_url_by_port: HashMap<u16, String> = HashMap::new();
    for line in &logs {
        for (s, e) in find_urls(&line.text) {
            let u = &line.text[s..e];
            if let Some(port) = port_from_url(u) {
                log_url_by_port
                    .entry(port)
                    .or_insert_with(|| u.to_string());
            }
        }
    }

    let err_count = rt.error_count();
    let stderr_count = rt.stderr_count();
    let warn_count = rt.warning_count();
    let pid = rt.pid;
    let exit_code = rt.exit_code;

    // Clear "Copied N chars" indicator after 2.2s
    if let Some((at, _)) = state.last_copied_info
        && at.elapsed() > std::time::Duration::from_millis(2200)
    {
        state.last_copied_info = None;
    }

    // ── Header Row 1: Status + Live Endpoints + PID + Command/Dir + Actions ──
    let row1_resp = Frame::new()
        .fill(p.bg)
        .inner_margin(Margin::symmetric(14, 9))
        .show(ui, |ui| {
            let row_w = ui.available_width();
            let row_right = ui.cursor().left() + row_w;
            let utility_icons = 3
                + usize::from(live_port.is_some())
                + usize::from(svc_opt.is_some())
                + if run.working_dir.trim().is_empty() { 0 } else { 2 };
            let right_reserve = (utility_icons as f32) * 27.0
                + 24.0
                + if status.is_active() { 104.0 } else { 82.0 };

            ui.allocate_ui_with_layout(
                vec2(row_w, 26.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                ui.spacing_mut().item_spacing.x = 6.0;

                status_pill(ui, status, p);

                if !all_live_ports.is_empty() || pid.is_some() {
                    ui.add_space(2.0);
                    header_divider(ui, 15.0, p);
                    ui.add_space(2.0);
                }

                ui.spacing_mut().item_spacing.x = 5.0;
                for port_entry in &all_live_ports {
                    let url = log_url_by_port
                        .get(&port_entry.local_port)
                        .cloned()
                        .unwrap_or_else(|| port_entry.browser_url());
                    let chip_resp = live_port_chip(ui, port_entry.local_port, p).on_hover_text(
                        format!("Open {url} in browser\nRight-click for more options"),
                    );
                    if chip_resp.clicked() {
                        actions.push(ServicesAction::OpenBrowser(url.clone()));
                    }
                    chip_resp.context_menu(|ui| {
                        if ui.button(format!("🌐  Open {url}")).clicked() {
                            actions.push(ServicesAction::OpenBrowser(url.clone()));
                            ui.close();
                        }
                        if ui.button("Copy URL").clicked() {
                            actions.push(ServicesAction::CopyText {
                                label: "URL",
                                text: url.clone(),
                            });
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Show in Ports Table").clicked() {
                            actions.push(ServicesAction::JumpToPort(port_entry.key()));
                            ui.close();
                        }
                    });
                }

                if pid.is_some() && !all_live_ports.is_empty() {
                    ui.add_space(3.0);
                }
                if let Some(p_id) = pid {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    ui.label(
                        RichText::new("PID")
                            .font(semibold(9.5))
                            .color(p.text_dim.gamma_multiply(0.85)),
                    );
                    ui.label(
                        RichText::new(p_id.to_string())
                            .font(FontId::monospace(11.0))
                            .color(p.text),
                    );
                }

                // Inline runner + command + working dir (bounded to available space before actions)
                let avail_for_cmd = (row_right - right_reserve - ui.cursor().left() - 10.0).max(0.0);
                if avail_for_cmd > 64.0 {
                    ui.add_space(4.0);
                    header_divider(ui, 15.0, p);
                    ui.add_space(4.0);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    runner_badge(ui, runner, p);

                    let cmd_budget = (row_right - right_reserve - ui.cursor().left() - 10.0).max(24.0);
                    let dir_trimmed = run.working_dir.trim();
                    let cmd_tooltip = if dir_trimmed.is_empty() {
                        format!("{}\n\nClick to copy command", run.command)
                    } else {
                        format!(
                            "{}\nin {}\n\nClick to copy command",
                            run.command, dir_trimmed
                        )
                    };
                    let cmd_galley = layout_single_line_truncated(
                        ui.painter(),
                        &run.command,
                        FontId::monospace(11.0),
                        p.text,
                        cmd_budget,
                    );
                    let cmd_w = cmd_galley.size().x;
                    let (cmd_rect, cmd_resp) =
                        ui.allocate_exact_size(vec2(cmd_w, 20.0), Sense::click());
                    ui.painter().galley(
                        pos2(cmd_rect.left(), cmd_rect.center().y - cmd_galley.size().y * 0.5 - 1.0),
                        cmd_galley,
                        p.text,
                    );
                    if cmd_resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if cmd_resp.on_hover_text(cmd_tooltip).clicked() {
                        actions.push(ServicesAction::CopyText {
                            label: "command",
                            text: run.command.clone(),
                        });
                    }

                    if !dir_trimmed.is_empty() {
                        let dir_budget = (row_right - right_reserve - ui.cursor().left() - 10.0).max(0.0);
                        if dir_budget > 55.0 {
                            let dir_str = format!("in {}", compact_dir(dir_trimmed));
                            let dir_galley = layout_single_line_truncated(
                                ui.painter(),
                                &dir_str,
                                FontId::proportional(10.5),
                                p.text_dim,
                                dir_budget,
                            );
                            let dir_w = dir_galley.size().x;
                            let (dir_rect, dir_resp) =
                                ui.allocate_exact_size(vec2(dir_w, 20.0), Sense::hover());
                            ui.painter().galley(
                                pos2(
                                    dir_rect.left(),
                                    dir_rect.center().y - dir_galley.size().y * 0.5 - 0.5,
                                ),
                                dir_galley,
                                p.text_dim,
                            );
                            dir_resp.on_hover_text(dir_trimmed);
                        }
                    }
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;

                    // Grouped secondary utility toolbar
                    Frame::new()
                        .fill(p.panel_bg)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(Radius::MD)
                        .inner_margin(Margin::symmetric(2, 1))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 1.0;
                                if header_icon_btn(ui, Icon::Plus, "Run another instance in new tab", p)
                                    .clicked()
                                {
                                    actions.push(ServicesAction::StartRun(run.service_id.clone()));
                                }
                                if let Some(pe) = live_port
                                    && header_icon_btn(ui, Icon::Globe, "Open in browser", p)
                                        .clicked()
                                {
                                    actions.push(ServicesAction::OpenBrowser(pe.browser_url()));
                                }
                                // Integrated terminal toggle (active highlighted when drawer is open)
                                if header_toggle_icon_btn(
                                    ui,
                                    Icon::Terminal,
                                    state.terminal.open,
                                    "Toggle integrated terminal (Ctrl+`)",
                                    p,
                                )
                                .clicked()
                                {
                                    let ctx = ui.ctx().clone();
                                    state.terminal.toggle(&ctx, &run.service_id, &run.working_dir);
                                }
                                if !run.working_dir.trim().is_empty() {
                                    if header_icon_btn(ui, Icon::Folder, "Open folder in Explorer", p)
                                        .clicked()
                                    {
                                        actions.push(ServicesAction::OpenFolder(run.working_dir.clone()));
                                    }
                                    if header_icon_btn(
                                        ui,
                                        Icon::Link,
                                        "Open external terminal (Windows Terminal)",
                                        p,
                                    )
                                    .clicked()
                                    {
                                        actions.push(ServicesAction::OpenTerminal(run.working_dir.clone()));
                                    }
                                }
                                if header_icon_btn(ui, Icon::Edit, "Edit service", p).clicked() {
                                    actions.push(ServicesAction::Edit(run.service_id.clone()));
                                }
                            });
                        });

                    header_divider(ui, 16.0, p);

                    // Primary lifecycle actions
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        if status.is_active() {
                            if header_bordered_icon_btn(ui, Icon::Restart, "Restart this tab", p)
                                .clicked()
                            {
                                actions.push(ServicesAction::RestartRun(run.run_id));
                            }
                            if header_stop_button(ui, p).clicked() {
                                actions.push(ServicesAction::StopRun(run.run_id));
                            }
                        } else if header_play_button(ui, p).clicked() {
                            actions.push(ServicesAction::RestartRun(run.run_id));
                        }
                    });
                });
            },
            );
        });
    bottom_border(ui.painter(), row1_resp.response.rect, p.border);

    // ── Header Row 2: Stream filters + LogCat controls ───────────────────────
    let render_font_controls = |ui: &mut Ui,
                                state: &mut ServicesUiState,
                                actions: &mut Vec<ServicesAction>| {
        let cur_font = state
            .view
            .log_font_size
            .clamp(MIN_LOG_FONT_SIZE, MAX_LOG_FONT_SIZE);
        let dec_btn = egui::Button::new(
            RichText::new("A-")
                .font(semibold(10.5))
                .color(if cur_font > MIN_LOG_FONT_SIZE {
                    p.text
                } else {
                    p.text_dim
                }),
        )
        .min_size(vec2(26.0, 20.0))
        .corner_radius(Radius::SM);
        if ui
            .add_enabled(cur_font > MIN_LOG_FONT_SIZE, dec_btn)
            .on_hover_text("Decrease log font size")
            .clicked()
        {
            state.view.log_font_size =
                (cur_font - 1.0).clamp(MIN_LOG_FONT_SIZE, MAX_LOG_FONT_SIZE);
            actions.push(ServicesAction::ViewConfigChanged);
        }
        let is_default_font = (cur_font - DEFAULT_LOG_FONT_SIZE).abs() < 0.05;
        let size_lbl = if (cur_font - cur_font.round()).abs() < 0.05 {
            format!("{:.0}", cur_font)
        } else {
            format!("{:.1}", cur_font)
        };
        let size_resp = ui
            .add(
                egui::Label::new(
                    RichText::new(size_lbl)
                        .font(FontId::monospace(10.5))
                        .color(if is_default_font {
                            p.text_dim
                        } else {
                            p.accent
                        }),
                )
                .sense(Sense::click()),
            )
            .on_hover_text("Log font size (click to reset to 11.5)");
        if size_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if size_resp.clicked() && !is_default_font {
            state.view.log_font_size = DEFAULT_LOG_FONT_SIZE;
            actions.push(ServicesAction::ViewConfigChanged);
        }
        let inc_btn = egui::Button::new(
            RichText::new("A+")
                .font(semibold(10.5))
                .color(if cur_font < MAX_LOG_FONT_SIZE {
                    p.text
                } else {
                    p.text_dim
                }),
        )
        .min_size(vec2(26.0, 20.0))
        .corner_radius(Radius::SM);
        if ui
            .add_enabled(cur_font < MAX_LOG_FONT_SIZE, inc_btn)
            .on_hover_text("Increase log font size")
            .clicked()
        {
            state.view.log_font_size =
                (cur_font + 1.0).clamp(MIN_LOG_FONT_SIZE, MAX_LOG_FONT_SIZE);
            actions.push(ServicesAction::ViewConfigChanged);
        }
    };
    let render_log_icon_actions = |ui: &mut Ui, actions: &mut Vec<ServicesAction>| {
        if widgets::icon_button(ui, Icon::Copy, "Copy all logs").clicked() {
            let all: String = logs
                .iter()
                .map(|l| format!("[{}] {}", l.timestamp.format("%H:%M:%S"), l.text))
                .collect::<Vec<_>>()
                .join("\n");
            actions.push(ServicesAction::CopyText {
                label: "logs",
                text: all,
            });
        }
        if widgets::icon_button_tinted(
            ui,
            Icon::Trash,
            "Clear logs",
            Some(p.deleted),
            false,
        )
        .clicked()
        {
            actions.push(ServicesAction::ClearRunLogs(run.run_id));
        }
    };

    let row2_resp = Frame::new()
        .fill(p.panel_bg)
        .inner_margin(Margin::symmetric(14, 7))
        .show(ui, |ui| {
            let avail_w = ui.available_width();
            ui.set_width(avail_w);
            ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));

            const SINGLE_ROW_MIN_W: f32 = 860.0;
            if avail_w >= SINGLE_ROW_MIN_W {
                ui.horizontal(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    if let Some(next_sf) = log_stream_segmented_filter(
                        ui,
                        state.stream_filter,
                        stderr_count,
                        err_count,
                        p,
                    ) {
                        state.stream_filter = next_sf;
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if widgets::icon_button_tinted(
                            ui,
                            Icon::Trash,
                            "Clear logs",
                            Some(p.deleted),
                            false,
                        )
                        .clicked()
                        {
                            actions.push(ServicesAction::ClearRunLogs(run.run_id));
                        }
                        if widgets::icon_button(ui, Icon::Copy, "Copy all logs").clicked() {
                            let all: String = logs
                                .iter()
                                .map(|l| {
                                    format!("[{}] {}", l.timestamp.format("%H:%M:%S"), l.text)
                                })
                                .collect::<Vec<_>>()
                                .join("\n");
                            actions.push(ServicesAction::CopyText {
                                label: "logs",
                                text: all,
                            });
                        }
                        header_divider(ui, 16.0, p);
                        // Log font size controls (independent of UI zoom): A-  11.5  A+
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            render_font_controls(ui, state, actions);
                        });
                        header_divider(ui, 16.0, p);
                        ui.checkbox(&mut state.auto_scroll, "Auto-scroll");
                        ui.checkbox(&mut state.copy_on_select, "Copy on select").on_hover_text(
                            "LogCat mode: automatically copy selected text to clipboard on mouse release",
                        );
                        widgets::clearable_text_edit(
                            ui,
                            &mut state.log_filter,
                            Some(145.0),
                            |te| te.hint_text("Filter logs…"),
                        );
                    });
                });
            } else {
                // Narrow layout: stack stream filter and LogCat controls cleanly without overlap.
                let icons_on_top_row = avail_w >= 400.0;
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.horizontal(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        if let Some(next_sf) = log_stream_segmented_filter(
                            ui,
                            state.stream_filter,
                            stderr_count,
                            err_count,
                            p,
                        ) {
                            state.stream_filter = next_sf;
                        }
                        if icons_on_top_row {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                if widgets::icon_button_tinted(
                                    ui,
                                    Icon::Trash,
                                    "Clear logs",
                                    Some(p.deleted),
                                    false,
                                )
                                .clicked()
                                {
                                    actions.push(ServicesAction::ClearRunLogs(run.run_id));
                                }
                                if widgets::icon_button(ui, Icon::Copy, "Copy all logs").clicked() {
                                    let all: String = logs
                                        .iter()
                                        .map(|l| {
                                            format!(
                                                "[{}] {}",
                                                l.timestamp.format("%H:%M:%S"),
                                                l.text
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    actions.push(ServicesAction::CopyText {
                                        label: "logs",
                                        text: all,
                                    });
                                }
                            });
                        }
                    });

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(8.0, 5.0);
                        let filter_w = 145.0_f32.min((avail_w - 8.0).max(90.0));
                        widgets::clearable_text_edit(
                            ui,
                            &mut state.log_filter,
                            Some(filter_w),
                            |te| te.hint_text("Filter logs…"),
                        );
                        ui.checkbox(&mut state.copy_on_select, "Copy on select").on_hover_text(
                            "LogCat mode: automatically copy selected text to clipboard on mouse release",
                        );
                        ui.checkbox(&mut state.auto_scroll, "Auto-scroll");
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            render_font_controls(ui, state, actions);
                        });
                        if !icons_on_top_row {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                render_log_icon_actions(ui, actions);
                            });
                        }
                    });
                });
            }
        });
    bottom_border(ui.painter(), row2_resp.response.rect, p.border);

    let q = state.log_filter.trim().to_ascii_lowercase();
    let filtered_logs: Vec<_> = logs
        .iter()
        .filter(|l| {
            let stream_ok = match state.stream_filter {
                LogStreamFilter::All => true,
                LogStreamFilter::Stdout => l.stream == LogStream::Stdout,
                LogStreamFilter::Stderr => l.stream == LogStream::Stderr,
                LogStreamFilter::System => l.stream == LogStream::System,
                LogStreamFilter::Errors => services::is_error_line(l.stream, &l.text),
            };
            stream_ok && (q.is_empty() || l.text.to_ascii_lowercase().contains(&q))
        })
        .collect();

    let status_bar_h = 28.0;
    let avail_after_header = (ui.available_height() - status_bar_h).max(120.0);
    let term_open = state.terminal.open;
    let term_h = if term_open {
        terminal::effective_drawer_height(&state.terminal, avail_after_header)
    } else {
        0.0
    };
    let body_h = (avail_after_header - if term_open { term_h + 5.0 } else { 0.0 }).max(60.0);

    // ── LogCat-style True Multi-Line Selectable Console ──────────────────────
    Frame::new()
        .fill(p.bg)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_size(vec2(ui.available_width(), body_h));
            ui.set_max_height(body_h);
            if filtered_logs.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(64.0);
                    let (ir, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                    ui.painter().rect_filled(ir, Radius::MD, p.panel_bg);
                    ui.painter().rect_stroke(
                        ir,
                        Radius::MD,
                        Stroke::new(1.0, p.border),
                        StrokeKind::Inside,
                    );
                    widgets::paint_icon(ui.painter(), ir.shrink(10.0), Icon::Terminal, p.text_dim);
                    ui.add_space(10.0);
                    let msg = if logs.is_empty() {
                        "Waiting for output…"
                    } else {
                        "No log lines match the current filter."
                    };
                    ui.label(RichText::new(msg).size(TextSize::SM).color(p.text_dim));
                });
            } else {
                // Build combined text + per-line kind + URL/path char spans for colored clickable layouter
                let mut combined = String::with_capacity(filtered_logs.len() * 64);
                let mut line_kinds: Vec<u8> = Vec::with_capacity(filtered_logs.len());
                let mut link_spans: Vec<(usize, usize, LogLinkTarget)> = Vec::new();
                let mut line_link_ranges: Vec<Vec<(usize, usize)>> =
                    Vec::with_capacity(filtered_logs.len());
                let mut char_cursor: usize = 0;
                let wd = run.working_dir.as_str();
                for (i, line) in filtered_logs.iter().enumerate() {
                    if i > 0 {
                        combined.push('\n');
                        char_cursor += 1;
                    }
                    let prefix = format!("{}  ", line.timestamp.format("%H:%M:%S"));
                    let prefix_chars = prefix.chars().count();
                    combined.push_str(&prefix);
                    combined.push_str(&line.text);
                    let line_links = find_log_links_with(&line.text, wd, |cand| {
                        cached_path_exists(cand, &mut state.path_exists_cache)
                    });
                    let mut ranges = Vec::with_capacity(line_links.len());
                    for (s_b, e_b, target) in line_links {
                        let start_c =
                            char_cursor + prefix_chars + line.text[..s_b].chars().count();
                        let len_c = line.text[s_b..e_b].chars().count();
                        link_spans.push((start_c, start_c + len_c, target));
                        ranges.push((s_b, e_b));
                    }
                    line_link_ranges.push(ranges);
                    char_cursor += prefix_chars + line.text.chars().count();
                    let kind = if services::is_error_line(line.stream, &line.text) {
                        1 // error
                    } else if services::is_warning_line(&line.text) {
                        2 // warning
                    } else if line.stream == LogStream::System {
                        3 // system
                    } else {
                        0 // stdout
                    };
                    line_kinds.push(kind);
                }

                let text_col = p.text;
                let dim_col = p.text_dim.gamma_multiply(0.75);
                let err_col = p.deleted;
                let warn_col = p.modified;
                let sys_col = p.accent;
                let link_col = p.accent;
                let log_font_size = state
                    .view
                    .log_font_size
                    .clamp(MIN_LOG_FONT_SIZE, MAX_LOG_FONT_SIZE);
                let mono = FontId::monospace(log_font_size);
                let mut layouter = move |ui: &Ui, buf: &dyn egui::TextBuffer, _wrap_width: f32| {
                    let mut job = egui::text::LayoutJob::default();
                    let s = buf.as_str();
                    for (idx, line_str) in s.split('\n').enumerate() {
                        let kind = line_kinds.get(idx).copied().unwrap_or(0);
                        let fg = match kind {
                            1 => err_col,
                            2 => warn_col,
                            3 => sys_col,
                            _ => text_col,
                        };
                        let body = if line_str.len() >= 10 && line_str.as_bytes()[2] == b':' {
                            job.append(
                                &line_str[..10],
                                0.0,
                                egui::TextFormat {
                                    font_id: mono.clone(),
                                    color: dim_col,
                                    ..Default::default()
                                },
                            );
                            &line_str[10..]
                        } else {
                            line_str
                        };

                        let ranges = line_link_ranges.get(idx).map(Vec::as_slice).unwrap_or(&[]);
                        if ranges.is_empty() {
                            job.append(
                                body,
                                0.0,
                                egui::TextFormat {
                                    font_id: mono.clone(),
                                    color: fg,
                                    ..Default::default()
                                },
                            );
                        } else {
                            let mut pos = 0;
                            for &(us, ue) in ranges {
                                if ue > body.len() || us < pos || us >= ue {
                                    continue;
                                }
                                if us > pos {
                                    job.append(
                                        &body[pos..us],
                                        0.0,
                                        egui::TextFormat {
                                            font_id: mono.clone(),
                                            color: fg,
                                            ..Default::default()
                                        },
                                    );
                                }
                                job.append(
                                    &body[us..ue],
                                    0.0,
                                    egui::TextFormat {
                                        font_id: mono.clone(),
                                        color: link_col,
                                        underline: Stroke::new(1.0, link_col),
                                        ..Default::default()
                                    },
                                );
                                pos = ue;
                            }
                            if pos < body.len() {
                                job.append(
                                    &body[pos..],
                                    0.0,
                                    egui::TextFormat {
                                        font_id: mono.clone(),
                                        color: fg,
                                        ..Default::default()
                                    },
                                );
                            }
                        }

                        if idx + 1 < line_kinds.len() {
                            job.append(
                                "\n",
                                0.0,
                                egui::TextFormat {
                                    font_id: mono.clone(),
                                    color: fg,
                                    ..Default::default()
                                },
                            );
                        }
                    }
                    ui.fonts_mut(|f| f.layout_job(job))
                };

                let mut read_only_text = combined.as_str();
                let log_edit_id = log_edit_id(run.run_id);
                let dragging_log_selection = ui.is_being_dragged(log_edit_id)
                    && ui.input(|i| i.pointer.primary_down());
                egui::ScrollArea::both()
                    .id_salt(("svc-run-logs", run.run_id))
                    .stick_to_bottom(state.auto_scroll && !dragging_log_selection)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let output = egui::TextEdit::multiline(&mut read_only_text)
                            .id(log_edit_id)
                            .font(FontId::monospace(log_font_size))
                            .frame(Frame::NONE)
                            .desired_width(f32::INFINITY)
                            .layouter(&mut layouter)
                            .show(ui);

                        // Auto-scroll the log viewport when drag-selecting past its edges
                        let is_dragging = ui.is_being_dragged(output.response.id)
                            && ui.input(|i| i.pointer.primary_down());
                        if is_dragging
                            && let Some(pointer_pos) = ui.input(|i| i.pointer.latest_pos())
                        {
                            let viewport = ui.clip_rect();
                            let edge_margin = 4.0_f32;
                            let speed_for = |dist: f32| (100.0 + dist * 10.0).min(1800.0);
                            let dt = ui.input(|i| i.unstable_dt).clamp(0.0, 0.1);
                            let mut scroll_delta = egui::Vec2::ZERO;

                            if pointer_pos.y > viewport.bottom() - edge_margin {
                                let dist = pointer_pos.y - (viewport.bottom() - edge_margin);
                                scroll_delta.y -= speed_for(dist) * dt;
                            } else if pointer_pos.y < viewport.top() + edge_margin {
                                let dist = (viewport.top() + edge_margin) - pointer_pos.y;
                                scroll_delta.y += speed_for(dist) * dt;
                            }

                            if pointer_pos.x > viewport.right() - edge_margin {
                                let dist = pointer_pos.x - (viewport.right() - edge_margin);
                                scroll_delta.x -= speed_for(dist) * dt;
                            } else if pointer_pos.x < viewport.left() + edge_margin {
                                let dist = (viewport.left() + edge_margin) - pointer_pos.x;
                                scroll_delta.x += speed_for(dist) * dt;
                            }

                            if scroll_delta != egui::Vec2::ZERO {
                                ui.scroll_with_delta_animation(
                                    scroll_delta,
                                    egui::style::ScrollAnimation::none(),
                                );
                                ui.ctx().request_repaint();
                            }
                        }

                        // Hover pointer cursor + tooltip when hovering any URL or file path in the log
                        let hovered_link = ui
                            .input(|i| i.pointer.hover_pos())
                            .filter(|pos| output.response.rect.contains(*pos))
                            .and_then(|pos| {
                                let local = pos - output.galley_pos;
                                let c = output.galley.cursor_from_pos(local);
                                let ci: usize = c.index.into();
                                link_spans
                                    .iter()
                                    .find(|(sc, ec, _)| ci >= *sc && ci < *ec)
                                    .map(|(_, _, t)| t.clone())
                            });
                        if let Some(ref target) = hovered_link {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            let tip = match target {
                                LogLinkTarget::Url(u) => format!("Click to open {u}"),
                                LogLinkTarget::Path(path) => {
                                    format!("Click to reveal in File Explorer:\n{path}")
                                }
                            };
                            egui::Tooltip::always_open(
                                ui.ctx().clone(),
                                output.response.layer_id,
                                ui.scope_id().with("svc-url-tip"),
                                egui::PopupAnchor::Pointer,
                            )
                            .show(|ui| {
                                ui.label(tip);
                            });
                        }

                        // Clicking a URL opens it in the browser; clicking a path reveals it in File Explorer.
                        let has_selection = output.cursor_range.is_some_and(|r| !r.is_empty());
                        if !has_selection
                            && output.response.clicked()
                            && let Some(target) = hovered_link.or_else(|| {
                                output.cursor_range.and_then(|r| {
                                    let ci: usize = r.primary.index.into();
                                    link_spans
                                        .iter()
                                        .find(|(sc, ec, _)| ci >= *sc && ci < *ec)
                                        .map(|(_, _, t)| t.clone())
                                })
                            })
                        {
                            match target {
                                LogLinkTarget::Url(u) => {
                                    actions.push(ServicesAction::OpenBrowser(u));
                                }
                                LogLinkTarget::Path(path) => {
                                    actions.push(ServicesAction::OpenFolder(path));
                                }
                            }
                        }

                        // LogCat Copy-on-select: copy selected slice to clipboard on mouse release!
                        if state.copy_on_select
                            && ui.input(|i| i.pointer.any_released())
                            && let Some(range) = output.cursor_range
                            && !range.is_empty()
                        {
                            let [min_c, max_c] = range.sorted_cursors();
                            let start_idx: usize = min_c.index.into();
                            let end_idx: usize = max_c.index.into();
                            let start_b = combined
                                .char_indices()
                                .nth(start_idx)
                                .map(|(b, _)| b)
                                .unwrap_or(combined.len());
                            let end_b = combined
                                .char_indices()
                                .nth(end_idx)
                                .map(|(b, _)| b)
                                .unwrap_or(combined.len());
                            if start_b < end_b {
                                let slice = &combined[start_b..end_b];
                                if slice != state.last_copied_text {
                                    state.last_copied_text = slice.to_string();
                                    state.last_copied_info =
                                        Some((std::time::Instant::now(), slice.chars().count()));
                                    ui.ctx().copy_text(slice.to_string());
                                }
                            }
                        }
                    });
            }
        });

    // ── Embedded Interactive Terminal Drawer ─────────────────────────────────
    if state.terminal.open {
        terminal::render_splitter(
            ui,
            &mut state.terminal,
            (avail_after_header - 80.0).max(120.0),
            p,
        );
        let mut t_actions = Vec::new();
        terminal::render_drawer(
            ui,
            &mut state.terminal,
            &run.service_id,
            &run.working_dir,
            term_h,
            p,
            &mut t_actions,
        );
        for ta in t_actions {
            match ta {
                TerminalAction::OpenExternal(dir) => actions.push(ServicesAction::OpenTerminal(dir)),
            }
        }
    }

    // ── Bottom Console Status Bar ─────────────────────────────────────────────
    Frame::new()
        .fill(p.panel_bg)
        .stroke(Stroke::new(1.0, p.border))
        .inner_margin(Margin::symmetric(14, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.label(
                    RichText::new(format!("{} / {} lines", filtered_logs.len(), logs.len()))
                        .font(FontId::monospace(10.5))
                        .color(p.text_dim),
                );
                if err_count > 0 {
                    ui.label(
                        RichText::new(format!("{err_count} errors"))
                            .font(semibold(10.5))
                            .color(p.deleted),
                    );
                }
                if warn_count > 0 {
                    ui.label(
                        RichText::new(format!("{warn_count} warnings"))
                            .font(semibold(10.5))
                            .color(p.modified),
                    );
                }
                if let Some(code) = exit_code {
                    ui.label(
                        RichText::new(format!("Exit code: {code}"))
                            .font(FontId::monospace(10.5))
                            .color(if code == 0 { p.added } else { p.deleted }),
                    );
                }
                if let Some((_, chars)) = state.last_copied_info {
                    ui.label(
                        RichText::new(format!("✓ Copied {chars} chars"))
                            .font(semibold(10.5))
                            .color(p.added),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let grp = svc_opt
                        .map(|s| normalized_group(&s.group))
                        .unwrap_or_else(|| "—".to_string());
                    ui.label(
                        RichText::new(format!(
                            "Tab #{} • Group: {grp}",
                            run.run_number
                        ))
                        .size(10.5)
                        .color(p.text_dim),
                    );
                });
            });
        });
}

#[allow(dead_code)]
fn _unused_meta_hint(_m: &ServiceGroupMeta) {}

fn org_section_card(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    add_contents: impl FnOnce(&mut Ui),
) {
    ui.label(
        RichText::new(title)
            .font(semibold(TextSize::XS))
            .color(p.text_dim),
    );
    ui.add_space(4.0);
    Frame::new()
        .fill(p.panel_bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(Radius::MD)
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}

fn org_segmented_btn(ui: &mut Ui, p: &Palette, label: &str, active: bool) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label)
            .font(FontId::proportional(TextSize::SM))
            .color(if active { p.accent_text } else { p.text }),
    )
    .fill(if active { p.accent_fill } else { p.control })
    .stroke(Stroke::new(1.0, if active { p.accent } else { p.border }));
    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn render_ports_modal(
    ctx: &egui::Context,
    state: &mut ServicesUiState,
    services_list: &[DevServiceConfig],
    manager: &ServiceManager,
    snapshot: &PortSnapshot,
    actions: &mut Vec<ServicesAction>,
) {
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        state.ports_dialog_service_id = None;
        return;
    }

    let Some(svc_id) = state.ports_dialog_service_id.clone() else {
        return;
    };
    let Some(svc) = services_list.iter().find(|s| s.id == svc_id) else {
        state.ports_dialog_service_id = None;
        return;
    };

    let ports = collect_service_ports(svc, manager, snapshot);
    let p = Palette::for_ctx(ctx);
    let rect = ctx.content_rect();
    egui::Area::new(egui::Id::unique("services-ports-backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let r = ui.allocate_response(rect.size(), Sense::click());
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_black_alpha(120));
            if r.clicked() {
                state.ports_dialog_service_id = None;
            }
        });

    let mut open = true;
    let mut close_after = false;

    egui::Window::new(format!("Ports — {}", svc.name))
        .id(egui::Id::unique("services-ports-window"))
        .order(egui::Order::Foreground)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .default_width(420.0)
        .show(ctx, |ui| {
            ui.set_min_width(390.0);
            if ports.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new("No active ports detected for this service.")
                        .size(TextSize::SM)
                        .color(p.text_dim),
                );
                ui.add_space(8.0);
            } else {
                ui.label(
                    RichText::new("Click a port to open it in your browser:")
                        .size(TextSize::XS)
                        .color(p.text_dim),
                );
                ui.add_space(6.0);

                egui::ScrollArea::vertical()
                    .id_salt("services-ports-list")
                    .max_height(320.0)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 5.0;
                        for info in &ports {
                            let row_h = 44.0;
                            let (row_rect, row_resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), row_h),
                                Sense::click(),
                            );
                            let hovered = row_resp.hovered();
                            let bg = if hovered {
                                p.added.gamma_multiply(0.14)
                            } else {
                                p.panel_bg
                            };
                            let border = if hovered {
                                p.added.gamma_multiply(0.55)
                            } else {
                                p.border
                            };
                            ui.painter().rect_filled(row_rect, Radius::SM, bg);
                            ui.painter().rect_stroke(
                                row_rect,
                                Radius::SM,
                                Stroke::new(1.0, border),
                                StrokeKind::Inside,
                            );

                            let cy = row_rect.center().y;
                            let mut lx = row_rect.left() + 12.0;

                            // Status dot
                            let dot_col = if info.live_in_snapshot {
                                p.added
                            } else {
                                p.modified
                            };
                            ui.painter()
                                .circle_filled(pos2(lx, cy), 4.5, dot_col.gamma_multiply(0.24));
                            ui.painter().circle_filled(pos2(lx, cy), 3.0, dot_col);
                            lx += 12.0;

                            // Port number
                            let port_g = ui.painter().layout_no_wrap(
                                format!(":{}", info.port),
                                FontId::monospace(13.0),
                                p.text,
                            );
                            let port_w = port_g.size().x;
                            ui.painter().galley(
                                pos2(lx, row_rect.top() + 7.0),
                                port_g,
                                p.text,
                            );

                            // URL next to port
                            let url_x = lx + port_w + 10.0;
                            let url_max_w = (row_rect.right() - url_x - 36.0).max(60.0);
                            let url_g = layout_single_line_truncated(
                                ui.painter(),
                                &info.url,
                                FontId::monospace(10.5),
                                p.accent,
                                url_max_w,
                            );
                            ui.painter().galley(
                                pos2(url_x, row_rect.top() + 8.5),
                                url_g,
                                p.accent,
                            );

                            // Second line: instance title + PID
                            let mut meta = info.run_title.clone();
                            if let Some(pid) = info.pid {
                                meta.push_str(&format!("  ·  PID {pid}"));
                            }
                            if !info.live_in_snapshot {
                                meta.push_str("  ·  from logs");
                            }
                            let meta_g = layout_single_line_truncated(
                                ui.painter(),
                                &meta,
                                FontId::proportional(10.0),
                                p.text_dim,
                                (row_rect.right() - lx - 36.0).max(60.0),
                            );
                            ui.painter().galley(
                                pos2(lx, row_rect.bottom() - meta_g.size().y - 6.0),
                                meta_g,
                                p.text_dim,
                            );

                            // Right: Globe icon
                            let icon_r = Rect::from_center_size(
                                pos2(row_rect.right() - 18.0, cy),
                                vec2(16.0, 16.0),
                            );
                            widgets::paint_icon(
                                ui.painter(),
                                icon_r,
                                Icon::Globe,
                                if hovered { p.added } else { p.text_dim },
                            );

                            if hovered {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            if row_resp
                                .on_hover_text(format!("Open {} in browser", info.url))
                                .clicked()
                            {
                                actions.push(ServicesAction::OpenBrowser(info.url.clone()));
                                close_after = true;
                            }
                        }
                    });
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        close_after = true;
                    }
                });
            });
        });

    if !open || close_after {
        state.ports_dialog_service_id = None;
    }
}

fn render_organizer_modal(
    ctx: &egui::Context,
    state: &mut ServicesUiState,
    services_list: &[DevServiceConfig],
    actions: &mut Vec<ServicesAction>,
) {
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        state.organizer_open = false;
        return;
    }

    let p = Palette::for_ctx(ctx);
    let rect = ctx.content_rect();
    egui::Area::new(egui::Id::unique("services-organizer-backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let r = ui.allocate_response(rect.size(), Sense::click());
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_black_alpha(120));
            if r.clicked() {
                state.organizer_open = false;
            }
        });

    let mut open = state.organizer_open;
    let mut changed = false;
    let view = &mut state.view;

    egui::Window::new("Organize Services")
        .id(egui::Id::unique("services-organizer-window"))
        .order(egui::Order::Foreground)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .fixed_size(vec2(560.0, 560.0))
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("services-org-scroll")
                .max_height(485.0)
                .show(ui, |ui| {
                    let mut levels = view.effective_levels();

                    // ── QUICK PRESETS ──────────────────────────────────────────
                    org_section_card(ui, &p, "QUICK PRESETS", |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let presets: [(&str, &[ServiceGroupBy]); 7] = [
                                ("Group", &[ServiceGroupBy::Group]),
                                (
                                    "Group → Directory",
                                    &[ServiceGroupBy::Group, ServiceGroupBy::Directory],
                                ),
                                (
                                    "Group → Dir → Type",
                                    &[
                                        ServiceGroupBy::Group,
                                        ServiceGroupBy::Directory,
                                        ServiceGroupBy::Runner,
                                    ],
                                ),
                                ("Directory", &[ServiceGroupBy::Directory]),
                                (
                                    "Directory → Type",
                                    &[ServiceGroupBy::Directory, ServiceGroupBy::Runner],
                                ),
                                (
                                    "Group → Type",
                                    &[ServiceGroupBy::Group, ServiceGroupBy::Runner],
                                ),
                                ("Flat", &[]),
                            ];
                            for (label, preset) in presets {
                                let active = levels.as_slice() == preset;
                                if org_segmented_btn(ui, &p, label, active).clicked() {
                                    levels = preset.to_vec();
                                    view.set_levels(levels.clone());
                                    view.collapsed_groups.clear();
                                    changed = true;
                                }
                            }
                        });
                    });

                    ui.add_space(10.0);

                    // ── GROUPING HIERARCHY ─────────────────────────────────────
                    org_section_card(ui, &p, "GROUPING HIERARCHY (TOP TO BOTTOM)", |ui| {
                        if levels.is_empty() {
                            ui.label(
                                RichText::new(
                                    "No grouping levels — services are shown as a flat list.",
                                )
                                .size(TextSize::XS)
                                .color(p.text_dim),
                            );
                        } else {
                            let mut remove_idx = None;
                            let mut swap_pair = None;
                            let len = levels.len();
                            for idx in 0..len {
                                let current = levels[idx];
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("Level {}", idx + 1))
                                            .font(semibold(TextSize::XS))
                                            .color(p.text_dim),
                                    );
                                    let mut picked = current;
                                    egui::ComboBox::from_id_salt(("svc-org-level", idx))
                                        .width(260.0)
                                        .selected_text(current.label())
                                        .show_ui(ui, |ui| {
                                            for dim in ServiceGroupBy::DIMENSIONS {
                                                let used_elsewhere = levels
                                                    .iter()
                                                    .enumerate()
                                                    .any(|(j, &d)| j != idx && d == dim);
                                                if !used_elsewhere {
                                                    ui.selectable_value(
                                                        &mut picked,
                                                        dim,
                                                        dim.label(),
                                                    );
                                                }
                                            }
                                        });
                                    if picked != current {
                                        levels[idx] = picked;
                                        view.set_levels(levels.clone());
                                        view.collapsed_groups.clear();
                                        changed = true;
                                    }

                                    ui.with_layout(
                                        Layout::right_to_left(Align::Center),
                                        |ui| {
                                            if widgets::icon_button(
                                                ui,
                                                Icon::Close,
                                                "Remove level",
                                            )
                                            .clicked()
                                            {
                                                remove_idx = Some(idx);
                                            }
                                            if ui
                                                .add_enabled(
                                                    idx + 1 < len,
                                                    egui::Button::new("↓").small(),
                                                )
                                                .on_hover_text("Move level down")
                                                .clicked()
                                            {
                                                swap_pair = Some((idx, idx + 1));
                                            }
                                            if ui
                                                .add_enabled(
                                                    idx > 0,
                                                    egui::Button::new("↑").small(),
                                                )
                                                .on_hover_text("Move level up")
                                                .clicked()
                                            {
                                                swap_pair = Some((idx - 1, idx));
                                            }
                                        },
                                    );
                                });
                            }
                            if let Some((a, b)) = swap_pair {
                                levels.swap(a, b);
                                view.set_levels(levels.clone());
                                view.collapsed_groups.clear();
                                changed = true;
                            } else if let Some(idx) = remove_idx {
                                levels.remove(idx);
                                view.set_levels(levels.clone());
                                view.collapsed_groups.clear();
                                changed = true;
                            }
                        }

                        if let Some(next_dim) = ServiceGroupBy::DIMENSIONS
                            .iter()
                            .copied()
                            .find(|d| !levels.contains(d))
                        {
                            ui.add_space(6.0);
                            if ui.button("+ Add grouping level").clicked() {
                                levels.push(next_dim);
                                view.set_levels(levels.clone());
                                view.collapsed_groups.clear();
                                changed = true;
                            }
                        }
                    });

                    ui.add_space(10.0);

                    // ── DIRECTORY PATH OPTIONS ─────────────────────────────────
                    let dir_active = levels.contains(&ServiceGroupBy::Directory);
                    let dir_title = if dir_active {
                        "DIRECTORY PATH OPTIONS"
                    } else {
                        "DIRECTORY PATH OPTIONS (ADD 'DIRECTORY' LEVEL ABOVE TO USE)"
                    };
                    org_section_card(ui, &p, dir_title, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Format");
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                for mode in DirectoryPathMode::ALL.into_iter().rev() {
                                    let active = view.dir_path_mode == mode;
                                    if org_segmented_btn(ui, &p, mode.short_label(), active)
                                        .clicked()
                                    {
                                        view.dir_path_mode = mode;
                                        view.collapsed_groups.clear();
                                        changed = true;
                                    }
                                }
                            });
                        });

                        if view.dir_path_mode != DirectoryPathMode::FullPath {
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label("Trailing folders to show");
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add_enabled(
                                            view.dir_last_n < 8,
                                            egui::Button::new("+").small(),
                                        )
                                        .clicked()
                                    {
                                        view.dir_last_n = (view.dir_last_n + 1).min(8);
                                        view.collapsed_groups.clear();
                                        changed = true;
                                    }
                                    ui.label(
                                        RichText::new(format!("{}", view.dir_last_n.clamp(1, 8)))
                                            .font(FontId::monospace(12.0)),
                                    );
                                    if ui
                                        .add_enabled(
                                            view.dir_last_n > 1,
                                            egui::Button::new("−").small(),
                                        )
                                        .clicked()
                                    {
                                        view.dir_last_n = view.dir_last_n.saturating_sub(1).max(1);
                                        view.collapsed_groups.clear();
                                        changed = true;
                                    }
                                    ui.add_space(8.0);
                                    for n in [4u8, 3, 2, 1] {
                                        let active = view.dir_last_n == n;
                                        if org_segmented_btn(ui, &p, &format!("{n}"), active)
                                            .clicked()
                                        {
                                            view.dir_last_n = n;
                                            view.collapsed_groups.clear();
                                            changed = true;
                                        }
                                    }
                                });
                            });
                        }

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label("Strip base prefix");
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut view.dir_strip_prefix)
                                    .hint_text(r"e.g. C:\temp\projects")
                                    .desired_width(230.0),
                            );
                            if resp.changed() {
                                changed = true;
                            }
                            if ui
                                .small_button("Auto")
                                .on_hover_text("Auto-detect common prefix from your services")
                                .clicked()
                            {
                                let paths: Vec<&str> = services_list
                                    .iter()
                                    .map(|s| s.working_dir.as_str())
                                    .filter(|s| !s.trim().is_empty())
                                    .collect();
                                let detected = ServiceViewConfig::detect_common_prefix(
                                    &paths,
                                    view.dir_case_insensitive,
                                );
                                if !detected.is_empty() {
                                    view.dir_strip_prefix = detected;
                                    view.collapsed_groups.clear();
                                    changed = true;
                                }
                            }
                            if !view.dir_strip_prefix.is_empty()
                                && ui.small_button("Clear").clicked()
                            {
                                view.dir_strip_prefix.clear();
                                view.collapsed_groups.clear();
                                changed = true;
                            }
                        });

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui
                                .checkbox(&mut view.dir_forward_slash, "Use forward slashes (/)")
                                .changed()
                            {
                                changed = true;
                            }
                            if ui
                                .checkbox(
                                    &mut view.dir_case_insensitive,
                                    "Case-insensitive merge",
                                )
                                .changed()
                            {
                                changed = true;
                            }
                        });

                        // Live preview from real services (or example path)
                        ui.add_space(6.0);
                        let mut sample_paths: Vec<String> = Vec::new();
                        let mut seen: HashSet<String> = HashSet::new();
                        for s in services_list {
                            let d = s.working_dir.trim();
                            if !d.is_empty() && seen.insert(d.to_ascii_lowercase()) {
                                sample_paths.push(d.to_string());
                                if sample_paths.len() >= 3 {
                                    break;
                                }
                            }
                        }
                        if sample_paths.is_empty() {
                            sample_paths.push(r"C:\temp\projects\BCD_v8\backend".to_string());
                        }
                        Frame::new()
                            .fill(p.bg)
                            .stroke(Stroke::new(1.0, p.border.gamma_multiply(0.6)))
                            .corner_radius(4.0)
                            .inner_margin(Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.label(
                                    RichText::new("PREVIEW")
                                        .font(semibold(9.5))
                                        .color(p.text_dim),
                                );
                                for sp in &sample_paths {
                                    let formatted = view.format_directory(sp);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(compact_dir(sp))
                                                .font(FontId::monospace(10.0))
                                                .color(p.text_dim),
                                        );
                                        ui.label(
                                            RichText::new("→")
                                                .font(FontId::monospace(10.0))
                                                .color(p.text_dim),
                                        );
                                        ui.label(
                                            RichText::new(formatted)
                                                .font(FontId::monospace(10.5))
                                                .color(p.accent),
                                        );
                                    });
                                }
                            });
                    });

                    ui.add_space(10.0);

                    // ── SORTING & FILTERS ──────────────────────────────────────
                    org_section_card(ui, &p, "SORTING & FILTERS", |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Sort services by");
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let mut sort_by = view.sort_by;
                                egui::ComboBox::from_id_salt("svc-org-sort-by")
                                    .width(180.0)
                                    .selected_text(sort_by.label())
                                    .show_ui(ui, |ui| {
                                        for mode in ServiceSortBy::ALL {
                                            ui.selectable_value(&mut sort_by, mode, mode.label());
                                        }
                                    });
                                if sort_by != view.sort_by {
                                    view.sort_by = sort_by;
                                    changed = true;
                                }
                            });
                        });
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .checkbox(&mut view.pin_favorites, "Pin favorites first")
                                .changed()
                            {
                                changed = true;
                            }
                            if ui.checkbox(&mut view.sort_desc, "Descending").changed() {
                                changed = true;
                            }
                            if ui
                                .checkbox(&mut view.hide_empty_groups, "Hide empty groups")
                                .changed()
                            {
                                changed = true;
                            }
                            if ui.checkbox(&mut view.running_only, "Running only").changed() {
                                changed = true;
                            }
                            if ui.checkbox(&mut view.errors_only, "Errors only").changed() {
                                changed = true;
                            }
                        });
                    });

                    ui.add_space(10.0);

                    // ── ORDER & TIPS ───────────────────────────────────────────
                    org_section_card(ui, &p, "ORDER & TIPS", |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(
                                    "Tip: Drag & drop groups or services directly in the sidebar.",
                                )
                                .size(TextSize::XS)
                                .color(p.text_dim),
                            );
                            if !view.group_order.is_empty()
                                && ui
                                    .with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.small_button("Reset drag order").clicked()
                                    })
                                    .inner
                            {
                                view.group_order.clear();
                                changed = true;
                            }
                        });
                    });
                });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Active: {}", view.hierarchy_summary()))
                        .size(TextSize::XS)
                        .color(p.text_dim),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Done").clicked() {
                        state.organizer_open = false;
                    }
                });
            });
        });

    if !open {
        state.organizer_open = false;
    }
    if changed {
        actions.push(ServicesAction::ViewConfigChanged);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nightrun_core::model::ServiceGroupMeta;

    #[test]
    fn existing_groups_ignores_scoped_group_meta_keys() {
        let mut state = ServicesUiState::default();
        for key in [
            "BCD_v8",
            "dir::BCD_v8\\Docker",
            "runner::Node / Scripts",
            "status::Running",
            "color::Amber",
            "none::",
        ] {
            state.view.group_meta.insert(
                key.to_string(),
                ServiceGroupMeta {
                    name: key.to_string(),
                    pinned: true,
                    ..Default::default()
                },
            );
        }
        state.view.group_order = vec!["BCD_v8".into(), "dir::BCD_v8\\Docker".into()];

        let groups = state.existing_groups(&[]);
        assert_eq!(groups, vec!["BCD_v8".to_string()]);
    }

    #[test]
    fn dir_pin_matches_case_insensitively_when_enabled() {
        let mut state = ServicesUiState::default();
        state.view.dir_case_insensitive = true;
        state.view.group_meta.insert(
            "dir::BCD_v8\\Docker".to_string(),
            ServiceGroupMeta {
                name: "dir::BCD_v8\\Docker".to_string(),
                pinned: true,
                ..Default::default()
            },
        );

        assert!(state.is_dim_group_pinned(ServiceGroupBy::Directory, "BCD_v8\\Docker"));
        assert!(state.is_dim_group_pinned(ServiceGroupBy::Directory, "bcd_v8\\docker"));

        state.view.dir_case_insensitive = false;
        assert!(state.is_dim_group_pinned(ServiceGroupBy::Directory, "BCD_v8\\Docker"));
        assert!(!state.is_dim_group_pinned(ServiceGroupBy::Directory, "bcd_v8\\docker"));
    }

    #[test]
    fn collect_all_group_path_keys_includes_hierarchical_parents_and_children() {
        let mut state = ServicesUiState::default();
        state.view.set_levels(vec![ServiceGroupBy::Group]);
        state.view.pin_favorites = false;

        let mut s1 = DevServiceConfig::default();
        s1.id = "s1".into();
        s1.name = "svc1".into();
        s1.group = "AI / AIHELPER".into();

        let mut s2 = DevServiceConfig::default();
        s2.id = "s2".into();
        s2.name = "svc2".into();
        s2.group = "AI / Backend".into();

        let manager = ServiceManager::new();
        let snapshot = PortSnapshot::default();
        let keys = collect_all_group_path_keys(&[s1, s2], &manager, &snapshot, &state);

        assert!(keys.contains(&"AI".to_string()), "missing parent key: {keys:?}");
        assert!(
            keys.contains(&"AI\u{1f}AIHELPER".to_string()),
            "missing child key: {keys:?}"
        );
        assert!(
            keys.contains(&"AI\u{1f}Backend".to_string()),
            "missing child key: {keys:?}"
        );
    }

    #[test]
    fn search_groups_only_filters_by_active_group_keys() {
        let mut state = ServicesUiState::default();
        state.view.set_levels(vec![ServiceGroupBy::Group]);
        let manager = ServiceManager::new();
        let snapshot = PortSnapshot::default();

        let mut in_night_group = DevServiceConfig::default();
        in_night_group.id = "s1".into();
        in_night_group.name = "build.bat".into();
        in_night_group.command = "build.bat".into();
        in_night_group.group = "AI / NightRun".into();

        let mut named_night_other_group = DevServiceConfig::default();
        named_night_other_group.id = "s2".into();
        named_night_other_group.name = "night-worker.bat".into();
        named_night_other_group.command = "night-worker.bat".into();
        named_night_other_group.group = "Other".into();

        // Default ("Search all"): both match.
        state.view.search_groups_only = false;
        assert!(matches_service(&in_night_group, &manager, &snapshot, &state, "night"));
        assert!(matches_service(&named_night_other_group, &manager, &snapshot, &state, "night"));

        // "Only search in groups": only the service whose group contains "night" matches.
        state.view.search_groups_only = true;
        assert!(matches_service(&in_night_group, &manager, &snapshot, &state, "night"));
        assert!(!matches_service(&named_night_other_group, &manager, &snapshot, &state, "night"));
    }

    #[test]
    fn typing_anywhere_fills_the_search_and_escape_clears_it() {
        let ctx = egui::Context::default();
        let mut state = ServicesUiState::default();
        let frame = |state: &mut ServicesUiState, event: egui::Event| {
            let input = egui::RawInput {
                events: vec![event],
                ..Default::default()
            };
            let mut changed = false;
            let mut output = ctx.run_ui(input, |ui| {
                changed = state.handle_type_to_search(ui.ctx(), &[]);
            });
            output.textures_delta.clear();
            changed
        };

        assert!(!frame(&mut state, egui::Event::Text(" ".into())));
        assert!(frame(&mut state, egui::Event::Text("git".into())));
        assert_eq!(state.search, "git");
        assert_eq!(state.view.search, "git");

        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        assert!(frame(&mut state, escape));
        assert!(state.search.is_empty() && state.view.search.is_empty());
    }

    #[test]
    fn groups_can_be_collapsed_and_expanded_while_search_filter_is_active() {
        let mut state = ServicesUiState::default();
        // Pre-collapse GroupA when no search is active.
        assert!(state.toggle_group_collapsed("GroupA"));
        assert!(!state.is_group_open("GroupA", false));
        assert!(state.is_group_open("GroupB", false));

        // When a search filter is active, groups default to open so matches are visible.
        state.search = "bcd".into();
        assert!(state.is_group_open("GroupA", true));
        assert!(state.is_group_open("GroupB", true));

        // Clicking a group while searching collapses it without mutating view.collapsed_groups.
        assert!(!state.toggle_group_collapsed("GroupB"));
        assert!(!state.is_group_open("GroupB", true));
        assert!(state.is_group_open("GroupA", true));

        // Collapse all & expand all work while searching.
        assert!(!state.collapse_all_groups(["GroupA".into(), "GroupB".into()]));
        assert!(!state.is_group_open("GroupA", true));
        assert!(!state.is_group_open("GroupB", true));
        assert!(!state.expand_all_groups());
        assert!(state.is_group_open("GroupA", true));
        assert!(state.is_group_open("GroupB", true));

        // Clearing filters resets search_collapsed and restores the non-filtered state.
        assert!(!state.toggle_group_collapsed("GroupB"));
        state.clear_filters();
        assert!(!state.is_group_open("GroupA", false));
        assert!(state.is_group_open("GroupB", false));
    }

    #[test]
    fn strip_line_col_handles_windows_paths() {
        assert_eq!(
            strip_line_col_suffix(r"crates\nightandroid-app\src\sidebar.rs:335:4"),
            r"crates\nightandroid-app\src\sidebar.rs"
        );
        assert_eq!(strip_line_col_suffix(r"C:\foo\bar.rs:42"), r"C:\foo\bar.rs");
        assert_eq!(strip_line_col_suffix(r"C:\foo\bar.exe"), r"C:\foo\bar.exe");
    }

    #[test]
    fn find_log_links_detects_abs_rel_and_urls() {
        let wd = r"C:\temp\projects\AI\NightAndroid";
        let existing = [
            r"C:\temp\projects\AI\NightAndroid\dist\NightAndroid.exe",
            r"C:\temp\projects\AI\NightAndroid\crates\nightandroid-app\src\sidebar.rs",
            r"C:\temp\projects\AI\NightAndroid\src\main.rs",
        ];
        let exists = |p: &str| existing.iter().any(|e| e.eq_ignore_ascii_case(p));

        let abs_line = r"DONE: C:\temp\projects\AI\NightAndroid\dist\NightAndroid.exe";
        let links = find_log_links_with(abs_line, wd, exists);
        assert_eq!(links.len(), 1);
        assert_eq!(
            &abs_line[links[0].0..links[0].1],
            r"C:\temp\projects\AI\NightAndroid\dist\NightAndroid.exe"
        );
        assert_eq!(
            links[0].2,
            LogLinkTarget::Path(r"C:\temp\projects\AI\NightAndroid\dist\NightAndroid.exe".into())
        );

        let rel_line = r" --> crates\nightandroid-app\src\sidebar.rs:335:4";
        let links = find_log_links_with(rel_line, wd, exists);
        assert_eq!(links.len(), 1);
        assert_eq!(
            &rel_line[links[0].0..links[0].1],
            r"crates\nightandroid-app\src\sidebar.rs:335:4"
        );
        assert_eq!(
            links[0].2,
            LogLinkTarget::Path(
                r"C:\temp\projects\AI\NightAndroid\crates\nightandroid-app\src\sidebar.rs".into()
            )
        );

        let mixed = r"open https://example.com/a/b and ./src/main.rs:10";
        let links = find_log_links_with(mixed, wd, exists);
        assert_eq!(links.len(), 2);
        assert_eq!(
            links[0].2,
            LogLinkTarget::Url("https://example.com/a/b".into())
        );
        assert_eq!(
            links[1].2,
            LogLinkTarget::Path(r"C:\temp\projects\AI\NightAndroid\src\main.rs".into())
        );

        // Non-existent paths should not become links
        let missing = r"see C:\does\not\exist.exe and foo/bar.rs";
        assert!(find_log_links_with(missing, wd, exists).is_empty());
    }
}
