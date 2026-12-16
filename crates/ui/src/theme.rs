//! The look: a neutral, compact theme in the style of the ArtCraft apps
//! (PdfCraft, PhotoCraft): thin separators, small type, one accent. It comes
//! dark and light; "system" follows the computer. The choice is shared by
//! both apps (stored in `~/.railcraft-theme`).

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, Theme, ThemePreference, vec2,
};
use std::sync::atomic::{AtomicBool, Ordering};

/// Every colour the apps draw with, for one theme.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Canvas background.
    pub canvas: Color32,
    /// Panels, bars and docks.
    pub panel: Color32,
    /// Tab strips and the tool strip, a step away from panels.
    pub chrome: Color32,
    /// Hairlines between areas.
    pub line: Color32,
    pub text: Color32,
    pub text_weak: Color32,
    /// Text and icons when hovered or active.
    pub strong: Color32,
    pub accent: Color32,
    pub hover_bg: Color32,
    pub active_bg: Color32,
    /// A row under the pointer.
    pub row_hover: Color32,
    pub warn: Color32,
    /// Behind a warning marker on the plan.
    pub warn_bg: Color32,
    pub error: Color32,
    pub ok: Color32,
    extreme_bg: Color32,
    text_edit_bg: Color32,
    faint_bg: Color32,
    widget_bg: Color32,
    hover_stroke: Color32,
    // The plan.
    pub grid: Color32,
    /// Track not in a block.
    pub no_block: Color32,
    pub rail: Color32,
    /// The gap drawn at rail joints.
    pub joint: Color32,
    pub open_end: Color32,
    pub selected: Color32,
    /// A piece under the pointer.
    pub hover: Color32,
    pub conflict: Color32,
    /// The 3D view's background, sRGB.
    pub background_3d: [u8; 3],
}

pub const DARK: Palette = Palette {
    canvas: Color32::from_rgb(24, 25, 28),
    panel: Color32::from_rgb(35, 36, 40),
    chrome: Color32::from_rgb(29, 30, 33),
    line: Color32::from_rgb(52, 54, 59),
    text: Color32::from_rgb(214, 216, 220),
    text_weak: Color32::from_rgb(138, 142, 150),
    strong: Color32::WHITE,
    accent: Color32::from_rgb(76, 156, 255),
    hover_bg: Color32::from_rgb(50, 52, 57),
    active_bg: Color32::from_rgb(58, 61, 68),
    row_hover: Color32::from_rgba_premultiplied(10, 10, 10, 10),
    warn: Color32::from_rgb(232, 168, 56),
    warn_bg: Color32::from_rgb(70, 50, 10),
    error: Color32::from_rgb(236, 92, 84),
    ok: Color32::from_rgb(92, 196, 120),
    extreme_bg: Color32::from_rgb(22, 23, 26),
    text_edit_bg: Color32::from_rgb(26, 27, 30),
    faint_bg: Color32::from_rgb(40, 41, 46),
    widget_bg: Color32::from_rgb(44, 46, 51),
    hover_stroke: Color32::from_rgb(70, 73, 80),
    grid: Color32::from_rgb(36, 38, 42),
    no_block: Color32::from_rgb(88, 94, 102),
    rail: Color32::from_rgb(205, 208, 212),
    joint: Color32::from_rgb(18, 20, 22),
    open_end: Color32::from_rgb(230, 160, 40),
    selected: Color32::from_rgb(90, 200, 255),
    hover: Color32::from_rgb(200, 205, 210),
    conflict: Color32::from_rgb(235, 60, 60),
    background_3d: [27, 29, 32],
};

pub const LIGHT: Palette = Palette {
    canvas: Color32::from_rgb(238, 239, 242),
    panel: Color32::from_rgb(248, 248, 250),
    chrome: Color32::from_rgb(234, 235, 238),
    line: Color32::from_rgb(214, 216, 221),
    text: Color32::from_rgb(32, 34, 38),
    text_weak: Color32::from_rgb(104, 109, 117),
    strong: Color32::BLACK,
    accent: Color32::from_rgb(0, 112, 230),
    hover_bg: Color32::from_rgb(228, 230, 235),
    active_bg: Color32::from_rgb(214, 224, 240),
    row_hover: Color32::from_rgba_premultiplied(0, 0, 0, 12),
    warn: Color32::from_rgb(184, 110, 0),
    warn_bg: Color32::from_rgb(255, 236, 200),
    error: Color32::from_rgb(200, 40, 35),
    ok: Color32::from_rgb(30, 140, 70),
    extreme_bg: Color32::WHITE,
    text_edit_bg: Color32::WHITE,
    faint_bg: Color32::from_rgb(241, 242, 245),
    widget_bg: Color32::from_rgb(226, 228, 233),
    hover_stroke: Color32::from_rgb(186, 190, 198),
    grid: Color32::from_rgb(224, 226, 230),
    no_block: Color32::from_rgb(118, 124, 134),
    rail: Color32::from_rgb(58, 62, 70),
    joint: Color32::from_rgb(252, 252, 253),
    open_end: Color32::from_rgb(222, 140, 0),
    selected: Color32::from_rgb(0, 120, 220),
    hover: Color32::from_rgb(40, 44, 52),
    conflict: Color32::from_rgb(215, 40, 40),
    background_3d: [212, 216, 222],
};

static LIGHT_ON: AtomicBool = AtomicBool::new(false);

/// The palette of the theme on screen now.
pub fn palette() -> &'static Palette {
    if LIGHT_ON.load(Ordering::Relaxed) {
        &LIGHT
    } else {
        &DARK
    }
}

