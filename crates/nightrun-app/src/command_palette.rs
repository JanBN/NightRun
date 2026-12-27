//! VS Code-style Command Palette (`Ctrl+K` / `Ctrl+Shift+P` / `F1`).
use egui::{Align2, Color32, FontId, Frame, Key, Margin, Modifiers, RichText, Sense, Stroke, pos2, vec2};

use crate::theme::{Palette, Radius, Space, TextSize};
use crate::widgets::{self, marked};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandAction {
    Refresh,
    TogglePause,
    ToggleDevOnly,
    ToggleListeningOnly,
    TogglePinnedOnly,
    FilterAllProto,
    FilterTcp,
    FilterUdp,
    SwitchPorts,
    SwitchServices,
    ToggleInspector,
    KillSelected,
    KillSelectedTree,
    OpenSelectedBrowser,
    AddDevService,
    ImportFolder,
    QuickRefresh,
    QuickAddNew,
    StartAllServices,
    StopAllServices,
    ExportCsv,
    ExportJson,
    SelectColorTheme,
    OpenThemeBrowser,
    ToggleThemeMode,
    ToggleCompactMode,
    OpenSettings,
    QuickOpen,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    FocusSearch,
}

#[derive(Clone, Copy)]
pub struct CommandDef {
    pub action: CommandAction,
    pub label: &'static str,
    pub shortcut: &'static str,
    pub needs_selection: bool,
}

const COMMANDS: &[CommandDef] = &[
    CommandDef { action: CommandAction::Refresh, label: "Ports: Refresh Now", shortcut: "F5", needs_selection: false },
    CommandDef { action: CommandAction::TogglePause, label: "Ports: Pause / Resume Auto-Refresh", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::ToggleDevOnly, label: "Filter: Toggle Dev Only", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::ToggleListeningOnly, label: "Filter: Toggle Listening Only", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::TogglePinnedOnly, label: "Filter: Toggle Pinned Only", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::FilterAllProto, label: "Filter: Show All Protocols (TCP + UDP)", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::FilterTcp, label: "Filter: Show TCP Only", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::FilterUdp, label: "Filter: Show UDP Only", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::FocusSearch, label: "Filter: Focus Search Bar", shortcut: "Ctrl+F", needs_selection: false },
    CommandDef { action: CommandAction::KillSelected, label: "Process: Kill Selected Process", shortcut: "Delete", needs_selection: true },
    CommandDef { action: CommandAction::KillSelectedTree, label: "Process: Kill Selected Process Tree", shortcut: "Shift+Delete", needs_selection: true },
    CommandDef { action: CommandAction::OpenSelectedBrowser, label: "Process: Open Selected Port in Browser", shortcut: "", needs_selection: true },
    CommandDef { action: CommandAction::SwitchPorts, label: "View: Go to Ports Table", shortcut: "Ctrl+1", needs_selection: false },
    CommandDef { action: CommandAction::SwitchServices, label: "View: Go to Dev Services", shortcut: "Ctrl+2", needs_selection: false },
    CommandDef { action: CommandAction::ToggleInspector, label: "View: Toggle Process Inspector", shortcut: "Ctrl+I", needs_selection: false },
    CommandDef { action: CommandAction::QuickOpen, label: "Run Anything: Services, Scripts, Ports…", shortcut: "Ctrl+P", needs_selection: false },
    CommandDef { action: CommandAction::AddDevService, label: "Services: Add New Dev Service…", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::ImportFolder, label: "Services: Import Folder / Scripts…", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::QuickRefresh, label: "Services: Quick Refresh (new scripts)", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::QuickAddNew, label: "Services: Quick Add New (incl. new folders)", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::StartAllServices, label: "Services: Start All Services", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::StopAllServices, label: "Services: Stop All Services", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::ExportCsv, label: "Export: Save Filtered Ports as CSV…", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::ExportJson, label: "Export: Save Filtered Ports as JSON…", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::SelectColorTheme, label: "Preferences: Color Theme", shortcut: "Ctrl+K Ctrl+T", needs_selection: false },
    CommandDef { action: CommandAction::OpenThemeBrowser, label: "Preferences: Browse Themes (Open VSX Store)", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::ToggleThemeMode, label: "Preferences: Cycle Light / Dark / System Theme", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::ToggleCompactMode, label: "View: Toggle Compact Density", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::OpenSettings, label: "Preferences: Open Settings", shortcut: "", needs_selection: false },
    CommandDef { action: CommandAction::ZoomIn, label: "View: Zoom In", shortcut: "Ctrl+=", needs_selection: false },
    CommandDef { action: CommandAction::ZoomOut, label: "View: Zoom Out", shortcut: "Ctrl+-", needs_selection: false },
    CommandDef { action: CommandAction::ZoomReset, label: "View: Reset Zoom", shortcut: "Ctrl+0", needs_selection: false },
];

