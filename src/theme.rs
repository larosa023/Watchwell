//! Watchwell look: System / Dark / Light with a user accent color.

use eframe::egui::{self, Color32, CornerRadius, Stroke, Visuals};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ThemeMode {
    System,
    Dark,
    Light,
}

pub const ACCENTS: [(&str, [u8; 3]); 8] = [
    ("Teal", [79, 209, 197]),
    ("Sky", [64, 150, 255]),
    ("Violet", [140, 108, 255]),
    ("Rose", [240, 84, 120]),
    ("Ember", [255, 112, 64]),
    ("Amber", [245, 176, 40]),
    ("Lime", [132, 204, 62]),
    ("Slate", [130, 144, 168]),
];

pub struct Palette {
    /// Title bar and navigation rail.
    pub chrome: Color32,
    pub border: Color32,
    pub nav_active: Color32,
    /// Content area.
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
            chrome: Color32::from_rgb(15, 16, 19),
            border: Color32::from_rgb(35, 38, 44),
            nav_active: Color32::from_rgb(31, 34, 40),
            bg: Color32::from_rgb(22, 24, 28),
            surface: Color32::from_rgb(28, 30, 35),
            surface2: Color32::from_rgb(35, 38, 44),
            text: Color32::from_rgb(232, 234, 237),
            muted: Color32::from_rgb(154, 160, 166),
            accent: a,
            on_accent,
            danger: Color32::from_rgb(229, 53, 43),
            ok: Color32::from_rgb(72, 210, 120),
            warn: Color32::from_rgb(250, 190, 60),
        }
    } else {
        Palette {
            chrome: Color32::from_rgb(243, 244, 246),
            border: Color32::from_rgb(227, 229, 232),
            nav_active: Color32::from_rgb(230, 232, 236),
            bg: Color32::from_rgb(255, 255, 255),
            surface: Color32::from_rgb(244, 245, 247),
            surface2: Color32::from_rgb(233, 235, 238),
            text: Color32::from_rgb(17, 19, 23),
            muted: Color32::from_rgb(95, 99, 104),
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

/// Use Windows' own UI fonts: Segoe UI (regular + semibold) for text, plus Symbol/Emoji/CJK
/// fallbacks so titles with emoji, Japanese or Korean characters render instead of boxes.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut added = vec![];
    if let Some(dir) = std::env::var_os("WINDIR").map(|w| std::path::PathBuf::from(w).join("Fonts")) {
        for (name, file) in [
            ("segoe", "segoeui.ttf"),
            ("segoe-semibold", "seguisb.ttf"),
            ("segoe-symbol", "seguisym.ttf"),
            ("segoe-emoji", "seguiemj.ttf"),
            ("yugothic", "YuGothM.ttc"),
            ("malgun", "malgun.ttf"),
        ] {
            if let Ok(bytes) = std::fs::read(dir.join(file)) {
                fonts.font_data.insert(name.to_owned(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
                added.push(name);
            }
        }
    }
    let fallbacks: Vec<String> = added.iter().filter(|f| !f.starts_with("segoe") || **f == "segoe-symbol" || **f == "segoe-emoji").map(|f| f.to_string()).collect();
    let mut prop = fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    if added.contains(&"segoe") {
        prop.insert(0, "segoe".to_owned());
    }
    prop.extend(fallbacks.iter().cloned());
    let mut semi = prop.clone();
    if added.contains(&"segoe-semibold") {
        semi.insert(0, "segoe-semibold".to_owned());
    }
    fonts.families.insert(egui::FontFamily::Proportional, prop);
    fonts.families.insert(egui::FontFamily::Name("semibold".into()), semi);
    if let Some(mono) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        mono.extend(fallbacks);
    }
    ctx.set_fonts(fonts);
    log::info!("fonts: {}", added.join(", "));
}

/// Semibold text (Segoe UI Semibold on Windows).
pub fn semibold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("semibold".into()))
}

/// A wrapped text block capped at `rows` lines with an ellipsis.
pub fn text_block(text: &str, font: egui::FontId, color: Color32, width: f32, rows: usize) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width);
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = false;
    job.wrap.overflow_character = Some('…');
    job
}

/// The rounded content sheet that sits inside the window chrome (top-left corner rounded).
pub fn content_sheet(ui: &egui::Ui, r: egui::Rect, pal: &Palette) {
    let cr = egui::CornerRadius { nw: 12, ne: 0, sw: 0, se: 0 };
    ui.painter().rect_filled(r, cr, pal.bg);
    ui.painter().rect_stroke(r, cr, Stroke::new(1.0, pal.border), egui::StrokeKind::Inside);
}

/// Paint `color` over the corners of `r` so a rectangular surface (the video) looks rounded.
pub fn round_corners(p: &egui::Painter, r: egui::Rect, radius: f32, color: Color32) {
    use egui::{pos2, Shape};
    let n = 8;
    for (corner, center, a0) in [
        (r.left_top(), pos2(r.left() + radius, r.top() + radius), std::f32::consts::PI),
        (r.right_top(), pos2(r.right() - radius, r.top() + radius), 1.5 * std::f32::consts::PI),
        (r.right_bottom(), pos2(r.right() - radius, r.bottom() - radius), 0.0),
        (r.left_bottom(), pos2(r.left() + radius, r.bottom() - radius), 0.5 * std::f32::consts::PI),
    ] {
        let mut pts = vec![corner];
        for i in 0..=n {
            let a = a0 + (i as f32 / n as f32) * std::f32::consts::FRAC_PI_2;
            pts.push(center + egui::vec2(a.cos(), a.sin()) * radius);
        }
        // Fan from the corner point: each triangle is convex.
        for w in pts[1..].windows(2) {
            p.add(Shape::convex_polygon(vec![corner, w[0], w[1]], color, Stroke::NONE));
        }
    }
}

/// Stable pleasant color for a name (avatar placeholder).
pub fn name_color(name: &str) -> Color32 {
    const TONES: [[u8; 3]; 8] = [[74, 111, 165], [165, 90, 74], [74, 165, 124], [138, 74, 165], [165, 148, 74], [74, 147, 165], [165, 74, 120], [96, 125, 70]];
    let h = name.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
    let t = TONES[(h % 8) as usize];
    Color32::from_rgb(t[0], t[1], t[2])
}
