//! Painted widgets, crisp vector icons, sparklines, badges, and text highlight helpers.
use crate::fonts::semibold;
use crate::theme::{FILTER_ACTIVE, Palette, Radius, TextSize};
use egui::text::{LayoutJob, TextFormat};
use egui::{
    Color32, CursorIcon, FontId, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind,
    Ui, pos2, vec2,
};

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub enum Icon {
    Plus,
    Close,
    Refresh,
    Search,
    Check,
    Sun,
    Moon,
    ThemeSystem,
    Theme,
    Settings,
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    ChevronUp,
    Terminal,
    Link,
    Play,
    Stop,
    Restart,
    Trash,
    Download,
    Folder,
    Info,
    Copy,
    Pin,
    PinFilled,
    Network,
    Globe,
    Server,
    Activity,
    Pause,
    Kill,
    SidebarRight,
    Command,
    Filter,
    Shield,
    FolderPlus,
    Sort,
    ExpandAll,
    CollapseAll,
    More,
    Alert,
    Edit,
    Database,
    Cpu,
    Mobile,
    Bolt,
    Package,
    Bug,
    Rocket,
    Layers,
    MiniHud,
    Plug,
    Eye,
    EyeOff,
}

/// Map a configurable `ServiceIcon` to a vector `Icon`, or `None` for the default.
pub fn service_icon_to_icon(icon: nightrun_core::model::ServiceIcon) -> Option<Icon> {
    use nightrun_core::model::ServiceIcon;
    match icon {
        ServiceIcon::None => None,
        ServiceIcon::Globe => Some(Icon::Globe),
        ServiceIcon::Server => Some(Icon::Server),
        ServiceIcon::Database => Some(Icon::Database),
        ServiceIcon::Terminal => Some(Icon::Terminal),
        ServiceIcon::Cpu => Some(Icon::Cpu),
        ServiceIcon::Mobile => Some(Icon::Mobile),
        ServiceIcon::Bolt => Some(Icon::Bolt),
        ServiceIcon::Package => Some(Icon::Package),
        ServiceIcon::Bug => Some(Icon::Bug),
        ServiceIcon::Rocket => Some(Icon::Rocket),
        ServiceIcon::Shield => Some(Icon::Shield),
        ServiceIcon::Layers => Some(Icon::Layers),
    }
}

