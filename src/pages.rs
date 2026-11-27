//! YouTube-style pages: Home, Live, Subscriptions, Search, Channel, Library, History,
//! the Watch page (player + info + comments + Up next), live chat and the mini player.

use crate::app::{Page, WatchwellApp};
use crate::icons::{self, Icon};
use crate::theme::{self, Palette};
use crate::youtube::VideoCard;
use eframe::egui::{self, Align, Color32, CornerRadius, Layout, Rect, RichText, Sense, Stroke, Vec2};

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

/// Paint a thumbnail; on load failure keep the neutral placeholder.
pub fn paint_thumb(ui: &mut egui::Ui, url: &str, r: Rect, radius: u8) {
    let img = egui::Image::new(url.to_string()).corner_radius(CornerRadius::same(radius)).fit_to_exact_size(r.size());
    if let Ok(egui::load::TexturePoll::Ready { .. }) = img.load_for_size(ui.ctx(), r.size()) {
        img.paint_at(ui, r);
    }
}

fn badge(ui: &egui::Ui, thumb: Rect, c: &VideoCard, pal: &Palette) {
    let b = if c.live { Some(("LIVE".to_string(), pal.danger)) } else { c.duration.map(|d| (fmt_dur(d), Color32::from_black_alpha(210))) };
    if let Some((t, bg)) = b {
        let g = ui.painter().layout_no_wrap(t, egui::FontId::proportional(11.5), Color32::WHITE);
        let br = Rect::from_min_size(thumb.right_bottom() - g.size() - Vec2::new(14.0, 10.0), g.size() + Vec2::new(8.0, 4.0));
        ui.painter().rect_filled(br, CornerRadius::same(4), bg);
        ui.painter().galley(br.min + Vec2::new(4.0, 2.0), g, Color32::WHITE);
    }
}

pub enum CardClick {
    Play(VideoCard),
    Channel(String, String),
}

/// Clickable channel name; returns a CardClick if it has a channel id and was clicked.
fn channel_label(ui: &mut egui::Ui, c: &VideoCard, pal: &Palette, size: f32) -> Option<CardClick> {
    let r = ui.add(egui::Label::new(RichText::new(&c.channel).color(pal.muted).size(size)).truncate().selectable(false).sense(Sense::click()));
    if c.channel_id.is_some() && r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if r.clicked() {
        if let Some(id) = &c.channel_id {
            return Some(CardClick::Channel(id.clone(), c.channel.clone()));
        }
    }
    None
}

/// Responsive thumbnail grid (YouTube home style).
pub fn video_grid(ui: &mut egui::Ui, cards: &[VideoCard], pal: &Palette) -> Option<CardClick> {
    let mut clicked = None;
    let avail = ui.available_width();
    let gap = 16.0;
    let cols = ((avail + gap) / (290.0 + gap)).floor().clamp(1.0, 6.0) as usize;
    let w = (avail - gap * (cols as f32 - 1.0)) / cols as f32;
    let thumb_h = w * 9.0 / 16.0;
    for row in cards.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for c in row {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, thumb_h + 74.0), Sense::click());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let thumb = Rect::from_min_size(rect.min, Vec2::new(w, thumb_h));
                ui.painter().rect_filled(thumb, CornerRadius::same(12), pal.surface2);
                paint_thumb(ui, &c.thumb(), thumb, 12);
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                badge(ui, thumb, c, pal);
                let text_rect = Rect::from_min_max(thumb.left_bottom() + Vec2::new(2.0, 9.0), rect.right_bottom());
                ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect).layout(Layout::top_down(Align::Min)), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let title_col = if resp.hovered() { pal.accent } else { pal.text };
                    ui.add(egui::Label::new(RichText::new(&c.title).strong().size(14.5).color(title_col)).truncate().selectable(false));
                    if let Some(cc) = channel_label(ui, c, pal, 13.0) {
                        clicked = Some(cc);
                    }
                    let m = card_meta(c);
                    if !m.is_empty() {
                        ui.add(egui::Label::new(RichText::new(m).color(pal.muted).size(12.5)).truncate().selectable(false));
                    }
                });
                if resp.clicked() && clicked.is_none() {
                    clicked = Some(CardClick::Play(c.clone()));
                }
            }
        });
        ui.add_space(18.0);
    }
    clicked
}

