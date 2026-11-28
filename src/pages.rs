//! YouTube-style pages (Home, Live, Subscriptions, Search, Channel, History, Watch later,
//! Playlists, Liked), navigation, video cards, live chat and the mini player.

use crate::app::{Page, RecentItem, WatchwellApp};
use crate::icons::{self, Icon};
use crate::theme::{self, semibold, text_block, Palette};
use crate::youtube::VideoCard;
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Layout, Rect, RichText, Sense, Stroke, UiBuilder, Vec2};

pub fn time_ago(iso: &str) -> String {
    let parse = |s: &str| -> Option<i64> {
        let (date, time) = s.split_once('T')?;
        let mut d = date.split('-').map(|x| x.parse::<i64>().ok());
        let (y, m, dd) = (d.next()??, d.next()??, d.next()??);
        let mut t = time.split(|c| c == ':' || c == '+' || c == 'Z' || c == '.').map(|x| x.parse::<i64>().ok());
        let (h, mi) = (t.next()??, t.next()??);
        let y2 = if m <= 2 { y - 1 } else { y };
        let era = y2.div_euclid(400);
        let yoe = y2 - era * 400;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + dd - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        Some((era * 146097 + doe - 719468) * 86400 + h * 3600 + mi * 60)
    };
    let Some(t) = parse(iso) else { return String::new() };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let s = (now - t).max(0);
    let (n, unit) = match s {
        0..=3599 => (s / 60, "minute"),
        3600..=86399 => (s / 3600, "hour"),
        86400..=2_591_999 => (s / 86400, "day"),
        2_592_000..=31_535_999 => (s / 2_592_000, "month"),
        _ => (s / 31_536_000, "year"),
    };
    let n = n.max(1);
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

pub fn fmt_dur(t: f64) -> String {
    let t = t as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}

pub fn compact(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1000..=999_999 => format!("{:.1}K", n as f64 / 1e3).replace(".0K", "K"),
        1_000_000..=999_999_999 => format!("{:.1}M", n as f64 / 1e6).replace(".0M", "M"),
        _ => format!("{:.1}B", n as f64 / 1e9),
    }
}

fn card_meta(c: &VideoCard) -> String {
    if let Some(m) = &c.meta {
        return m.clone();
    }
    let mut meta = vec![];
    if let Some(v) = c.views {
        meta.push(format!("{} views", compact(v)));
    }
    if let Some(p) = &c.published {
        let a = time_ago(p);
        if !a.is_empty() {
            meta.push(a);
        }
    }
    meta.join(" · ")
}

/// Paint a thumbnail filling `r` (4:3 "hqdefault" images are cropped to 16:9).
/// Remembers when each image was last drawn so off-screen ones can be dropped from memory.
fn seen() -> &'static std::sync::Mutex<(std::collections::HashMap<String, std::time::Instant>, Option<std::time::Instant>)> {
    static S: std::sync::OnceLock<std::sync::Mutex<(std::collections::HashMap<String, std::time::Instant>, Option<std::time::Instant>)>> = std::sync::OnceLock::new();
    S.get_or_init(Default::default)
}

pub fn mark_seen(url: &str) {
    if let Ok(mut g) = seen().lock() {
        if let Some(t) = g.0.get_mut(url) {
            *t = std::time::Instant::now();
        } else {
            g.0.insert(url.to_string(), std::time::Instant::now());
        }
    }
}

/// Free textures and decoded images that haven't been on screen for a while (keeps RAM low
/// after long browsing sessions). Cheap; call once per frame.
pub fn evict_images(ctx: &egui::Context) {
    let Ok(mut g) = seen().lock() else { return };
    let now = std::time::Instant::now();
    if g.1.map(|t| now.duration_since(t).as_secs() < 20).unwrap_or(false) {
        return;
    }
    g.1 = Some(now);
    let stale: Vec<String> = g.0.iter().filter(|(_, t)| now.duration_since(**t).as_secs() > 90).map(|(u, _)| u.clone()).collect();
    for u in stale {
        ctx.forget_image(&u);
        g.0.remove(&u);
    }
}

pub fn paint_thumb(ui: &mut egui::Ui, url: &str, r: Rect, radius: u8) {
    mark_seen(url);
    let mut img = egui::Image::new(url.to_string()).corner_radius(CornerRadius::same(radius)).fit_to_exact_size(r.size()).maintain_aspect_ratio(false);
    if url.contains("hqdefault") {
        img = img.uv(Rect::from_min_max(pos2(0.0, 0.125), pos2(1.0, 0.875)));
    }
    if let Ok(egui::load::TexturePoll::Ready { .. }) = img.load_for_size(ui.ctx(), r.size()) {
        img.paint_at(ui, r);
    }
}

fn badge(ui: &egui::Ui, thumb: Rect, c: &VideoCard, pal: &Palette) {
    let b = if c.live { Some(("LIVE".to_string(), pal.danger)) } else { c.duration.map(|d| (fmt_dur(d), Color32::from_black_alpha(205))) };
    if let Some((t, bg)) = b {
        let g = ui.painter().layout_no_wrap(t, semibold(11.5), Color32::WHITE);
        let br = Rect::from_min_size(thumb.right_bottom() - g.size() - vec2(14.0, 12.0), g.size() + vec2(8.0, 4.0));
        ui.painter().rect_filled(br, CornerRadius::same(4), bg);
        ui.painter().galley(br.min + vec2(4.0, 2.0), g, Color32::WHITE);
    }
}

/// Circle avatar: the image if it's loaded, otherwise the name's initial on a stable color.
pub fn avatar(ui: &mut egui::Ui, r: Rect, name: &str, url: Option<&str>) {
    let rad = r.width() / 2.0;
    ui.painter().circle_filled(r.center(), rad, theme::name_color(name));
    if let Some(u) = url {
        mark_seen(u);
        let img = egui::Image::new(u.to_string()).corner_radius(CornerRadius::same(rad as u8)).fit_to_exact_size(r.size());
        if let Ok(egui::load::TexturePoll::Ready { .. }) = img.load_for_size(ui.ctx(), r.size()) {
            img.paint_at(ui, r);
            return;
        }
    }
    let initial: String = name.trim_start_matches('@').chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
    ui.painter().text(r.center(), Align2::CENTER_CENTER, initial, semibold(rad * 0.9), Color32::WHITE);
}

pub enum CardClick {
    Play(VideoCard),
    Resume(VideoCard, f64),
    Channel(String, String),
}