/// Paint a crisp 16x16 vector icon centered in `rect`.
pub fn paint_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let s = Stroke::new(1.4, color);
    let thin = Stroke::new(1.2, color);
    let at = |x: f32, y: f32| pos2(c.x + x, c.y + y);
    let line = |points: &[(f32, f32)]| {
        painter.add(Shape::line(points.iter().map(|&(x, y)| at(x, y)).collect(), s));
    };
    let arc = |cx: f32, cy: f32, radius: f32, from: f32, to: f32| {
        let points: Vec<Pos2> = (0..=24)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / 24.0).to_radians();
                at(cx + radius * a.cos(), cy + radius * a.sin())
            })
            .collect();
        painter.add(Shape::line(points, s));
    };

    match icon {
        Icon::Plus => {
            line(&[(-4.5, 0.0), (4.5, 0.0)]);
            line(&[(0.0, -4.5), (0.0, 4.5)]);
        }
        Icon::Close => {
            line(&[(-3.8, -3.8), (3.8, 3.8)]);
            line(&[(3.8, -3.8), (-3.8, 3.8)]);
        }
        Icon::Refresh => {
            arc(0.0, 0.0, 4.8, -30.0, 270.0);
            line(&[(4.5, -5.8), (4.5, -2.0), (0.8, -2.0)]);
        }
        Icon::Search => {
            painter.circle_stroke(at(-1.2, -1.2), 3.8, s);
            line(&[(1.6, 1.6), (5.0, 5.0)]);
        }
        Icon::Check => {
            line(&[(-4.2, 0.4), (-1.2, 3.4), (4.5, -3.2)]);
        }
        Icon::Sun => {
            painter.circle_stroke(c, 2.8, s);
            for i in 0..8 {
                let a = (45.0 * i as f32).to_radians();
                line(&[
                    (4.8 * a.cos(), 4.8 * a.sin()),
                    (6.6 * a.cos(), 6.6 * a.sin()),
                ]);
            }
        }
        Icon::Moon => {
            arc(0.0, 0.0, 5.2, 20.0, 250.0);
            arc(3.4, -3.4, 4.8, 66.0, 204.0);
        }
        Icon::ThemeSystem => {
            let r = 5.5;
            painter.circle_stroke(c, r, s);
            let half: Vec<Pos2> = (0..=16)
                .map(|i| {
                    let a = (90.0 + 180.0 * i as f32 / 16.0).to_radians();
                    at(r * a.cos(), r * a.sin())
                })
                .collect();
            painter.add(Shape::convex_polygon(half, color, Stroke::NONE));
        }
        Icon::Theme => {
            painter.circle_stroke(c, 5.2, thin);
            painter.circle_filled(at(-1.8, -1.8), 1.1, color);
            painter.circle_filled(at(2.0, -1.6), 1.1, color);
            painter.circle_filled(at(-2.2, 1.8), 1.1, color);
            painter.circle_filled(at(1.8, 2.0), 1.5, color);
        }
        Icon::Settings => {
            painter.circle_stroke(c, 2.4, thin);
            painter.circle_stroke(c, 4.5, Stroke::new(1.0, color.gamma_multiply(0.7)));
            for i in 0..8 {
                let a = (45.0 * i as f32).to_radians();
                line(&[
                    (4.6 * a.cos(), 4.6 * a.sin()),
                    (6.3 * a.cos(), 6.3 * a.sin()),
                ]);
            }
        }
        Icon::ChevronLeft => line(&[(2.0, -4.0), (-2.0, 0.0), (2.0, 4.0)]),
        Icon::ChevronRight => line(&[(-2.0, -4.0), (2.0, 0.0), (-2.0, 4.0)]),
        Icon::ChevronDown => line(&[(-3.6, -1.8), (0.0, 2.0), (3.6, -1.8)]),
        Icon::ChevronUp => line(&[(-3.6, 1.8), (0.0, -2.0), (3.6, 1.8)]),
        Icon::Terminal => {
            painter.rect_stroke(
                Rect::from_min_max(at(-5.5, -4.5), at(5.5, 4.5)),
                1.5,
                thin,
                StrokeKind::Middle,
            );
            line(&[(-3.0, -1.6), (-0.8, 0.0), (-3.0, 1.6)]);
            line(&[(0.5, 1.8), (3.2, 1.8)]);
        }
        Icon::Link => {
            arc(-2.0, 1.6, 2.6, 45.0, 225.0);
            arc(2.0, -1.6, 2.6, -135.0, 45.0);
            line(&[(-1.2, 0.8), (1.2, -0.8)]);
        }
        Icon::Play => {
            painter.add(Shape::convex_polygon(
                vec![at(-3.2, -4.8), at(4.8, 0.0), at(-3.2, 4.8)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Stop => {
            painter.rect_filled(
                Rect::from_center_size(c, vec2(8.0, 8.0)),
                1.2,
                color,
            );
        }
        Icon::Restart => {
            arc(0.0, 0.0, 4.5, -20.0, 250.0);
            line(&[(4.2, -4.8), (4.2, -1.2), (0.8, -1.2)]);
        }
        Icon::Trash => {
            line(&[(-4.8, -3.5), (4.8, -3.5)]);
            line(&[(-1.8, -5.2), (1.8, -5.2)]);
            painter.rect_stroke(
                Rect::from_min_max(at(-3.5, -3.5), at(3.5, 5.0)),
                1.0,
                thin,
                StrokeKind::Middle,
            );
            line(&[(-1.2, -1.2), (-1.2, 3.0)]);
            line(&[(1.2, -1.2), (1.2, 3.0)]);
        }
        Icon::Download => {
            line(&[(0.0, -5.0), (0.0, 2.2)]);
            line(&[(-3.2, -0.8), (0.0, 2.6), (3.2, -0.8)]);
            line(&[(-5.0, 5.0), (5.0, 5.0)]);
        }
        Icon::Folder => {
            painter.add(Shape::closed_line(
                vec![
                    at(-5.2, -3.5),
                    at(-1.2, -3.5),
                    at(0.2, -1.8),
                    at(5.2, -1.8),
                    at(5.2, 4.5),
                    at(-5.2, 4.5),
                ],
                thin,
            ));
        }
        Icon::Info => {
            painter.circle_stroke(c, 5.4, thin);
            painter.circle_filled(at(0.0, -2.6), 0.9, color);
            line(&[(0.0, -0.6), (0.0, 3.2)]);
        }
        Icon::Copy => {
            painter.rect_stroke(
                Rect::from_min_max(at(-2.2, -2.2), at(4.5, 4.5)),
                1.2,
                thin,
                StrokeKind::Middle,
            );
            line(&[(-4.5, 2.0), (-4.5, -4.5), (2.0, -4.5)]);
        }
        Icon::Eye | Icon::EyeOff => {
            arc(0.0, 4.0, 6.8, 220.0, 320.0);
            arc(0.0, -4.0, 6.8, 40.0, 140.0);
            painter.circle_filled(c, 1.8, color);
            if matches!(icon, Icon::EyeOff) {
                line(&[(-4.8, 4.8), (4.8, -4.8)]);
            }
        }
        Icon::Pin => {
            line(&[(-2.5, -4.5), (2.5, -4.5)]);
            line(&[(-1.8, -4.5), (-2.8, 0.5), (2.8, 0.5), (1.8, -4.5)]);
            line(&[(0.0, 0.5), (0.0, 5.2)]);
        }
        Icon::PinFilled => {
            painter.add(Shape::convex_polygon(
                vec![at(-2.0, -4.5), at(2.0, -4.5), at(3.0, 0.8), at(-3.0, 0.8)],
                color,
                Stroke::NONE,
            ));
            line(&[(0.0, 0.8), (0.0, 5.2)]);
        }
        Icon::Network => {
            painter.circle_stroke(c, 2.0, thin);
            painter.circle_filled(at(0.0, -4.8), 1.4, color);
            painter.circle_filled(at(4.4, 3.6), 1.4, color);
            painter.circle_filled(at(-4.4, 3.6), 1.4, color);
            line(&[(0.0, -3.4), (0.0, -2.0)]);
            line(&[(3.2, 2.6), (1.6, 1.4)]);
            line(&[(-3.2, 2.6), (-1.6, 1.4)]);
        }
        Icon::Globe => {
            painter.circle_stroke(c, 5.2, thin);
            line(&[(-5.0, 0.0), (5.0, 0.0)]);
            painter.add(Shape::ellipse_stroke(c, vec2(2.4, 5.2), Stroke::new(1.0, color)));
        }
        Icon::Server => {
            painter.rect_stroke(
                Rect::from_min_max(at(-5.2, -4.8), at(5.2, -0.5)),
                1.2,
                thin,
                StrokeKind::Middle,
            );
            painter.rect_stroke(
                Rect::from_min_max(at(-5.2, 0.8), at(5.2, 5.1)),
                1.2,
                thin,
                StrokeKind::Middle,
            );
            painter.circle_filled(at(2.8, -2.6), 0.9, color);
            painter.circle_filled(at(2.8, 3.0), 0.9, color);
        }
        Icon::Activity => {
            line(&[(-5.6, 0.5), (-3.0, 0.5), (-1.4, -4.2), (1.4, 4.4), (3.0, 0.5), (5.6, 0.5)]);
        }
        Icon::Pause => {
            line(&[(-2.4, -4.2), (-2.4, 4.2)]);
            line(&[(2.4, -4.2), (2.4, 4.2)]);
        }
        Icon::Kill => {
            painter.circle_stroke(c, 4.8, thin);
            line(&[(0.0, -6.0), (0.0, -1.0)]);
            line(&[(-2.2, 1.2), (2.2, 3.6)]);
            line(&[(2.2, 1.2), (-2.2, 3.6)]);
        }
        Icon::SidebarRight => {
            painter.rect_stroke(
                Rect::from_min_max(at(-5.2, -4.4), at(5.2, 4.4)),
                1.3,
                thin,
                StrokeKind::Middle,
            );
            line(&[(1.6, -4.4), (1.6, 4.4)]);
        }
        Icon::Command => {
            painter.rect_stroke(
                Rect::from_min_max(at(-5.2, -4.4), at(5.2, 4.4)),
                1.3,
                thin,
                StrokeKind::Middle,
            );
            line(&[(-2.2, -1.8), (0.0, 0.0), (-2.2, 1.8)]);
            line(&[(0.8, 1.8), (3.2, 1.8)]);
        }
        Icon::Filter => {
            painter.add(Shape::closed_line(
                vec![
                    at(-5.0, -4.0),
                    at(5.0, -4.0),
                    at(1.2, 0.5),
                    at(1.2, 4.5),
                    at(-1.2, 3.5),
                    at(-1.2, 0.5),
                ],
                thin,
            ));
        }
        Icon::Shield => {
            painter.add(Shape::closed_line(
                vec![
                    at(0.0, -5.2),
                    at(4.4, -3.4),
                    at(4.0, 1.4),
                    at(0.0, 5.2),
                    at(-4.0, 1.4),
                    at(-4.4, -3.4),
                ],
                thin,
            ));
        }
        Icon::FolderPlus => {
            painter.add(Shape::closed_line(
                vec![
                    at(-5.2, -3.5),
                    at(-1.2, -3.5),
                    at(0.2, -1.8),
                    at(5.2, -1.8),
                    at(5.2, 4.5),
                    at(-5.2, 4.5),
                ],
                thin,
            ));
            line(&[(0.0, -0.3), (0.0, 2.9)]);
            line(&[(-1.6, 1.3), (1.6, 1.3)]);
        }
        Icon::Sort => {
            line(&[(-2.4, 4.5), (-2.4, -4.2)]);
            line(&[(-4.4, -2.2), (-2.4, -4.2), (-0.4, -2.2)]);
            line(&[(2.4, -4.5), (2.4, 4.2)]);
            line(&[(0.4, 2.2), (2.4, 4.2), (4.4, 2.2)]);
        }
        Icon::ExpandAll => {
            line(&[(-3.2, -1.6), (0.0, -4.6), (3.2, -1.6)]);
            line(&[(-3.2, 1.6), (0.0, 4.6), (3.2, 1.6)]);
        }
        Icon::CollapseAll => {
            line(&[(-3.2, -4.6), (0.0, -1.6), (3.2, -4.6)]);
            line(&[(-3.2, 4.6), (0.0, 1.6), (3.2, 4.6)]);
        }
        Icon::More => {
            painter.circle_filled(at(-4.0, 0.0), 1.15, color);
            painter.circle_filled(at(0.0, 0.0), 1.15, color);
            painter.circle_filled(at(4.0, 0.0), 1.15, color);
        }
        Icon::Alert => {
            painter.add(Shape::closed_line(
                vec![at(0.0, -5.0), at(5.2, 4.2), at(-5.2, 4.2)],
                thin,
            ));
            line(&[(0.0, -1.5), (0.0, 1.2)]);
            painter.circle_filled(at(0.0, 2.8), 0.75, color);
        }
        Icon::Edit => {
            line(&[(-4.2, 4.2), (-1.4, 3.6), (4.2, -2.0), (2.0, -4.2), (-3.6, 1.4), (-4.2, 4.2)]);
        }
        Icon::Database => {
            // Cylinder top ellipse (approximated) + sides + bottom arc
            let rx = 4.6_f32;
            let ry = 1.8_f32;
            let top: Vec<Pos2> = (0..=20)
                .map(|i| {
                    let a = (i as f32 / 20.0) * std::f32::consts::TAU;
                    at(rx * a.cos(), -3.4 + ry * a.sin())
                })
                .collect();
            painter.add(Shape::line(top, thin));
            let mid: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let a = (i as f32 / 12.0) * std::f32::consts::PI;
                    at(rx * a.cos(), 0.0 + ry * a.sin())
                })
                .collect();
            painter.add(Shape::line(mid, thin));
            let bot: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let a = (i as f32 / 12.0) * std::f32::consts::PI;
                    at(rx * a.cos(), 3.4 + ry * a.sin())
                })
                .collect();
            painter.add(Shape::line(bot, thin));
            line(&[(-rx, -3.4), (-rx, 3.4)]);
            line(&[(rx, -3.4), (rx, 3.4)]);
        }
        Icon::Cpu => {
            painter.rect_stroke(
                Rect::from_center_size(c, vec2(6.4, 6.4)),
                1.0,
                thin,
                StrokeKind::Middle,
            );
            painter.rect_filled(Rect::from_center_size(c, vec2(2.6, 2.6)), 0.5, color);
            for d in [-2.0_f32, 0.0, 2.0] {
                line(&[(d, -3.2), (d, -5.2)]);
                line(&[(d, 3.2), (d, 5.2)]);
                line(&[(-3.2, d), (-5.2, d)]);
                line(&[(3.2, d), (5.2, d)]);
            }
        }
        Icon::Mobile => {
            painter.rect_stroke(
                Rect::from_center_size(c, vec2(6.4, 10.6)),
                1.4,
                thin,
                StrokeKind::Middle,
            );
            line(&[(-1.4, -3.6), (1.4, -3.6)]);
            painter.circle_filled(at(0.0, 3.7), 0.7, color);
        }
        Icon::Bolt => {
            painter.add(Shape::closed_line(
                vec![
                    at(0.8, -5.4),
                    at(-4.0, 0.6),
                    at(-0.2, 0.6),
                    at(-1.2, 5.4),
                    at(4.2, -1.0),
                    at(0.2, -1.0),
                ],
                thin,
            ));
        }
        Icon::Package => {
            painter.add(Shape::closed_line(
                vec![
                    at(0.0, -5.2),
                    at(4.8, -2.6),
                    at(4.8, 2.6),
                    at(0.0, 5.2),
                    at(-4.8, 2.6),
                    at(-4.8, -2.6),
                ],
                thin,
            ));
            line(&[(-4.8, -2.6), (0.0, 0.0), (4.8, -2.6)]);
            line(&[(0.0, 0.0), (0.0, 5.2)]);
        }
        Icon::Bug => {
            painter.circle_stroke(at(0.0, 0.8), 3.3, thin);
            line(&[(-1.6, -2.2), (-2.6, -4.4)]);
            line(&[(1.6, -2.2), (2.6, -4.4)]);
            line(&[(-3.3, 0.2), (-5.2, -0.4)]);
            line(&[(3.3, 0.2), (5.2, -0.4)]);
            line(&[(-3.3, 2.0), (-5.2, 3.0)]);
            line(&[(3.3, 2.0), (5.2, 3.0)]);
            line(&[(0.0, -2.4), (0.0, 4.0)]);
        }
        Icon::Rocket => {
            painter.add(Shape::closed_line(
                vec![
                    at(4.2, -4.4),
                    at(3.6, -0.2),
                    at(0.2, 3.2),
                    at(-3.2, -0.2),
                    at(0.2, -3.6),
                ],
                thin,
            ));
            painter.circle_stroke(at(1.4, -1.6), 1.0, thin);
            line(&[(-1.6, 1.6), (-4.2, 4.2)]);
            line(&[(-2.8, 0.2), (-4.8, 0.8)]);
            line(&[(-0.2, 2.8), (-0.8, 4.8)]);
        }
        Icon::Layers => {
            painter.add(Shape::closed_line(
                vec![at(0.0, -4.8), at(5.2, -2.0), at(0.0, 0.8), at(-5.2, -2.0)],
                thin,
            ));
            line(&[(-5.2, 1.0), (0.0, 3.6), (5.2, 1.0)]);
            line(&[(-5.2, 3.2), (0.0, 5.6), (5.2, 3.2)]);
        }
        Icon::MiniHud => {
            // Picture-in-picture icon: outer frame + tiny solid floating badge in bottom-right.
            painter.rect_stroke(
                Rect::from_center_size(c, vec2(11.0, 9.0)),
                1.5,
                thin,
                StrokeKind::Inside,
            );
            painter.rect_filled(
                Rect::from_min_max(at(0.2, -0.2), at(4.4, 3.4)),
                1.0,
                color,
            );
        }
        Icon::Plug => {
            // Two prongs
            line(&[(-1.8, -5.0), (-1.8, -1.8)]);
            line(&[(1.8, -5.0), (1.8, -1.8)]);
            // Shoulder + rounded plug body
            line(&[(-3.8, -1.8), (3.8, -1.8)]);
            painter.rect_filled(
                Rect::from_min_max(at(-3.2, -1.8), at(3.2, 1.6)),
                egui::CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 3,
                    se: 3,
                },
                color,
            );
            // Cord stem
            line(&[(0.0, 1.6), (0.0, 5.0)]);
        }
    }
}

