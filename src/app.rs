//! Watchwell UI.

use crate::extract::{self, Quality};
use crate::icons::{self, Icon};
use crate::player::{LiveDelay, PlaybackPrefs, Player, Status};
use crate::theme::{self, ThemeMode, ACCENTS};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Key, Layout, Rect, RichText, Sense, Stroke, UiBuilder,
    Vec2,
};
use std::time::Instant;

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    Watch,
    Home,
    Live,
    Subscriptions,
    Search,
    Channel(String, String, String),
    History,
    WatchLater,
    Playlists,
    Playlist(String, String),
    Liked,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub google: crate::auth::ClientConfig,
    pub show_chat: bool,
    pub autoplay: bool,
    pub theme: ThemeMode,
    pub accent: [u8; 3],
    pub playback: PlaybackPrefs,
    pub show_stats: bool,
    pub recent: Vec<RecentItem>,
    /// Local "Watch later" list (YouTube's own isn't available to third-party apps).
    #[serde(default)]
    pub saved: Vec<RecentItem>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RecentItem {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub channel_id: Option<String>,
    pub url: String,
    pub title: String,
    pub channel: String,
    pub live: bool,
    /// Last playback position and duration (seconds), for "Continue watching".
    #[serde(default)]
    pub pos: f64,
    #[serde(default)]
    pub dur: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            accent: ACCENTS[0].1,
            playback: PlaybackPrefs::default(),
            show_stats: false,
            recent: vec![],
            saved: vec![],
            google: Default::default(),
            show_chat: true,
            autoplay: true,
        }
    }
}

#[derive(Default)]
pub struct UpdateUi {
    pub checking: bool,
    pub checked: bool,
    pub available: Option<crate::updater::Release>,
    pub progress: std::sync::Arc<std::sync::atomic::AtomicU32>,
    pub installing: bool,
    pub ready: Option<std::path::PathBuf>,
    pub message: Option<String>,
    pub show: bool,
    pub ytdlp: Option<String>,
}

enum UpdMsg {
    Checked(Result<Option<crate::updater::Release>, String>),
    Installed(Result<std::path::PathBuf, String>),
    YtDlp(String),
}

pub struct WatchwellApp {
    pub(crate) upd: UpdateUi,
    upd_tx: std::sync::mpsc::Sender<UpdMsg>,
    upd_rx: std::sync::mpsc::Receiver<UpdMsg>,
    pub(crate) settings: Settings,
    pub(crate) player: Result<Player, String>,
    pub(crate) link: String,
    link_error: Option<String>,
    pub(crate) fullscreen: bool,
    pub(crate) show_settings: bool,
    pub(crate) page: Page,
    pub(crate) account: crate::account::Account,
    pub(crate) search_text: String,
    pub(crate) browse: crate::browse::Browse,
    pub(crate) watching: Option<crate::youtube::VideoCard>,
    pub(crate) show_desc: bool,
    pub(crate) autoplayed_from: Option<String>,
    pub(crate) home_chip: usize,
    last_pointer_move: Instant,
    last_pointer_pos: Option<egui::Pos2>,
    seek_drag: Option<f64>,
    applied_theme: Option<(ThemeMode, [u8; 3])>,
    recorded_recent_for: Option<String>,
    selftest: Option<crate::SelfTest>,
    is_test: bool,
    started: Instant,
}

