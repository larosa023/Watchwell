//! Watchwell look: System / Dark / Light with a user accent color.

use eframe::egui::{self, Color32, CornerRadius, Stroke, Visuals};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ThemeMode {
    System,
    Dark,
    Light,
}

pub const ACCENTS: [(&str, [u8; 3]); 8] = [
    ("Mint", [46, 196, 166]),
    ("Sky", [64, 150, 255]),
    ("Violet", [140, 108, 255]),
    ("Rose", [240, 84, 120]),
    ("Ember", [255, 112, 64]),
    ("Amber", [245, 176, 40]),
    ("Lime", [132, 204, 62]),
    ("Slate", [130, 144, 168]),
];

pub struct Palette {
    pub bg: Color32,
    pub surface: Color32,
    pub surface2: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    pub ok: Color32,
    pub warn: Color32,
}

pub fn palette(dark: bool, accent: [u8; 3]) -> Palette {
    let a = Color32::from_rgb(accent[0], accent[1], accent[2]);
    let lum = 0.299 * accent[0] as f32 + 0.587 * accent[1] as f32 + 0.114 * accent[2] as f32;
    let on_accent = if lum > 150.0 { Color32::from_rgb(12, 14, 18) } else { Color32::WHITE };
    if dark {
        Palette {
            bg: Color32::from_rgb(13, 15, 19),
            surface: Color32::from_rgb(21, 24, 30),
            surface2: Color32::from_rgb(31, 35, 43),
            text: Color32::from_rgb(234, 236, 241),
            muted: Color32::from_rgb(138, 145, 160),
            accent: a,
            on_accent,
            danger: Color32::from_rgb(255, 92, 92),
            ok: Color32::from_rgb(72, 210, 120),
            warn: Color32::from_rgb(250, 190, 60),
        }
    } else {
        Palette {
            bg: Color32::from_rgb(244, 245, 248),
            surface: Color32::from_rgb(255, 255, 255),
            surface2: Color32::from_rgb(232, 235, 240),
            text: Color32::from_rgb(20, 22, 28),
            muted: Color32::from_rgb(100, 106, 120),
            accent: a,
            on_accent,
            danger: Color32::from_rgb(210, 50, 50),
            ok: Color32::from_rgb(30, 150, 80),
            warn: Color32::from_rgb(190, 130, 0),
        }
    }
}

pub fn visuals(dark: bool, accent: [u8; 3]) -> Visuals {
    let p = palette(dark, accent);
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.extreme_bg_color = p.surface2;
    v.faint_bg_color = p.surface;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent.gamma_multiply(if dark { 0.55 } else { 0.35 });
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_stroke = Stroke::new(1.0, p.surface2);
    v.window_shadow.color = Color32::from_black_alpha(if dark { 120 } else { 40 });
    let r = CornerRadius::same(8);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = r;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.surface2);
    v.widgets.inactive.bg_fill = p.surface2;
    v.widgets.inactive.weak_bg_fill = p.surface2;
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_fill = p.surface2.gamma_multiply(1.3);
    v.widgets.hovered.weak_bg_fill = p.surface2.gamma_multiply(1.3);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent.gamma_multiply(0.6));
    v.widgets.active.bg_fill = p.accent;
    v.widgets.active.weak_bg_fill = p.accent.gamma_multiply(0.8);
    v.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    v.slider_trailing_fill = true;
    v
}

pub fn apply(ctx: &egui::Context, mode: ThemeMode, accent: [u8; 3]) {
    ctx.set_visuals_of(egui::Theme::Dark, visuals(true, accent));
    ctx.set_visuals_of(egui::Theme::Light, visuals(false, accent));
    ctx.set_theme(match mode {
        ThemeMode::System => egui::ThemePreference::System,
        ThemeMode::Dark => egui::ThemePreference::Dark,
        ThemeMode::Light => egui::ThemePreference::Light,
    });
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.interact_size.y = 30.0;
    });
}

pub fn is_dark(ctx: &egui::Context) -> bool {
    ctx.global_style().visuals.dark_mode
}

/// Lay out `add` inside an explicit rect without advancing the parent's cursor
/// (unlike `scope_builder`, which would push sibling widgets sideways).
pub fn place<R>(ui: &mut egui::Ui, builder: egui::UiBuilder, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut child = ui.new_child(builder);
    add(&mut child)
}

/// Use Windows' own UI fonts: Segoe UI for text, plus Symbol/Emoji/CJK fallbacks so
/// titles with emoji, Japanese, Korean or Chinese characters render instead of boxes.
pub fn install_fonts(ctx: &egui::Context) {
    let dir = std::env::var_os("WINDIR").map(|w| std::path::PathBuf::from(w).join("Fonts"));
    let Some(dir) = dir else { return };
    let mut fonts = egui::FontDefinitions::default();
    let mut added = vec![];
    // (name, file, collection index)
    for (name, file, index) in [
        ("segoe", "segoeui.ttf", 0u32),
        ("segoe-symbol", "seguisym.ttf", 0),
        ("segoe-emoji", "seguiemj.ttf", 0),
        ("yugothic", "YuGothM.ttc", 0),
        ("malgun", "malgun.ttf", 0),
    ] {
        if let Ok(bytes) = std::fs::read(dir.join(file)) {
            let mut data = egui::FontData::from_owned(bytes);
            data.index = index;
            fonts.font_data.insert(name.to_owned(), std::sync::Arc::new(data));
            added.push(name);
        }
    }
    if added.is_empty() {
        return;
    }
    let prop = fonts.families.entry(egui::FontFamily::Proportional).or_default();
    if added.contains(&"segoe") {
        prop.insert(0, "segoe".to_owned());
    }
    for f in added.iter().filter(|f| **f != "segoe") {
        prop.push((*f).to_owned());
    }
    let mono = fonts.families.entry(egui::FontFamily::Monospace).or_default();
    for f in added.iter().filter(|f| **f != "segoe") {
        mono.push((*f).to_owned());
    }
    ctx.set_fonts(fonts);
    log::info!("fonts: {}", added.join(", "));
}