/// Compact list (Up next / search-style row).
pub fn video_list(ui: &mut egui::Ui, cards: &[VideoCard], pal: &Palette, thumb_w: f32) -> Option<CardClick> {
    let mut clicked = None;
    let th = thumb_w * 9.0 / 16.0;
    for c in cards {
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, th + 8.0), Sense::click());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        if resp.hovered() {
            ui.painter().rect_filled(rect.expand(3.0), CornerRadius::same(10), pal.surface2.gamma_multiply(0.6));
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let thumb = Rect::from_min_size(rect.min + Vec2::new(0.0, 4.0), Vec2::new(thumb_w, th));
        ui.painter().rect_filled(thumb, CornerRadius::same(8), pal.surface2);
        paint_thumb(ui, &c.thumb(), thumb, 8);
        badge(ui, thumb, c, pal);
        let text = Rect::from_min_max(egui::pos2(thumb.right() + 10.0, thumb.top()), rect.right_bottom());
        ui.scope_builder(egui::UiBuilder::new().max_rect(text).layout(Layout::top_down(Align::Min)), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(egui::Label::new(RichText::new(&c.title).strong().size(13.5)).wrap_mode(egui::TextWrapMode::Truncate).selectable(false));
            if let Some(cc) = channel_label(ui, c, pal, 12.5) {
                clicked = Some(cc);
            }
            let m = card_meta(c);
            if !m.is_empty() {
                ui.add(egui::Label::new(RichText::new(m).color(pal.muted).size(12.0)).truncate().selectable(false));
            }
        });
        if resp.clicked() && clicked.is_none() {
            clicked = Some(CardClick::Play(c.clone()));
        }
    }
    clicked
}

fn page_header(ui: &mut egui::Ui, title: &str, sub: Option<&str>, pal: &Palette) {
    ui.add_space(4.0);
    ui.label(RichText::new(title).size(22.0).strong());
    if let Some(s) = sub {
        ui.label(RichText::new(s).color(pal.muted));
    }
    ui.add_space(10.0);
}

fn loading_line(ui: &mut egui::Ui, loading: bool, error: &Option<String>, pal: &Palette) {
    if loading {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().color(pal.accent));
            ui.label(RichText::new("Loading…").color(pal.muted));
        });
    } else if let Some(e) = error {
        ui.horizontal(|ui| {
            ui.colored_label(pal.danger, e);
            if ui.button("Try again").clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("retry"), true));
            }
        });
    }
}

fn shelf_title(ui: &mut egui::Ui, t: &str) {
    if !t.is_empty() {
        ui.label(RichText::new(t).size(18.0).strong());
        ui.add_space(6.0);
    }
}

fn nav_item(ui: &mut egui::Ui, label: &str, icon: Icon, selected: bool, pal: &Palette) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::click());
    let bg = if selected {
        pal.accent.gamma_multiply(0.18)
    } else if resp.hovered() {
        pal.surface2
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(r, CornerRadius::same(9), bg);
    let fg = if selected { pal.accent } else { pal.text };
    icons::paint(ui.painter(), Rect::from_center_size(r.left_center() + Vec2::new(20.0, 0.0), Vec2::splat(16.0)), icon, fg);
    ui.painter().text(r.left_center() + Vec2::new(42.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), fg);
    resp
}

impl WatchwellApp {
    pub(crate) fn handle_click(&mut self, c: CardClick) {
        match c {
            CardClick::Play(card) => self.play_card(card),
            CardClick::Channel(id, name) => self.page = Page::Channel(id, name, "videos".into()),
        }
    }

    pub(crate) fn play_card(&mut self, c: VideoCard) {
        self.link = c.url();
        self.watching = Some(c.clone());
        self.show_desc = false;
        self.page = Page::Watch;
        if let Ok(p) = &mut self.player {
            p.open(&c.url(), None, None, &self.settings.playback);
        }
        self.browse.load_watch(&c.id);
    }