/// Responsive thumbnail grid in the style of YouTube's home feed.
pub fn video_grid(ui: &mut egui::Ui, cards: &[VideoCard], pal: &Palette) -> Option<CardClick> {
    let mut clicked = None;
    let avail = ui.available_width();
    let gap = 20.0;
    let cols = ((avail + gap) / (240.0 + gap)).floor().clamp(1.0, 6.0) as usize;
    let w = (avail - gap * (cols as f32 - 1.0)) / cols as f32;
    let thumb_h = w * 9.0 / 16.0;
    let text_w = w - 44.0;
    for row in cards.chunks(cols) {
        let row_h = thumb_h + 84.0;
        let (row_rect, _) = ui.allocate_exact_size(vec2(avail, row_h), Sense::hover());
        if !ui.is_rect_visible(row_rect) {
            ui.add_space(14.0);
            continue;
        }
        for (i, c) in row.iter().enumerate() {
            let rect = Rect::from_min_size(row_rect.min + vec2(i as f32 * (w + gap), 0.0), vec2(w, row_h));
            let resp = ui.interact(rect, ui.scope_id().with(("card", &c.id, i)), Sense::click());
            let thumb = Rect::from_min_size(rect.min, vec2(w, thumb_h));
            ui.painter().rect_filled(thumb, CornerRadius::same(12), pal.surface2);
            paint_thumb(ui, &c.thumb(), thumb, 12);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                crate::fastpath::prefetch(&c.id);
                ui.painter().rect_stroke(thumb, CornerRadius::same(12), Stroke::new(1.5, Color32::from_white_alpha(40)), egui::StrokeKind::Inside);
            }
            badge(ui, thumb, c, pal);
            let av = Rect::from_min_size(pos2(rect.left(), thumb.bottom() + 12.0), Vec2::splat(34.0));
            avatar(ui, av, &c.channel, None);
            let tx = av.right() + 10.0;
            let title = ui.painter().layout_job(text_block(&c.title, semibold(14.5), pal.text, text_w, 2));
            let title_h = title.size().y;
            ui.painter().galley(pos2(tx, thumb.bottom() + 11.0), title, pal.text);
            let mut y = thumb.bottom() + 13.0 + title_h;
            let ch_rect = Rect::from_min_size(pos2(tx, y), vec2(text_w, 18.0));
            let ch = ui.interact(ch_rect, ui.scope_id().with(("ch", &c.id, i)), Sense::click());
            let ch_col = if ch.hovered() && c.channel_id.is_some() { pal.text } else { pal.muted };
            let g = ui.painter().layout_job(text_block(&c.channel, FontId::proportional(13.0), ch_col, text_w, 1));
            ui.painter().galley(ch_rect.min, g, ch_col);
            y += 18.0;
            let m = card_meta(c);
            if !m.is_empty() {
                let g = ui.painter().layout_job(text_block(&m, FontId::proportional(13.0), pal.muted, text_w, 1));
                ui.painter().galley(pos2(tx, y), g, pal.muted);
            }
            if ch.clicked() {
                if let Some(id) = &c.channel_id {
                    clicked = Some(CardClick::Channel(id.clone(), c.channel.clone()));
                }
            } else if resp.clicked() {
                clicked = Some(CardClick::Play(c.clone()));
            }
        }
        ui.add_space(14.0);
    }
    clicked
}

/// Compact rows (Up next, search results, playlists).
pub fn video_list(ui: &mut egui::Ui, cards: &[VideoCard], pal: &Palette, thumb_w: f32) -> Option<CardClick> {
    let mut clicked = None;
    let th = thumb_w * 9.0 / 16.0;
    let big = thumb_w > 240.0;
    for (i, c) in cards.iter().enumerate() {
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(w, th), Sense::click());
        ui.add_space(if big { 14.0 } else { 8.0 });
        if !ui.is_rect_visible(rect) {
            continue;
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            crate::fastpath::prefetch(&c.id);
        }
        let thumb = Rect::from_min_size(rect.min, vec2(thumb_w, th));
        ui.painter().rect_filled(thumb, CornerRadius::same(if big { 12 } else { 8 }), pal.surface2);
        paint_thumb(ui, &c.thumb(), thumb, if big { 12 } else { 8 });
        badge(ui, thumb, c, pal);
        let tx = thumb.right() + if big { 16.0 } else { 10.0 };
        let tw = (rect.right() - tx).max(40.0);
        let title_col = if resp.hovered() { Color32::WHITE.lerp_to_gamma(pal.text, 0.3) } else { pal.text };
        let title = ui.painter().layout_job(text_block(&c.title, semibold(if big { 17.0 } else { 13.5 }), title_col, tw, 2));
        let mut y = rect.top() + title.size().y + 4.0;
        ui.painter().galley(pos2(tx, rect.top()), title, title_col);
        let fs = if big { 13.0 } else { 12.0 };
        if big {
            let m = card_meta(c);
            ui.painter().text(pos2(tx, y), Align2::LEFT_TOP, &m, FontId::proportional(fs), pal.muted);
            y += 26.0;
            let av = Rect::from_min_size(pos2(tx, y), Vec2::splat(24.0));
            avatar(ui, av, &c.channel, None);
            let ch_rect = Rect::from_min_size(pos2(tx + 32.0, y + 3.0), vec2(tw - 32.0, 18.0));
            let ch = ui.interact(ch_rect, ui.scope_id().with(("lch", &c.id, i)), Sense::click());
            let col = if ch.hovered() && c.channel_id.is_some() { pal.text } else { pal.muted };
            ui.painter().text(ch_rect.min, Align2::LEFT_TOP, &c.channel, FontId::proportional(fs), col);
            if ch.clicked() {
                if let Some(id) = &c.channel_id {
                    clicked = Some(CardClick::Channel(id.clone(), c.channel.clone()));
                }
            }
        } else {
            let ch_rect = Rect::from_min_size(pos2(tx, y), vec2(tw, 16.0));
            let ch = ui.interact(ch_rect, ui.scope_id().with(("lch", &c.id, i)), Sense::click());
            let col = if ch.hovered() && c.channel_id.is_some() { pal.text } else { pal.muted };
            let g = ui.painter().layout_job(text_block(&c.channel, FontId::proportional(fs), col, tw, 1));
            ui.painter().galley(ch_rect.min, g, col);
            y += 17.0;
            let g = ui.painter().layout_job(text_block(&card_meta(c), FontId::proportional(fs), pal.muted, tw, 1));
            ui.painter().galley(pos2(tx, y), g, pal.muted);
            if ch.clicked() {
                if let Some(id) = &c.channel_id {
                    clicked = Some(CardClick::Channel(id.clone(), c.channel.clone()));
                }
            }
        }
        if resp.clicked() && clicked.is_none() {
            clicked = Some(CardClick::Play(c.clone()));
        }
    }
    clicked
}

