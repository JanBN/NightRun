//! The button bar in the top panel: scripts dragged there from the sidebar.
//! Click runs one, drag reorders, right click opens the menu.

use std::path::Path;

use egui::{
    Align2, CursorIcon, FontId, Key, Rect, RichText, Sense, Stroke, StrokeKind, TextureId, Ui,
    pos2, vec2,
};
use nightrun_core::config;
use nightrun_core::model::DevServiceConfig;
use nightrun_core::services::{self, ServiceManager};
use serde::{Deserialize, Serialize};

use crate::button_icons::{self, ButtonIcons};
use crate::fonts::semibold;
use crate::services_view::{ServicesAction, color_rgb, runner_accent};
use crate::theme::{Palette, Radius};
use crate::widgets;

const FILE: &str = "button_bar.json";
const HEIGHT: f32 = 28.0;
const ICON: f32 = 20.0;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BarButton {
    pub service_id: String,
    /// Empty shows the name of the service.
    pub label: String,
    pub icon_only: bool,
    /// Empty (default), `builtin:name`, a picture or any file with an icon.
    pub icon: String,
}

pub enum BarAction {
    Service(ServicesAction),
    /// Show the script in the sidebar.
    Reveal(String),
    /// Show the console of a script which already runs.
    Focus(String),
}

#[derive(Default)]
pub struct ButtonBar {
    pub buttons: Vec<BarButton>,
    /// Button being moved, by position.
    drag: Option<usize>,
    /// Button edited in the dialog: its position and the unsaved values.
    edit: Option<(usize, BarButton)>,
    icons: ButtonIcons,
}

/// Moves the button at `from` into the gap `gap` (0 = before the first one).
fn move_button(buttons: &mut Vec<BarButton>, from: usize, gap: usize) {
    if from >= buttons.len() {
        return;
    }
    let button = buttons.remove(from);
    let to = if gap > from { gap - 1 } else { gap };
    buttons.insert(to.min(buttons.len()), button);
}

/// Puts the services into the gap `gap`. One already on the bar is moved there.
fn insert_services(buttons: &mut Vec<BarButton>, ids: &[String], mut gap: usize) {
    for id in ids {
        if let Some(from) = buttons.iter().position(|b| &b.service_id == id) {
            move_button(buttons, from, gap);
            if from >= gap {
                gap += 1;
            }
        } else {
            gap = gap.min(buttons.len());
            buttons.insert(
                gap,
                BarButton {
                    service_id: id.clone(),
                    ..Default::default()
                },
            );
            gap += 1;
        }
    }
}

/// Full path of the script a service runs, or its folder when the command is
/// not a file in it (`npm run dev`).
fn script_path(svc: &DevServiceConfig) -> String {
    let dir = Path::new(svc.working_dir.trim());
    let command = svc.command.trim();
    let command = command.strip_prefix("call ").unwrap_or(command).trim();
    let quoted = command.strip_prefix('"').and_then(|c| c.split('"').next());
    // `-File script.ps1` and similar: the first word which names a file.
    let found = quoted
        .into_iter()
        .chain([command])
        .chain(command.split_whitespace().map(|w| w.trim_matches('"')))
        .map(|w| w.strip_prefix(".\\").or_else(|| w.strip_prefix("./")).unwrap_or(w))
        .filter(|w| !w.is_empty())
        .map(|w| dir.join(w))
        .find(|p| p.is_file());
    match found {
        Some(path) => path.display().to_string(),
        None if svc.working_dir.trim().is_empty() => command.to_string(),
        None => dir.display().to_string(),
    }
}

impl ButtonBar {
    pub fn load() -> Self {
        Self {
            buttons: config::read_json(FILE).unwrap_or_default(),
            ..Default::default()
        }
    }

    fn save(&self) -> Result<(), String> {
        config::write_json(FILE, &self.buttons)
    }

    pub fn editing(&self) -> bool {
        self.edit.is_some()
    }

    /// Adds services at the end; those already there stay where they are.
    pub fn add(&mut self, ids: &[String]) -> Result<(), String> {
        let new: Vec<String> = ids
            .iter()
            .filter(|id| !self.buttons.iter().any(|b| &b.service_id == *id))
            .cloned()
            .collect();
        let end = self.buttons.len();
        insert_services(&mut self.buttons, &new, end);
        self.save()
    }

