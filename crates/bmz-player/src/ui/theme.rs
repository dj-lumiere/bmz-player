//! The look of the BMZ menu, after SocialSkin Dark: deep navy and violet panels,
//! rounded cards, pill shaped controls, a violet accent for selection and focus,
//! pink for emphasis and cyan for secondary highlights.

use egui::{Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, vec2};

pub(super) const ACCENT: Color32 = Color32::from_rgb(168, 85, 247);
pub(super) const ACCENT_PINK: Color32 = Color32::from_rgb(236, 92, 170);
pub(super) const ACCENT_CYAN: Color32 = Color32::from_rgb(86, 214, 255);
const TEXT: Color32 = Color32::from_rgb(226, 222, 244);
const TEXT_STRONG: Color32 = Color32::from_rgb(250, 248, 255);
const WINDOW: Color32 = Color32::from_rgba_premultiplied(19, 16, 36, 246);
const CARD: Color32 = Color32::from_rgb(30, 25, 52);
const CARD_EDGE: Color32 = Color32::from_rgb(52, 44, 86);
const CONTROL: Color32 = Color32::from_rgb(42, 35, 72);
const CONTROL_HOVER: Color32 = Color32::from_rgb(60, 48, 104);
const FIELD: Color32 = Color32::from_rgb(14, 11, 28);

/// Applies the menu look to every egui theme, so a light OS theme looks the same.
pub(super) fn apply_social_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(apply_to_style);
}

pub(super) fn apply_to_style(style: &mut egui::Style) {
    let mut visuals = egui::Visuals::dark();
    visuals.override_text_color = None;
    visuals.hyperlink_color = ACCENT_CYAN;
    visuals.faint_bg_color = Color32::from_rgb(27, 22, 47);
    visuals.extreme_bg_color = FIELD;
    visuals.text_edit_bg_color = Some(FIELD);
    visuals.code_bg_color = Color32::from_rgb(24, 20, 42);
    visuals.warn_fg_color = Color32::from_rgb(255, 196, 92);
    visuals.error_fg_color = Color32::from_rgb(255, 110, 140);
    visuals.window_fill = WINDOW;
    visuals.panel_fill = WINDOW;
    visuals.window_stroke = Stroke::new(1.0_f32, CARD_EDGE);
    visuals.window_corner_radius = CornerRadius::same(18);
    visuals.window_shadow =
        Shadow { offset: [0, 10], blur: 32, spread: 2, color: Color32::from_black_alpha(150) };
    visuals.popup_shadow =
        Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(140) };
    visuals.menu_corner_radius = CornerRadius::same(12);
    visuals.text_cursor.stroke = Stroke::new(2.0_f32, ACCENT_PINK);
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.85);
    visuals.selection.stroke = Stroke::new(1.0_f32, TEXT_STRONG);
    visuals.striped = true;
    visuals.slider_trailing_fill = true;
    visuals.collapsing_header_frame = true;
    visuals.indent_has_left_vline = false;

    let pill = CornerRadius::same(13);
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = CARD;
    widgets.noninteractive.weak_bg_fill = CARD;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, CARD_EDGE);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    widgets.noninteractive.corner_radius = CornerRadius::same(12);
    widgets.inactive.bg_fill = CONTROL;
    widgets.inactive.weak_bg_fill = CONTROL;
    widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(58, 49, 96));
    widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    widgets.inactive.corner_radius = pill;
    widgets.hovered.bg_fill = CONTROL_HOVER;
    widgets.hovered.weak_bg_fill = CONTROL_HOVER;
    // The hovered look also marks keyboard and controller focus.
    widgets.hovered.bg_stroke = Stroke::new(1.5_f32, ACCENT.gamma_multiply(0.9));
    widgets.hovered.fg_stroke = Stroke::new(1.5_f32, TEXT_STRONG);
    widgets.hovered.corner_radius = pill;
    widgets.hovered.expansion = 1.0;
    widgets.active.bg_fill = Color32::from_rgb(124, 58, 200);
    widgets.active.weak_bg_fill = Color32::from_rgb(124, 58, 200);
    widgets.active.bg_stroke = Stroke::new(1.5_f32, ACCENT_PINK);
    widgets.active.fg_stroke = Stroke::new(2.0_f32, TEXT_STRONG);
    widgets.active.corner_radius = pill;
    widgets.active.expansion = 0.0;
    widgets.open.bg_fill = Color32::from_rgb(50, 41, 88);
    widgets.open.weak_bg_fill = Color32::from_rgb(50, 41, 88);
    widgets.open.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    widgets.open.fg_stroke = Stroke::new(1.0_f32, TEXT_STRONG);
    widgets.open.corner_radius = pill;
    style.visuals = visuals;

    let spacing = &mut style.spacing;
    spacing.item_spacing = vec2(8.0, 8.0);
    spacing.button_padding = vec2(14.0, 5.0);
    spacing.window_margin = Margin::same(14);
    spacing.menu_margin = Margin::same(8);
    spacing.indent = 16.0;
    spacing.interact_size.y = 28.0;
    spacing.combo_width = 120.0;
    spacing.scroll.bar_width = 8.0;
    spacing.scroll.floating = true;

    style.text_styles = [
        (TextStyle::Small, FontId::new(13.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(16.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(16.0, FontFamily::Proportional)),
        (TextStyle::Heading, FontId::new(22.0, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
    ]
    .into();
}

/// The frame of one settings section: a rounded card on the window.
pub(super) fn card_frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::new()
        .fill(style.visuals.widgets.noninteractive.bg_fill)
        .stroke(style.visuals.widgets.noninteractive.bg_stroke)
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(14, 12))
        .shadow(Shadow {
            offset: [0, 4],
            blur: 12,
            spread: 0,
            color: Color32::from_black_alpha(70),
        })
}

/// The frame of the menu's detail side: a large rounded panel holding the page.
pub(super) fn detail_frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgb(25, 21, 45))
        .stroke(style.visuals.widgets.noninteractive.bg_stroke)
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(16))
}