impl WatchwellApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_url: Option<String>, selftest: Option<crate::SelfTest>) -> Self {
        let mut settings: Settings = if selftest.is_some() {
            Settings::default()
        } else {
            cc.storage.and_then(|s| eframe::get_value(s, "settings")).unwrap_or_default()
        };
        if selftest.is_some() {
            settings.show_stats = true;
        }
        let pixcheck = selftest.is_some() || std::env::var_os("WATCHWELL_PIXCHECK").is_some();
        let initial_url = selftest.as_ref().map(|t| t.url.clone()).or(initial_url);
        theme::apply(&cc.egui_ctx, settings.theme, settings.accent);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        theme::install_fonts(&cc.egui_ctx);
        // A mouse-wheel notch should move about as far as it does in a browser.
        cc.egui_ctx.options_mut(|o| o.input_options.line_scroll_speed = 100.0);
        let player = Player::new(cc, &settings.playback).map_err(|e| format!("{e:#}"));
        let account = crate::account::Account::new(&cc.egui_ctx, &settings.google);
        if let Ok(p) = &player {
            p.set_pixel_check(pixcheck);
        }
        if let Err(e) = &player {
            log::error!("player init failed: {e}");
        }
        let (upd_tx, upd_rx) = std::sync::mpsc::channel();
        crate::updater::cleanup();
        let mut app = Self {
            upd: UpdateUi::default(),
            upd_tx,
            upd_rx,
            applied_theme: Some((settings.theme, settings.accent)),
            page: Page::Home,
            account,
            search_text: String::new(),
            browse: crate::browse::Browse::new(&cc.egui_ctx),
            watching: None,
            show_desc: false,
            autoplayed_from: None,
            home_chip: 0,
            settings,
            player,
            link: String::new(),
            link_error: None,
            fullscreen: false,
            show_settings: false,
            last_pointer_move: Instant::now(),
            last_pointer_pos: None,
            seek_drag: None,
            recorded_recent_for: None,
            is_test: selftest.is_some(),
            selftest,
            started: Instant::now(),
        };
        if !app.is_test {
            app.check_updates(&cc.egui_ctx, true);
        }
        if let Some(u) = initial_url {
            app.link = u;
            app.play_link();
        }
        app
    }

    pub(crate) fn play_link(&mut self) {
        self.link_error = None;
        match extract::normalize_input(&self.link) {
            Some(url) => {
                self.link.clear();
                self.page = Page::Watch;
                self.watching = None;
                self.show_desc = false;
                if let Ok(p) = &mut self.player {
                    p.open(&url, None, None, &self.settings.playback);
                }
                if let Some(id) = extract::video_id_from_url(&url) {
                    self.browse.load_watch(&id);
                }
            }
            None if !self.link.trim().is_empty() => {
                // Not a link: search, like YouTube's search box.
                self.search_text = self.link.trim().to_string();
                let q = self.search_text.clone();
                self.browse.run_search(&q);
                self.page = Page::Search;
            }
            None => {}
        }
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        set_fs(&mut self.fullscreen, ctx, on);
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (space, f, esc, left, right, up, down, m, l, s) = ctx.input(|i| {
            (
                i.key_pressed(Key::Space) || i.key_pressed(Key::K),
                i.key_pressed(Key::F),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::ArrowLeft),
                i.key_pressed(Key::ArrowRight),
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::M),
                i.key_pressed(Key::L) && i.modifiers.command,
                i.key_pressed(Key::I),
            )
        });
        if f {
            let on = !self.fullscreen;
            self.set_fullscreen(ctx, on);
        }
        if esc && self.fullscreen {
            self.set_fullscreen(ctx, false);
        }
        if s {
            self.settings.show_stats = !self.settings.show_stats;
        }
        if l {
            ctx.memory_mut(|m| m.request_focus(egui::Id::unique("link-field")));
        }
        let Ok(p) = &mut self.player else { return };
        if space && p.has_media() {
            p.toggle_pause();
        }
        if !p.is_live() && p.has_media() {
            if left {
                p.seek_rel(-5.0);
            }
            if right {
                p.seek_rel(5.0);
            }
        }
        let pb = &mut self.settings.playback;
        if up || down {
            pb.volume = (pb.volume + if up { 5.0 } else { -5.0 }).clamp(0.0, 130.0);
            p.set_volume(pb.volume);
        }
        if m {
            pb.muted = !pb.muted;
            p.set_muted(pb.muted);
        }
    }

    fn check_updates(&mut self, ctx: &egui::Context, background: bool) {
        if self.upd.checking {
            return;
        }
        self.upd.checking = true;
        self.upd.message = None;
        let tx = self.upd_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            if background {
                std::thread::sleep(std::time::Duration::from_secs(4));
            }
            let _ = tx.send(UpdMsg::Checked(crate::updater::check().map_err(|e| e.to_string())));
            if background {
                // Keep yt-dlp current; YouTube changes break old versions. Done later so it
                // never competes with the first video's startup.
                std::thread::sleep(std::time::Duration::from_secs(120));
                if let Ok(s) = crate::updater::update_ytdlp() {
                    let _ = tx.send(UpdMsg::YtDlp(s));
                }
            }
            ctx.request_repaint();
        });
    }

    fn install_update(&mut self, ctx: &egui::Context) {
        let Some(rel) = self.upd.available.clone() else { return };
        self.upd.installing = true;
        self.upd.message = None;
        let tx = self.upd_tx.clone();
        let prog = self.upd.progress.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let c2 = ctx.clone();
            let r = crate::updater::install(&rel, &move |f| {
                prog.store((f * 1000.0) as u32, std::sync::atomic::Ordering::Relaxed);
                c2.request_repaint();
            });
            let _ = tx.send(UpdMsg::Installed(r.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    fn update_events(&mut self) {
        while let Ok(m) = self.upd_rx.try_recv() {
            match m {
                UpdMsg::Checked(r) => {
                    self.upd.checking = false;
                    self.upd.checked = true;
                    match r {
                        Ok(Some(rel)) => self.upd.available = Some(rel),
                        Ok(None) => self.upd.message = Some(format!("You're on the latest version ({}).", crate::updater::current_version())),
                        Err(e) => self.upd.message = Some(format!("Update check failed: {e}")),
                    }
                }
                UpdMsg::Installed(r) => {
                    self.upd.installing = false;
                    match r {
                        Ok(p) => self.upd.ready = Some(p),
                        Err(e) => self.upd.message = Some(e),
                    }
                }
                UpdMsg::YtDlp(s) => self.upd.ytdlp = Some(s),
            }
        }
    }

    fn update_window(&mut self, ctx: &egui::Context) {
        if !self.upd.show {
            return;
        }
        let pal = theme::palette(theme::is_dark(ctx), self.settings.accent);
        let mut open = true;
        egui::Window::new("Update Watchwell")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(420.0)
            .show(ctx, |ui| {
                if let Some(rel) = self.upd.available.clone() {
                    ui.label(RichText::new(format!("Version {} is available", rel.version)).size(17.0).strong());
                    ui.label(RichText::new(format!("You have {}. Download size {:.1} MB.", crate::updater::current_version(), rel.size as f64 / 1e6)).color(pal.muted));
                    // GitHub's notes are markdown; show them as plain text without the changelog link.
                    let notes: String = rel
                        .notes
                        .lines()
                        .filter(|l| !l.contains("Full Changelog") && !l.trim().is_empty())
                        .map(|l| l.replace("**", "").trim_start_matches(['#', '*', '-', ' ']).to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !notes.is_empty() {
                        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                            ui.label(notes);
                        });
                    }
                    ui.label(
                        RichText::new("The download is checked against Watchwell's signing key before anything is replaced.")
                            .small()
                            .color(pal.muted),
                    );
                    if rel.sig_url.is_none() {
                        ui.colored_label(pal.danger, "This release isn't signed, so it can't be installed automatically.");
                    }
                    ui.add_space(6.0);
                    if let Some(exe) = self.upd.ready.clone() {
                        ui.colored_label(pal.ok, "Update verified and installed.");
                        if icons::pill(ui, Icon::Play, "Restart now", pal.accent, pal.on_accent).clicked() {
                            if let Ok(p) = &mut self.player {
                                p.shutdown(None);
                            }
                            crate::updater::restart(&exe);
                        }
                    } else if self.upd.installing {
                        let f = self.upd.progress.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0;
                        ui.add(egui::ProgressBar::new(f).show_percentage().fill(pal.accent));
                    } else if rel.sig_url.is_some() && icons::pill(ui, Icon::Download, "Download & install", pal.accent, pal.on_accent).clicked() {
                        self.install_update(ctx);
                    }
                }
                if let Some(m) = &self.upd.message {
                    ui.label(m);
                }
            });
        if !open {
            self.upd.show = false;
        }
    }

    fn run_selftest(&mut self, ctx: &egui::Context) {
        let Some(t) = &self.selftest else { return };
        let elapsed = self.started.elapsed().as_secs_f64();
        let (done, ok, summary) = match &self.player {
            Err(e) => (true, false, serde_json::json!({ "error": e })),
            Ok(p) => {
                let frames = p.frames_painted();
                let s = &p.stats;
                let summary = serde_json::json!({
                    "url": t.url,
                    "status": format!("{:?}", p.status),
                    "live": p.is_live(),
                    "quality": p.selection.as_ref().map(|s| s.quality.to_string()),
                    "resolve_ms": s.extract_ms,
                    "startup_ms": s.first_frame_ms,
                    "played_s": p.played_secs(),
                    "frames_painted": frames,
                    "visible_fraction": p.visible_fraction(),
                    "hwdec": s.hwdec,
                    "codec": s.video_codec,
                    "size": [s.width, s.height],
                    "fps": s.fps,
                    "buffer_s": s.buffer_s,
                    "stalls": s.stalls,
                    "stalled_s": s.stalled_s,
                    "dropped": s.dropped,
                    "decoder_dropped": s.decoder_dropped,
                    "working_set_mb": s.working_set as f64 / 1048576.0,
                    "private_mb": s.private_bytes as f64 / 1048576.0,
                    "elapsed_s": elapsed,
                });
                let failed = matches!(p.status, Status::Error(_));
                let visible = p.visible_fraction();
                let passed = p.has_frame() && frames > 10 && p.played_secs() >= t.seconds && visible > 0.2;
                (passed || failed || elapsed > t.seconds + 90.0, passed, summary)
            }
        };
        if done {
            let text = serde_json::to_string_pretty(&summary).unwrap_or_default();
            log::info!("selftest {}: {text}", if ok { "PASSED" } else { "FAILED" });
            println!("{text}");
            if let Some(path) = &t.report {
                let _ = std::fs::write(path, &text);
            }
            crate::SELFTEST_OK.store(ok, std::sync::atomic::Ordering::SeqCst);
            self.selftest = None;
            if let Ok(p) = &mut self.player {
                p.stop();
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let pal = theme::palette(theme::is_dark(ui.ctx()), self.settings.accent);
        egui::Panel::top("top")
            .exact_size(52.0)
            .frame(egui::Frame::new().fill(pal.chrome).inner_margin(egui::Margin { left: 16, right: 12, top: 0, bottom: 0 }))
            .show(ui, |ui| {
                let bar = ui.max_rect();
                // Wordmark (click = Home)
                let logo = Rect::from_min_size(egui::pos2(bar.left(), bar.center().y - 12.0), Vec2::new(200.0, 24.0));
                let lr = ui.interact(logo, egui::Id::unique("logo"), Sense::click());
                let sq = Rect::from_min_size(logo.min, Vec2::splat(24.0));
                ui.painter().rect_filled(sq, CornerRadius::same(6), pal.accent);
                let c = sq.center();
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![c + Vec2::new(-3.5, -5.5), c + Vec2::new(6.0, 0.0), c + Vec2::new(-3.5, 5.5)],
                    pal.chrome,
                    Stroke::NONE,
                ));
                ui.painter().text(
                    egui::pos2(sq.right() + 10.0, c.y),
                    Align2::LEFT_CENTER,
                    "Watchwell",
                    FontId::proportional(15.0),
                    pal.text,
                );
                if lr.clicked() {
                    self.page = Page::Home;
                }
                if lr.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }

                // Centered search pill
                let w = (bar.width() - 520.0).clamp(240.0, 600.0);
                let pill = Rect::from_center_size(egui::pos2(bar.center().x, bar.center().y), Vec2::new(w, 36.0));
                let focused = ui.memory(|m| m.has_focus(egui::Id::unique("link-field")));
                ui.painter().rect_filled(pill, CornerRadius::same(18), pal.surface);
                ui.painter().rect_stroke(
                    pill,
                    CornerRadius::same(18),
                    Stroke::new(1.0, if focused { pal.accent } else { pal.border.gamma_multiply(1.6) }),
                    egui::StrokeKind::Inside,
                );
                icons::paint(ui.painter(), Rect::from_center_size(pill.left_center() + Vec2::new(20.0, 0.0), Vec2::splat(15.0)), Icon::Search, pal.muted);
                let field = Rect::from_min_max(egui::pos2(pill.left() + 38.0, pill.center().y - 10.0), egui::pos2(pill.right() - 14.0, pill.center().y + 10.0));
                let mut submit = false;
                crate::theme::place(ui, UiBuilder::new().max_rect(field).layout(Layout::left_to_right(Align::Center)), |ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.link)
                            .id(egui::Id::unique("link-field"))
                            .hint_text(RichText::new("Search").color(pal.muted))
                            .frame(egui::Frame::NONE)
                            .desired_width(field.width())
                            .font(FontId::proportional(14.0)),
                    );
                    submit = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                });
                if submit {
                    self.play_link();
                }

                // Right side: update badge, health, settings, account
                let right = Rect::from_min_max(egui::pos2(pill.right() + 12.0, bar.top()), bar.max);
                crate::theme::place(ui, UiBuilder::new().max_rect(right).layout(Layout::right_to_left(Align::Center)), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let initial = self
                        .account
                        .me
                        .data
                        .as_ref()
                        .and_then(|c| c.title.chars().next())
                        .map(|c| c.to_uppercase().to_string());
                    let (ar, aresp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
                    match initial {
                        Some(i) => {
                            ui.painter().circle_filled(ar.center(), 16.0, theme::name_color(&i));
                            if let Some(t) = self.account.me.data.as_ref().and_then(|c| c.thumb.clone()) {
                                let img = egui::Image::new(t).corner_radius(CornerRadius::same(16)).fit_to_exact_size(Vec2::splat(32.0));
                                let r = Rect::from_center_size(ar.center(), Vec2::splat(32.0));
                                if let Ok(egui::load::TexturePoll::Ready { .. }) = img.load_for_size(ui.ctx(), r.size()) {
                                    img.paint_at(ui, r);
                                } else {
                                    ui.painter().text(ar.center(), Align2::CENTER_CENTER, i, FontId::proportional(14.0), Color32::WHITE);
                                }
                            }
                        }
                        None => {
                            ui.painter().circle_filled(ar.center(), 16.0, pal.surface2);
                            icons::paint(ui.painter(), Rect::from_center_size(ar.center(), Vec2::splat(18.0)), Icon::User, pal.text);
                        }
                    }
                    let tip = if self.account.signed_in() { "Account" } else { "Sign in" };
                    if aresp.on_hover_text(tip).clicked() {
                        if self.account.signed_in() {
                            self.show_settings = true;
                        } else {
                            self.account.sign_in(&self.settings.google);
                            if self.account.sign_in_error.is_some() {
                                self.show_settings = true;
                            }
                        }
                    }
                    ui.add_space(6.0);
                    if icons::button(ui, Icon::Settings, 17.0, pal.muted).on_hover_text("Settings").clicked() {
                        self.show_settings = !self.show_settings;
                    }
                    let c = if self.settings.show_stats { pal.accent } else { pal.muted };
                    if icons::button(ui, Icon::Stats, 17.0, c).on_hover_text("Playback health (I)").clicked() {
                        self.settings.show_stats = !self.settings.show_stats;
                    }
                    if let Some(rel) = &self.upd.available {
                        let label = format!("Update {}", rel.version);
                        if icons::pill(ui, Icon::Download, &label, pal.accent.gamma_multiply(0.2), pal.accent).clicked() {
                            self.upd.show = true;
                        }
                    }
                });
            });
    }

    pub(crate) fn video_area(&mut self, ui: &mut egui::Ui) {
        let dark = theme::is_dark(ui.ctx());
        let pal = theme::palette(dark, self.settings.accent);
        let rect = ui.max_rect();
        let resp = ui.interact(rect, egui::Id::unique("video"), Sense::click());
        ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::BLACK);
        let live_card = self.watching.as_ref().map(|w| w.live).unwrap_or(false);
        let poster = self
            .current_video_id()
            .map(|id| format!("https://i.ytimg.com/vi/{id}/{}", if live_card { "hqdefault_live.jpg" } else { "hq720.jpg" }));

        let player = match &mut self.player {
            Ok(p) => p,
            Err(e) => {
                let e = e.clone();
                center_card(ui, rect, |ui| {
                    ui.label(RichText::new("Playback engine couldn't start").size(18.0).strong().color(Color32::WHITE));
                    ui.label(RichText::new(e).color(Color32::from_gray(190)));
                });
                return;
            }
        };

        // Always drive the mpv renderer (it draws black when idle). Rendering before the
        // first video frame arrives keeps libmpv's frame hand-off in a known-good state.
        ui.painter().add(player.paint_callback(rect));
        // Until the first frame arrives, show the video's thumbnail (like YouTube) instead of black.
        if !player.has_frame() && matches!(player.status, Status::Resolving | Status::Buffering) {
            if let Some(url) = &poster {
                let h = rect.height().min(rect.width() * 9.0 / 16.0);
                let r = Rect::from_center_size(rect.center(), Vec2::new(h * 16.0 / 9.0, h));
                let img = egui::Image::new(url.clone()).fit_to_exact_size(r.size()).maintain_aspect_ratio(false);
                if let Ok(egui::load::TexturePoll::Ready { .. }) = img.load_for_size(ui.ctx(), r.size()) {
                    img.paint_at(ui, r);
                    ui.painter().rect_filled(r, CornerRadius::ZERO, Color32::from_black_alpha(110));
                }
            }
        }

        // Pointer activity drives control auto-hide.
        let pos = ui.input(|i| i.pointer.hover_pos());
        if pos != self.last_pointer_pos {
            self.last_pointer_pos = pos;
            self.last_pointer_move = Instant::now();
        }
        if resp.double_clicked() {
            let on = !self.fullscreen;
            set_fs(&mut self.fullscreen, ui.ctx(), on);
        } else if resp.clicked() && player.has_frame() {
            player.toggle_pause();
        }

        match player.status.clone() {
            Status::Idle => {
                center_card(ui, rect, |ui| {
                    ui.label(RichText::new("Paste a link to start watching").size(22.0).strong().color(Color32::WHITE));
                    ui.label(
                        RichText::new("Videos and livestreams play right here — hardware decoded, no browser.")
                            .color(Color32::from_gray(170)),
                    );
                    if !self.settings.recent.is_empty() {
                        ui.add_space(12.0);
                        ui.label(RichText::new("Recently watched").color(Color32::from_gray(150)).small());
                        let mut clicked = None;
                        for r in self.settings.recent.iter().take(6) {
                            let label = format!("{}{}  —  {}", if r.live { "LIVE · " } else { "" }, r.title, r.channel);
                            if ui.add(egui::Button::new(RichText::new(label).color(Color32::WHITE)).frame(false)).clicked() {
                                clicked = Some(r.url.clone());
                            }
                        }
                        if let Some(u) = clicked {
                            self.link = u;
                            self.play_link();
                        }
                    }
                });
                return;
            }
            Status::Resolving => loading_spinner(ui, rect, player.load_stage()),
            Status::Error(e) => {
                let mut retry = false;
                center_card(ui, rect, |ui| {
                    ui.label(RichText::new("Couldn't play this").size(18.0).strong().color(Color32::WHITE));
                    ui.add(egui::Label::new(RichText::new(&e).color(Color32::from_gray(200))).wrap());
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new("Try again").color(pal.on_accent)).fill(pal.accent)).clicked() {
                            retry = true;
                        }
                        if ui.button("Open log folder").clicked() {
                            crate::net::open_browser(&crate::metrics::data_dir().display().to_string());
                        }
                    });
                });
                if retry {
                    if let Some(u) = player.url.clone() {
                        player.open(&u, None, None, &self.settings.playback);
                    }
                }
                return;
            }
            Status::Buffering => loading_spinner(ui, rect, player.load_stage()),
            _ => {}
        }

        // Remember what was watched.
        if player.has_frame() {
            if let (Some(info), Some(url)) = (&player.info, &player.url) {
                if self.recorded_recent_for.as_deref() != Some(url) {
                    self.recorded_recent_for = Some(url.clone());
                    self.settings.recent.retain(|r| &r.url != url);
                    self.settings.recent.insert(
                        0,
                        RecentItem {
                            id: (info.id.len() == 11).then(|| info.id.clone()),
                            channel_id: info.channel_id.clone(),
                            url: url.clone(),
                            title: info.title.clone(),
                            channel: info.author(),
                            live: info.live(),
                            pos: 0.0,
                            dur: info.duration.unwrap_or(0.0),
                        },
                    );
                    self.settings.recent.truncate(20);
                }
                if let Some(r) = self.settings.recent.first_mut() {
                    if &r.url == url && !r.live && player.time_pos > 0.0 {
                        r.pos = player.time_pos;
                        if player.duration > 0.0 {
                            r.dur = player.duration;
                        }
                    }
                }
            }
        }

        if self.settings.show_stats {
            stats_overlay(ui, rect, player, &pal);
        } else if let (Some(secs), Some(since)) = (player.startup_secs(), player.played_secs_opt()) {
            // Brief "started in" note so slow starts are visible without opening the stats.
            if since < 3.0 {
                let txt = format!("Started in {secs:.1} s{}", if player.source == "yt-dlp" { " (backup method)" } else { "" });
                let g = ui.painter().layout_no_wrap(txt, FontId::proportional(12.5), Color32::WHITE);
                let r = Rect::from_min_size(rect.left_top() + Vec2::new(14.0, 14.0), g.size() + Vec2::new(16.0, 10.0));
                ui.painter().rect_filled(r, CornerRadius::same(8), Color32::from_black_alpha(170));
                ui.painter().galley(r.min + Vec2::new(8.0, 5.0), g, Color32::WHITE);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            }
        }

        let idle = self.last_pointer_move.elapsed().as_secs_f32() > 2.5;
        let hovering = pos.map(|p| rect.contains(p)).unwrap_or(false);
        let show_controls =
            !idle && (hovering || self.fullscreen) || player.paused() || !matches!(player.status, Status::Playing) || self.seek_drag.is_some();
        if show_controls {
            self.controls(ui, rect, &pal);
        } else if self.fullscreen && hovering {
            ui.ctx().set_cursor_icon(CursorIcon::None);
        }
        if !idle {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui, video: Rect, pal: &theme::Palette) {
        let Ok(player) = &mut self.player else { return };
        let h = 84.0;
        let bar = Rect::from_min_max(egui::pos2(video.left(), video.bottom() - h), video.right_bottom());
        // Soft gradient scrim.
        let scrim = Rect::from_min_max(egui::pos2(bar.left(), bar.top() - 40.0), bar.max);
        let mut mesh = egui::Mesh::default();
        let (top, bot) = (Color32::TRANSPARENT, Color32::from_black_alpha(200));
        mesh.colored_vertex(scrim.left_top(), top);
        mesh.colored_vertex(scrim.right_top(), top);
        mesh.colored_vertex(scrim.left_bottom(), bot);
        mesh.colored_vertex(scrim.right_bottom(), bot);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 2, 3);
        ui.painter().add(egui::Shape::mesh(mesh));
        let live = player.is_live();
        let inner = bar.shrink2(Vec2::new(16.0, 10.0));

        if live {
            let line = Rect::from_min_size(inner.left_top() + Vec2::new(0.0, 10.0), Vec2::new(inner.width(), 3.0));
            ui.painter().rect_filled(line, CornerRadius::same(2), pal.danger);
        }
        // Seek bar (VOD) — shows played and buffered ranges.
        if !live && player.duration > 0.0 {
            let track = Rect::from_min_size(inner.left_top() + Vec2::new(0.0, 4.0), Vec2::new(inner.width(), 16.0));
            let resp = ui.interact(track, egui::Id::unique("seek"), Sense::click_and_drag());
            let dur = player.duration;
            let frac_at = |x: f32| ((x - track.left()) / track.width()).clamp(0.0, 1.0) as f64;
            if let Some(pp) = resp.interact_pointer_pos() {
                if resp.dragged() || resp.drag_started() {
                    self.seek_drag = Some(frac_at(pp.x) * dur);
                }
            }
            if resp.drag_stopped() || resp.clicked() {
                let t = self.seek_drag.take().or(resp.interact_pointer_pos().map(|p| frac_at(p.x) * dur));
                if let Some(t) = t {
                    player.seek_abs(t);
                }
            }
            let pos = self.seek_drag.unwrap_or(player.time_pos);
            let line_h = if resp.hovered() || self.seek_drag.is_some() { 6.0 } else { 4.0 };
            let line = Rect::from_center_size(track.center(), Vec2::new(track.width(), line_h));
            let p = ui.painter();
            p.rect_filled(line, CornerRadius::same(3), Color32::from_white_alpha(50));
            let buf_end = ((player.time_pos + player.stats.buffer_s) / dur).clamp(0.0, 1.0) as f32;
            p.rect_filled(
                Rect::from_min_max(line.left_top(), egui::pos2(line.left() + line.width() * buf_end, line.bottom())),
                CornerRadius::same(3),
                Color32::from_white_alpha(90),
            );
            let played = (pos / dur).clamp(0.0, 1.0) as f32;
            let px = line.left() + line.width() * played;
            p.rect_filled(Rect::from_min_max(line.left_top(), egui::pos2(px, line.bottom())), CornerRadius::same(3), pal.accent);
            p.circle_filled(egui::pos2(px, line.center().y), line_h + 1.5, pal.accent);
            if let Some(hp) = resp.hover_pos() {
                let t = frac_at(hp.x) * dur;
                p.text(
                    egui::pos2(hp.x, track.top() - 6.0),
                    Align2::CENTER_BOTTOM,
                    fmt_time(t),
                    FontId::proportional(12.0),
                    Color32::WHITE,
                );
            }
        }

        let row = Rect::from_min_max(egui::pos2(inner.left(), inner.bottom() - 34.0), inner.right_bottom());
        let mut reload_live = false;
        let mut new_quality: Option<Option<Quality>> = None;
        let mut toggle_fs = false;
        crate::theme::place(ui, UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Center)), |ui| {
            ui.visuals_mut().override_text_color = Some(Color32::WHITE);
            ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            let paused = player.paused();
            if icons::button(ui, if paused { Icon::Play } else { Icon::Pause }, 22.0, Color32::WHITE).clicked() {
                player.toggle_pause();
            }
            let pb = &mut self.settings.playback;
            let vi = if pb.muted || pb.volume == 0.0 { Icon::Muted } else { Icon::Volume };
            if icons::button(ui, vi, 20.0, Color32::WHITE).clicked() {
                pb.muted = !pb.muted;
                player.set_muted(pb.muted);
            }
            let vs = ui.add_sized([90.0, 18.0], egui::Slider::new(&mut pb.volume, 0.0..=130.0).show_value(false));
            if vs.changed() {
                player.set_volume(pb.volume);
                if pb.muted {
                    pb.muted = false;
                    player.set_muted(false);
                }
            }
            ui.add_space(8.0);
            if live {
                live_pill(ui, pal.danger);
                let behind = self.settings.playback.live_delay;
                let go_live = ui
                    .add(egui::Button::new(RichText::new(format!("{} behind", behind.short())).color(Color32::from_gray(220))).frame(false))
                    .on_hover_text("Click to rejoin the stream at your chosen delay");
                if go_live.clicked() {
                    reload_live = true;
                }
            } else if player.duration > 0.0 {
                ui.label(
                    RichText::new(format!("{} / {}", fmt_time(player.time_pos), fmt_time(player.duration)))
                        .color(Color32::from_gray(220)),
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let fi = if self.fullscreen { Icon::ExitFullscreen } else { Icon::Fullscreen };
                if icons::button(ui, fi, 20.0, Color32::WHITE).on_hover_text("Fullscreen (F)").clicked() {
                    toggle_fs = true;
                }
                // Quality
                let cur = player.selection.as_ref().map(|s| s.quality.to_string()).unwrap_or_else(|| "Auto".into());
                let qualities = player.info.as_ref().map(|i| i.qualities()).unwrap_or_default();
                ui.menu_button(RichText::new(format!("{cur}")).color(Color32::WHITE).strong(), |ui| {
                    ui.label(RichText::new("Quality").strong());
                    if ui.button(format!("Auto (up to {}p)", self.settings.playback.max_height)).clicked() {
                        new_quality = Some(None);
                        ui.close();
                    }
                    for q in &qualities {
                        let selected = player.selection.as_ref().map(|s| s.quality == *q).unwrap_or(false);
                        if ui.selectable_label(selected, q.to_string()).clicked() {
                            new_quality = Some(Some(*q));
                            ui.close();
                        }
                    }
                });
                if live {
                    let chat_c = if self.settings.show_chat { pal.accent } else { Color32::WHITE };
                    if ui.add(egui::Button::new(RichText::new("Chat").color(chat_c)).frame(false)).clicked() {
                        self.settings.show_chat = !self.settings.show_chat;
                    }
                    ui.menu_button(RichText::new("Live delay").color(Color32::WHITE), |ui| {
                        ui.label(RichText::new("Play behind live").strong());
                        ui.label(RichText::new("More delay = bigger buffer = fewer stalls").small());
                        for d in LiveDelay::CHOICES {
                            if ui.selectable_label(self.settings.playback.live_delay == d, d.label()).clicked() {
                                self.settings.playback.live_delay = d;
                                reload_live = true;
                                ui.close();
                            }
                        }
                    });
                }
            });
        });
        if toggle_fs {
            let on = !self.fullscreen;
            set_fs(&mut self.fullscreen, ui.ctx(), on);
        }
        if let Some(q) = new_quality {
            player.set_quality(q, &self.settings.playback);
        }
        if reload_live {
            player.reload_live(&self.settings.playback);
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_settings;
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(380.0)
            .anchor(Align2::RIGHT_TOP, Vec2::new(-16.0, 64.0))
            .show(ctx, |ui| {
                ui.heading("Appearance");
                ui.horizontal(|ui| {
                    for (m, l) in [(ThemeMode::System, "System"), (ThemeMode::Dark, "Dark"), (ThemeMode::Light, "Light")] {
                        ui.selectable_value(&mut self.settings.theme, m, l);
                    }
                });
                ui.label("Accent");
                ui.horizontal_wrapped(|ui| {
                    for (name, c) in ACCENTS {
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                        let col = Color32::from_rgb(c[0], c[1], c[2]);
                        ui.painter().circle_filled(r.center(), 11.0, col);
                        if self.settings.accent == c {
                            ui.painter().circle_stroke(r.center(), 13.0, Stroke::new(2.0, ui.visuals().text_color()));
                        }
                        if resp.on_hover_text(name).clicked() {
                            self.settings.accent = c;
                        }
                    }
                    egui::color_picker::color_edit_button_srgb(ui, &mut self.settings.accent).on_hover_text("Custom color");
                });
                ui.separator();
                ui.heading("Playback");
                let pb = &mut self.settings.playback;
                egui::Grid::new("pbgrid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    ui.label("Default max quality");
                    egui::ComboBox::from_id_salt("maxq").selected_text(format!("{}p", pb.max_height)).show_ui(ui, |ui| {
                        for h in [2160, 1440, 1080, 720, 480, 360] {
                            ui.selectable_value(&mut pb.max_height, h, format!("{h}p"));
                        }
                    });
                    ui.end_row();
                    ui.label("Livestream delay");
                    egui::ComboBox::from_id_salt("delay").selected_text(pb.live_delay.label()).show_ui(ui, |ui| {
                        for d in LiveDelay::CHOICES {
                            ui.selectable_value(&mut pb.live_delay, d, d.label());
                        }
                    });
                    ui.end_row();
                    ui.label("Resume after stall at").on_hover_text("Seconds of buffer to collect before resuming after a stall");
                    if ui.add(egui::Slider::new(&mut pb.resume_buffer_s, 0.5..=10.0).suffix(" s")).changed() {
                        if let Ok(p) = &self.player {
                            p.set_resume_buffer(pb.resume_buffer_s);
                        }
                    }
                    ui.end_row();
                    ui.label("Browser cookies").on_hover_text(
                        "Only needed if YouTube says \"Sign in to confirm you're not a bot\" or for members-only videos. \
                         Firefox works best; Chrome/Edge may need to be closed first.",
                    );
                    let cur = pb.cookies_browser.clone().unwrap_or_else(|| "Off".into());
                    egui::ComboBox::from_id_salt("cookies").selected_text(cur).show_ui(ui, |ui| {
                        ui.selectable_value(&mut pb.cookies_browser, None, "Off");
                        for b in ["firefox", "edge", "chrome", "brave"] {
                            ui.selectable_value(&mut pb.cookies_browser, Some(b.to_string()), b);
                        }
                    });
                    ui.end_row();
                    ui.label("Hardware decoding");
                    let before = pb.hwdec.clone();
                    egui::ComboBox::from_id_salt("hwdec").selected_text(hwdec_label(&pb.hwdec)).show_ui(ui, |ui| {
                        for h in ["auto-safe", "auto-copy-safe", "d3d11va", "nvdec", "no"] {
                            ui.selectable_value(&mut pb.hwdec, h.to_string(), hwdec_label(h));
                        }
                    });
                    if pb.hwdec != before {
                        if let Ok(p) = &self.player {
                            p.set_hwdec(&pb.hwdec);
                        }
                    }
                    ui.end_row();
                });
                ui.separator();
                let pal = theme::palette(theme::is_dark(ui.ctx()), self.settings.accent);
                self.account_settings(ui, &pal);
                ui.separator();
                ui.heading("About");
                ui.label(format!("Watchwell {}", env!("CARGO_PKG_VERSION")));
                ui.horizontal(|ui| {
                    if self.upd.checking {
                        ui.add(egui::Spinner::new());
                        ui.label("Checking…");
                    } else if ui.button("Check for updates").clicked() {
                        self.upd.show = true;
                        let ctx = ui.ctx().clone();
                        self.check_updates(&ctx, false);
                    }
                });
                if let Some(m) = &self.upd.message {
                    ui.label(RichText::new(m).small());
                }
                if let Some(y) = &self.upd.ytdlp {
                    ui.label(RichText::new(format!("yt-dlp: {y}")).small().color(pal.muted));
                }
                let dir = crate::metrics::data_dir();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Data & playback reports: {}", dir.display())).small());
                });
                if ui.button("Open data folder").clicked() {
                    crate::net::open_browser(&dir.display().to_string());
                }
            });
        self.show_settings = open;
    }
}