fn page_title(ui: &mut egui::Ui, title: &str, sub: Option<&str>, pal: &Palette) {
    ui.label(RichText::new(title).font(semibold(22.0)).color(pal.text));
    if let Some(s) = sub {
        ui.label(RichText::new(s).size(13.5).color(pal.muted));
    }
    ui.add_space(14.0);
}

fn section_title(ui: &mut egui::Ui, t: &str, pal: &Palette) {
    if !t.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new(t).font(semibold(17.0)).color(pal.text));
        ui.add_space(10.0);
    }
}

fn loading(ui: &mut egui::Ui, loading: bool, error: &Option<String>, pal: &Palette) {
    if loading {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().color(pal.accent));
            ui.label(RichText::new("Loading…").color(pal.muted));
        });
    } else if let Some(e) = error {
        ui.horizontal(|ui| {
            ui.label(RichText::new(e).color(pal.muted));
            if pill_button(ui, "Try again", pal.surface2, pal.text).clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("retry"), true));
            }
        });
    }
}

/// Rounded pill button (chips, Subscribe, Share…).
pub fn pill_button(ui: &mut egui::Ui, text: &str, fill: Color32, fg: Color32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(text.to_owned(), semibold(13.5), fg);
    let size = vec2(g.size().x + 32.0, 36.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let f = if resp.hovered() { fill.lerp_to_gamma(Color32::WHITE, 0.08) } else { fill };
    ui.painter().rect_filled(r, CornerRadius::same(18), f);
    ui.painter().galley(r.center() - g.size() / 2.0, g, fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn chip(ui: &mut egui::Ui, text: &str, active: bool, pal: &Palette) -> egui::Response {
    let fg = if active { pal.chrome } else { pal.text };
    let g = ui.painter().layout_no_wrap(text.to_owned(), semibold(13.0), fg);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 28.0, 32.0), Sense::click());
    let bg = if active { pal.text } else if resp.hovered() { pal.surface2.lerp_to_gamma(Color32::WHITE, 0.08) } else { pal.surface2 };
    ui.painter().rect_filled(r, CornerRadius::same(8), bg);
    ui.painter().galley(r.center() - g.size() / 2.0, g, fg);
    resp
}

fn nav_item(ui: &mut egui::Ui, label: &str, icon: Icon, selected: bool, compact: bool, pal: &Palette) -> egui::Response {
    let size = if compact { vec2(48.0, 48.0) } else { vec2(ui.available_width(), 40.0) };
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if selected {
        pal.nav_active
    } else if resp.hovered() {
        pal.nav_active.gamma_multiply(0.7)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(r, CornerRadius::same(8), bg);
    let fg = if selected { pal.text } else { pal.text.gamma_multiply(0.82) };
    if compact {
        icons::paint(ui.painter(), Rect::from_center_size(r.center(), Vec2::splat(19.0)), icon, fg);
        if selected {
            ui.painter().rect_filled(Rect::from_min_size(pos2(r.left() - 8.0, r.center().y - 8.0), vec2(3.0, 16.0)), CornerRadius::same(2), pal.accent);
        }
        return resp.on_hover_text(label);
    }
    if selected {
        ui.painter().rect_filled(Rect::from_min_size(pos2(r.left(), r.center().y - 8.0), vec2(3.0, 16.0)), CornerRadius::same(2), pal.accent);
    }
    icons::paint(ui.painter(), Rect::from_center_size(r.left_center() + vec2(22.0, 0.0), Vec2::splat(17.0)), icon, fg);
    let font = if selected { semibold(14.0) } else { FontId::proportional(14.0) };
    ui.painter().text(r.left_center() + vec2(48.0, 0.0), Align2::LEFT_CENTER, label, font, fg);
    resp
}

fn recent_card(r: &RecentItem) -> VideoCard {
    VideoCard {
        id: r.id.clone().unwrap_or_else(|| crate::extract::video_id_from_url(&r.url).unwrap_or_default()),
        title: r.title.clone(),
        channel: r.channel.clone(),
        channel_id: r.channel_id.clone(),
        live: r.live,
        duration: (r.dur > 0.0).then_some(r.dur),
        ..Default::default()
    }
}

impl WatchwellApp {
    pub(crate) fn handle_click(&mut self, c: CardClick) {
        match c {
            CardClick::Play(card) => self.play_card(card, None),
            CardClick::Resume(card, pos) => self.play_card(card, Some(pos)),
            CardClick::Channel(id, name) => self.page = Page::Channel(id, name, "videos".into()),
        }
    }

    pub(crate) fn play_card(&mut self, c: VideoCard, start: Option<f64>) {
        self.watching = Some(c.clone());
        self.show_desc = false;
        self.page = Page::Watch;
        if let Ok(p) = &mut self.player {
            p.open(&c.url(), None, start, &self.settings.playback);
        }
        self.browse.load_watch(&c.id);
    }

    pub(crate) fn nav_rail(&mut self, ui: &mut egui::Ui, pal: &Palette, compact: bool) {
        egui::Panel::left(if compact { "nav-compact" } else { "nav" })
            .exact_size(if compact { 72.0 } else { 240.0 })
            .frame(egui::Frame::new().fill(pal.chrome).inner_margin(if compact { egui::Margin::symmetric(12, 8) } else { egui::Margin::symmetric(10, 8) }))
            .show(ui, |ui| {
                let playing = self.player.as_ref().map(|p| p.has_media()).unwrap_or(false);
                let mut items: Vec<(Page, &str, Icon)> = vec![(Page::Home, "Home", Icon::Home), (Page::Live, "Live", Icon::Live), (Page::Subscriptions, "Subscriptions", Icon::Subs)];
                if playing {
                    items.insert(0, (Page::Watch, "Now playing", Icon::Volume));
                }
                let you: [(Page, &str, Icon); 5] = [
                    (Page::History, "History", Icon::Stats),
                    (Page::WatchLater, "Watch later", Icon::Download),
                    (Page::Playlists, "Playlists", Icon::List),
                    (Page::Liked, "Liked videos", Icon::Heart),
                    (Page::Settings, "Settings", Icon::Settings),
                ];
                let is = |a: &Page, b: &Page| std::mem::discriminant(a) == std::mem::discriminant(b) || (matches!(a, Page::Playlist(..)) && matches!(b, Page::Playlists));
                if compact {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for (page, label, icon) in items.into_iter().chain(you) {
                        if nav_item(ui, label, icon, is(&self.page, &page), true, pal).clicked() {
                            self.page = page;
                        }
                    }
                    return;
                }
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (page, label, icon) in items {
                        if nav_item(ui, label, icon, is(&self.page, &page), false, pal).clicked() {
                            self.page = page;
                        }
                    }
                    ui.add_space(8.0);
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().rect_filled(r.shrink2(vec2(12.0, 0.0)), CornerRadius::ZERO, pal.border);
                    ui.add_space(8.0);
                    ui.label(RichText::new("   You").font(semibold(12.5)).color(pal.muted));
                    for (page, label, icon) in you {
                        if nav_item(ui, label, icon, is(&self.page, &page), false, pal).clicked() {
                            self.page = page;
                        }
                    }
                    ui.add_space(8.0);
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().rect_filled(r.shrink2(vec2(12.0, 0.0)), CornerRadius::ZERO, pal.border);
                    ui.add_space(8.0);
                    ui.label(RichText::new("   Subscriptions").font(semibold(12.5)).color(pal.muted));
                    if self.account.signed_in() {
                        let subs = self.account.subs.data.clone().unwrap_or_default();
                        for ch in subs.iter().take(50) {
                            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
                            let sel = matches!(&self.page, Page::Channel(id, ..) if *id == ch.id);
                            if sel || resp.hovered() {
                                ui.painter().rect_filled(r, CornerRadius::same(8), pal.nav_active);
                            }
                            avatar(ui, Rect::from_center_size(r.left_center() + vec2(22.0, 0.0), Vec2::splat(24.0)), &ch.title, ch.thumb.as_deref());
                            let g = ui.painter().layout_job(text_block(&ch.title, FontId::proportional(13.5), pal.text, r.width() - 56.0, 1));
                            ui.painter().galley(pos2(r.left() + 46.0, r.center().y - g.size().y / 2.0), g, pal.text);
                            if resp.clicked() {
                                self.page = Page::Channel(ch.id.clone(), ch.title.clone(), "videos".into());
                            }
                        }
                    } else if self.account.signing_in {
                        ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            ui.add(egui::Spinner::new().color(pal.accent));
                            ui.label(RichText::new("Finish in your browser…").color(pal.muted));
                        });
                    } else {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new("Sign in to see your channels here.").size(12.5).color(pal.muted));
                                ui.add_space(6.0);
                                if pill_button(ui, "Sign in", pal.surface2, pal.text).clicked() {
                                    self.account.sign_in(&self.settings.google);
                                    if self.account.sign_in_error.is_some() {
                                        self.page = Page::Settings;
                                    }
                                }
                            });
                        });
                    }
                });
            });
    }

    fn signed_out_card(&mut self, ui: &mut egui::Ui, pal: &Palette, what: &str) {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(format!("Sign in to see your {what}")).font(semibold(18.0)).color(pal.text));
            ui.add_space(4.0);
            ui.label(RichText::new("Google sign-in opens in your browser once. Everything else happens here.").color(pal.muted));
            ui.add_space(14.0);
            if self.account.signing_in {
                ui.add(egui::Spinner::new().color(pal.accent));
            } else if pill_button(ui, "Sign in with Google", pal.accent, pal.chrome).clicked() {
                self.account.sign_in(&self.settings.google);
                if self.account.sign_in_error.is_some() {
                    self.page = Page::Settings;
                }
            }
            if let Some(e) = &self.account.sign_in_error {
                ui.add_space(6.0);
                ui.colored_label(pal.danger, e);
            }
        });
    }

    fn hero(&mut self, ui: &mut egui::Ui, pal: &Palette) -> Option<CardClick> {
        let featured = self
            .browse
            .home
            .data
            .as_ref()
            .and_then(|sh| sh.iter().flat_map(|s| s.videos.iter()).find(|v| v.live).cloned())?;
        crate::fastpath::prefetch(&featured.id);
        let resume: Vec<RecentItem> = self.settings.recent.iter().filter(|r| !r.live && r.dur > 60.0 && r.pos > 20.0 && r.pos < r.dur - 30.0).take(3).cloned().collect();
        let avail = ui.available_width();
        let side_w = if resume.is_empty() || avail < 900.0 { 0.0 } else { (avail * 0.36).min(420.0) };
        let hero_w = avail - if side_w > 0.0 { side_w + 20.0 } else { 0.0 };
        let h = (hero_w * 9.0 / 16.0).min(300.0);
        let (row, _) = ui.allocate_exact_size(vec2(avail, h), Sense::hover());
        let r = Rect::from_min_size(row.min, vec2(hero_w, h));
        let mut click = None;
        let resp = ui.interact(r, ui.scope_id().with("hero"), Sense::click());
        ui.painter().rect_filled(r, CornerRadius::same(14), pal.surface2);
        let img_w = h * 16.0 / 9.0;
        let ir = Rect::from_min_size(pos2(r.right() - img_w.min(r.width()), r.top()), vec2(img_w.min(r.width()), h));
        paint_thumb(ui, &format!("https://i.ytimg.com/vi/{}/hqdefault_live.jpg", featured.id), ir, 14);
        // Darken toward the text side and the bottom.
        let mut mesh = egui::Mesh::default();
        let dark = Color32::from_rgba_unmultiplied(12, 13, 16, 245);
        let clear = Color32::from_rgba_unmultiplied(12, 13, 16, 0);
        mesh.colored_vertex(r.left_top(), dark);
        mesh.colored_vertex(pos2(r.left() + r.width() * 0.75, r.top()), clear);
        mesh.colored_vertex(r.left_bottom(), dark);
        mesh.colored_vertex(pos2(r.left() + r.width() * 0.75, r.bottom()), clear);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 2, 3);
        ui.painter().rect_filled(Rect::from_min_max(r.min, pos2(ir.left() + 2.0, r.bottom())), CornerRadius { nw: 14, sw: 14, ne: 0, se: 0 }, dark);
        ui.painter().add(egui::Shape::mesh(mesh));
        let pad = 28.0;
        let tw = (r.width() * 0.55).max(280.0);
        let mut y = r.top() + pad;
        let lg = ui.painter().layout_no_wrap("LIVE".into(), semibold(11.0), Color32::WHITE);
        let lb = Rect::from_min_size(pos2(r.left() + pad, y), lg.size() + vec2(12.0, 6.0));
        ui.painter().rect_filled(lb, CornerRadius::same(4), pal.danger);
        ui.painter().galley(lb.min + vec2(6.0, 3.0), lg, Color32::WHITE);
        if let Some(m) = &featured.meta {
            ui.painter().text(pos2(lb.right() + 10.0, lb.center().y), Align2::LEFT_CENTER, m, FontId::proportional(13.0), Color32::from_gray(215));
        }
        y += 34.0;
        let tg = ui.painter().layout_job(text_block(&featured.title, semibold(26.0), Color32::WHITE, tw, 2));
        let th = tg.size().y;
        ui.painter().galley(pos2(r.left() + pad, y), tg, Color32::WHITE);
        y += th + 8.0;
        ui.painter().text(pos2(r.left() + pad, y), Align2::LEFT_TOP, &featured.channel, FontId::proportional(14.0), Color32::from_gray(200));
        let btn = Rect::from_min_size(pos2(r.left() + pad, r.bottom() - pad - 38.0), vec2(136.0, 38.0));
        ui.painter().rect_filled(btn, CornerRadius::same(19), pal.accent);
        icons::paint(ui.painter(), Rect::from_center_size(btn.left_center() + vec2(22.0, 0.0), Vec2::splat(12.0)), Icon::Play, pal.chrome);
        ui.painter().text(btn.left_center() + vec2(36.0, 0.0), Align2::LEFT_CENTER, "Watch now", semibold(14.0), pal.chrome);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            click = Some(CardClick::Play(featured.clone()));
        }

        if side_w > 0.0 {
            let side = Rect::from_min_size(pos2(r.right() + 20.0, row.top()), vec2(side_w, h));
            ui.painter().text(side.left_top(), Align2::LEFT_TOP, "Continue watching", semibold(16.0), pal.text);
            let mut y = side.top() + 32.0;
            let item_h = ((h - 32.0) / 3.0 - 8.0).min(86.0);
            for (i, it) in resume.iter().enumerate() {
                let ir = Rect::from_min_size(pos2(side.left(), y), vec2(side_w, item_h));
                let resp = ui.interact(ir, ui.scope_id().with(("resume", i)), Sense::click());
                ui.painter().rect_filled(ir, CornerRadius::same(10), if resp.hovered() { pal.surface2 } else { pal.surface });
                let tw2 = (item_h - 12.0) * 16.0 / 9.0;
                let t = Rect::from_min_size(ir.min + vec2(6.0, 6.0), vec2(tw2, item_h - 12.0));
                let card = recent_card(it);
                ui.painter().rect_filled(t, CornerRadius::same(7), pal.surface2);
                paint_thumb(ui, &card.thumb(), t, 7);
                let frac = (it.pos / it.dur).clamp(0.0, 1.0) as f32;
                ui.painter().rect_filled(Rect::from_min_size(pos2(t.left(), t.bottom() - 3.0), vec2(t.width() * frac, 3.0)), CornerRadius::ZERO, pal.accent);
                let x = t.right() + 12.0;
                let w = ir.right() - x - 8.0;
                let g = ui.painter().layout_job(text_block(&it.title, semibold(13.5), pal.text, w, 2));
                let gh = g.size().y;
                ui.painter().galley(pos2(x, t.top() + 2.0), g, pal.text);
                let left = (it.dur - it.pos).max(0.0);
                ui.painter().text(
                    pos2(x, t.top() + gh + 6.0),
                    Align2::LEFT_TOP,
                    format!("{} · {} left", it.channel, fmt_dur(left)),
                    FontId::proportional(12.0),
                    pal.muted,
                );
                if resp.clicked() {
                    click = Some(CardClick::Resume(card, it.pos));
                }
                y += item_h + 8.0;
            }
        }
        ui.add_space(26.0);
        click
    }

    pub(crate) fn library_page(&mut self, ui: &mut egui::Ui) {
        let pal = theme::palette(theme::is_dark(ui.ctx()), self.settings.accent);
        if ui.ctx().data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("retry"))).unwrap_or(false) {
            self.browse.clear_errors();
        }
        match self.page.clone() {
            Page::Home => self.browse.load_home(false),
            Page::Live => self.browse.load_topic("Live"),
            Page::Channel(id, _, tab) => self.browse.load_channel(&id, &tab),
            _ => {}
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let full = ui.max_rect();
            ui.painter().rect_filled(full, CornerRadius::ZERO, pal.chrome);
            theme::content_sheet(ui, full, &pal);
            let inner = full.shrink2(vec2(30.0, 0.0));
            let mut content = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(full.left() + 1.0, full.top() + 1.0), full.max)).layout(Layout::top_down(Align::Min)));
            content.set_clip_rect(Rect::from_min_max(pos2(full.left() + 1.0, full.top() + 1.0), full.max));
            let ui = &mut content;
            egui::ScrollArea::vertical().auto_shrink(false).id_salt(format!("{:?}", self.page)).show(ui, |ui| {
                ui.add_space(20.0);
                let mut col = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(inner.left(), ui.cursor().top()), pos2(inner.right(), f32::INFINITY))).layout(Layout::top_down(Align::Min)));
                let clicked = self.page_body(&mut col, &pal);
                let used = col.min_rect().height();
                ui.allocate_space(vec2(1.0, used + 40.0));
                if let Some(c) = clicked {
                    self.handle_click(c);
                }
            });
        });
    }

    fn page_body(&mut self, ui: &mut egui::Ui, pal: &Palette) -> Option<CardClick> {
        let mut clicked: Option<CardClick> = None;
        let mut set = |c: Option<CardClick>| {
            if c.is_some() {
                clicked = c;
            }
        };
        match self.page.clone() {
            Page::Home => {
                let chips = ["All", "Live", "Music", "Sports", "News"];
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for (i, c) in chips.iter().enumerate() {
                        if chip(ui, c, self.home_chip == i, pal).clicked() {
                            self.home_chip = i;
                        }
                    }
                });
                ui.add_space(20.0);
                let filter = chips[self.home_chip];
                if self.home_chip == 0 {
                    set(self.hero(ui, pal));
                    if self.account.signed_in() {
                        if let Some(f) = &self.account.feed.data {
                            if !f.is_empty() {
                                section_title(ui, "Latest from your subscriptions", pal);
                                let n = f.len().min(8);
                                set(video_grid(ui, &f[..n], pal));
                            }
                        }
                    }
                }
                loading(ui, self.browse.home.loading, &self.browse.home.error, pal);
                if let Some(sh) = &self.browse.home.data {
                    for s in sh.iter().filter(|s| filter == "All" || s.title.starts_with(filter)) {
                        let title = s.title.split_once(" · ").map(|(_, t)| t.to_string()).unwrap_or(s.title.clone());
                        section_title(ui, &title, pal);
                        set(video_grid(ui, &s.videos, pal));
                    }
                }
            }
            Page::Live => {
                page_title(ui, "Live", Some("Streaming right now"), pal);
                if let Some(l) = self.browse.topics.get("Live") {
                    loading(ui, l.loading, &l.error, pal);
                    if let Some(sh) = &l.data {
                        for s in sh {
                            section_title(ui, &s.title, pal);
                            set(video_grid(ui, &s.videos, pal));
                        }
                    }
                }
            }
            Page::Subscriptions => {
                page_title(ui, "Subscriptions", Some("Latest uploads from channels you follow"), pal);
                if !self.account.signed_in() {
                    self.signed_out_card(ui, pal, "subscriptions");
                } else {
                    if pill_button(ui, "Refresh", pal.surface2, pal.text).clicked() {
                        self.account.refresh_subs();
                    }
                    ui.add_space(12.0);
                    loading(ui, self.account.subs.loading || self.account.feed.loading, &self.account.feed.error, pal);
                    if let Some(f) = &self.account.feed.data {
                        set(video_grid(ui, f, pal));
                    }
                }
            }
            Page::Search => {
                page_title(ui, &format!("Results for \"{}\"", self.browse.search_query), None, pal);
                loading(ui, self.browse.search.loading, &self.browse.search.error, pal);
                if let Some(r) = &self.browse.search.data {
                    if r.is_empty() {
                        ui.label(RichText::new("No results.").color(pal.muted));
                    }
                    let w = (ui.available_width() * 0.42).clamp(240.0, 400.0);
                    set(video_list(ui, r, pal, w));
                }
            }
            Page::Channel(id, name, tab) => {
                let key = (id.clone(), tab.clone());
                let ch = self.browse.channels.get(&key);
                let data = ch.and_then(|c| c.data.as_ref());
                if let Some(b) = data.and_then(|d| d.banner.clone()) {
                    let w = ui.available_width();
                    let (r, _) = ui.allocate_exact_size(vec2(w, (w / 6.2).min(190.0)), Sense::hover());
                    ui.painter().rect_filled(r, CornerRadius::same(14), pal.surface2);
                    let img = egui::Image::new(b).corner_radius(CornerRadius::same(14)).maintain_aspect_ratio(false).fit_to_exact_size(r.size());
                    if let Ok(egui::load::TexturePoll::Ready { .. }) = img.load_for_size(ui.ctx(), r.size()) {
                        img.paint_at(ui, r);
                    }
                    ui.add_space(18.0);
                }
                let title = data.map(|d| d.title.clone()).filter(|t| !t.is_empty()).unwrap_or(name.clone());
                ui.horizontal(|ui| {
                    let (av, _) = ui.allocate_exact_size(Vec2::splat(88.0), Sense::hover());
                    avatar(ui, av, &title, data.and_then(|d| d.avatar.as_deref()));
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.add_space(8.0);
                        ui.label(RichText::new(&title).font(semibold(26.0)).color(pal.text));
                        if let Some(f) = data.and_then(|d| d.followers) {
                            ui.label(RichText::new(format!("{} subscribers", compact(f))).color(pal.muted));
                        }
                        if let Some(d) = data.map(|d| d.description.clone()).filter(|d| !d.is_empty()) {
                            let g = text_block(d.lines().next().unwrap_or(""), FontId::proportional(13.0), pal.muted, 640.0, 1);
                            ui.label(g);
                        }
                    });
                });
                ui.add_space(14.0);
                let mut new_tab = None;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for (t, l) in [("videos", "Videos"), ("streams", "Live"), ("shorts", "Shorts")] {
                        if chip(ui, l, tab == t, pal).clicked() {
                            new_tab = Some(t.to_string());
                        }
                    }
                });
                ui.add_space(20.0);
                if let Some(c) = ch {
                    loading(ui, c.loading, &c.error, pal);
                }
                if let Some(d) = data {
                    if d.videos.is_empty() {
                        ui.label(RichText::new("Nothing here yet.").color(pal.muted));
                    }
                    set(video_grid(ui, &d.videos, pal));
                }
                if let Some(t) = new_tab {
                    self.page = Page::Channel(id, name, t);
                }
            }
            Page::History | Page::WatchLater => {
                let history = matches!(self.page, Page::History);
                let list = if history { &self.settings.recent } else { &self.settings.saved };
                if history {
                    page_title(ui, "History", Some("What you've watched in Watchwell"), pal);
                } else {
                    page_title(ui, "Watch later", Some("Videos you saved with the Save button"), pal);
                }
                let cards: Vec<VideoCard> = list.iter().map(recent_card).filter(|c| !c.id.is_empty()).collect();
                if cards.is_empty() {
                    ui.label(RichText::new(if history { "Nothing watched yet." } else { "Nothing saved yet." }).color(pal.muted));
                } else if pill_button(ui, if history { "Clear history" } else { "Clear list" }, pal.surface2, pal.text).clicked() {
                    if history {
                        self.settings.recent.clear();
                    } else {
                        self.settings.saved.clear();
                    }
                }
                ui.add_space(16.0);
                let w = (ui.available_width() * 0.36).clamp(220.0, 320.0);
                set(video_list(ui, &cards, pal, w));
            }
            Page::Playlists => {
                page_title(ui, "Playlists", Some("Playlists you own"), pal);
                if !self.account.signed_in() {
                    self.signed_out_card(ui, pal, "playlists");
                } else {
                    loading(ui, self.account.playlists.loading, &self.account.playlists.error, pal);
                    let pls = self.account.playlists.data.clone().unwrap_or_default();
                    if pls.is_empty() && !self.account.playlists.loading {
                        ui.label(RichText::new("No playlists on this account.").color(pal.muted));
                    }
                    let avail = ui.available_width();
                    let cols = ((avail + 20.0) / 300.0).floor().max(1.0) as usize;
                    let w = (avail - 20.0 * (cols as f32 - 1.0)) / cols as f32;
                    for row in pls.chunks(cols) {
                        let th = w * 9.0 / 16.0;
                        let (rr, _) = ui.allocate_exact_size(vec2(avail, th + 50.0), Sense::hover());
                        for (i, p) in row.iter().enumerate() {
                            let rect = Rect::from_min_size(rr.min + vec2(i as f32 * (w + 20.0), 0.0), vec2(w, th + 50.0));
                            let resp = ui.interact(rect, ui.scope_id().with(("pl", &p.id)), Sense::click());
                            let t = Rect::from_min_size(rect.min, vec2(w, th));
                            ui.painter().rect_filled(t, CornerRadius::same(12), pal.surface2);
                            if let Some(u) = &p.thumb {
                                paint_thumb(ui, u, t, 12);
                            }
                            let tag = ui.painter().layout_no_wrap(format!("{} videos", p.count), semibold(12.0), Color32::WHITE);
                            let tr = Rect::from_min_size(t.right_bottom() - tag.size() - vec2(16.0, 12.0), tag.size() + vec2(10.0, 5.0));
                            ui.painter().rect_filled(tr, CornerRadius::same(5), Color32::from_black_alpha(200));
                            ui.painter().galley(tr.min + vec2(5.0, 2.5), tag, Color32::WHITE);
                            let g = ui.painter().layout_job(text_block(&p.title, semibold(14.5), pal.text, w, 1));
                            ui.painter().galley(t.left_bottom() + vec2(0.0, 12.0), g, pal.text);
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if resp.clicked() {
                                self.account.load_playlist(&p.id);
                                self.page = Page::Playlist(p.id.clone(), p.title.clone());
                            }
                        }
                        ui.add_space(16.0);
                    }
                }
            }
            Page::Playlist(id, title) => {
                if pill_button(ui, "← Playlists", pal.surface2, pal.text).clicked() {
                    self.page = Page::Playlists;
                }
                ui.add_space(12.0);
                page_title(ui, &title, None, pal);
                if let Some(l) = self.account.items.get(&id) {
                    loading(ui, l.loading, &l.error, pal);
                    if let Some(v) = &l.data {
                        set(video_list(ui, v, pal, 260.0));
                    }
                }
            }
            Page::Settings => {
                self.settings_page(ui, pal);
            }
            Page::Liked => {
                page_title(ui, "Liked videos", Some("Your 50 most recent likes"), pal);
                if !self.account.signed_in() {
                    self.signed_out_card(ui, pal, "liked videos");
                } else {
                    loading(ui, self.account.liked.loading, &self.account.liked.error, pal);
                    if let Some(v) = &self.account.liked.data {
                        set(video_grid(ui, v, pal));
                    }
                }
            }
            Page::Watch => {}
        }
        clicked
    }

    pub(crate) fn mini_player(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let Ok(p) = &mut self.player else { return };
        if !p.has_media() {
            return;
        }
        let title = p.info.as_ref().map(|i| i.title.clone()).or(self.watching.as_ref().map(|w| w.title.clone())).unwrap_or_default();
        let channel = p.info.as_ref().map(|i| i.author()).or(self.watching.as_ref().map(|w| w.channel.clone())).unwrap_or_default();
        let id = self.watching.as_ref().map(|w| w.id.clone()).or(p.info.as_ref().map(|i| i.id.clone())).unwrap_or_default();
        let live = p.is_live();
        let mut go = false;
        egui::Panel::bottom("mini")
            .exact_size(64.0)
            .frame(egui::Frame::new().fill(pal.chrome).inner_margin(egui::Margin::symmetric(16, 8)).stroke(Stroke::new(1.0, pal.border)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let (t, tr) = ui.allocate_exact_size(vec2(85.0, 48.0), Sense::click());
                    ui.painter().rect_filled(t, CornerRadius::same(6), pal.surface2);
                    paint_thumb(ui, &format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"), t, 6);
                    if tr.clicked() {
                        go = true;
                    }
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add_space(4.0);
                        let g = text_block(&title, semibold(14.0), pal.text, 520.0, 1);
                        if ui.add(egui::Label::new(g).sense(Sense::click())).clicked() {
                            go = true;
                        }
                        ui.horizontal(|ui| {
                            if live {
                                ui.label(RichText::new("LIVE").font(semibold(11.0)).color(pal.danger));
                            }
                            ui.label(RichText::new(&channel).size(12.5).color(pal.muted));
                        });
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill_button(ui, "Back to video", pal.accent, pal.chrome).clicked() {
                            go = true;
                        }
                        ui.add_space(8.0);
                        let paused = p.paused();
                        if icons::button(ui, if paused { Icon::Play } else { Icon::Pause }, 20.0, pal.text).clicked() {
                            p.toggle_pause();
                        }
                    });
                });
            });
        if go {
            self.page = Page::Watch;
        }
    }

    pub(crate) fn chat_panel(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let area = ui.max_rect();
        ui.painter().rect_filled(area, CornerRadius::same(12), pal.surface);
        ui.painter().rect_stroke(area, CornerRadius::same(12), Stroke::new(1.0, pal.border), egui::StrokeKind::Inside);
        // Header
        let head = Rect::from_min_size(area.min, vec2(area.width(), 48.0));
        ui.painter().text(head.left_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, "Live chat", semibold(14.5), pal.text);
        let hide = Rect::from_center_size(head.right_center() - vec2(42.0, 0.0), vec2(56.0, 28.0));
        let hr = ui.interact(hide, ui.scope_id().with("chat-hide"), Sense::click());
        ui.painter().rect_filled(hide, CornerRadius::same(6), if hr.hovered() { pal.surface2.lerp_to_gamma(Color32::WHITE, 0.08) } else { pal.surface2 });
        ui.painter().text(hide.center(), Align2::CENTER_CENTER, "Hide", semibold(12.0), pal.text);
        if hr.clicked() {
            self.settings.show_chat = false;
        }
        ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, pal.border));
        let signed = self.account.signed_in();
        let foot_h = 56.0;
        let foot = Rect::from_min_max(pos2(area.left(), area.bottom() - foot_h), area.max);
        ui.painter().hline(foot.x_range(), foot.top(), Stroke::new(1.0, pal.border));
        let list = Rect::from_min_max(pos2(area.left() + 14.0, head.bottom() + 6.0), pos2(area.right() - 8.0, foot.top() - 4.0));

        let mut list_ui = ui.new_child(UiBuilder::new().max_rect(list).layout(Layout::top_down(Align::Min)));
        list_ui.set_clip_rect(list);
        let chat = &self.browse.chat;
        egui::ScrollArea::vertical()
            .id_salt("chat-list")
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show(&mut list_ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                if chat.unavailable && chat.items.is_empty() {
                    ui.label(RichText::new("Chat is off or unavailable for this stream.").color(pal.muted));
                } else if chat.items.is_empty() {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(pal.muted));
                        ui.label(RichText::new("Connecting to chat…").color(pal.muted));
                    });
                }
                let w = ui.available_width() - 34.0;
                for m in &chat.items {
                    let name_col = if m.owner {
                        pal.warn
                    } else if m.moderator {
                        Color32::from_rgb(138, 180, 248)
                    } else if m.member {
                        Color32::from_rgb(110, 231, 168)
                    } else {
                        pal.muted
                    };
                    let mut job = egui::text::LayoutJob::default();
                    job.wrap.max_width = w - if m.amount.is_some() { 12.0 } else { 0.0 };
                    let f = FontId::proportional(13.5);
                    job.append(&format!("{}  ", m.author.trim_start_matches('@')), 0.0, egui::TextFormat { font_id: semibold(13.0), color: name_col, ..Default::default() });
                    if let Some(a) = &m.amount {
                        job.append(&format!("{a}  "), 0.0, egui::TextFormat { font_id: semibold(13.0), color: pal.accent, ..Default::default() });
                    }
                    job.append(&m.text, 0.0, egui::TextFormat { font_id: f, color: pal.text, ..Default::default() });
                    let g = ui.painter().layout_job(job);
                    let h = g.size().y.max(22.0) + if m.amount.is_some() { 12.0 } else { 0.0 };
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                    if m.amount.is_some() {
                        ui.painter().rect_filled(r, CornerRadius::same(8), pal.accent.gamma_multiply(0.14));
                    }
                    let off = if m.amount.is_some() { vec2(6.0, 6.0) } else { Vec2::ZERO };
                    avatar(ui, Rect::from_min_size(r.min + off, Vec2::splat(22.0)), &m.author, None);
                    ui.painter().galley(r.min + off + vec2(32.0, 2.0), g, pal.text);
                }
            });

        let mut do_send = false;
        let mut foot_ui = ui.new_child(UiBuilder::new().max_rect(foot.shrink2(vec2(12.0, 10.0))).layout(Layout::left_to_right(Align::Center)));
        if !signed {
            foot_ui.label(RichText::new("Sign in to chat").color(pal.muted));
            if pill_button(&mut foot_ui, "Sign in", pal.surface2, pal.text).clicked() {
                self.account.sign_in(&self.settings.google);
                if self.account.sign_in_error.is_some() {
                    self.page = Page::Settings;
                }
            }
        } else {
            let achat = &mut self.account.chat;
            let can_send = !achat.sending && achat.chat_id.is_some();
            let field_w = foot_ui.available_width() - 44.0;
            let (fr, _) = foot_ui.allocate_exact_size(vec2(field_w, 36.0), Sense::hover());
            foot_ui.painter().rect_filled(fr, CornerRadius::same(18), pal.surface2);
            let mut fui = foot_ui.new_child(UiBuilder::new().max_rect(fr.shrink2(vec2(14.0, 8.0))).layout(Layout::left_to_right(Align::Center)));
            let r = fui.add(
                egui::TextEdit::singleline(&mut achat.input)
                    .hint_text(RichText::new("Chat…").color(pal.muted))
                    .frame(egui::Frame::NONE)
                    .desired_width(fr.width() - 28.0)
                    .char_limit(200),
            );
            let (sr, sresp) = foot_ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
            foot_ui.painter().circle_filled(sr.center(), 18.0, if can_send { pal.accent } else { pal.surface2 });
            let c = sr.center();
            foot_ui.painter().add(egui::Shape::convex_polygon(
                vec![c + vec2(-6.0, -6.5), c + vec2(7.0, 0.0), c + vec2(-6.0, 6.5), c + vec2(-3.5, 0.0)],
                pal.chrome,
                Stroke::NONE,
            ));
            do_send = (sresp.clicked() || (r.lost_focus() && foot_ui.input(|i| i.key_pressed(egui::Key::Enter)))) && can_send;
        }
        if do_send {
            self.account.send_chat();
            self.browse.chat_poll_soon();
        }
    }

    pub(crate) fn account_settings(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        ui.heading("Account");
        if self.account.signed_in() {
            let name = self.account.me.data.as_ref().map(|c| c.title.clone()).unwrap_or_else(|| "Google account".into());
            ui.horizontal(|ui| {
                ui.label(format!("Signed in as {name}"));
                if ui.button("Sign out").clicked() {
                    self.account.sign_out();
                }
            });
        } else {
            let builtin = option_env!("WATCHWELL_GOOGLE_CLIENT_ID").is_some();
            if !builtin {
                ui.label(
                    RichText::new(
                        "Google sign-in needs your own OAuth client (free). In Google Cloud Console: create a project, enable \
                         \"YouTube Data API v3\", set up the OAuth consent screen (External, add yourself as a test user), then \
                         Credentials → Create OAuth client ID → Desktop app. Paste the ID and secret here.",
                    )
                    .color(pal.muted)
                    .small(),
                );
                if ui.link("Open Google Cloud Console").clicked() {
                    crate::net::open_browser("https://console.cloud.google.com/apis/credentials");
                }
            }
            egui::Grid::new("oauth").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Client ID");
                ui.add(egui::TextEdit::singleline(&mut self.settings.google.client_id).desired_width(230.0));
                ui.end_row();
                ui.label("Client secret");
                ui.add(egui::TextEdit::singleline(&mut self.settings.google.client_secret).password(true).desired_width(230.0));
                ui.end_row();
            });
            ui.horizontal(|ui| {
                if self.account.signing_in {
                    ui.add(egui::Spinner::new().color(pal.accent));
                    ui.label("Waiting for browser sign-in…");
                } else if ui.button("Sign in with Google").clicked() {
                    self.account.sign_in(&self.settings.google);
                }
            });
            if let Some(e) = &self.account.sign_in_error {
                ui.colored_label(pal.danger, e);
            }
        }
    }
}