/// A rounded square in the page colour with a white glyph, allocated in the layout.
pub(super) fn icon_tile(ui: &mut egui::Ui, glyph: &str, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    paint_icon_tile(ui.painter(), rect, glyph, color);
}

/// Paints a page icon: a rounded square in the page colour with a white glyph.
pub(super) fn paint_icon_tile(painter: &egui::Painter, rect: egui::Rect, glyph: &str, color: Color32) {
    painter.rect_filled(rect, rect.height() * 0.28, color);
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(rect.height() * 0.52),
        TEXT_STRONG,
    );
}

/// A short accent bar in front of a section title.
pub(super) fn title_mark(ui: &mut egui::Ui) {
    let height = ui.text_style_height(&TextStyle::Body);
    let (rect, _) = ui.allocate_exact_size(vec2(4.0, height), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, ACCENT_PINK);
}

/// Puts the regional CJK face first for proportional text, so Latin and CJK text
/// share one clear face. Monospace keeps the egui face.
pub(super) fn with_primary_ui_font(mut fonts: egui::FontDefinitions) -> egui::FontDefinitions {
    let Some(first) = fonts
        .families
        .get(&FontFamily::Proportional)
        .and_then(|chain| chain.iter().find(|name| name.starts_with("bmz_cjk_")))
        .cloned()
    else {
        return fonts;
    };
    let Some(data) = fonts.font_data.get(&first) else { return fonts };
    let mut primary = (**data).clone();
    primary.tweak.y_offset_factor = 0.0;
    let name = "bmz_ui_primary".to_string();
    fonts.font_data.insert(name.clone(), std::sync::Arc::new(primary));
    if let Some(chain) = fonts.families.get_mut(&FontFamily::Proportional) {
        chain.insert(0, name);
    }
    fonts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_is_dark_with_the_violet_accent_on_selection() {
        let ctx = egui::Context::default();
        apply_social_theme(&ctx);
        let style = ctx.global_style();
        assert!(style.visuals.dark_mode);
        assert_eq!(style.visuals.selection.bg_fill, ACCENT.gamma_multiply(0.85));
        assert_eq!(style.visuals.hyperlink_color, ACCENT_CYAN);
        assert!(style.visuals.widgets.inactive.corner_radius.nw >= 12);
    }

    #[test]
    fn the_primary_face_is_added_only_when_a_cjk_face_exists() {
        let plain = with_primary_ui_font(egui::FontDefinitions::default());
        assert!(!plain.font_data.contains_key("bmz_ui_primary"));
        let mut fonts = egui::FontDefinitions::default();
        let some = fonts.font_data.values().next().unwrap().clone();
        fonts.font_data.insert("bmz_cjk_korean".into(), some);
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().push("bmz_cjk_korean".into());
        let fonts = with_primary_ui_font(fonts);
        assert_eq!(fonts.families[&FontFamily::Proportional][0], "bmz_ui_primary");
        assert_eq!(
            fonts.families[&FontFamily::Monospace],
            egui::FontDefinitions::default().families[&FontFamily::Monospace]
        );
    }
}
