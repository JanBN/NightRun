//! Session port activity history (newly opened & closed listening ports).
use crate::fonts::semibold;
use crate::theme::{Palette, Space, TextSize};
use crate::widgets::{self, Icon, Pointer as _};
use egui::{FontId, Frame, Margin, RichText, Stroke, Ui, vec2};
use nightports_core::model::{PortChangeEvent, PortChangeKind};

pub fn show(
    ui: &mut Ui,
    events: &[PortChangeEvent],
    filter_query: &mut String,
    dev_only: &mut bool,
    clear_requested: &mut bool,
) {
    let p = Palette::of(ui);

    Frame::new()
        .fill(p.panel_bg)
        .inner_margin(Margin::symmetric(12, 8))
        .stroke(Stroke::new(1.0, p.border))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                widgets::clearable_text_edit(ui, filter_query, Some(240.0), |te| {
                    te.hint_text("Filter port history…")
                });
                if widgets::filter_chip(ui, "Dev Only", *dev_only, Some(p.added)).clicked() {
                    *dev_only = !*dev_only;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::icon_button(ui, Icon::Trash, "Clear session history").clicked() {
                        *clear_requested = true;
                    }
                    ui.label(
                        RichText::new(format!("{} events", events.len()))
                            .size(TextSize::XS)
                            .color(p.text_dim),
                    );
                });
            });
        });

    let q = filter_query.trim().to_ascii_lowercase();
    let shown: Vec<&PortChangeEvent> = events
        .iter()
        .rev()
        .filter(|e| !*dev_only || e.is_dev)
        .filter(|e| {
            q.is_empty()
                || e.port.to_string().contains(&q)
                || e.process_name.to_ascii_lowercase().contains(&q)
                || e.cmdline.to_ascii_lowercase().contains(&q)
        })
        .collect();

    if shown.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(60.0);
            ui.label(
                RichText::new("No port changes recorded yet in this session.")
                    .font(semibold(TextSize::MD))
                    .color(p.text_dim),
            );
            ui.label(
                RichText::new("Start or stop a local server to see OPENED and CLOSED events here.")
                    .size(TextSize::SM)
                    .color(p.text_dim),
            );
        });
        return;
    }

    Frame::new().fill(p.bg).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("history-scroll")
            .auto_shrink([false, false])
            .show_rows(ui, 28.0, shown.len(), |ui, range| {
                for idx in range {
                    let ev = shown[idx];
                    let (rect, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 28.0), egui::Sense::hover());
                    if idx % 2 == 1 {
                        ui.painter().rect_filled(rect, 0.0, p.row_alt);
                    }
                    let (badge_bg, badge_fg) = match ev.kind {
                        PortChangeKind::Opened => (p.added.gamma_multiply(0.18), p.added),
                        PortChangeKind::Closed => (p.deleted.gamma_multiply(0.18), p.deleted),
                    };
                    let mut x = rect.left() + 12.0;
                    let cy = rect.center().y;
                    let ts_g = ui.painter().layout_no_wrap(
                        ev.timestamp.format("%H:%M:%S").to_string(),
                        FontId::monospace(TextSize::XS),
                        p.text_dim,
                    );
                    ui.painter().galley(
                        egui::pos2(x, cy - ts_g.size().y / 2.0),
                        ts_g,
                        p.text_dim,
                    );
                    x += 72.0;
                    let bw = widgets::paint_badge(
                        ui.painter(),
                        egui::pos2(x, cy),
                        ev.kind.label(),
                        badge_bg,
                        badge_fg,
                    );
                    x += bw + 12.0;
                    let port_g = ui.painter().layout_no_wrap(
                        format!(":{} {} ({})", ev.port, ev.protocol, ev.ip_version.short()),
                        semibold(TextSize::SM),
                        p.accent,
                    );
                    ui.painter().galley(
                        egui::pos2(x, cy - port_g.size().y / 2.0),
                        port_g,
                        p.accent,
                    );
                    x += 120.0;
                    let proc_g = ui.painter().layout_no_wrap(
                        format!("{} (PID {})", ev.process_name, ev.pid),
                        FontId::proportional(TextSize::SM),
                        p.text,
                    );
                    ui.painter().galley(
                        egui::pos2(x, cy - proc_g.size().y / 2.0),
                        proc_g,
                        p.text,
                    );
                    let _ = resp.pointer();
                }
            });
    });
    let _ = Space::XS;
}