pub struct CommandPalette {
    pub query: String,
    pub selected: usize,
    pub just_opened: bool,
}

impl Default for CommandPalette {
    fn default() -> Self {
        Self {
            query: String::new(),
            selected: 0,
            just_opened: true,
        }
    }
}

pub enum PaletteResult {
    Close,
    Run(CommandAction),
}

struct MatchedCommand {
    def: &'static CommandDef,
    score: i32,
    marks: Vec<usize>,
}

/// Case-insensitive fuzzy subsequence match returning `(score, char_indices)`.
pub(crate) fn fuzzy_match(text: &str, query: &str) -> Option<(i32, Vec<usize>)> {
    let q = query.trim().strip_prefix('>').unwrap_or(query.trim()).trim();
    if q.is_empty() {
        return Some((0, Vec::new()));
    }
    let text_chars: Vec<char> = text.chars().collect();
    let text_lower: Vec<char> = text_chars.iter().flat_map(|c| c.to_lowercase()).collect();
    let query_lower: Vec<char> = q.chars().flat_map(|c| c.to_lowercase()).collect();

    let text_str_lower: String = text_lower.iter().collect();
    let query_str_lower: String = query_lower.iter().collect();
    if let Some(byte_pos) = text_str_lower.find(&query_str_lower) {
        let start = text_str_lower[..byte_pos].chars().count();
        let marks: Vec<usize> = (start..start + query_lower.len()).collect();
        let boundary_bonus = if start == 0
            || matches!(
                text_chars.get(start.wrapping_sub(1)),
                Some(' ' | ':' | '/' | '-' | '_' | '(')
            )
        {
            50
        } else {
            0
        };
        return Some((200 + boundary_bonus - start as i32, marks));
    }

    let mut marks = Vec::with_capacity(query_lower.len());
    let mut qi = 0;
    let mut score = 0i32;
    let mut prev_match: Option<usize> = None;
    for (ti, &tc) in text_lower.iter().enumerate() {
        if qi < query_lower.len() && tc == query_lower[qi] {
            marks.push(ti);
            score += 10;
            if prev_match == Some(ti.wrapping_sub(1)) {
                score += 15;
            }
            if ti == 0
                || matches!(
                    text_chars.get(ti.wrapping_sub(1)),
                    Some(' ' | ':' | '/' | '-' | '_' | '(')
                )
            {
                score += 12;
            }
            prev_match = Some(ti);
            qi += 1;
        }
    }
    if qi == query_lower.len() {
        Some((score, marks))
    } else {
        None
    }
}

fn filter_commands(query: &str, has_selection: bool) -> Vec<MatchedCommand> {
    let mut out: Vec<MatchedCommand> = COMMANDS
        .iter()
        .filter(|c| !c.needs_selection || has_selection)
        .filter_map(|def| {
            fuzzy_match(def.label, query).map(|(score, marks)| MatchedCommand { def, score, marks })
        })
        .collect();
    if !query.trim().strip_prefix('>').unwrap_or(query.trim()).trim().is_empty() {
        out.sort_by(|a, b| b.score.cmp(&a.score));
    }
    out
}