pub trait Pointer {
    fn pointer(self) -> Self;
}

impl Pointer for Response {
    fn pointer(self) -> Self {
        self.on_hover_cursor(CursorIcon::PointingHand)
    }
}

pub fn icon_button(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    icon_button_tinted(ui, icon, tooltip, None, false)
}

pub fn icon_button_tinted(
    ui: &mut Ui,
    icon: Icon,
    tooltip: &str,
    tint: Option<Color32>,
    active: bool,
) -> Response {
    let p = Palette::of(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    if response.hovered() || active {
        let fill = if active { p.selected } else { p.hover };
        ui.painter().rect_filled(rect, Radius::MD, fill);
    }
    let color = tint.unwrap_or(if active { p.accent } else { p.text_dim });
    paint_icon(ui.painter(), rect, icon, color);
    response.on_hover_text(tooltip).pointer()
}

pub fn icon_button_sized(ui: &mut Ui, icon: Icon, tooltip: &str, size: f32) -> Response {
    let p = Palette::of(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, Radius::SM, p.hover);
    }
    paint_icon(
        ui.painter(),
        rect,
        icon,
        if response.hovered() { p.text } else { p.text_dim },
    );
    response.on_hover_text(tooltip).pointer()
}

pub fn icon_text_button(ui: &mut Ui, icon: Icon, text: &str, active: bool) -> Response {
    let p = Palette::of(ui);
    let font = FontId::proportional(TextSize::SM);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, if active { p.accent } else { p.text });
    let w = 26.0 + galley.size().x + 10.0;
    let (rect, response) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
    let fill = if active {
        p.selected
    } else if response.hovered() {
        p.hover
    } else {
        p.control
    };
    let stroke = if active {
        Stroke::new(1.0, p.accent.gamma_multiply(0.7))
    } else {
        Stroke::new(1.0, p.border)
    };
    ui.painter().rect(rect, Radius::MD, fill, stroke, StrokeKind::Inside);
    let icon_rect = Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), vec2(14.0, 14.0));
    paint_icon(ui.painter(), icon_rect, icon, if active { p.accent } else { p.text_dim });
    ui.painter().galley(
        pos2(rect.left() + 26.0, rect.center().y - galley.size().y / 2.0),
        galley,
        if active { p.accent } else { p.text },
    );
    response.pointer()
}

