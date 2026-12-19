//! Load Windows system fonts at runtime, keeping egui's built-ins as fallback.
use egui::{FontData, FontDefinitions, FontFamily, FontTweak};
use std::sync::Arc;

const SEMIBOLD: &str = "semibold";

pub fn semibold(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");

    let mut load = |name: &str, file: &str, tweak: FontTweak| -> bool {
        let Ok(bytes) = std::fs::read(dir.join(file)) else {
            return false;
        };
        fonts.font_data.insert(
            name.to_owned(),
            Arc::new(FontData::from_owned(bytes).tweak(tweak)),
        );
        true
    };
    let ui = load("segoe", "segoeui.ttf", FontTweak::default());
    let bold = load("segoe-semibold", "seguisb.ttf", FontTweak::default());
    let symbols = load("segoe-symbol", "seguisym.ttf", FontTweak::default());
    // Consolas's hhea ascent sits ~0.18em higher than Segoe UI's winAscent baseline;
    // shifting it down aligns monospace text with proportional UI labels and badges.
    let mono = load(
        "consolas",
        "consola.ttf",
        FontTweak {
            y_offset_factor: 0.18,
            ..Default::default()
        },
    );

    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    if ui {
        proportional.insert(0, "segoe".into());
    }
    if symbols {
        proportional.push("segoe-symbol".into());
    }
    let mut semi = proportional.clone();
    if bold {
        semi.insert(0, "segoe-semibold".into());
    }
    fonts.families.insert(FontFamily::Name(SEMIBOLD.into()), semi);

    let monospace = fonts.families.entry(FontFamily::Monospace).or_default();
    if mono {
        monospace.insert(0, "consolas".into());
    }
    if symbols {
        monospace.push("segoe-symbol".into());
    }
    ctx.set_fonts(fonts);
}
