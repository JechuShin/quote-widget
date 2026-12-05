//! Fuente (Montserrat ExtraBold Italic en TODO) y colores.

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};

pub const BG: Color32 = Color32::from_rgb(0x12, 0x12, 0x12);
pub const CARD: Color32 = Color32::from_rgb(0x1a, 0x1a, 0x1a);
pub const PANEL: Color32 = Color32::from_rgb(0x1a, 0x1a, 0x1a);
pub const FIELD: Color32 = Color32::from_rgb(0x21, 0x21, 0x21);
pub const HOVER: Color32 = Color32::from_rgb(0x2b, 0x2b, 0x2b);
pub const BORDER: Color32 = Color32::from_rgb(0x2d, 0x2d, 0x2d);
pub const CARD_BORDER: Color32 = Color32::from_rgb(0x32, 0x32, 0x32);
pub const FG: Color32 = Color32::from_rgb(0xf3, 0xf3, 0xf3);
pub const MUTED: Color32 = Color32::from_rgb(0x8d, 0x8d, 0x8d);
pub const MARK: Color32 = Color32::from_rgb(0x6b, 0x6b, 0x6b);
pub const ACCENT: Color32 = Color32::from_rgb(0x5b, 0xb8, 0xc4);
pub const DANGER: Color32 = Color32::from_rgb(0xe0, 0x64, 0x5c);

/// Color con transparencia extra (para el fundido y la opacidad del widget).
pub fn fade(c: Color32, alpha: f32) -> Color32 {
    c.gamma_multiply(alpha.clamp(0.0, 1.0))
}

pub fn setup(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert(
        "montserrat".to_owned(),
        Arc::new(FontData::from_static(include_bytes!("../assets/Montserrat-ExtraBoldItalic.ttf"))),
    );
    fonts.families.insert(FontFamily::Proportional, vec!["montserrat".to_owned()]);
    fonts.families.insert(FontFamily::Monospace, vec!["montserrat".to_owned()]);
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = BG;
        v.window_fill = PANEL;
        v.extreme_bg_color = FIELD;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.window_corner_radius = CornerRadius::same(10);
        v.selection.bg_fill = Color32::from_rgb(0x2e, 0x6a, 0x73);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, FG);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::same(8);
        }
        v.widgets.inactive.bg_fill = FIELD;
        v.widgets.inactive.weak_bg_fill = FIELD;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, FG);
        v.widgets.hovered.bg_fill = HOVER;
        v.widgets.hovered.weak_bg_fill = HOVER;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x44, 0x44, 0x44));
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        v.widgets.active.bg_fill = Color32::from_rgb(0x33, 0x33, 0x33);
        v.widgets.active.weak_bg_fill = Color32::from_rgb(0x33, 0x33, 0x33);
        v.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);

        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 7.0);
        style.text_styles = [
            (TextStyle::Small, FontId::new(11.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(13.0, FontFamily::Proportional)),
            (TextStyle::Heading, FontId::new(20.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Proportional)),
        ]
        .into();
    });
}

/// Icono de la ventana (PNG incluido en el programa).
pub fn window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory_with_format(include_bytes!("../assets/icon.png"), image::ImageFormat::Png).ok()?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(egui::IconData { rgba: rgba.into_raw(), width, height })
}
