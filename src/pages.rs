//! Library pages: Home (subscriptions), Search, Playlists, Liked, plus live chat and the mini player.

use crate::app::{Page, WatchwellApp};
use crate::icons::{self, Icon};
use crate::theme::{self, Palette};
use crate::youtube::VideoCard;
use eframe::egui::{self, Align, Color32, CornerRadius, Layout, Rect, RichText, Sense, Stroke, Vec2};

pub fn time_ago(iso: &str) -> String {
    // ISO-8601 → rough "x days ago" without a date library.
    let parse = |s: &str| -> Option<i64> {
        let (date, time) = s.split_once('T')?;
        let mut d = date.split('-').map(|x| x.parse::<i64>().ok());
        let (y, m, dd) = (d.next()??, d.next()??, d.next()??);
        let mut t = time.split(|c| c == ':' || c == '+' || c == 'Z' || c == '.').map(|x| x.parse::<i64>().ok());
        let (h, mi) = (t.next()??, t.next()??);
        // days from civil (Howard Hinnant)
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

fn fmt_dur(t: f64) -> String {
    let t = t as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}

fn compact(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1000..=999_999 => format!("{:.1}K", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// Paint a thumbnail; on load failure keep the neutral placeholder instead of an error glyph.
fn paint_thumb(ui: &mut egui::Ui, url: &str, r: Rect) {
    let img = egui::Image::new(url.to_string()).corner_radius(CornerRadius::same(10)).fit_to_exact_size(r.size());
    match img.load_for_size(ui.ctx(), r.size()) {
        Ok(egui::load::TexturePoll::Ready { .. }) => img.paint_at(ui, r),
        Ok(egui::load::TexturePoll::Pending { .. }) => {}
        Err(_) => {}
    }
}

/// Responsive thumbnail grid. Returns the clicked card.
pub fn video_grid(ui: &mut egui::Ui, cards: &[VideoCard], pal: &Palette) -> Option<VideoCard> {
    let mut clicked = None;
    let avail = ui.available_width();
    let min_w = 250.0;
    let gap = 18.0;
    let cols = ((avail + gap) / (min_w + gap)).floor().max(1.0) as usize;
    let w = (avail - gap * (cols as f32 - 1.0)) / cols as f32;
    let thumb_h = w * 9.0 / 16.0;
    for row in cards.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for c in row {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, thumb_h + 78.0), Sense::click());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let thumb = Rect::from_min_size(rect.min, Vec2::new(w, thumb_h));
                ui.painter().rect_filled(thumb, CornerRadius::same(10), pal.surface2);
                paint_thumb(ui, &c.thumb(), thumb);
                if resp.hovered() {
                    ui.painter().rect_stroke(thumb, CornerRadius::same(10), Stroke::new(2.0, pal.accent), egui::StrokeKind::Inside);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let badge = if c.live { Some(("LIVE".to_string(), pal.danger)) } else { c.duration.map(|d| (fmt_dur(d), Color32::from_black_alpha(200))) };
                if let Some((t, bg)) = badge {
                    let g = ui.painter().layout_no_wrap(t, egui::FontId::proportional(11.5), Color32::WHITE);
                    let br = Rect::from_min_size(thumb.right_bottom() - g.size() - Vec2::new(16.0, 12.0), g.size() + Vec2::new(10.0, 4.0));
                    ui.painter().rect_filled(br, CornerRadius::same(4), bg);
                    ui.painter().galley(br.min + Vec2::new(5.0, 2.0), g, Color32::WHITE);
                }
                let text_rect = Rect::from_min_max(thumb.left_bottom() + Vec2::new(2.0, 8.0), rect.right_bottom());
                ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect).layout(Layout::top_down(Align::Min)), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(egui::Label::new(RichText::new(&c.title).strong().size(14.0)).truncate().selectable(false));
                    ui.add(egui::Label::new(RichText::new(&c.channel).color(pal.muted).size(12.5)).truncate().selectable(false));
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
                    if !meta.is_empty() {
                        ui.add(egui::Label::new(RichText::new(meta.join(" · ")).color(pal.muted).size(12.0)).selectable(false));
                    }
                });
                if resp.clicked() {
                    clicked = Some(c.clone());
                }
            }
        });
        ui.add_space(14.0);
    }
    clicked
}

