//! Signed-in state, background jobs and cached library data.

use crate::auth::{ClientConfig, Session};
use crate::youtube::{self, Channel, ChatMessage, Playlist, VideoCard};
use eframe::egui;
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub enum JobResult {
    SignedIn(Result<Session, String>),
    Me(Result<Channel, String>),
    Subs(Result<Vec<Channel>, String>),
    Feed(Vec<VideoCard>),
    Playlists(Result<Vec<Playlist>, String>),
    Items(String, Result<Vec<VideoCard>, String>),
    Liked(Result<Vec<VideoCard>, String>),
    ChatId(String, Result<Option<String>, String>),
    ChatPage(String, Result<youtube::ChatPage, String>),
    ChatSent(Result<(), String>),
    Subscribed(String, String, Result<(), String>),
    Liked1(String, Result<(), String>),
}

#[derive(Default)]
pub struct Loadable<T> {
    pub data: Option<T>,
    pub loading: bool,
    pub error: Option<String>,
}

impl<T> Loadable<T> {
    fn set(&mut self, r: Result<T, String>) {
        self.loading = false;
        match r {
            Ok(d) => {
                self.data = Some(d);
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }
}

#[derive(Default)]
pub struct Chat {
    pub video_id: String,
    pub chat_id: Option<String>,
    pub resolved: bool,
    pub messages: VecDeque<ChatMessage>,
    pub seen: std::collections::HashSet<String>,
    pub next_token: Option<String>,
    pub next_poll: Option<Instant>,
    pub in_flight: bool,
    pub error: Option<String>,
    pub input: String,
    pub sending: bool,
    pub calls: u32,
    pub started: Option<Instant>,
}

pub struct Account {
    pub session: Option<Arc<Session>>,
    pub signing_in: bool,
    pub sign_in_error: Option<String>,
    pub me: Loadable<Channel>,
    pub subs: Loadable<Vec<Channel>>,
    pub feed: Loadable<Vec<VideoCard>>,
    pub playlists: Loadable<Vec<Playlist>>,
    pub items: HashMap<String, Loadable<Vec<VideoCard>>>,
    pub liked: Loadable<Vec<VideoCard>>,
    pub chat: Chat,
    pub liked_ids: std::collections::HashSet<String>,
    pub action_error: Option<String>,
    tx: Sender<JobResult>,
    rx: Receiver<JobResult>,
    ctx: egui::Context,
}

/// Minimum seconds between chat polls. Each poll costs 5 of the default 10,000 daily API units.
pub const CHAT_MIN_POLL_S: u64 = 6;

impl Account {
    pub fn new(ctx: &egui::Context, client: &ClientConfig) -> Self {
        let (tx, rx) = channel();
        let session = client.effective().and_then(|c| Session::load(&c)).map(Arc::new);
        let mut a = Account {
            session,
            signing_in: false,
            sign_in_error: None,
            me: Default::default(),
            subs: Default::default(),
            feed: Default::default(),
            playlists: Default::default(),
            items: HashMap::new(),
            liked: Default::default(),
            chat: Chat::default(),
            liked_ids: Default::default(),
            action_error: None,
            tx,
            rx,
            ctx: ctx.clone(),
        };
        if a.session.is_some() {
            a.refresh_all();
        }
        a
    }

    fn spawn(&self, f: impl FnOnce() -> JobResult + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
    }

    fn with_session(&self, f: impl FnOnce(Arc<Session>) -> JobResult + Send + 'static) -> bool {
        match self.session.clone() {
            Some(s) => {
                self.spawn(move || f(s));
                true
            }
            None => false,
        }
    }

    pub fn signed_in(&self) -> bool {
        self.session.is_some()
    }

    pub fn sign_in(&mut self, client: &ClientConfig) {
        let Some(c) = client.effective() else {
            self.sign_in_error = Some("Add your Google OAuth client ID in Settings → Account first.".into());
            return;
        };
        self.signing_in = true;
        self.sign_in_error = None;
        self.spawn(move || JobResult::SignedIn(Session::sign_in(c).map_err(|e| format!("{e:#}"))));
    }

    pub fn sign_out(&mut self) {
        if let Some(s) = self.session.take() {
            if let Ok(s) = Arc::try_unwrap(s) {
                std::thread::spawn(move || s.sign_out());
            } else {
                let _ = std::fs::remove_file(crate::metrics::data_dir().join("account.bin"));
            }
        }
        self.me = Default::default();
        self.subs = Default::default();
        self.feed = Default::default();
        self.playlists = Default::default();
        self.items.clear();
        self.liked = Default::default();
        self.chat = Chat::default();
    }

    pub fn refresh_all(&mut self) {
        self.me.loading = self.with_session(|s| JobResult::Me(youtube::me(&s).map_err(|e| e.to_string())));
        self.refresh_subs();
        self.playlists.loading =
            self.with_session(|s| JobResult::Playlists(youtube::my_playlists(&s).map_err(|e| e.to_string())));
        self.liked.loading = self.with_session(|s| JobResult::Liked(youtube::liked(&s).map_err(|e| e.to_string())));
    }

    pub fn refresh_subs(&mut self) {
        self.subs.loading = self.with_session(|s| JobResult::Subs(youtube::subscriptions(&s).map_err(|e| e.to_string())));
        self.feed.loading = self.subs.loading;
    }

    pub fn load_playlist(&mut self, id: &str) {
        let e = self.items.entry(id.to_string()).or_default();
        if e.loading {
            return;
        }
        e.loading = true;
        let id2 = id.to_string();
        let started = self.with_session(move |s| {
            let r = youtube::playlist_items(&s, &id2).map_err(|e| e.to_string());
            JobResult::Items(id2, r)
        });
        if !started {
            self.items.get_mut(id).unwrap().loading = false;
        }
    }

    /// Point live chat at a video (resets state when the video changes).
    pub fn chat_for(&mut self, video_id: Option<&str>) {
        let vid = video_id.unwrap_or("");
        if self.chat.video_id == vid {
            return;
        }
        self.chat = Chat { video_id: vid.to_string(), ..Default::default() };
        if vid.is_empty() {
            return;
        }
        let v = vid.to_string();
        self.chat.in_flight = self.with_session(move |s| {
            let r = youtube::live_chat_id(&s, &v).map_err(|e| e.to_string());
            JobResult::ChatId(v, r)
        });
    }

    pub fn is_subscribed(&self, channel_id: &str) -> bool {
        self.subs.data.as_ref().map(|s| s.iter().any(|c| c.id == channel_id)).unwrap_or(false)
    }

    pub fn subscribe(&mut self, channel_id: &str, name: &str) {
        let (id, n) = (channel_id.to_string(), name.to_string());
        // Optimistic: show "Subscribed" immediately.
        if let Some(subs) = &mut self.subs.data {
            subs.push(Channel { id: id.clone(), title: n.clone(), thumb: None });
        }
        self.with_session(move |s| {
            let r = youtube::subscribe(&s, &id).map_err(|e| e.to_string());
            JobResult::Subscribed(id, n, r)
        });
    }

    pub fn like(&mut self, video_id: &str) {
        if !self.liked_ids.insert(video_id.to_string()) {
            return;
        }
        let id = video_id.to_string();
        self.with_session(move |s| {
            let r = youtube::like(&s, &id).map_err(|e| e.to_string());
            JobResult::Liked1(id, r)
        });
    }

    pub fn send_chat(&mut self) {
        let text = self.chat.input.trim().to_string();
        let Some(id) = self.chat.chat_id.clone() else { return };
        if text.is_empty() || self.chat.sending {
            return;
        }
        self.chat.sending = true;
        self.chat.input.clear();
        self.with_session(move |s| JobResult::ChatSent(youtube::send_chat(&s, &id, &text).map_err(|e| e.to_string())));
        self.chat.next_poll = Some(Instant::now() + Duration::from_millis(800));
    }

    pub fn update(&mut self, chat_active: bool) {
        while let Ok(r) = self.rx.try_recv() {
            match r {
                JobResult::SignedIn(r) => {
                    self.signing_in = false;
                    match r {
                        Ok(s) => {
                            self.session = Some(Arc::new(s));
                            self.refresh_all();
                            let v = std::mem::take(&mut self.chat.video_id);
                            self.chat_for(Some(&v));
                        }
                        Err(e) => self.sign_in_error = Some(e),
                    }
                }
                JobResult::Me(r) => self.me.set(r),
                JobResult::Subs(r) => {
                    let chans = r.as_ref().ok().cloned();
                    self.subs.set(r);
                    if let Some(c) = chans {
                        self.feed.loading = true;
                        self.spawn(move || JobResult::Feed(youtube::feed(&c)));
                    } else {
                        self.feed.loading = false;
                    }
                }
                JobResult::Feed(v) => self.feed.set(Ok(v)),
                JobResult::Playlists(r) => self.playlists.set(r),
                JobResult::Items(id, r) => self.items.entry(id).or_default().set(r),
                JobResult::Liked(r) => self.liked.set(r),
                JobResult::ChatId(v, r) => {
                    if v == self.chat.video_id {
                        self.chat.in_flight = false;
                        self.chat.resolved = true;
                        match r {
                            Ok(id) => {
                                self.chat.chat_id = id;
                                self.chat.next_poll = Some(Instant::now());
                                self.chat.started = Some(Instant::now());
                            }
                            Err(e) => self.chat.error = Some(e),
                        }
                    }
                }
                JobResult::ChatPage(chat_id, r) => {
                    if Some(&chat_id) != self.chat.chat_id.as_ref() {
                        continue;
                    }
                    self.chat.in_flight = false;
                    self.chat.calls += 1;
                    match r {
                        Ok(p) => {
                            self.chat.error = None;
                            for m in p.messages {
                                if self.chat.seen.insert(m.id.clone()) {
                                    self.chat.messages.push_back(m);
                                }
                            }
                            while self.chat.messages.len() > 400 {
                                if let Some(m) = self.chat.messages.pop_front() {
                                    self.chat.seen.remove(&m.id);
                                }
                            }
                            self.chat.next_token = p.next;
                            let wait = p.poll_ms.max(CHAT_MIN_POLL_S * 1000);
                            self.chat.next_poll = Some(Instant::now() + Duration::from_millis(wait));
                        }
                        Err(e) => {
                            let quota = e.contains("quota");
                            self.chat.error = Some(if quota {
                                "Daily YouTube API quota used up. Chat resumes after midnight Pacific time.".into()
                            } else {
                                e
                            });
                            self.chat.next_poll = (!quota).then(|| Instant::now() + Duration::from_secs(20));
                        }
                    }
                }
                JobResult::Subscribed(id, _n, r) => {
                    if let Err(e) = r {
                        if let Some(subs) = &mut self.subs.data {
                            subs.retain(|c| c.id != id);
                        }
                        self.action_error = Some(format!("Couldn't subscribe: {e}"));
                    }
                }
                JobResult::Liked1(id, r) => {
                    if let Err(e) = r {
                        self.liked_ids.remove(&id);
                        self.action_error = Some(format!("Couldn't like: {e}"));
                    }
                }
                JobResult::ChatSent(r) => {
                    self.chat.sending = false;
                    if let Err(e) = r {
                        self.chat.error = Some(format!("Couldn't send: {e}"));
                    }
                }
            }
        }

        // Live chat polling (only while the chat panel is visible).
        if chat_active && !self.chat.in_flight {
            if let (Some(id), Some(due)) = (self.chat.chat_id.clone(), self.chat.next_poll) {
                if Instant::now() >= due {
                    self.chat.in_flight = true;
                    let page = self.chat.next_token.clone();
                    let id2 = id.clone();
                    self.with_session(move |s| {
                        let r = youtube::chat_messages(&s, &id2, page.as_deref()).map_err(|e| e.to_string());
                        JobResult::ChatPage(id2, r)
                    });
                } else {
                    self.ctx.request_repaint_after(due - Instant::now());
                }
            }
        }
    }
}