pub fn primary_button(ui: &mut Ui, icon: Option<Icon>, text: &str) -> Response {
    let p = Palette::of(ui);
    filled_button(ui, icon, text, p.accent_fill)
}

pub fn filled_button(ui: &mut Ui, icon: Option<Icon>, text: &str, fill_color: Color32) -> Response {
    let fg = crate::theme::contrasting_fg(fill_color);
    let font = semibold(TextSize::SM);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, fg);
    let icon_w = if icon.is_some() { 18.0 } else { 0.0 };
    let w = (galley.size().x + icon_w + 20.0).max(58.0);
    let (rect, response) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
    let bg = if response.hovered() {
        Color32::from_rgb(
            fill_color.r().saturating_add(14),
            fill_color.g().saturating_add(14),
            fill_color.b().saturating_add(14),
        )
    } else {
        fill_color
    };
    ui.painter().rect_filled(rect, Radius::MD, bg);
    let mut x = rect.left() + (rect.width() - (galley.size().x + icon_w)) / 2.0;
    if let Some(ic) = icon {
        paint_icon(
            ui.painter(),
            Rect::from_center_size(pos2(x + 6.0, rect.center().y), vec2(14.0, 14.0)),
            ic,
            fg,
        );
        x += 18.0;
    }
    ui.painter().galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, fg);
    response.pointer()
}