fn page_header(ui: &mut egui::Ui, title: &str, sub: Option<&str>, pal: &Palette) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).size(24.0).strong());
    if let Some(s) = sub {
        ui.label(RichText::new(s).color(pal.muted));
    }
    ui.add_space(10.0);
}

fn state_line<T>(ui: &mut egui::Ui, l: &crate::account::Loadable<T>, pal: &Palette) {
    if l.loading {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().color(pal.accent));
            ui.label(RichText::new("Loading…").color(pal.muted));
        });
    }
    if let Some(e) = &l.error {
        ui.colored_label(pal.danger, e);
    }
}

impl WatchwellApp {
    pub(crate) fn nav_rail(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        egui::Panel::left("nav")
            .exact_size(196.0)
            .frame(egui::Frame::new().fill(pal.surface).inner_margin(egui::Margin::symmetric(10, 14)))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let playing = self.player.as_ref().map(|p| p.has_media()).unwrap_or(false);
                let items: [(Page, &str, Icon); 5] = [
                    (Page::Watch, if playing { "Now playing" } else { "Player" }, Icon::Play),
                    (Page::Home, "Subscriptions", Icon::Subs),
                    (Page::Search, "Search", Icon::Search),
                    (Page::Playlists, "Playlists", Icon::List),
                    (Page::Liked, "Liked videos", Icon::Heart),
                ];
                for (page, label, icon) in items {
                    let selected = std::mem::discriminant(&self.page) == std::mem::discriminant(&page)
                        || (matches!(self.page, Page::Playlist(..)) && matches!(page, Page::Playlists));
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
                    ui.painter().text(
                        r.left_center() + Vec2::new(40.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        label,
                        egui::FontId::proportional(14.0),
                        fg,
                    );
                    if playing && matches!(page, Page::Watch) && !selected {
                        ui.painter().circle_filled(r.right_center() - Vec2::new(14.0, 0.0), 4.0, pal.accent);
                    }
                    if resp.clicked() {
                        self.page = page;
                        if matches!(self.page, Page::Liked | Page::Playlists | Page::Home) && self.account.signed_in() {
                            // data is loaded at sign-in; refresh lazily if missing
                        }
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    if self.account.signed_in() {
                        let name = self.account.me.data.as_ref().map(|c| c.title.clone()).unwrap_or_else(|| "Signed in".into());
                        ui.horizontal(|ui| {
                            if let Some(t) = self.account.me.data.as_ref().and_then(|c| c.thumb.clone()) {
                                ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(28.0)).corner_radius(CornerRadius::same(14)));
                            }
                            ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                        });
                    } else if self.account.signing_in {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().color(pal.accent));
                            ui.label("Finish in your browser…");
                        });
                    } else if icons::pill(ui, Icon::Play, "Sign in with Google", pal.surface2, pal.text).clicked() {
                        self.account.sign_in(&self.settings.google);
                        if self.account.sign_in_error.is_some() {
                            self.show_settings = true;
                        }
                    }
                });
            });
    }

    fn signed_out_card(&mut self, ui: &mut egui::Ui, pal: &Palette, what: &str) {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(format!("Sign in to see your {what}")).size(18.0).strong());
            ui.label(RichText::new("Google sign-in opens in your browser. Videos always play here in Watchwell.").color(pal.muted));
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

    fn play_card(&mut self, c: VideoCard) {
        self.link = c.url();
        self.play_link();
        self.page = Page::Watch;
    }

    pub(crate) fn library_page(&mut self, ui: &mut egui::Ui) {
        let pal = theme::palette(theme::is_dark(ui.ctx()), self.settings.accent);
        egui::CentralPanel::no_frame().show(ui, |ui| {
            egui::Frame::new().fill(pal.bg).inner_margin(egui::Margin::symmetric(26, 18)).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    let mut clicked = None;
                    match self.page.clone() {
                        Page::Home => {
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
                                state_line(ui, &self.account.subs, &pal);
                                state_line(ui, &self.account.feed, &pal);
                                if let Some(f) = &self.account.feed.data {
                                    clicked = video_grid(ui, f, &pal);
                                }
                            }
                        }
                        Page::Search => {
                            page_header(ui, "Search", None, &pal);
                            ui.horizontal(|ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.search_text)
                                        .hint_text("Search YouTube")
                                        .desired_width(480.0)
                                        .margin(egui::Margin::symmetric(10, 7)),
                                );
                                let go = icons::pill(ui, Icon::Search, "Search", pal.accent, pal.on_accent).clicked();
                                if go || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    let q = self.search_text.clone();
                                    self.account.run_search(&q);
                                }
                            });
                            ui.add_space(10.0);
                            state_line(ui, &self.account.search, &pal);
                            if let Some(r) = &self.account.search.data {
                                if r.is_empty() {
                                    ui.label(RichText::new("No results.").color(pal.muted));
                                }
                                clicked = video_grid(ui, r, &pal);
                            }
                        }
                        Page::Playlists => {
                            page_header(ui, "Playlists", Some("Playlists you own"), &pal);
                            if !self.account.signed_in() {
                                self.signed_out_card(ui, &pal, "playlists");
                            } else {
                                state_line(ui, &self.account.playlists, &pal);
                                let pls = self.account.playlists.data.clone().unwrap_or_default();
                                if pls.is_empty() && !self.account.playlists.loading {
                                    ui.label(RichText::new("No playlists on this account.").color(pal.muted));
                                }
                                let avail = ui.available_width();
                                let cols = ((avail + 18.0) / 268.0).floor().max(1.0) as usize;
                                let w = (avail - 18.0 * (cols as f32 - 1.0)) / cols as f32;
                                for row in pls.chunks(cols) {
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing.x = 18.0;
                                        for p in row {
                                            let th = w * 9.0 / 16.0;
                                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, th + 48.0), Sense::click());
                                            let t = Rect::from_min_size(rect.min, Vec2::new(w, th));
                                            ui.painter().rect_filled(t, CornerRadius::same(10), pal.surface2);
                                            if let Some(u) = &p.thumb {
                                                paint_thumb(ui, u, t);
                                            }
                                            let band = Rect::from_min_max(egui::pos2(t.right() - 90.0, t.top()), t.max);
                                            ui.painter().rect_filled(band, CornerRadius { nw: 0, ne: 10, sw: 0, se: 10 }, Color32::from_black_alpha(170));
                                            ui.painter().text(band.center(), egui::Align2::CENTER_CENTER, format!("{} videos", p.count), egui::FontId::proportional(13.0), Color32::WHITE);
                                            if resp.hovered() {
                                                ui.painter().rect_stroke(t, CornerRadius::same(10), Stroke::new(2.0, pal.accent), egui::StrokeKind::Inside);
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
                                state_line(ui, l, &pal);
                                if let Some(v) = &l.data {
                                    clicked = video_grid(ui, v, &pal);
                                }
                            }
                        }
                        Page::Liked => {
                            page_header(ui, "Liked videos", Some("Your 50 most recent likes"), &pal);
                            if !self.account.signed_in() {
                                self.signed_out_card(ui, &pal, "liked videos");
                            } else {
                                state_line(ui, &self.account.liked, &pal);
                                if let Some(v) = &self.account.liked.data {
                                    clicked = video_grid(ui, v, &pal);
                                }
                            }
                        }
                        Page::Watch => {}
                    }
                    if let Some(c) = clicked {
                        self.play_card(c);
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
        let title = p.info.as_ref().map(|i| i.title.clone()).unwrap_or_default();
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
        egui::Panel::right("chat")
            .exact_size(330.0)
            .frame(egui::Frame::new().fill(pal.surface).inner_margin(egui::Margin::symmetric(12, 12)))
            .show(ui, |ui| {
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