    pub(crate) fn nav_rail(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        egui::Panel::left("nav")
            .exact_size(214.0)
            .frame(egui::Frame::new().fill(pal.surface).inner_margin(egui::Margin::symmetric(10, 12)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    let playing = self.player.as_ref().map(|p| p.has_media()).unwrap_or(false);
                    let mut items: Vec<(Page, &str, Icon)> = vec![
                        (Page::Home, "Home", Icon::Home),
                        (Page::Live, "Live", Icon::Live),
                        (Page::Subscriptions, "Subscriptions", Icon::Subs),
                    ];
                    if playing {
                        items.insert(0, (Page::Watch, "Now playing", Icon::Volume));
                    }
                    let lib: [(Page, &str, Icon); 3] = [
                        (Page::History, "History", Icon::Stats),
                        (Page::Playlists, "Playlists", Icon::List),
                        (Page::Liked, "Liked videos", Icon::Heart),
                    ];
                    for (page, label, icon) in items {
                        let sel = std::mem::discriminant(&self.page) == std::mem::discriminant(&page);
                        if nav_item(ui, label, icon, sel, pal).clicked() {
                            self.page = page;
                        }
                    }
                    ui.add_space(6.0);
                    ui.separator();
                    ui.label(RichText::new("You").color(pal.muted).small());
                    for (page, label, icon) in lib {
                        let sel = std::mem::discriminant(&self.page) == std::mem::discriminant(&page)
                            || (matches!(self.page, Page::Playlist(..)) && matches!(page, Page::Playlists));
                        if nav_item(ui, label, icon, sel, pal).clicked() {
                            self.page = page;
                        }
                    }
                    ui.add_space(6.0);
                    ui.separator();
                    if self.account.signed_in() {
                        ui.label(RichText::new("Subscriptions").color(pal.muted).small());
                        let subs = self.account.subs.data.clone().unwrap_or_default();
                        for ch in subs.iter().take(40) {
                            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
                            let sel = matches!(&self.page, Page::Channel(id, ..) if *id == ch.id);
                            if sel || resp.hovered() {
                                ui.painter().rect_filled(r, CornerRadius::same(8), pal.surface2);
                            }
                            let av = Rect::from_center_size(r.left_center() + Vec2::new(18.0, 0.0), Vec2::splat(24.0));
                            ui.painter().circle_filled(av.center(), 12.0, pal.surface2);
                            if let Some(t) = &ch.thumb {
                                let img = egui::Image::new(t.clone()).corner_radius(CornerRadius::same(12)).fit_to_exact_size(av.size());
                                if let Ok(egui::load::TexturePoll::Ready { .. }) = img.load_for_size(ui.ctx(), av.size()) {
                                    img.paint_at(ui, av);
                                }
                            }
                            let g = ui.painter().layout(ch.title.clone(), egui::FontId::proportional(13.0), pal.text, r.width() - 50.0);
                            ui.painter().galley(egui::pos2(r.left() + 40.0, r.center().y - g.size().y / 2.0), g, pal.text);
                            if resp.clicked() {
                                self.page = Page::Channel(ch.id.clone(), ch.title.clone(), "videos".into());
                            }
                        }
                    } else if self.account.signing_in {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().color(pal.accent));
                            ui.label("Finish in your browser…");
                        });
                    } else {
                        ui.label(RichText::new("Sign in to see your subscriptions, playlists and likes.").color(pal.muted).small());
                        if icons::pill(ui, Icon::Play, "Sign in", pal.surface2, pal.text).clicked() {
                            self.account.sign_in(&self.settings.google);
                            if self.account.sign_in_error.is_some() {
                                self.show_settings = true;
                            }
                        }
                    }
                });
            });
    }

    fn signed_out_card(&mut self, ui: &mut egui::Ui, pal: &Palette, what: &str) {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(format!("Sign in to see your {what}")).size(18.0).strong());
            ui.label(RichText::new("Google sign-in opens in your browser once. Videos always play here in Watchwell.").color(pal.muted));
            ui.add_space(10.0);
            if self.account.signing_in {
                ui.add(egui::Spinner::new().color(pal.accent));
            } else if icons::pill(ui, Icon::Play, "Sign in with Google", pal.accent, pal.on_accent).clicked() {
                self.account.sign_in(&self.settings.google);
                if self.account.sign_in_error.is_some() {
                    self.show_settings = true;
                }
            }
            if let Some(e) = &self.account.sign_in_error {
                ui.colored_label(pal.danger, e);
            }
        });
    }

    pub(crate) fn library_page(&mut self, ui: &mut egui::Ui) {
        let pal = theme::palette(theme::is_dark(ui.ctx()), self.settings.accent);
        if ui.ctx().data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("retry"))).unwrap_or(false) {
            self.browse.clear_errors();
        }
        // Kick off loads for the visible page.
        match self.page.clone() {
            Page::Home => self.browse.load_home(false),
            Page::Live => self.browse.load_topic("Live"),
            Page::Channel(id, _, tab) => self.browse.load_channel(&id, &tab),
            _ => {}
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            egui::Frame::new().fill(pal.bg).inner_margin(egui::Margin::symmetric(24, 16)).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                egui::ScrollArea::vertical().auto_shrink(false).id_salt(format!("{:?}", self.page)).show(ui, |ui| {
                    let mut clicked: Option<CardClick> = None;
                    let mut set = |c: Option<CardClick>| {
                        if c.is_some() {
                            clicked = c;
                        }
                    };
                    match self.page.clone() {
                        Page::Home => {
                            if self.account.signed_in() {
                                if let Some(f) = &self.account.feed.data {
                                    if !f.is_empty() {
                                        shelf_title(ui, "Latest from your subscriptions");
                                        let n = f.len().min(12);
                                        set(video_grid(ui, &f[..n], &pal));
                                    }
                                }
                            }
                            loading_line(ui, self.browse.home.loading, &self.browse.home.error, &pal);
                            if let Some(sh) = &self.browse.home.data {
                                for s in sh {
                                    shelf_title(ui, &s.title);
                                    set(video_grid(ui, &s.videos, &pal));
                                }
                            }
                        }
                        Page::Live => {
                            page_header(ui, "Live", Some("Streaming right now"), &pal);
                            if let Some(l) = self.browse.topics.get("Live") {
                                loading_line(ui, l.loading, &l.error, &pal);
                                if let Some(sh) = &l.data {
                                    for s in sh {
                                        shelf_title(ui, &s.title);
                                        set(video_grid(ui, &s.videos, &pal));
                                    }
                                }
                            }
                        }
                        Page::Subscriptions => {
                            ui.horizontal_top(|ui| {
                                ui.vertical(|ui| page_header(ui, "Subscriptions", Some("Latest uploads from channels you follow"), &pal));
                                if self.account.signed_in() {
                                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                        if ui.button("Refresh").clicked() {
                                            self.account.refresh_subs();
                                        }
                                    });
                                }
                            });
                            if !self.account.signed_in() {
                                self.signed_out_card(ui, &pal, "subscriptions");
                            } else {
                                loading_line(ui, self.account.subs.loading || self.account.feed.loading, &self.account.feed.error, &pal);
                                if let Some(f) = &self.account.feed.data {
                                    set(video_grid(ui, f, &pal));
                                }
                            }
                        }
                        Page::Search => {
                            page_header(ui, &format!("Results for \"{}\"", self.browse.search_query), None, &pal);
                            loading_line(ui, self.browse.search.loading, &self.browse.search.error, &pal);
                            if let Some(r) = &self.browse.search.data {
                                if r.is_empty() {
                                    ui.label(RichText::new("No results.").color(pal.muted));
                                }
                                set(video_list(ui, r, &pal, 360.0));
                            }
                        }
                        Page::Channel(id, name, tab) => {
                            let key = (id.clone(), tab.clone());
                            let ch = self.browse.channels.get(&key);
                            let data = ch.and_then(|c| c.data.as_ref());
                            if let Some(b) = data.and_then(|d| d.banner.clone()) {
                                let w = ui.available_width();
                                let (r, _) = ui.allocate_exact_size(Vec2::new(w, (w / 6.2).min(200.0)), Sense::hover());
                                ui.painter().rect_filled(r, CornerRadius::same(14), pal.surface2);
                                let img = egui::Image::new(b).corner_radius(CornerRadius::same(14)).maintain_aspect_ratio(false).fit_to_exact_size(r.size());
                                if let Ok(egui::load::TexturePoll::Ready { .. }) = img.load_for_size(ui.ctx(), r.size()) {
                                    img.paint_at(ui, r);
                                }
                                ui.add_space(12.0);
                            }
                            ui.horizontal(|ui| {
                                let (av, _) = ui.allocate_exact_size(Vec2::splat(84.0), Sense::hover());
                                ui.painter().circle_filled(av.center(), 42.0, pal.surface2);
                                if let Some(a) = data.and_then(|d| d.avatar.clone()) {
                                    let img = egui::Image::new(a).corner_radius(CornerRadius::same(42)).fit_to_exact_size(av.size());
                                    if let Ok(egui::load::TexturePoll::Ready { .. }) = img.load_for_size(ui.ctx(), av.size()) {
                                        img.paint_at(ui, av);
                                    }
                                }
                                ui.vertical(|ui| {
                                    let title = data.map(|d| d.title.clone()).filter(|t| !t.is_empty()).unwrap_or(name.clone());
                                    ui.label(RichText::new(title).size(24.0).strong());
                                    if let Some(f) = data.and_then(|d| d.followers) {
                                        ui.label(RichText::new(format!("{} subscribers", compact(f))).color(pal.muted));
                                    }
                                    if let Some(d) = data.map(|d| d.description.clone()).filter(|d| !d.is_empty()) {
                                        ui.add(egui::Label::new(RichText::new(d.lines().next().unwrap_or("")).color(pal.muted)).truncate());
                                    }
                                });
                            });
                            ui.add_space(8.0);
                            let mut new_tab = None;
                            ui.horizontal(|ui| {
                                for (t, l) in [("videos", "Videos"), ("streams", "Live"), ("shorts", "Shorts")] {
                                    if ui.selectable_label(tab == t, RichText::new(l).size(15.0)).clicked() {
                                        new_tab = Some(t.to_string());
                                    }
                                }
                            });
                            ui.separator();
                            ui.add_space(8.0);
                            if let Some(c) = ch {
                                loading_line(ui, c.loading, &c.error, &pal);
                            }
                            if let Some(d) = data {
                                if d.videos.is_empty() {
                                    ui.label(RichText::new("Nothing here yet.").color(pal.muted));
                                }
                                set(video_grid(ui, &d.videos, &pal));
                            }
                            if let Some(t) = new_tab {
                                self.page = Page::Channel(id, name, t);
                            }
                        }
                        Page::History => {
                            page_header(ui, "History", Some("Videos you've watched in Watchwell"), &pal);
                            let cards: Vec<VideoCard> = self
                                .settings
                                .recent
                                .iter()
                                .map(|r| VideoCard {
                                    id: r.id.clone().unwrap_or_else(|| crate::extract::video_id_from_url(&r.url).unwrap_or_default()),
                                    title: r.title.clone(),
                                    channel: r.channel.clone(),
                                    channel_id: r.channel_id.clone(),
                                    live: r.live,
                                    ..Default::default()
                                })
                                .filter(|c| !c.id.is_empty())
                                .collect();
                            if cards.is_empty() {
                                ui.label(RichText::new("Nothing watched yet.").color(pal.muted));
                            } else if ui.button("Clear history").clicked() {
                                self.settings.recent.clear();
                            }
                            ui.add_space(8.0);
                            set(video_list(ui, &cards, &pal, 300.0));
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new("YouTube doesn't let third-party apps read your YouTube watch history, so this list is Watchwell's own.")
                                    .small()
                                    .color(pal.muted),
                            );
                        }
                        Page::Playlists => {
                            page_header(ui, "Playlists", Some("Playlists you own"), &pal);
                            if !self.account.signed_in() {
                                self.signed_out_card(ui, &pal, "playlists");
                            } else {
                                loading_line(ui, self.account.playlists.loading, &self.account.playlists.error, &pal);
                                let pls = self.account.playlists.data.clone().unwrap_or_default();
                                if pls.is_empty() && !self.account.playlists.loading {
                                    ui.label(RichText::new("No playlists on this account.").color(pal.muted));
                                }
                                let avail = ui.available_width();
                                let cols = ((avail + 16.0) / 306.0).floor().max(1.0) as usize;
                                let w = (avail - 16.0 * (cols as f32 - 1.0)) / cols as f32;
                                for row in pls.chunks(cols) {
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing.x = 16.0;
                                        for p in row {
                                            let th = w * 9.0 / 16.0;
                                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, th + 48.0), Sense::click());
                                            let t = Rect::from_min_size(rect.min, Vec2::new(w, th));
                                            ui.painter().rect_filled(t, CornerRadius::same(12), pal.surface2);
                                            if let Some(u) = &p.thumb {
                                                paint_thumb(ui, u, t, 12);
                                            }
                                            let band = Rect::from_min_max(egui::pos2(t.right() - 90.0, t.top()), t.max);
                                            ui.painter().rect_filled(band, CornerRadius { nw: 0, ne: 12, sw: 0, se: 12 }, Color32::from_black_alpha(170));
                                            ui.painter().text(band.center(), egui::Align2::CENTER_CENTER, format!("{} videos", p.count), egui::FontId::proportional(13.0), Color32::WHITE);
                                            if resp.hovered() {
                                                ui.painter().rect_stroke(t, CornerRadius::same(12), Stroke::new(2.0, pal.accent), egui::StrokeKind::Inside);
                                            }
                                            ui.painter().text(t.left_bottom() + Vec2::new(2.0, 10.0), egui::Align2::LEFT_TOP, &p.title, egui::FontId::proportional(14.5), pal.text);
                                            if resp.clicked() {
                                                self.account.load_playlist(&p.id);
                                                self.page = Page::Playlist(p.id.clone(), p.title.clone());
                                            }
                                        }
                                    });
                                    ui.add_space(14.0);
                                }
                            }
                        }
                        Page::Playlist(id, title) => {
                            if ui.button("← Playlists").clicked() {
                                self.page = Page::Playlists;
                            }
                            page_header(ui, &title, None, &pal);
                            if let Some(l) = self.account.items.get(&id) {
                                loading_line(ui, l.loading, &l.error, &pal);
                                if let Some(v) = &l.data {
                                    set(video_list(ui, v, &pal, 260.0));
                                }
                            }
                        }
                        Page::Liked => {
                            page_header(ui, "Liked videos", Some("Your 50 most recent likes"), &pal);
                            if !self.account.signed_in() {
                                self.signed_out_card(ui, &pal, "liked videos");
                            } else {
                                loading_line(ui, self.account.liked.loading, &self.account.liked.error, &pal);
                                if let Some(v) = &self.account.liked.data {
                                    set(video_grid(ui, v, &pal));
                                }
                            }
                        }
                        Page::Watch => {}
                    }
                    if let Some(c) = clicked {
                        self.handle_click(c);
                    }
                });
            });
        });
    }

    pub(crate) fn mini_player(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let Ok(p) = &mut self.player else { return };
        if !p.has_media() {
            return;
        }
        let title = p.info.as_ref().map(|i| i.title.clone()).or(self.watching.as_ref().map(|w| w.title.clone())).unwrap_or_default();
        let live = p.is_live();
        let mut go = false;
        egui::Panel::bottom("mini")
            .exact_size(56.0)
            .frame(egui::Frame::new().fill(pal.surface).inner_margin(egui::Margin::symmetric(16, 8)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let paused = p.paused();
                    if icons::button(ui, if paused { Icon::Play } else { Icon::Pause }, 20.0, pal.text).clicked() {
                        p.toggle_pause();
                    }
                    if live {
                        ui.label(RichText::new("LIVE").color(pal.danger).strong().size(11.0));
                    }
                    let r = ui.add(egui::Label::new(RichText::new(&title).strong()).truncate().sense(Sense::click()));
                    if r.clicked() {
                        go = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icons::pill(ui, Icon::Fullscreen, "Back to video", pal.accent, pal.on_accent).clicked() {
                            go = true;
                        }
                    });
                });
            });
        if go {
            self.page = Page::Watch;
        }
    }

    pub(crate) fn chat_panel(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        egui::Frame::new()
            .fill(pal.surface)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size() - Vec2::splat(24.0));
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Live chat").strong().size(16.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Hide").clicked() {
                            self.settings.show_chat = false;
                        }
                    });
                });
                ui.separator();
                if !self.account.signed_in() {
                    ui.label(RichText::new("Sign in to read and send live chat.").color(pal.muted));
                    ui.label(
                        RichText::new("Chat uses YouTube's official API, which requires a signed-in account.")
                            .color(pal.muted)
                            .small(),
                    );
                    return;
                }
                let chat = &mut self.account.chat;
                if chat.resolved && chat.chat_id.is_none() && chat.error.is_none() {
                    ui.label(RichText::new("Chat is off or unavailable for this stream.").color(pal.muted));
                    return;
                }
                if let Some(e) = &chat.error {
                    ui.colored_label(pal.danger, e);
                }
                let input_h = 44.0;
                let list_h = (ui.available_height() - input_h - 26.0).max(80.0);
                egui::ScrollArea::vertical()
                    .max_height(list_h)
                    .auto_shrink(false)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        if chat.messages.is_empty() {
                            ui.label(RichText::new(if chat.chat_id.is_some() { "Waiting for messages…" } else { "Connecting…" }).color(pal.muted));
                        }
                        for m in &chat.messages {
                            let name_col = if m.is_owner {
                                pal.warn
                            } else if m.is_mod {
                                Color32::from_rgb(94, 132, 241)
                            } else if m.is_member {
                                pal.ok
                            } else {
                                pal.muted
                            };
                            let frame = if m.super_chat.is_some() {
                                egui::Frame::new().fill(pal.accent.gamma_multiply(0.2)).corner_radius(CornerRadius::same(6)).inner_margin(egui::Margin::same(6))
                            } else {
                                egui::Frame::new()
                            };
                            frame.show(ui, |ui| {
                                let mut job = egui::text::LayoutJob::default();
                                job.wrap.max_width = ui.available_width();
                                let f = egui::FontId::proportional(13.5);
                                job.append(&format!("{}  ", m.author), 0.0, egui::TextFormat { font_id: f.clone(), color: name_col, ..Default::default() });
                                if let Some(a) = &m.super_chat {
                                    job.append(&format!("{a}  "), 0.0, egui::TextFormat { font_id: f.clone(), color: pal.accent, ..Default::default() });
                                }
                                job.append(&m.text, 0.0, egui::TextFormat { font_id: f, color: pal.text, ..Default::default() });
                                ui.label(job);
                            });
                        }
                    });
                ui.add_space(4.0);
                let can_send = !chat.sending && chat.chat_id.is_some();
                let mut do_send = false;
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut chat.input)
                            .hint_text("Say something…")
                            .desired_width(ui.available_width() - 64.0)
                            .char_limit(200),
                    );
                    let send = ui.add_enabled(can_send, egui::Button::new("Send"));
                    do_send = send.clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                });
                if do_send {
                    self.account.send_chat();
                }
                let chat = &self.account.chat;
                if let Some(st) = chat.started {
                    let hrs = st.elapsed().as_secs_f64() / 3600.0;
                    let per_hr = if hrs > 0.01 { chat.calls as f64 * 5.0 / hrs } else { 0.0 };
                    ui.label(
                        RichText::new(format!("API use: {} units this session (~{:.0}/h of 10,000/day)", chat.calls * 5, per_hr))
                            .color(pal.muted)
                            .small(),
                    );
                }
            });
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