pub fn hline(ui: &mut Ui) {
    let p = Palette::of(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [pos2(rect.left(), rect.center().y), pos2(rect.right(), rect.center().y)],
        Stroke::new(1.0, p.border),
    );
}

pub fn section_label(ui: &mut Ui, title: &str) {
    let p = Palette::of(ui);
    ui.label(
        egui::RichText::new(title)
            .font(semibold(TextSize::XS))
            .color(p.text_dim),
    );
}

pub fn segmented<T: Copy + PartialEq>(ui: &mut Ui, current: T, items: &[(T, &str)]) -> Option<T> {
    let p = Palette::of(ui);
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for &(val, label) in items {
            let active = val == current;
            let font = if active { semibold(TextSize::XS) } else { FontId::proportional(TextSize::XS) };
            let fg = if active { p.accent } else { p.text_dim };
            let galley = ui.painter().layout_no_wrap(label.to_owned(), font, fg);
            let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 14.0, 22.0), Sense::click());
            let fill = if active {
                p.selected
            } else if resp.hovered() {
                p.hover
            } else {
                p.control
            };
            let stroke = if active {
                Stroke::new(1.0, p.accent.gamma_multiply(0.7))
            } else {
                Stroke::new(1.0, p.border)
            };
            ui.painter().rect(rect, Radius::SM, fill, stroke, StrokeKind::Inside);
            ui.painter().galley(
                pos2(rect.center().x - galley.size().x / 2.0, rect.center().y - galley.size().y / 2.0),
                galley,
                fg,
            );
            if resp.pointer().clicked() {
                picked = Some(val);
            }
        }
    });
    picked
}