impl eframe::App for WatchwellApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.applied_theme != Some((self.settings.theme, self.settings.accent)) {
            theme::apply(&ctx, self.settings.theme, self.settings.accent);
            self.applied_theme = Some((self.settings.theme, self.settings.accent));
        }
        if let Ok(p) = &mut self.player {
            p.update(&self.settings.playback);
        }
        self.handle_keys(&ctx);
        self.run_selftest(&ctx);
        self.update_events();
        if let Ok(p) = &self.player {
            let title = match &p.info {
                Some(i) if p.has_media() => format!("{} — Watchwell", i.title),
                _ => "Watchwell".into(),
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }

        let pal = theme::palette(theme::is_dark(&ctx), self.settings.accent);
        let live = matches!(&self.player, Ok(p) if p.has_media() && p.is_live());
        let chat_visible = live && self.settings.show_chat && self.page == Page::Watch && !self.fullscreen;
        // Reading chat uses YouTube's web chat feed (no sign-in, no quota); the API is only
        // used to look up the chat id for sending when signed in.
        let live_id = if live { self.current_video_id() } else { None };
        if self.account.signed_in() {
            self.account.chat_for(live_id.as_deref());
        }
        self.account.update(false);
        self.browse.update();
        self.browse.chat_tick(live_id.as_deref(), chat_visible);
        self.maybe_autoplay();

        // Nothing playing: the watch page falls back to Home, like YouTube.
        if self.page == Page::Watch && matches!(self.player.as_ref().map(|p| p.status.clone()), Ok(Status::Idle)) {
            self.page = Page::Home;
        }
        if self.fullscreen {
            self.page = Page::Watch;
        } else {
            self.top_bar(ui);
            let compact = self.page == Page::Watch;
            self.nav_rail(ui, &pal, compact);
        }
        if self.page == Page::Watch {
            self.watch_page(ui);
        } else {
            self.mini_player(ui, &pal);
            self.library_page(ui);
        }
        if self.show_settings {
            self.settings_window(&ctx);
        }
        self.update_window(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.is_test {
            return;
        }
        eframe::set_value(storage, "settings", &self.settings);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Ok(p) = &mut self.player {
            p.shutdown(gl);
        }
    }
}

