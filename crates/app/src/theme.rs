//! The look: a dark, neutral, compact theme in the style of the ArtCraft
//! apps (PdfCraft, PhotoCraft): thin separators, small type, one accent.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, vec2};

/// Canvas background.
pub const CANVAS: Color32 = Color32::from_rgb(24, 25, 28);
/// Panels, bars and docks.
pub const PANEL: Color32 = Color32::from_rgb(35, 36, 40);
/// Tab strips and the tool strip, a step darker than panels.
pub const CHROME: Color32 = Color32::from_rgb(29, 30, 33);
/// Hairlines between areas.
pub const LINE: Color32 = Color32::from_rgb(52, 54, 59);
pub const TEXT: Color32 = Color32::from_rgb(214, 216, 220);
pub const TEXT_WEAK: Color32 = Color32::from_rgb(138, 142, 150);
pub const ACCENT: Color32 = Color32::from_rgb(76, 156, 255);
pub const HOVER_BG: Color32 = Color32::from_rgb(50, 52, 57);
pub const ACTIVE_BG: Color32 = Color32::from_rgb(58, 61, 68);
pub const WARN: Color32 = Color32::from_rgb(232, 168, 56);
pub const ERROR: Color32 = Color32::from_rgb(236, 92, 84);
pub const OK: Color32 = Color32::from_rgb(92, 196, 120);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::new(10.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(12.5, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(12.5, FontFamily::Proportional)),
            (TextStyle::Heading, FontId::new(13.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(11.5, FontFamily::Monospace)),
        ]
        .into();

        let s = &mut style.spacing;
        s.item_spacing = vec2(6.0, 4.0);
        s.button_padding = vec2(7.0, 2.0);
        s.interact_size = vec2(36.0, 20.0);
        s.menu_margin = Margin::same(4);
        s.window_margin = Margin::same(8);
        s.indent = 14.0;
        s.combo_height = 300.0;

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.override_text_color = None;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = CornerRadius::same(6);
        v.menu_corner_radius = CornerRadius::same(6);
        v.extreme_bg_color = Color32::from_rgb(22, 23, 26);
        v.text_edit_bg_color = Some(Color32::from_rgb(26, 27, 30));
        v.faint_bg_color = Color32::from_rgb(40, 41, 46);
        v.hyperlink_color = ACCENT;
        v.warn_fg_color = WARN;
        v.error_fg_color = ERROR;
        v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.collapsing_header_frame = false;
        v.indent_has_left_vline = false;

        let radius = CornerRadius::same(4);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = PANEL;
        w.noninteractive.weak_bg_fill = PANEL;
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.corner_radius = radius;

        w.inactive.bg_fill = Color32::from_rgb(44, 46, 51);
        w.inactive.weak_bg_fill = Color32::from_rgb(44, 46, 51);
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        w.inactive.corner_radius = radius;

        w.hovered.bg_fill = HOVER_BG;
        w.hovered.weak_bg_fill = HOVER_BG;
        w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(70, 73, 80));
        w.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
        w.hovered.corner_radius = radius;
        w.hovered.expansion = 0.0;

        w.active.bg_fill = ACTIVE_BG;
        w.active.weak_bg_fill = ACTIVE_BG;
        w.active.bg_stroke = Stroke::new(1.0, ACCENT);
        w.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
        w.active.corner_radius = radius;
        w.active.expansion = 0.0;

        w.open.bg_fill = ACTIVE_BG;
        w.open.weak_bg_fill = ACTIVE_BG;
        w.open.bg_stroke = Stroke::new(1.0, LINE);
        w.open.fg_stroke = Stroke::new(1.0, TEXT);
        w.open.corner_radius = radius;
    });
}

/// A frame for bars and panels: flat fill, small margins.
pub fn bar(fill: Color32, margin: Margin) -> egui::Frame {
    egui::Frame::NONE.fill(fill).inner_margin(margin)
}