pub fn show(
    ctx: &egui::Context,
    state: &mut CommandPalette,
    has_selection: bool,
) -> Option<PaletteResult> {
    let matches = filter_commands(&state.query, has_selection);
    let count = matches.len();

    let (esc, up, down, enter) = ctx.input_mut(|i| {
        (
            i.consume_key(Modifiers::NONE, Key::Escape),
            i.consume_key(Modifiers::NONE, Key::ArrowUp),
            i.consume_key(Modifiers::NONE, Key::ArrowDown),
            i.consume_key(Modifiers::NONE, Key::Enter),
        )
    });
    if esc {
        return Some(PaletteResult::Close);
    }
    if count > 0 {
        if down {
            state.selected = (state.selected + 1) % count;
        }
        if up {
            state.selected = if state.selected == 0 {
                count - 1
            } else {
                state.selected - 1
            };
        }
        state.selected = state.selected.min(count - 1);
    } else {
        state.selected = 0;
    }

    let screen = ctx.content_rect();
    let mut result = None;

    egui::Area::new(egui::Id::unique("command-palette-backdrop"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let r = ui.allocate_response(screen.size(), Sense::click());
            if r.clicked() {
                result = Some(PaletteResult::Close);
            }
        });

    let width = 560.0_f32.min((screen.width() - 32.0).max(280.0));
    egui::Area::new(egui::Id::unique("command-palette-popup"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_TOP, vec2(0.0, 38.0))
        .show(ctx, |ui| {
            let p = Palette::of(ui);
            Frame::new()
                .fill(p.raised)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(Radius::LG)
                .inner_margin(Margin::same(8))
                .shadow(egui::Shadow {
                    offset: [0, 8],
                    blur: 24,
                    spread: 0,
                    color: Color32::from_black_alpha(110),
                })
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = Space::XS;

                    let input = ui
                        .horizontal(|ui| {
                            ui.label(
                                RichText::new(">")
                                    .font(FontId::monospace(TextSize::MD))
                                    .color(p.accent),
                            );
                            widgets::clearable_text_edit(
                                ui,
                                &mut state.query,
                                Some(f32::INFINITY),
                                |te| te.hint_text("Type a command to run…"),
                            )
                        })
                        .inner;

                    if state.just_opened {
                        input.request_focus();
                        state.just_opened = false;
                    } else if !input.has_focus() {
                        input.request_focus();
                    }
                    if input.changed() {
                        state.selected = 0;
                    }

                    ui.add_space(2.0);
                    if matches.is_empty() {
                        ui.label(
                            RichText::new("No matching commands")
                                .size(TextSize::SM)
                                .color(p.text_dim),
                        );
                        return;
                    }

                    egui::ScrollArea::vertical()
                        .max_height(360.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for (i, item) in matches.iter().enumerate() {
                                let (rect, response) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 26.0),
                                    Sense::click(),
                                );
                                if i == state.selected {
                                    ui.painter().rect_filled(rect, Radius::MD, p.selected);
                                    if up || down || input.changed() {
                                        ui.scroll_to_rect(rect, None);
                                    }
                                } else if response.hovered() {
                                    ui.painter().rect_filled(rect, Radius::MD, p.hover);
                                }

                                let shortcut_w = if item.def.shortcut.is_empty() {
                                    0.0
                                } else {
                                    let galley = ui.painter().layout_no_wrap(
                                        item.def.shortcut.to_owned(),
                                        FontId::proportional(TextSize::XS),
                                        p.text_dim,
                                    );
                                    let w = galley.size().x;
                                    ui.painter().galley(
                                        pos2(rect.right() - 8.0 - w, rect.center().y - galley.size().y / 2.0),
                                        galley,
                                        p.text_dim,
                                    );
                                    w + 16.0
                                };

                                let job = marked(
                                    item.def.label,
                                    &item.marks,
                                    FontId::proportional(TextSize::MD),
                                    &p,
                                );
                                let galley = ui.painter().layout_job(job);
                                let clip = egui::Rect::from_min_max(
                                    rect.min,
                                    pos2(rect.right() - 8.0 - shortcut_w, rect.bottom()),
                                );
                                ui.painter().with_clip_rect(clip).galley(
                                    pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0),
                                    galley,
                                    p.text,
                                );

                                if response.clicked() || (enter && i == state.selected) {
                                    result = Some(PaletteResult::Run(item.def.action));
                                }
                            }
                        });
                });
        });

    result
}