fn set_fs(flag: &mut bool, ctx: &egui::Context, on: bool) {
    *flag = on;
    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
}

fn hwdec_label(h: &str) -> &'static str {
    match h {
        "auto-safe" => "Auto (zero-copy when possible)",
        "auto-copy-safe" => "Auto (copy-back)",
        "d3d11va" => "D3D11VA",
        "nvdec" => "NVDEC (NVIDIA)",
        "no" => "Off (software)",
        _ => "Custom",
    }
}

fn loading_spinner(ui: &mut egui::Ui, rect: Rect, stage: Option<(String, f64)>) {
    let r = Rect::from_center_size(rect.center(), Vec2::splat(56.0));
    crate::theme::place(ui, UiBuilder::new().max_rect(r), |ui| {
        ui.add(egui::Spinner::new().size(48.0).color(Color32::WHITE));
    });
    if let Some((label, t)) = stage {
        // Only narrate once it's taking a moment.
        if t > 1.5 {
            ui.painter().text(
                rect.center() + Vec2::new(0.0, 46.0),
                Align2::CENTER_TOP,
                format!("{label}… {t:.0} s"),
                FontId::proportional(13.0),
                Color32::from_white_alpha(210),
            );
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    }
}

fn live_pill(ui: &mut egui::Ui, red: Color32) {
    let galley = ui.painter().layout_no_wrap("LIVE".into(), FontId::proportional(11.0), Color32::WHITE);
    let size = galley.size() + Vec2::new(14.0, 6.0);
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(4), red);
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

fn center_card(ui: &mut egui::Ui, area: Rect, add: impl FnOnce(&mut egui::Ui)) {
    let w = (area.width() - 40.0).clamp(200.0, 520.0);
    let r = Rect::from_center_size(area.center(), Vec2::new(w, area.height().min(420.0)));
    crate::theme::place(ui, UiBuilder::new().max_rect(r).layout(Layout::top_down(Align::Center).with_main_align(Align::Center)), |ui| {
        add(ui)
    });
}

fn stats_overlay(ui: &mut egui::Ui, video: Rect, p: &Player, pal: &theme::Palette) {
    let s = &p.stats;
    let r = Rect::from_min_size(video.left_top() + Vec2::new(14.0, 14.0), Vec2::new(300.0, 0.0));
    let health = if s.buffer_s >= 8.0 {
        ("Healthy", pal.ok)
    } else if s.buffer_s >= 3.0 {
        ("OK", pal.warn)
    } else {
        ("Low", pal.danger)
    };
    egui::Area::new(egui::Id::unique("stats"))
        .fixed_pos(r.min)
        .order(egui::Order::Foreground)
        .interactable(false)
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(Color32::from_black_alpha(185))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(276.0);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.spacing_mut().interact_size.y = 16.0;
                    let row = |ui: &mut egui::Ui, k: &str, v: String| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(k).color(Color32::from_gray(160)).monospace().size(12.0));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(v).color(Color32::WHITE).monospace().size(12.0));
                            });
                        });
                    };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Buffer").color(Color32::WHITE).strong());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(format!("{:.1} s  {}", s.buffer_s, health.0)).color(health.1).strong());
                        });
                    });
                    // Buffer bar (30 s full scale).
                    let (br, _) = ui.allocate_exact_size(Vec2::new(276.0, 6.0), Sense::hover());
                    ui.painter().rect_filled(br, CornerRadius::same(3), Color32::from_white_alpha(30));
                    let f = (s.buffer_s / 30.0).clamp(0.0, 1.0) as f32;
                    ui.painter().rect_filled(
                        Rect::from_min_size(br.min, Vec2::new(br.width() * f, br.height())),
                        CornerRadius::same(3),
                        health.1,
                    );
                    ui.add_space(4.0);
                    let hw = if s.hwdec.is_empty() || s.hwdec == "no" { "software".to_string() } else { s.hwdec.clone() };
                    row(ui, "Decoder", format!("{} · {}", hw, s.video_codec));
                    row(ui, "Video", format!("{}×{} @ {:.2} fps", s.width, s.height, s.fps));
                    if let Some(sel) = &p.selection {
                        row(ui, "Stream", format!("{} (itag {})", sel.quality, sel.video.format_id));
                    }
                    row(ui, "Dropped", format!("{} output · {} decoder", s.dropped, s.decoder_dropped));
                    row(ui, "Stalls", format!("{} ({:.1} s)", s.stalls, s.stalled_s));
                    row(ui, "Download", format!("{:.1} Mbit/s", s.cache_speed_bps * 8.0 / 1e6));
                    if p.is_live() {
                        row(
                            ui,
                            "Live segs",
                            s.live_segment_s.map(|t| format!("{t:.0} s target")).unwrap_or_else(|| "unknown".into()),
                        );
                    }
                    row(
                        ui,
                        "Startup",
                        format!(
                            "{} total · {} resolve",
                            s.first_frame_ms.map(|m| format!("{:.2} s", m as f64 / 1000.0)).unwrap_or("—".into()),
                            format!("{:.2} s", s.extract_ms as f64 / 1000.0)
                        ),
                    );
                    row(
                        ui,
                        "Memory",
                        format!("{:.0} MB ws · {:.0} MB priv", s.working_set as f64 / 1048576.0, s.private_bytes as f64 / 1048576.0),
                    );
                });
        });
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
}

fn fmt_time(t: f64) -> String {
    let t = t.max(0.0) as u64;
    let (h, m, s) = (t / 3600, (t / 60) % 60, t % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}
