//! Quick Jump (`Ctrl+P`) to jump directly to any listening port, process, or Dev Service.
use egui::{Align2, Color32, FontId, Frame, Key, Margin, Modifiers, RichText, Sense, Stroke, pos2, vec2};
use nightports_core::model::{DevServiceConfig, PortKey, PortSnapshot};

use crate::command_palette::fuzzy_match;
use crate::theme::{Palette, Radius, Space, TextSize};
use crate::widgets::{self, Icon, marked};

pub struct QuickOpen {
    pub query: String,
    pub selected: usize,
    pub just_opened: bool,
}

impl Default for QuickOpen {
    fn default() -> Self {
        Self {
            query: String::new(),
            selected: 0,
            just_opened: true,
        }
    }
}

pub enum QuickPick {
    Close,
    Port(PortKey),
    Service(String),
}

struct Hit {
    label: String,
    sub: String,
    is_service: bool,
    score: i32,
    marks: Vec<usize>,
    target: Target,
}

enum Target {
    Port(PortKey),
    Service(String),
}

pub fn show(
    ctx: &egui::Context,
    state: &mut QuickOpen,
    snapshot: &PortSnapshot,
    services: &[DevServiceConfig],
) -> Option<QuickPick> {
    let mut hits = Vec::new();
    for svc in services {
        let label = match svc.expected_port {
            Some(port) => format!("{} (:{port})", svc.name),
            None => svc.name.clone(),
        };
        if let Some((score, marks)) = fuzzy_match(&label, &state.query) {
            hits.push(Hit {
                label,
                sub: svc.command.clone(),
                is_service: true,
                score: score + 25,
                marks,
                target: Target::Service(svc.id.clone()),
            });
        }
    }
    for e in snapshot.entries.iter().filter(|e| e.state.is_listening()) {
        let label = format!(":{} — {} (PID {})", e.local_port, e.process_name, e.pid);
        if let Some((score, marks)) = fuzzy_match(&label, &state.query) {
            hits.push(Hit {
                label,
                sub: if !e.project_hint.is_empty() {
                    e.project_hint.clone()
                } else {
                    e.local_display()
                },
                is_service: false,
                score: if e.is_dev { score + 10 } else { score },
                marks,
                target: Target::Port(e.key()),
            });
        }
    }
    hits.sort_by(|a, b| b.score.cmp(&a.score));
    hits.truncate(60);

    let (esc, up, down, enter) = ctx.input_mut(|i| {
        (
            i.consume_key(Modifiers::NONE, Key::Escape),
            i.consume_key(Modifiers::NONE, Key::ArrowUp),
            i.consume_key(Modifiers::NONE, Key::ArrowDown),
            i.consume_key(Modifiers::NONE, Key::Enter),
        )
    });
    if esc {
        return Some(QuickPick::Close);
    }
    if !hits.is_empty() {
        if down {
            state.selected = (state.selected + 1) % hits.len();
        }
        if up {
            state.selected = if state.selected == 0 {
                hits.len() - 1
            } else {
                state.selected - 1
            };
        }
        state.selected = state.selected.min(hits.len() - 1);
    } else {
        state.selected = 0;
    }

    let screen = ctx.content_rect();
    let mut picked = None;
    egui::Area::new(egui::Id::unique("quick-open-backdrop"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            if ui.allocate_response(screen.size(), Sense::click()).clicked() {
                picked = Some(QuickPick::Close);
            }
        });

    let width = 560.0_f32.min((screen.width() - 32.0).max(280.0));
    egui::Area::new(egui::Id::unique("quick-open-popup"))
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

                    let input = widgets::clearable_text_edit(
                        ui,
                        &mut state.query,
                        Some(f32::INFINITY),
                        |te| te.hint_text("Jump to listening port, process, PID, or service…"),
                    );
                    if state.just_opened || !input.has_focus() {
                        input.request_focus();
                        state.just_opened = false;
                    }
                    if input.changed() {
                        state.selected = 0;
                    }

                    if hits.is_empty() {
                        ui.label(
                            RichText::new("No matching ports or services")
                                .size(TextSize::SM)
                                .color(p.text_dim),
                        );
                        return;
                    }

                    egui::ScrollArea::vertical()
                        .max_height(360.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for (i, hit) in hits.iter().enumerate() {
                                let (rect, resp) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 30.0),
                                    Sense::click(),
                                );
                                if i == state.selected {
                                    ui.painter().rect_filled(rect, Radius::MD, p.selected);
                                    if up || down || input.changed() {
                                        ui.scroll_to_rect(rect, None);
                                    }
                                } else if resp.hovered() {
                                    ui.painter().rect_filled(rect, Radius::MD, p.hover);
                                }
                                let icon_rect = egui::Rect::from_center_size(
                                    pos2(rect.left() + 14.0, rect.center().y),
                                    vec2(14.0, 14.0),
                                );
                                widgets::paint_icon(
                                    ui.painter(),
                                    icon_rect,
                                    if hit.is_service { Icon::Server } else { Icon::Network },
                                    if hit.is_service { p.added } else { p.accent },
                                );
                                let sub_g = ui.painter().layout_no_wrap(
                                    hit.sub.clone(),
                                    FontId::proportional(TextSize::XS),
                                    p.text_dim,
                                );
                                let sub_w = sub_g.size().x.min(180.0);
                                let sub_clip = egui::Rect::from_min_max(
                                    pos2(rect.right() - 8.0 - sub_w, rect.top()),
                                    pos2(rect.right() - 8.0, rect.bottom()),
                                );
                                ui.painter().with_clip_rect(sub_clip).galley(
                                    pos2(sub_clip.left(), rect.center().y - sub_g.size().y / 2.0),
                                    sub_g,
                                    p.text_dim,
                                );
                                let job = marked(
                                    &hit.label,
                                    &hit.marks,
                                    FontId::proportional(TextSize::MD),
                                    &p,
                                );
                                let galley = ui.painter().layout_job(job);
                                let clip = egui::Rect::from_min_max(
                                    pos2(rect.left() + 28.0, rect.top()),
                                    pos2(sub_clip.left() - 8.0, rect.bottom()),
                                );
                                ui.painter().with_clip_rect(clip).galley(
                                    pos2(clip.left(), rect.center().y - galley.size().y / 2.0),
                                    galley,
                                    p.text,
                                );
                                if resp.clicked() || (enter && i == state.selected) {
                                    picked = Some(match &hit.target {
                                        Target::Port(k) => QuickPick::Port(k.clone()),
                                        Target::Service(id) => QuickPick::Service(id.clone()),
                                    });
                                }
                            }
                        });
                });
        });

    picked
}
