//! The Watch page: player on the left with title, channel row, actions, description and
//! comments below; live chat and "Up next" in a column on the right.

use crate::app::{Page, RecentItem, WatchwellApp};
use crate::icons::{self, Icon};
use crate::pages::{avatar, compact, pill_button, video_list, CardClick};
use crate::player::Status;
use crate::theme::{self, semibold, text_block, Palette};
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Layout, Rect, RichText, Sense, UiBuilder, Vec2};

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
            let full = ui.max_rect();
            ui.painter().rect_filled(full, CornerRadius::ZERO, pal.chrome);
            theme::content_sheet(ui, full, &pal);
            let area = Rect::from_min_max(full.min + vec2(24.0, 20.0), full.max - vec2(24.0, 0.0));
            let theater = self.settings.theater;
            let side_w = if area.width() > 1080.0 { 392.0 } else { 0.0 };
            let gap = if side_w > 0.0 { 24.0 } else { 0.0 };
            let main_w = area.width() - side_w - gap;
            let (video_rect, area) = if theater {
                // Theater: video spans the full width; info + side column sit below it.
                let vr = Rect::from_min_max(full.min, pos2(full.right(), full.top() + (full.width() * 9.0 / 16.0).min(full.height() * 0.74)));
                (vr, Rect::from_min_max(pos2(area.left(), vr.bottom() - 20.0 + 20.0), area.max))
            } else {
                let vid_h = (main_w * 9.0 / 16.0).min((area.height() - 20.0) * 0.72).max(200.0);
                (Rect::from_min_size(area.min, vec2(main_w, vid_h)), area)
            };

            let mut vui = ui.new_child(UiBuilder::new().max_rect(video_rect));
            vui.set_clip_rect(video_rect);
            self.video_area(&mut vui);
            if !theater {
                theme::round_corners(ui.painter(), video_rect, 12.0, pal.bg);
            }
            let info_top = if theater { area.top() + 14.0 } else { video_rect.bottom() + 14.0 };
            let info_rect = Rect::from_min_max(pos2(area.left(), info_top), pos2(area.left() + main_w, area.bottom()));
            let mut click = None;
            let mut iui = ui.new_child(UiBuilder::new().max_rect(info_rect).layout(Layout::top_down(Align::Min)));
            iui.set_clip_rect(info_rect);
            egui::ScrollArea::vertical().id_salt("watch-info").auto_shrink(false).show(&mut iui, |ui| {
                ui.set_width(info_rect.width() - 12.0);
                if let Some(c) = self.watch_info(ui, &pal, live) {
                    click = Some(c);
                }
                if side_w == 0.0 {
                    ui.add_space(20.0);
                    if let Some(c) = self.up_next(ui, &pal) {
                        click = Some(c);
                    }
                }
                ui.add_space(24.0);
            });

            if side_w > 0.0 {
                let side = Rect::from_min_max(pos2(area.left() + main_w + gap, if theater { area.top() + 14.0 } else { area.top() }), area.max);
                let mut list_rect = side;
                if live && self.settings.show_chat {
                    let chat_h = (side.height() * 0.56).clamp(300.0, 480.0);
                    let chat_rect = Rect::from_min_size(side.min, vec2(side.width(), chat_h));
                    let mut cui = ui.new_child(UiBuilder::new().max_rect(chat_rect));
                    cui.set_clip_rect(chat_rect.expand(1.0));
                    self.chat_panel(&mut cui, &pal);
                    list_rect = Rect::from_min_max(pos2(side.left(), chat_rect.bottom() + 18.0), side.max);
                } else if live {
                    let r = Rect::from_min_size(side.min, vec2(side.width(), 40.0));
                    let mut sui = ui.new_child(UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)));
                    if pill_button(&mut sui, "Show live chat", pal.surface2, pal.text).clicked() {
                        self.settings.show_chat = true;
                    }
                    list_rect = Rect::from_min_max(pos2(side.left(), r.bottom() + 14.0), side.max);
                }
                let mut lui = ui.new_child(UiBuilder::new().max_rect(list_rect).layout(Layout::top_down(Align::Min)));
                lui.set_clip_rect(list_rect);
                egui::ScrollArea::vertical().id_salt("up-next").auto_shrink(false).show(&mut lui, |ui| {
                    if let Some(c) = self.up_next(ui, &pal) {
                        click = Some(c);
                    }
                    ui.add_space(24.0);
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
            ui.label(RichText::new("Up next").font(semibold(16.0)).color(pal.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.checkbox(&mut self.settings.autoplay, RichText::new("Autoplay").size(13.0).color(pal.muted));
            });
        });
        ui.add_space(8.0);
        let w = self.browse.watch.get(&id)?;
        if w.loading {
            ui.add(egui::Spinner::new().color(pal.accent));
        }
        if let Some(e) = &w.error {
            ui.label(RichText::new(format!("Couldn't load suggestions: {e}")).color(pal.muted).small());
        }
        let related = w.data.as_ref().map(|d| d.related.clone()).unwrap_or_default();
        // Resolve the likely next videos ahead of time so clicking one starts instantly.
        for c in related.iter().take(2) {
            crate::fastpath::prefetch(&c.id);
        }
        video_list(ui, &related, pal, 168.0)
    }

    fn watch_info(&mut self, ui: &mut egui::Ui, pal: &Palette, live: bool) -> Option<CardClick> {
        let mut click = None;
        let info = self.player.as_ref().ok().and_then(|p| p.info.clone());
        let card = self.watching.clone();
        let id = self.current_video_id().unwrap_or_default();
        let extras = self.browse.watch.get(&id).and_then(|w| w.data.clone());
        let title = info.as_ref().map(|i| i.title.clone()).filter(|t| !t.is_empty() && !t.starts_with("http")).or(card.as_ref().map(|c| c.title.clone())).unwrap_or_default();
        if title.is_empty() {
            return None;
        }
        let channel = info.as_ref().map(|i| i.author()).filter(|t| !t.is_empty()).or(card.as_ref().map(|c| c.channel.clone())).unwrap_or_default();
        let channel_id = info.as_ref().and_then(|i| i.channel_id.clone()).or(card.as_ref().and_then(|c| c.channel_id.clone()));
        let width = ui.available_width();

        ui.label(text_block(&title, semibold(20.0), pal.text, width, 2));
        ui.add_space(10.0);

        // Channel row + actions
        let row_h = 44.0;
        let (row, _) = ui.allocate_exact_size(vec2(width, row_h), Sense::hover());
        let av = Rect::from_min_size(pos2(row.left(), row.center().y - 20.0), Vec2::splat(40.0));
        avatar(ui, av, &channel, extras.as_ref().and_then(|e| e.channel_avatar.as_deref()));
        let name_g = ui.painter().layout_job(text_block(&channel, semibold(15.0), pal.text, 260.0, 1));
        let name_r = Rect::from_min_size(pos2(av.right() + 12.0, row.center().y - 19.0), name_g.size());
        let name_resp = ui.interact(name_r.union(av), ui.scope_id().with("chan-link"), Sense::click());
        ui.painter().galley(name_r.min, name_g, pal.text);
        let subs = extras
            .as_ref()
            .and_then(|e| e.subscriber_text.clone())
            .or(info.as_ref().and_then(|i| i.channel_follower_count).map(|n| format!("{} subscribers", compact(n))));
        if let Some(s) = &subs {
            ui.painter().text(pos2(name_r.left(), name_r.bottom() + 2.0), Align2::LEFT_TOP, s, FontId::proportional(12.5), pal.muted);
        }
        if name_resp.hovered() && channel_id.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if name_resp.clicked() {
            if let Some(cid) = &channel_id {
                click = Some(CardClick::Channel(cid.clone(), channel.clone()));
            }
        }
        let text_right = name_r.right().max(name_r.left() + 120.0);
        let subscribed = channel_id.as_ref().map(|cid| self.account.is_subscribed(cid)).unwrap_or(false);
        let mut lr = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(text_right + 16.0, row.top()), row.max)).layout(Layout::left_to_right(Align::Center)));
        lr.spacing_mut().item_spacing.x = 8.0;
        let (sub_label, sub_bg, sub_fg) = if subscribed { ("Subscribed", pal.surface2, pal.text) } else { ("Subscribe", pal.text, pal.chrome) };
        if channel_id.is_some() && pill_button(&mut lr, sub_label, sub_bg, sub_fg).clicked() && !subscribed {
            if self.account.signed_in() {
                if let Some(cid) = &channel_id {
                    self.account.subscribe(cid, &channel);
                }
            } else {
                self.account.sign_in(&self.settings.google);
                if self.account.sign_in_error.is_some() {
                    self.show_settings = true;
                }
            }
        }
        lr.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let saved = self.settings.saved.iter().any(|r| r.id.as_deref() == Some(id.as_str()));
            if pill_button(ui, if saved { "Saved" } else { "Save" }, pal.surface2, pal.text).clicked() {
                if saved {
                    self.settings.saved.retain(|r| r.id.as_deref() != Some(id.as_str()));
                } else {
                    self.settings.saved.insert(
                        0,
                        RecentItem {
                            id: Some(id.clone()),
                            channel_id: channel_id.clone(),
                            url: format!("https://www.youtube.com/watch?v={id}"),
                            title: title.clone(),
                            channel: channel.clone(),
                            live,
                            pos: 0.0,
                            dur: info.as_ref().and_then(|i| i.duration).unwrap_or(0.0),
                        },
                    );
                }
            }
            let copied = ui.ctx().data(|d| d.get_temp::<f64>(egui::Id::unique("share-copied"))).map(|t| ui.input(|i| i.time) - t < 2.0).unwrap_or(false);
            if pill_button(ui, if copied { "Link copied" } else { "Share" }, pal.surface2, pal.text).clicked() {
                ui.ctx().copy_text(format!("https://www.youtube.com/watch?v={id}"));
                let now = ui.input(|i| i.time);
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("share-copied"), now));
            }
            if let Some(l) = info.as_ref().and_then(|i| i.like_count).or(extras.as_ref().and_then(|e| e.like_count)) {
                let liked = self.account.liked_ids.contains(&id);
                let g = ui.painter().layout_no_wrap(compact(l + liked as u64), semibold(13.5), pal.text);
                let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 54.0, 36.0), Sense::click());
                ui.painter().rect_filled(r, CornerRadius::same(18), if resp.hovered() { pal.surface2.lerp_to_gamma(Color32::WHITE, 0.08) } else { pal.surface2 });
                icons::paint(ui.painter(), Rect::from_center_size(r.left_center() + vec2(20.0, 0.0), Vec2::splat(15.0)), Icon::Heart, if liked { pal.accent } else { pal.text });
                ui.painter().galley(pos2(r.left() + 36.0, r.center().y - g.size().y / 2.0), g, pal.text);
                if resp.clicked() {
                    if self.account.signed_in() {
                        self.account.like(&id);
                    } else {
                        self.account.sign_in(&self.settings.google);
                    }
                }
                resp.on_hover_text(if self.account.signed_in() { "Like" } else { "Sign in to like" });
            }
        });
        ui.add_space(14.0);

        // Description
        let views = info.as_ref().and_then(|i| {
            if live {
                i.concurrent_view_count.map(|v| format!("{} watching now", compact(v)))
            } else {
                i.view_count.map(|v| format!("{} views", compact(v)))
            }
        });
        let date = extras.as_ref().and_then(|e| e.date_text.clone()).or(info.as_ref().and_then(|i| i.upload_date.clone()).map(|d| {
            if d.len() == 8 {
                format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..])
            } else {
                d
            }
        }));
        let desc = info.as_ref().and_then(|i| i.description.clone()).unwrap_or_default();
        let resp = egui::Frame::new()
            .fill(pal.surface)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let head: Vec<String> = [views, date].into_iter().flatten().collect();
                if !head.is_empty() {
                    ui.label(RichText::new(head.join("  ·  ")).font(semibold(13.5)).color(pal.text));
                    ui.add_space(4.0);
                }
                let w = ui.available_width();
                if desc.is_empty() {
                    if info.is_none() {
                        ui.label(RichText::new("Loading details…").color(pal.muted));
                    }
                } else if self.show_desc {
                    ui.label(RichText::new(&desc).size(13.5).color(pal.text));
                    ui.add_space(6.0);
                    ui.label(RichText::new("Show less").font(semibold(13.5)).color(pal.text));
                } else {
                    ui.label(text_block(&desc, FontId::proportional(13.5), pal.text, w, 2));
                    ui.label(RichText::new("...more").font(semibold(13.5)).color(pal.text));
                }
            })
            .response;
        if !desc.is_empty() && ui.interact(resp.rect, ui.scope_id().with("desc"), Sense::click()).clicked() {
            self.show_desc = !self.show_desc;
        }
        ui.add_space(22.0);

        if live {
            return click;
        }
        // Comments
        let count = extras.as_ref().and_then(|e| e.comment_count.clone());
        ui.label(
            RichText::new(match &count {
                Some(c) => format!("{c} Comments"),
                None => "Comments".into(),
            })
            .font(semibold(17.0))
            .color(pal.text),
        );
        ui.add_space(14.0);
        let mut more = false;
        if let Some(cs) = self.browse.comments.get(&id) {
            let w = ui.available_width() - 52.0;
            for c in &cs.items {
                let text = ui.painter().layout(c.text.clone(), FontId::proportional(14.0), pal.text, w);
                let h = 20.0 + text.size().y + 24.0;
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                avatar(ui, Rect::from_min_size(r.min, Vec2::splat(38.0)), &c.author, c.avatar.as_deref());
                let x = r.left() + 52.0;
                let ag = ui.painter().layout_no_wrap(c.author.clone(), semibold(13.0), pal.text);
                let aw = ag.size().x;
                ui.painter().galley(pos2(x, r.top()), ag, pal.text);
                ui.painter().text(pos2(x + aw + 8.0, r.top() + 1.0), Align2::LEFT_TOP, &c.published, FontId::proportional(12.0), pal.muted);
                ui.painter().galley(pos2(x, r.top() + 20.0), text, pal.text);
                let mut meta = vec![];
                if !c.likes.is_empty() && c.likes != "0" {
                    meta.push(format!("♥ {}", c.likes));
                }
                if !c.replies.is_empty() && c.replies != "0" {
                    meta.push(format!("{} replies", c.replies));
                }
                if !meta.is_empty() {
                    ui.painter().text(pos2(x, r.bottom() - 18.0), Align2::LEFT_TOP, meta.join("     "), FontId::proportional(12.5), pal.muted);
                }
                ui.add_space(10.0);
            }
            if cs.loading {
                ui.add(egui::Spinner::new().color(pal.accent));
            } else if cs.next.is_some() && pill_button(ui, "Show more comments", pal.surface2, pal.text).clicked() {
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
            self.play_card(next, None);
        }
    }
}

#[allow(dead_code)]
fn _unused(_: Color32) {}