    /// Draws the bar into the rest of the row. `incoming` are the services being
    /// dragged in the sidebar.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        services_list: &[DevServiceConfig],
        manager: &ServiceManager,
        incoming: &[String],
        actions: &mut Vec<BarAction>,
    ) -> Result<(), String> {
        let p = Palette::of(ui);
        let area = Rect::from_min_size(
            pos2(ui.cursor().left(), ui.max_rect().center().y - HEIGHT * 0.5),
            vec2(ui.available_width().max(0.0), HEIGHT),
        );
        let (pointer, released, escape) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.any_released(),
                i.key_pressed(Key::Escape),
            )
        });
        if escape {
            self.drag = None;
        }

        // Places of the drawn buttons, by position in `self.buttons`.
        let mut placed: Vec<(usize, Rect)> = Vec::new();
        let mut changed = false;
        let mut remove = None;

        ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
            egui::ScrollArea::horizontal()
                .id_salt("button-bar")
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for i in 0..self.buttons.len() {
                            // A deleted service keeps its entry but is not drawn.
                            let Some(svc) = services_list
                                .iter()
                                .find(|s| s.id == self.buttons[i].service_id)
                            else {
                                continue;
                            };
                            let resp = self.button(ui, i, svc, manager, &p);
                            placed.push((i, resp.rect));
                            let active = manager.state(&svc.id).is_active();
                            if resp.drag_started_by(egui::PointerButton::Primary) {
                                self.drag = Some(i);
                            }
                            if resp.clicked() {
                                actions.push(if active {
                                    BarAction::Focus(svc.id.clone())
                                } else {
                                    BarAction::Service(ServicesAction::Start(svc.id.clone()))
                                });
                            }
                            let path = script_path(svc);
                            let resp = if self.drag.is_none() && incoming.is_empty() {
                                resp.on_hover_text(format!("{}\n{path}", svc.name))
                            } else {
                                resp
                            };
                            resp.context_menu(|ui| {
                                ui.set_min_width(180.0);
                                if active {
                                    menu_item(ui, actions, "■  Stop", ServicesAction::Stop(svc.id.clone()));
                                    menu_item(ui, actions, "↻  Restart", ServicesAction::Restart(svc.id.clone()));
                                    menu_item(ui, actions, "▶  Start in New Tab", ServicesAction::StartRun(svc.id.clone()));
                                } else {
                                    menu_item(ui, actions, "▶  Run", ServicesAction::Start(svc.id.clone()));
                                }
                                ui.separator();
                                if ui.button("Show in Sidebar").clicked() {
                                    actions.push(BarAction::Reveal(svc.id.clone()));
                                    ui.close();
                                }
                                menu_item(
                                    ui,
                                    actions,
                                    "Copy Path",
                                    ServicesAction::CopyText { label: "path", text: path.clone() },
                                );
                                if !svc.working_dir.trim().is_empty() {
                                    menu_item(ui, actions, "Open Folder", ServicesAction::OpenFolder(svc.working_dir.clone()));
                                }
                                menu_item(ui, actions, "Edit Script…", ServicesAction::Edit(svc.id.clone()));
                                ui.separator();
                                if ui.button("Icon & Text…").clicked() {
                                    self.icons.clear();
                                    self.edit = Some((i, self.buttons[i].clone()));
                                    ui.close();
                                }
                                let mut text = !self.buttons[i].icon_only;
                                if ui.checkbox(&mut text, "Show Text").changed() {
                                    self.buttons[i].icon_only = !text;
                                    changed = true;
                                    ui.close();
                                }
                                ui.separator();
                                if ui
                                    .button(RichText::new("Remove from Bar").color(p.deleted))
                                    .clicked()
                                {
                                    remove = Some(i);
                                    ui.close();
                                }
                            });
                        }
                        if placed.is_empty() {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new("Drag scripts here")
                                    .size(11.0)
                                    .color(p.text_dim.gamma_multiply(0.7)),
                            );
                        }
                    });
                });
        });

        // Where a dragged button or script would land.
        let dragging = self.drag.is_some() || !incoming.is_empty();
        if dragging && let Some(pos) = pointer.filter(|pos| area.expand(4.0).contains(*pos)) {
            let before = placed.iter().find(|(_, r)| pos.x < r.center().x);
            let (gap, x) = match (before, placed.last()) {
                (Some((i, r)), _) => (*i, r.left() - 2.0),
                (None, Some((_, r))) => (self.buttons.len(), r.right() + 2.0),
                (None, None) => (self.buttons.len(), area.left() + 2.0),
            };
            ui.painter().rect_stroke(
                area.expand(2.0),
                Radius::MD,
                Stroke::new(1.0, p.accent.gamma_multiply(0.6)),
                StrokeKind::Outside,
            );
            ui.painter().line_segment(
                [pos2(x, area.top()), pos2(x, area.bottom())],
                Stroke::new(2.0, p.accent),
            );
            if released {
                match self.drag {
                    Some(from) => move_button(&mut self.buttons, from, gap),
                    None => insert_services(&mut self.buttons, incoming, gap),
                }
                changed = true;
            }
        }
        if self.drag.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            if released || !ui.input(|i| i.pointer.primary_down()) {
                self.drag = None;
            }
        }

        if let Some(i) = remove {
            self.buttons.remove(i);
            changed = true;
        }
        if changed { self.save() } else { Ok(()) }
    }

    fn button(
        &mut self,
        ui: &mut Ui,
        i: usize,
        svc: &DevServiceConfig,
        manager: &ServiceManager,
        p: &Palette,
    ) -> egui::Response {
        let button = &self.buttons[i];
        let label = (!button.icon_only).then(|| {
            let text = if button.label.trim().is_empty() {
                &svc.name
            } else {
                &button.label
            };
            ui.painter()
                .layout_no_wrap(text.clone(), semibold(11.5), p.text)
        });
        let width = match &label {
            Some(galley) => ICON + galley.size().x + 19.0,
            None => HEIGHT + 2.0,
        };
        let (_, rect) = ui.allocate_space(vec2(width, HEIGHT));
        let id = egui::Id::unique(("bar-button", &svc.id));
        let resp = ui.interact(rect, id, Sense::click_and_drag());

        let fill = if resp.hovered() { p.hover } else { p.bg };
        ui.painter().rect_filled(rect, Radius::MD, fill);
        ui.painter().rect_stroke(
            rect,
            Radius::MD,
            Stroke::new(1.0, p.border),
            StrokeKind::Inside,
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let icon_x = match label {
            Some(_) => rect.left() + 6.0,
            None => rect.center().x - ICON * 0.5,
        };
        let icon_rect = Rect::from_min_size(
            pos2(icon_x, rect.center().y - ICON * 0.5),
            vec2(ICON, ICON),
        );
        let texture = self.icons.get(ui.ctx(), &button.icon, ICON);
        paint_button_icon(ui, icon_rect, texture, svc, p);
        if let Some(galley) = label {
            let at = pos2(icon_rect.right() + 6.0, rect.center().y - galley.size().y * 0.5);
            ui.painter().galley(at, galley, p.text);
        }

        let dot = if manager.service_has_errors(&svc.id) {
            Some(p.deleted)
        } else {
            manager.state(&svc.id).is_active().then_some(p.added)
        };
        if let Some(color) = dot {
            let center = rect.right_bottom() - vec2(4.0, 4.0);
            ui.painter().circle_filled(center, 4.0, p.panel_bg);
            ui.painter().circle_filled(center, 3.0, color);
        }
        resp
    }

    /// The "Icon & Text" dialog.
    pub fn show_dialog(
        &mut self,
        ctx: &egui::Context,
        services_list: &[DevServiceConfig],
    ) -> Result<(), String> {
        let Some((index, mut draft)) = self.edit.take() else {
            return Ok(());
        };
        let Some(svc) = services_list.iter().find(|s| s.id == draft.service_id) else {
            return Ok(());
        };
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("bar-button-dialog")).show(ctx, |ui| {
            let p = Palette::of(ui);
            ui.set_width(372.0);
            ui.label(RichText::new(format!("Button · {}", svc.name)).font(semibold(13.0)));
            ui.add_space(8.0);

            let mut text = !draft.icon_only;
            ui.checkbox(&mut text, "Show text");
            draft.icon_only = !text;
            ui.add_enabled(
                text,
                egui::TextEdit::singleline(&mut draft.label)
                    .hint_text(svc.name.as_str())
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(8.0);

            ui.label("Icon");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                let defaults = std::iter::once(String::new());
                let builtin = button_icons::BUILTIN
                    .iter()
                    .map(|(name, _)| button_icons::builtin(name));
                for spec in defaults.chain(builtin) {
                    let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                    if draft.icon == spec {
                        ui.painter().rect_filled(rect, Radius::MD, p.selected);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, Radius::MD, p.hover);
                    }
                    let inner = rect.shrink(3.0);
                    let texture = self.icons.get(ui.ctx(), &spec, inner.width());
                    paint_button_icon(ui, inner, texture, svc, &p);
                    let resp = if spec.is_empty() {
                        resp.on_hover_text("Default")
                    } else {
                        resp
                    };
                    if resp.clicked() {
                        draft.icon = spec;
                    }
                }
            });
            ui.add_space(6.0);
            ui.label("Or a picture, or a program to take the icon from");
            ui.horizontal(|ui| {
                if ui.button("Browse…").clicked() {
                    let mut kinds = button_icons::PICTURES.to_vec();
                    kinds.extend(["exe", "lnk", "dll"]);
                    let file = rfd::FileDialog::new()
                        .set_title("Choose an icon")
                        .add_filter("Icons and programs", &kinds)
                        .add_filter("All files", &["*"])
                        .set_directory(&svc.working_dir)
                        .pick_file();
                    if let Some(file) = file {
                        self.icons.clear();
                        draft.icon = file.display().to_string();
                    }
                }
                ui.add(
                    egui::TextEdit::singleline(&mut draft.icon).desired_width(f32::INFINITY),
                );
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ok = widgets::primary_button(ui, None, "OK").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        ok |= ctx.input(|i| i.key_pressed(Key::Enter));
        if cancel || modal.should_close() {
            return Ok(());
        }
        if ok {
            if let Some(button) = self.buttons.get_mut(index) {
                *button = draft;
            }
            return self.save();
        }
        self.edit = Some((index, draft));
        Ok(())
    }
}

fn menu_item(ui: &mut Ui, actions: &mut Vec<BarAction>, label: &str, act: ServicesAction) {
    if ui.button(label).clicked() {
        actions.push(BarAction::Service(act));
        ui.close();
    }
}

/// The chosen picture, or the icon the script has in the sidebar, or its type.
fn paint_button_icon(
    ui: &Ui,
    rect: Rect,
    texture: Option<TextureId>,
    svc: &DevServiceConfig,
    p: &Palette,
) {
    if let Some(texture) = texture {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter()
            .image(texture, rect, uv, egui::Color32::WHITE);
    } else if let Some(icon) = widgets::service_icon_to_icon(svc.icon) {
        widgets::paint_icon(ui.painter(), rect.shrink(2.0), icon, color_rgb(svc.color));
    } else {
        let runner = services::effective_runner(svc);
        let color = runner_accent(runner, p);
        ui.painter()
            .rect_filled(rect, Radius::MD, color.gamma_multiply(0.16));
        let badge = runner.badge();
        let size: f32 = if badge.len() > 3 { 6.5 } else { 8.0 };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            badge,
            FontId::new(size, semibold(size).family),
            color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(buttons: &[BarButton]) -> String {
        buttons.iter().map(|b| b.service_id.as_str()).collect()
    }

    fn strings(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn buttons_are_inserted_and_moved() {
        let mut bar = Vec::new();
        insert_services(&mut bar, &strings(&["a", "b", "c"]), 0);
        assert_eq!(ids(&bar), "abc");
        move_button(&mut bar, 0, 3);
        assert_eq!(ids(&bar), "bca");
        move_button(&mut bar, 2, 0);
        assert_eq!(ids(&bar), "abc");
        // Dragging one already there moves it, keeping its settings.
        bar[0].label = "kept".into();
        insert_services(&mut bar, &strings(&["a"]), 3);
        assert_eq!(ids(&bar), "bca");
        assert_eq!(bar[2].label, "kept");
        insert_services(&mut bar, &strings(&["c", "d"]), 0);
        assert_eq!(ids(&bar), "cdba");
    }

    #[test]
    fn script_path_finds_the_file_or_folder() {
        let dir = std::env::temp_dir().join(format!("nr-bar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("start.bat"), "").unwrap();
        let mut svc = DevServiceConfig {
            working_dir: dir.display().to_string(),
            ..Default::default()
        };
        let file = dir.join("start.bat").display().to_string();
        for command in ["start.bat", r".\start.bat", "call \"start.bat\" --x"] {
            svc.command = command.into();
            assert_eq!(script_path(&svc), file, "{command}");
        }
        svc.command = "npm run dev".into();
        assert_eq!(script_path(&svc), svc.working_dir);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// The whole window drawn without a screen, driven by made up mouse events.
#[cfg(test)]
mod window_tests {
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, pos2, vec2};

    use super::*;
    use crate::NightRunApp;

    struct Window {
        ctx: egui::Context,
        app: NightRunApp,
        texts: Vec<(String, Pos2)>,
        time: f64,
    }

    impl Window {
        fn frame(&mut self, events: Vec<Event>) {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
                events,
                time: Some(self.time),
                ..Default::default()
            };
            self.time += 1.0 / 60.0;
            let app = &mut self.app;
            let mut out = self.ctx.run_ui(input, |ui| app.frame(ui));
            out.textures_delta.clear();
            self.texts = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some((
                        t.galley.text().to_string(),
                        t.pos + t.galley.size() / 2.0,
                    )),
                    _ => None,
                })
                .collect();
        }

        fn mouse(&mut self, pos: Pos2, button: PointerButton, pressed: Option<bool>) {
            let mut events = vec![Event::PointerMoved(pos)];
            if let Some(pressed) = pressed {
                events.push(Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: Modifiers::default(),
                });
            }
            self.frame(events);
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            let b = PointerButton::Primary;
            self.mouse(from, b, None);
            self.mouse(from, b, Some(true));
            self.mouse(from.lerp(to, 0.5), b, None);
            self.mouse(to, b, None);
            self.mouse(to, b, Some(false));
            self.frame(Vec::new());
        }

        fn click(&mut self, at: Pos2, button: PointerButton) {
            self.mouse(at, button, None);
            self.mouse(at, button, Some(true));
            self.mouse(at, button, Some(false));
            self.frame(Vec::new());
            self.frame(Vec::new());
        }

        /// The first text drawn which reads `wanted`: the sidebar comes before
        /// the workbench.
        fn text(&self, wanted: &str) -> Pos2 {
            self.texts
                .iter()
                .find(|(t, _)| t == wanted)
                .unwrap_or_else(|| panic!("{wanted} is not on screen"))
                .1
        }

        fn button(&self, id: &str) -> Pos2 {
            self.ctx
                .read_response(egui::Id::unique(("bar-button", id)))
                .expect("button is drawn")
                .rect
                .center()
        }

        fn order(&self) -> Vec<&str> {
            self.app.button_bar.buttons.iter().map(|b| b.service_id.as_str()).collect()
        }
    }

    #[test]
    fn button_bar_takes_the_mouse() {
        let root = std::env::temp_dir().join(format!("nr-bar-window-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let services: Vec<DevServiceConfig> = ["alpha", "beta"]
            .iter()
            .map(|name| DevServiceConfig {
                id: name.to_string(),
                name: name.to_string(),
                command: "start.bat".into(),
                group: "pg".into(),
                ..Default::default()
            })
            .collect();
        config::write_json_to(&root, config::SERVICES_FILE, &services).unwrap();
        // SAFETY: no other test of this crate reads or writes the variable.
        unsafe { std::env::set_var("NIGHTRUN_CONFIG_DIR", &root) };

        let ctx = egui::Context::default();
        let app = NightRunApp::new(&ctx);
        let mut w = Window {
            ctx,
            app,
            texts: Vec::new(),
            time: 0.0,
        };
        for _ in 0..3 {
            w.frame(Vec::new());
        }
        let hint = w.text("Drag scripts here");
        let (alpha, beta) = (w.text("alpha"), w.text("beta"));

        w.drag(alpha, hint);
        w.drag(beta, pos2(hint.x + 300.0, hint.y));
        assert_eq!(w.order(), ["alpha", "beta"]);
        assert!(root.join(FILE).is_file());

        w.frame(Vec::new());
        let (first, second) = (w.button("alpha"), w.button("beta"));
        w.drag(second, first - vec2(8.0, 0.0));
        assert_eq!(w.order(), ["beta", "alpha"]);

        // Show in Sidebar opens the collapsed group and clears the filters.
        w.app.services_ui.view.collapsed_groups.insert("pg".into());
        w.app.services_ui.view.running_only = true;
        w.frame(Vec::new());
        let at = w.button("alpha");
        w.click(at, PointerButton::Secondary);
        let item = w.text("Show in Sidebar");
        w.click(item, PointerButton::Primary);
        assert_eq!(w.app.services_ui.selected_id.as_deref(), Some("alpha"));
        assert!(!w.app.services_ui.view.collapsed_groups.contains("pg"));
        assert!(!w.app.services_ui.view.running_only);

        w.click(at, PointerButton::Secondary);
        let item = w.text("Icon & Text…");
        w.click(item, PointerButton::Primary);
        assert!(w.app.button_bar.editing());
        let ok = w.text("OK");
        w.click(ok, PointerButton::Primary);
        assert!(!w.app.button_bar.editing());

        let at = w.button("alpha");
        w.click(at, PointerButton::Secondary);
        let item = w.text("Remove from Bar");
        w.click(item, PointerButton::Primary);
        assert_eq!(w.order(), ["beta"]);
        assert_eq!(w.app.services.len(), 2);

        std::fs::remove_dir_all(root).unwrap();
    }
}
