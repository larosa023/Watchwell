//! The Watch page: player on the left, info/description/comments below,
//! live chat and "Up next" on the right — laid out like YouTube.

use crate::app::{Page, WatchwellApp};
use crate::icons::{self, Icon};
use crate::pages::{compact, video_list, CardClick};
use crate::player::Status;
use crate::theme::{self, Palette};
use eframe::egui::{self, pos2, vec2, Align, Color32, CornerRadius, Layout, Rect, RichText, Sense, UiBuilder, Vec2};

impl WatchwellApp {
    /// Best-known id of what's playing (card clicked, resolved info, or the URL).
    pub(crate) fn current_video_id(&self) -> Option<String> {
        if let Some(w) = &self.watching {
            return Some(w.id.clone());
        }
        if let Ok(p) = &self.player {
            if let Some(i) = &p.info {
                if i.id.len() == 11 {
                    return Some(i.id.clone());
                }
            }
            if let Some(u) = &p.url {
                return crate::extract::video_id_from_url(u);
            }
        }
        None
    }

    pub(crate) fn watch_page(&mut self, ui: &mut egui::Ui) {
        let pal = theme::palette(theme::is_dark(ui.ctx()), self.settings.accent);
        if let Some(id) = self.current_video_id() {
            self.browse.load_watch(&id);
        }
        if self.fullscreen {
            egui::CentralPanel::no_frame().show(ui, |ui| self.video_area(ui));
            return;
        }
        let live = self.player.as_ref().map(|p| p.is_live()).unwrap_or(false);
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let area = ui.max_rect().shrink2(vec2(20.0, 14.0));
            ui.painter().rect_filled(ui.max_rect(), CornerRadius::ZERO, pal.bg);
            let side_w = if area.width() > 1100.0 { 402.0 } else { 0.0 };
            let gap = if side_w > 0.0 { 22.0 } else { 0.0 };
            let main_w = area.width() - side_w - gap;
            let vid_h = (main_w * 9.0 / 16.0).min(area.height() * 0.74).max(200.0);
            let video_rect = Rect::from_min_size(area.min, vec2(main_w, vid_h));

            crate::theme::place(ui, UiBuilder::new().max_rect(video_rect), |ui| {
                ui.set_clip_rect(video_rect);
                self.video_area(ui);
            });

            let info_rect = Rect::from_min_max(pos2(area.left(), video_rect.bottom() + 14.0), pos2(area.left() + main_w, area.bottom()));
            let mut click = None;
            crate::theme::place(ui, UiBuilder::new().max_rect(info_rect).layout(Layout::top_down(Align::Min)), |ui| {
                egui::ScrollArea::vertical().id_salt("watch-info").auto_shrink(false).show(ui, |ui| {
                    ui.set_width(info_rect.width() - 14.0);
                    if let Some(c) = self.watch_info(ui, &pal, live) {
                        click = Some(c);
                    }
                    if side_w == 0.0 {
                        ui.add_space(16.0);
                        if let Some(c) = self.up_next(ui, &pal) {
                            click = Some(c);
                        }
                    }
                });
            });

            if side_w > 0.0 {
                let side = Rect::from_min_max(pos2(video_rect.right() + gap, area.top()), area.max);
                crate::theme::place(ui, UiBuilder::new().max_rect(side).layout(Layout::top_down(Align::Min)), |ui| {
                    let show_chat = live && self.settings.show_chat;
                    let mut list_rect = side;
                    if show_chat {
                        // Chat gets its own block; Up next starts below it (never on top of it).
                        let chat_h = (side.height() * 0.6).clamp(300.0, side.height() - 160.0);
                        let chat_rect = Rect::from_min_size(side.min, vec2(side.width(), chat_h));
                        crate::theme::place(ui, UiBuilder::new().max_rect(chat_rect).layout(Layout::top_down(Align::Min)), |ui| {
                            ui.set_clip_rect(chat_rect);
                            self.chat_panel(ui, &pal);
                        });
                        list_rect = Rect::from_min_max(pos2(side.left(), chat_rect.bottom() + 14.0), side.max);
                    }
                    let mut list_ui = ui.new_child(UiBuilder::new().max_rect(list_rect).layout(Layout::top_down(Align::Min)));
                    list_ui.set_clip_rect(list_rect);
                    let ui = &mut list_ui;
                    egui::ScrollArea::vertical().id_salt("up-next").auto_shrink(false).show(ui, |ui| {
                        if let Some(c) = self.up_next(ui, &pal) {
                            click = Some(c);
                        }
                    });
                });
            }
            if let Some(c) = click {
                self.handle_click(c);
            }
        });
    }

    fn up_next(&mut self, ui: &mut egui::Ui, pal: &Palette) -> Option<CardClick> {
        let id = self.current_video_id()?;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Up next").size(16.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.checkbox(&mut self.settings.autoplay, "Autoplay");
            });
        });
        ui.add_space(4.0);
        let w = self.browse.watch.get(&id)?;
        if w.loading {
            ui.add(egui::Spinner::new().color(pal.accent));
        }
        if let Some(e) = &w.error {
            ui.label(RichText::new(format!("Couldn't load suggestions: {e}")).color(pal.muted).small());
        }
        let related = w.data.as_ref().map(|d| d.related.clone()).unwrap_or_default();
        video_list(ui, &related, pal, 168.0)
    }

    fn watch_info(&mut self, ui: &mut egui::Ui, pal: &Palette, live: bool) -> Option<CardClick> {
        let mut click = None;
        let (info, card) = match &self.player {
            Ok(p) => (p.info.clone(), self.watching.clone()),
            Err(_) => (None, self.watching.clone()),
        };
        let id = self.current_video_id().unwrap_or_default();
        let extras = self.browse.watch.get(&id).and_then(|w| w.data.clone());
        let title = info.as_ref().map(|i| i.title.clone()).filter(|t| !t.is_empty()).or(card.as_ref().map(|c| c.title.clone())).unwrap_or_default();
        if title.is_empty() {
            return None;
        }
        let channel = info.as_ref().map(|i| i.author()).filter(|t| !t.is_empty()).or(card.as_ref().map(|c| c.channel.clone())).unwrap_or_default();
        let channel_id = info.as_ref().and_then(|i| i.channel_id.clone()).or(card.as_ref().and_then(|c| c.channel_id.clone()));

        ui.add(egui::Label::new(RichText::new(&title).size(20.0).strong()).wrap());
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let (av, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
            ui.painter().circle_filled(av.center(), 20.0, pal.surface2);
            if let Some(a) = extras.as_ref().and_then(|e| e.channel_avatar.clone()) {
                let img = egui::Image::new(a).corner_radius(CornerRadius::same(20)).fit_to_exact_size(av.size());
                if let Ok(egui::load::TexturePoll::Ready { .. }) = img.load_for_size(ui.ctx(), av.size()) {
                    img.paint_at(ui, av);
                }
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let r = ui.add(egui::Label::new(RichText::new(&channel).strong().size(15.0)).sense(Sense::click()));
                if r.hovered() && channel_id.is_some() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if r.clicked() {
                    if let Some(cid) = &channel_id {
                        click = Some(CardClick::Channel(cid.clone(), channel.clone()));
                    }
                }
                let subs = extras
                    .as_ref()
                    .and_then(|e| e.subscriber_text.clone())
                    .or(info.as_ref().and_then(|i| i.channel_follower_count).map(|n| format!("{} subscribers", compact(n))));
                if let Some(s) = subs {
                    ui.label(RichText::new(s).color(pal.muted).size(12.5));
                }
            });
            ui.add_space(10.0);
            if channel_id.is_some() && icons::pill(ui, Icon::Subs, "Channel", pal.surface2, pal.text).clicked() {
                if let Some(cid) = &channel_id {
                    click = Some(CardClick::Channel(cid.clone(), channel.clone()));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(l) = info.as_ref().and_then(|i| i.like_count) {
                    let fr = egui::Frame::new().fill(pal.surface2).corner_radius(CornerRadius::same(16)).inner_margin(egui::Margin::symmetric(12, 6));
                    fr.show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            icons::paint(ui.painter(), r, Icon::Heart, pal.text);
                            ui.label(compact(l));
                        });
                    });
                }
            });
        });
        ui.add_space(10.0);

        // Description box
        let views = info
            .as_ref()
            .and_then(|i| if live { i.concurrent_view_count.map(|v| format!("{} watching now", compact(v))) } else { i.view_count.map(|v| format!("{} views", compact(v))) });
        let date = extras.as_ref().and_then(|e| e.date_text.clone()).or(info.as_ref().and_then(|i| i.upload_date.clone()).map(|d| {
            if d.len() == 8 {
                format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..])
            } else {
                d
            }
        }));
        let desc = info.as_ref().and_then(|i| i.description.clone()).unwrap_or_default();
        egui::Frame::new().fill(pal.surface).corner_radius(CornerRadius::same(12)).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let head: Vec<String> = [views, date].into_iter().flatten().collect();
            if !head.is_empty() {
                ui.label(RichText::new(head.join("   ")).strong());
            }
            if !desc.is_empty() {
                let shown: String = if self.show_desc { desc.clone() } else { desc.lines().take(3).collect::<Vec<_>>().join("\n") };
                ui.add(egui::Label::new(RichText::new(shown).size(13.5)).wrap());
                if desc.lines().count() > 3 || desc.len() > 300 {
                    let t = if self.show_desc { "Show less" } else { "...more" };
                    if ui.add(egui::Label::new(RichText::new(t).strong()).sense(Sense::click())).clicked() {
                        self.show_desc = !self.show_desc;
                    }
                }
            } else if info.is_none() {
                ui.label(RichText::new("Loading details…").color(pal.muted));
            }
        });
        ui.add_space(14.0);

        if live {
            return click;
        }
        // Comments
        let count = extras.as_ref().and_then(|e| e.comment_count.clone());
        ui.label(RichText::new(match &count {
            Some(c) => format!("{c} Comments"),
            None => "Comments".into(),
        })
        .size(17.0)
        .strong());
        ui.add_space(6.0);
        let mut more = false;
        if let Some(cs) = self.browse.comments.get(&id) {
            for c in &cs.items {
                ui.horizontal_top(|ui| {
                    let (av, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                    ui.painter().circle_filled(av.center(), 18.0, pal.surface2);
                    if let Some(a) = &c.avatar {
                        let img = egui::Image::new(a.clone()).corner_radius(CornerRadius::same(18)).fit_to_exact_size(av.size());
                        if let Ok(egui::load::TexturePoll::Ready { .. }) = img.load_for_size(ui.ctx(), av.size()) {
                            img.paint_at(ui, av);
                        }
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&c.author).strong().size(13.0));
                            ui.label(RichText::new(&c.published).color(pal.muted).size(12.0));
                        });
                        ui.add(egui::Label::new(RichText::new(&c.text).size(13.5)).wrap());
                        let mut meta = vec![];
                        if !c.likes.is_empty() && c.likes != "0" {
                            meta.push(format!("♥ {}", c.likes));
                        }
                        if !c.replies.is_empty() && c.replies != "0" {
                            meta.push(format!("{} replies", c.replies));
                        }
                        if !meta.is_empty() {
                            ui.label(RichText::new(meta.join("   ")).color(pal.muted).size(12.0));
                        }
                    });
                });
                ui.add_space(10.0);
            }
            if cs.loading {
                ui.add(egui::Spinner::new().color(pal.accent));
            } else if cs.next.is_some() && ui.button("Show more comments").clicked() {
                more = true;
            }
            if let Some(e) = &cs.error {
                ui.label(RichText::new(format!("Comments unavailable: {e}")).color(pal.muted).small());
            }
            if cs.items.is_empty() && !cs.loading && cs.error.is_none() {
                ui.label(RichText::new("Comments are turned off or there are none yet.").color(pal.muted));
            }
        } else if self.browse.watch.get(&id).map(|w| w.loading).unwrap_or(false) {
            ui.add(egui::Spinner::new().color(pal.accent));
        }
        if more {
            self.browse.load_comments(&id, true);
        }
        click
    }

    /// Autoplay the first "Up next" video when a regular video finishes.
    pub(crate) fn maybe_autoplay(&mut self) {
        if !self.settings.autoplay || self.page != Page::Watch {
            return;
        }
        let ended = matches!(self.player.as_ref().map(|p| p.status.clone()), Ok(Status::Ended)) && !self.player.as_ref().map(|p| p.is_live()).unwrap_or(true);
        if !ended {
            return;
        }
        let Some(id) = self.current_video_id() else { return };
        if self.autoplayed_from.as_deref() == Some(id.as_str()) {
            return;
        }
        if let Some(next) = self.browse.watch.get(&id).and_then(|w| w.data.as_ref()).and_then(|d| d.related.iter().find(|c| !c.live).cloned()) {
            self.autoplayed_from = Some(id);
            self.play_card(next);
        }
    }
}

#[allow(dead_code)]
fn _unused(_: Color32) {}