pub fn is_light() -> bool {
    LIGHT_ON.load(Ordering::Relaxed)
}

macro_rules! colour_fns {
    ($($name:ident),*) => {
        $(pub fn $name() -> Color32 {
            palette().$name
        })*
    };
}
colour_fns!(
    canvas, panel, chrome, line, text, text_weak, strong, accent, hover_bg, active_bg, row_hover, warn,
    warn_bg, error, ok
);

fn settings_file() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(std::path::PathBuf::from(home).join(".railcraft-theme"))
}

/// The stored choice: system (default), light or dark.
pub fn preference() -> ThemePreference {
    let text = settings_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .unwrap_or_default();
    match text.trim() {
        "light" => ThemePreference::Light,
        "dark" => ThemePreference::Dark,
        _ => ThemePreference::System,
    }
}

/// Switch theme and remember it for both apps.
pub fn set_preference(ctx: &egui::Context, pref: ThemePreference) {
    ctx.set_theme(pref);
    let word = match pref {
        ThemePreference::Light => "light",
        ThemePreference::Dark => "dark",
        ThemePreference::System => "system",
    };
    if let Some(f) = settings_file() {
        std::fs::write(f, word).ok();
    }
    sync(ctx);
}

/// Call at the start of every frame: the palette follows the theme on
/// screen (it changes when the computer switches, under "system").
pub fn sync(ctx: &egui::Context) {
    LIGHT_ON.store(ctx.theme() == Theme::Light, Ordering::Relaxed);
}

/// "Theme" menu items: System, Light, Dark.
pub fn menu(ui: &mut egui::Ui) {
    let current = ui.ctx().options(|o| o.theme_preference);
    for (pref, label) in [
        (ThemePreference::System, "Follow system"),
        (ThemePreference::Light, "Light"),
        (ThemePreference::Dark, "Dark"),
    ] {
        if ui.radio(current == pref, label).clicked() {
            set_preference(ui.ctx(), pref);
        }
    }
}

/// Set up both themes and pick the stored one.
pub fn apply(ctx: &egui::Context) {
    style(ctx, Theme::Dark, &DARK);
    style(ctx, Theme::Light, &LIGHT);
    ctx.set_theme(preference());
    sync(ctx);
}

fn style(ctx: &egui::Context, theme: Theme, p: &Palette) {
    ctx.style_mut_of(theme, |style| {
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
        v.dark_mode = theme == Theme::Dark;
        v.override_text_color = None;
        v.panel_fill = p.panel;
        v.window_fill = p.panel;
        v.window_stroke = Stroke::new(1.0, p.line);
        v.window_corner_radius = CornerRadius::same(6);
        v.menu_corner_radius = CornerRadius::same(6);
        v.extreme_bg_color = p.extreme_bg;
        v.text_edit_bg_color = Some(p.text_edit_bg);
        v.faint_bg_color = p.faint_bg;
        v.hyperlink_color = p.accent;
        v.warn_fg_color = p.warn;
        v.error_fg_color = p.error;
        v.selection.bg_fill = p.accent.gamma_multiply(0.45);
        v.selection.stroke = Stroke::new(1.0, p.accent);
        v.collapsing_header_frame = false;
        v.indent_has_left_vline = false;

        let radius = CornerRadius::same(4);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = p.panel;
        w.noninteractive.weak_bg_fill = p.panel;
        w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
        w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
        w.noninteractive.corner_radius = radius;

        w.inactive.bg_fill = p.widget_bg;
        w.inactive.weak_bg_fill = p.widget_bg;
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0, p.text);
        w.inactive.corner_radius = radius;

        w.hovered.bg_fill = p.hover_bg;
        w.hovered.weak_bg_fill = p.hover_bg;
        w.hovered.bg_stroke = Stroke::new(1.0, p.hover_stroke);
        w.hovered.fg_stroke = Stroke::new(1.5, p.strong);
        w.hovered.corner_radius = radius;
        w.hovered.expansion = 0.0;

        w.active.bg_fill = p.active_bg;
        w.active.weak_bg_fill = p.active_bg;
        w.active.bg_stroke = Stroke::new(1.0, p.accent);
        w.active.fg_stroke = Stroke::new(1.5, p.strong);
        w.active.corner_radius = radius;
        w.active.expansion = 0.0;

        w.open.bg_fill = p.active_bg;
        w.open.weak_bg_fill = p.active_bg;
        w.open.bg_stroke = Stroke::new(1.0, p.line);
        w.open.fg_stroke = Stroke::new(1.0, p.text);
        w.open.corner_radius = radius;
    });
}

/// A frame for bars and panels: flat fill, small margins.
pub fn bar(fill: Color32, margin: Margin) -> egui::Frame {
    egui::Frame::NONE.fill(fill).inner_margin(margin)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast ratio of two colours.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let ch = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.040_45 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn both_themes_are_readable() {
        for (name, p) in [("dark", DARK), ("light", LIGHT)] {
            for bg in [p.panel, p.chrome, p.canvas, p.text_edit_bg] {
                assert!(contrast(p.text, bg) >= 7.0, "{name}: text on {bg:?}");
                assert!(contrast(p.text_weak, bg) >= 3.0, "{name}: weak text on {bg:?}");
            }
            for fg in [p.rail, p.selected, p.hover, p.no_block, p.conflict] {
                assert!(contrast(fg, p.canvas) >= 2.5, "{name}: {fg:?} on the plan");
            }
            for fg in [p.warn, p.error, p.ok, p.accent] {
                assert!(contrast(fg, p.panel) >= 2.5, "{name}: {fg:?} on panels");
            }
        }
    }
}