/// Toggleable filter chip pill.
pub fn filter_chip(ui: &mut Ui, label: &str, active: bool, accent: Option<Color32>) -> Response {
    let p = Palette::of(ui);
    let ac = accent.unwrap_or(p.accent);
    let fg = if active { ac } else { p.text_dim };
    let font = if active { semibold(TextSize::XS) } else { FontId::proportional(TextSize::XS) };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, fg);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 16.0, 22.0), Sense::click());
    let fill = if active {
        ac.gamma_multiply(0.16)
    } else if resp.hovered() {
        p.hover
    } else {
        p.control
    };
    let stroke = if active {
        Stroke::new(1.0, ac.gamma_multiply(0.65))
    } else {
        Stroke::new(1.0, p.border)
    };
    ui.painter().rect(rect, 11.0, fill, stroke, StrokeKind::Inside);
    ui.painter().galley(
        pos2(rect.center().x - galley.size().x / 2.0, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    resp.pointer()
}

/// Compact rounded badge pill drawn directly onto a painter or UI.
pub fn paint_badge(painter: &Painter, pos: Pos2, text: &str, bg: Color32, fg: Color32) -> f32 {
    let galley = painter.layout_no_wrap(text.to_owned(), semibold(10.0), fg);
    let w = galley.size().x + 10.0;
    let h = 16.0;
    let rect = Rect::from_min_size(pos2(pos.x, pos.y - h / 2.0), vec2(w, h));
    painter.rect_filled(rect, 4.0, bg);
    painter.galley(
        pos2(rect.center().x - galley.size().x / 2.0, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    w
}

/// Single-line text edit with an inline clear (`×`) button when non-empty.
pub fn clearable_text_edit(
    ui: &mut Ui,
    text: &mut String,
    width: Option<f32>,
    configure: impl FnOnce(egui::TextEdit<'_>) -> egui::TextEdit<'_>,
) -> Response {
    let w = match width {
        Some(f) if f.is_infinite() => ui.available_width().max(60.0),
        Some(f) => f,
        None => 220.0,
    };
    let mut te = egui::TextEdit::singleline(text).desired_width(w);
    te = configure(te);
    let mut resp = ui.add(te);
    if !text.trim().is_empty() {
        ui.painter().rect_stroke(
            resp.rect.expand(1.5),
            Radius::MD + 1.5,
            Stroke::new(3.0, FILTER_ACTIVE.gamma_multiply(0.28)),
            StrokeKind::Middle,
        );
        ui.painter().rect_stroke(
            resp.rect,
            Radius::MD,
            Stroke::new(2.0, FILTER_ACTIVE),
            StrokeKind::Middle,
        );
    }
    if !text.is_empty() {
        let x_rect = Rect::from_center_size(
            pos2(resp.rect.right() - 12.0, resp.rect.center().y),
            vec2(16.0, 16.0),
        );
        let x_resp = ui.interact(x_rect, resp.id.with("clear_x"), Sense::click());
        let p = Palette::of(ui);
        paint_icon(
            ui.painter(),
            x_rect.shrink(3.0),
            Icon::Close,
            if x_resp.hovered() { p.text } else { p.text_dim },
        );
        if x_resp.pointer().clicked() {
            text.clear();
            resp.mark_changed();
        }
    }
    resp
}

/// Label with matched fuzzy search character indices highlighted.
pub fn marked(label: &str, marks: &[usize], font: FontId, p: &Palette) -> LayoutJob {
    let mut job = LayoutJob::default();
    let plain = TextFormat::simple(font.clone(), p.text);
    let mut hit = TextFormat::simple(semibold(font.size), p.accent);
    hit.background = p.accent.gamma_multiply(0.14);
    let mut run = String::new();
    let mut run_marked = false;
    for (i, c) in label.chars().enumerate() {
        let is_marked = marks.binary_search(&i).is_ok();
        if is_marked != run_marked && !run.is_empty() {
            let format = if run_marked { &hit } else { &plain };
            job.append(&std::mem::take(&mut run), 0.0, format.clone());
        }
        run_marked = is_marked;
        run.push(c);
    }
    job.append(&run, 0.0, if run_marked { hit } else { plain });
    job
}

/// Draws a sleek mini sparkline chart inside `rect`.
pub fn sparkline(ui: &mut Ui, values: &[f32], max_hint: f32, color: Color32, height: f32) {
    let p = Palette::of(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter().rect(rect, Radius::SM, p.bg, Stroke::new(1.0, p.border), StrokeKind::Inside);

    if values.len() < 2 {
        return;
    }
    let max_val = values
        .iter()
        .copied()
        .fold(max_hint.max(0.01), f32::max);
    let inner = rect.shrink(3.0);
    let step_x = inner.width() / (values.len() - 1) as f32;
    let pts: Vec<Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = inner.left() + i as f32 * step_x;
            let norm = (v / max_val).clamp(0.0, 1.0);
            let y = inner.bottom() - norm * inner.height();
            pos2(x, y)
        })
        .collect();

    // Subtle filled area under sparkline
    for win in pts.windows(2) {
        let poly = vec![
            win[0],
            win[1],
            pos2(win[1].x, inner.bottom()),
            pos2(win[0].x, inner.bottom()),
        ];
        ui.painter()
            .add(Shape::convex_polygon(poly, color.gamma_multiply(0.14), Stroke::NONE));
    }
    ui.painter().add(Shape::line(pts, Stroke::new(1.5, color)));
}

fn tab_scroll_style() -> egui::style::ScrollStyle {
    egui::style::ScrollStyle {
        bar_width: 3.0,
        floating_width: 3.0,
        handle_min_length: 20.0,
        bar_inner_margin: 0.0,
        bar_outer_margin: 1.0,
        floating_allocated_width: 0.0,
        ..egui::style::ScrollStyle::floating()
    }
}

fn paint_chevron(painter: &Painter, c: Pos2, direction: f32, color: Color32) {
    let dx = 2.5 * direction;
    let dy = 3.5;
    let stroke = Stroke::new(1.4, color);
    painter.line_segment([pos2(c.x - dx, c.y - dy), pos2(c.x + dx, c.y)], stroke);
    painter.line_segment([pos2(c.x + dx, c.y), pos2(c.x - dx, c.y + dy)], stroke);
}

/// Draw a compact 3-line list icon (`≡`) centered at `c`.
pub fn paint_split_icon(painter: &Painter, c: Pos2, color: Color32, split_active: bool) {
    let stroke = Stroke::new(1.25, color);
    let r = Rect::from_center_size(c, vec2(12.0, 10.0));
    if split_active {
        let right_half = Rect::from_min_max(pos2(c.x, r.top()), r.max);
        painter.rect_filled(
            right_half,
            egui::CornerRadius::same(1),
            color.gamma_multiply(0.28),
        );
    }
    painter.rect_stroke(
        r,
        egui::CornerRadius::same(2),
        stroke,
        egui::StrokeKind::Inside,
    );
    painter.line_segment([pos2(c.x, r.top() + 1.0), pos2(c.x, r.bottom() - 1.0)], stroke);
}

pub fn paint_list_icon(painter: &Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.3, color);
    for dy in [-3.0, 0.0, 3.0] {
        painter.line_segment(
            [pos2(c.x - 4.5, c.y + dy), pos2(c.x + 4.5, c.y + dy)],
            stroke,
        );
    }
}

/// Rounded tab strip with `<` `>` scroll buttons, mouse-wheel scrolling and a thin scrollbar
/// (ported from NightDB). Returns the visible viewport rect.
pub fn tab_strip(
    ui: &mut Ui,
    id_salt: &str,
    width: f32,
    tab_h: f32,
    add_tabs: impl FnOnce(&mut Ui),
) -> Rect {
    let p = Palette::of(ui);
    let ctx = ui.ctx().clone();
    let bar_radius = egui::CornerRadius::same(8);
    let button_w = 26.0;
    let scroll_step = 160.0;

    let (bar, _) = ui.allocate_exact_size(vec2(width, tab_h), Sense::hover());
    ui.painter().rect_filled(bar, bar_radius, p.panel_bg);

    let key = ui.make_persistent_id(id_salt);
    let content_key = key.with("content_w");
    let offset_x = ctx
        .data_mut(|d| d.get_temp::<egui::Id>(key))
        .and_then(|id| egui::scroll_area::State::load(&ctx, id))
        .map_or(0.0, |state| state.clamped_offset().x);
    let content_w: f32 = ctx.data_mut(|d| d.get_temp(content_key).unwrap_or(0.0));
    let viewport_w = (width - button_w * 2.0 - 2.0).max(40.0);

    let left = Rect::from_min_size(bar.min, vec2(button_w, tab_h));
    let right = Rect::from_min_size(
        pos2(bar.right() - button_w, bar.top()),
        vec2(button_w, tab_h),
    );
    let mut delta = 0.0;
    for (rect, direction, enabled) in [
        (left, -1.0_f32, offset_x > 0.5),
        (right, 1.0_f32, offset_x < (content_w - viewport_w).max(0.0) - 0.5),
    ] {
        let response = ui
            .interact(rect, key.with(("scroll", direction > 0.0)), Sense::click())
            .on_hover_cursor(if enabled {
                CursorIcon::PointingHand
            } else {
                CursorIcon::Default
            })
            .on_hover_text(if direction < 0.0 {
                "Scroll tabs left"
            } else {
                "Scroll tabs right"
            });
        let hovered = enabled && response.hovered();
        if hovered {
            let corners = if direction < 0.0 {
                egui::CornerRadius { nw: 8, sw: 8, ne: 0, se: 0 }
            } else {
                egui::CornerRadius { nw: 0, sw: 0, ne: 8, se: 8 }
            };
            ui.painter().rect_filled(rect, corners, p.hover);
        }
        let color = if !enabled {
            p.text_dim.gamma_multiply(0.35)
        } else if hovered {
            p.text
        } else {
            p.text_dim
        };
        paint_chevron(ui.painter(), rect.center(), direction, color);
        let edge = if direction < 0.0 { rect.right() } else { rect.left() };
        ui.painter()
            .vline(edge, bar.y_range(), Stroke::new(1.0, p.border));
        if enabled && response.clicked() {
            delta = -direction * scroll_step;
        }
    }

    let middle = Rect::from_min_size(
        pos2(left.right() + 1.0, bar.top() + 1.0),
        vec2(viewport_w, (tab_h - 2.0).max(1.0)),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(middle)
            .layout(egui::Layout::left_to_right(egui::Align::Min)),
    );
    child.set_clip_rect(middle.intersect(ui.clip_rect()));
    child.spacing_mut().scroll = tab_scroll_style();
    let output = egui::ScrollArea::horizontal()
        .id_salt(id_salt)
        .show(&mut child, |ui| {
            if delta != 0.0 {
                ui.scroll_with_delta(vec2(delta, 0.0));
            }
            if ui.rect_contains_pointer(middle) {
                let dy = ui.input(|i| i.smooth_scroll_delta.y);
                if dy.abs() > 0.0 {
                    ui.scroll_with_delta(vec2(dy, 0.0));
                }
            }
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                add_tabs(ui);
            });
        });
    ctx.data_mut(|d| {
        d.insert_temp(key, output.id);
        d.insert_temp(content_key, output.content_size.x);
    });

    ui.painter()
        .rect_stroke(bar, bar_radius, Stroke::new(1.0, p.border), StrokeKind::Inside);
    output.inner_rect
}
