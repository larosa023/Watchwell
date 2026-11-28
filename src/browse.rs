//! Browsing state (home shelves, live, search, channels, watch-page extras, comments)
//! loaded on background threads.

use crate::innertube::{self, Comment, Shelf, WatchExtras};
use crate::youtube::{self, ChannelPage, VideoCard};
use eframe::egui;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Default)]
pub struct Load<T> {
    pub data: Option<T>,
    pub loading: bool,
    pub error: Option<String>,
}

impl<T> Load<T> {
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

enum Msg {
    Home(Result<Vec<Shelf>, String>),
    Topic(String, Result<Vec<Shelf>, String>),
    Search(u64, Result<Vec<VideoCard>, String>),
    Watch(String, Result<WatchExtras, String>),
    Comments(String, bool, Result<(Vec<Comment>, Option<String>), String>),
    Channel(String, String, Result<ChannelPage, String>),
    Chat(String, Result<(Vec<innertube::ChatItem>, Option<String>, u64), String>),
}

#[derive(Default)]
pub struct LiveChat {
    pub video_id: String,
    pub items: std::collections::VecDeque<innertube::ChatItem>,
    seen: std::collections::HashSet<String>,
    pub next: Option<String>,
    pub due: Option<std::time::Instant>,
    pub in_flight: bool,
    pub error: Option<String>,
    pub unavailable: bool,
}

#[derive(Default)]
pub struct CommentsState {
    pub items: Vec<Comment>,
    pub next: Option<String>,
    pub loading: bool,
    pub error: Option<String>,
}

pub struct Browse {
    pub home: Load<Vec<Shelf>>,
    pub topics: HashMap<String, Load<Vec<Shelf>>>,
    pub search: Load<Vec<VideoCard>>,
    pub search_query: String,
    search_seq: u64,
    pub watch: HashMap<String, Load<WatchExtras>>,
    pub comments: HashMap<String, CommentsState>,
    pub channels: HashMap<(String, String), Load<ChannelPage>>,
    pub chat: LiveChat,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    ctx: egui::Context,
}

impl Browse {
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, rx) = channel();
        Browse {
            home: Default::default(),
            topics: HashMap::new(),
            search: Default::default(),
            search_query: String::new(),
            search_seq: 0,
            watch: HashMap::new(),
            comments: HashMap::new(),
            channels: HashMap::new(),
            chat: LiveChat::default(),
            tx,
            rx,
            ctx: ctx.clone(),
        }
    }

    fn spawn(&self, f: impl FnOnce() -> Msg + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
    }

    /// Signed-out home: YouTube's own home feed if it returns anything, otherwise
    /// "Live now" plus top shelves from the Gaming/Music/Sports/News destinations.
    pub fn load_home(&mut self, force: bool) {
        if demo() && self.home.data.is_none() {
            self.home.data = Some(demo_shelves());
            return;
        }
        if self.home.loading || ((self.home.data.is_some() || self.home.error.is_some()) && !force) {
            return;
        }
        self.home.loading = true;
        self.spawn(|| {
            let mut shelves: Vec<Shelf> = innertube::browse_shelves("FEwhat_to_watch").unwrap_or_default();
            shelves.retain(|s| s.videos.len() >= 3);
            if shelves.iter().map(|s| s.videos.len()).sum::<usize>() < 12 {
                let handles: Vec<_> = innertube::DESTINATIONS
                    .iter()
                    .map(|(name, id)| {
                        let (name, id) = (name.to_string(), id.to_string());
                        std::thread::spawn(move || (name, innertube::browse_shelves(&id)))
                    })
                    .collect();
                for h in handles {
                    if let Ok((name, Ok(sh))) = h.join() {
                        // Take the first two shelves from each destination.
                        for mut s in sh.into_iter().filter(|s| s.videos.len() >= 3).take(2) {
                            s.title = if s.title.is_empty() { name.clone() } else { format!("{name} · {}", s.title) };
                            s.videos.truncate(12);
                            shelves.push(s);
                        }
                    }
                }
            }
            if shelves.is_empty() {
                Msg::Home(Err("YouTube didn't return a home feed. Try Search, or sign in for your subscriptions.".into()))
            } else {
                Msg::Home(Ok(shelves))
            }
        });
    }

    /// A destination page such as "Live" (all shelves).
    pub fn load_topic(&mut self, name: &str) {
        let e = self.topics.entry(name.to_string()).or_default();
        if e.loading || e.data.is_some() || e.error.is_some() {
            return;
        }
        e.loading = true;
        let Some((_, id)) = innertube::DESTINATIONS.iter().find(|(n, _)| *n == name) else { return };
        let (n, id) = (name.to_string(), id.to_string());
        self.spawn(move || Msg::Topic(n, innertube::browse_shelves(&id).map_err(|e| e.to_string())));
    }

    pub fn run_search(&mut self, q: &str) {
        let q = q.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.search_query = q.clone();
        self.search_seq += 1;
        let seq = self.search_seq;
        self.search.loading = true;
        self.spawn(move || {
            // InnerTube is ~10x faster than spawning yt-dlp; fall back if it fails.
            let r = match innertube::search(&q) {
                Ok(v) if !v.is_empty() => Ok(v),
                _ => youtube::search(&q, 40).map_err(|e| e.to_string()),
            };
            Msg::Search(seq, r)
        });
    }

    pub fn load_watch(&mut self, video_id: &str) {
        if video_id.is_empty() || video_id.contains('/') {
            return;
        }
        if demo() && !self.watch.contains_key(video_id) {
            let mut ex = WatchExtras { related: demo_cards(12, 40), subscriber_text: Some("1.2M subscribers".into()), date_text: Some("Nov 25, 2026".into()), comment_count: Some("1.4K".into()), like_count: Some(24_300), ..Default::default() };
            ex.related[1].live = true;
            self.watch.insert(video_id.to_string(), Load { data: Some(ex), loading: false, error: None });
            let items = (0..8)
                .map(|i| Comment { author: format!("@viewer{i}"), avatar: None, text: "This is what a comment looks like when someone has a bit more to say about the video and it wraps onto a second line.".chars().take(40 + i * 12).collect(), published: format!("{} days ago", i + 1), likes: format!("{}", 120 * (8 - i)), replies: format!("{}", i) })
                .collect();
            self.comments.insert(video_id.to_string(), CommentsState { items, next: Some("x".into()), loading: false, error: None });
            return;
        }
        let e = self.watch.entry(video_id.to_string()).or_default();
        if e.loading || e.data.is_some() || e.error.is_some() {
            return;
        }
        e.loading = true;
        let id = video_id.to_string();
        self.spawn(move || {
            let r = innertube::watch_next(&id).map_err(|e| e.to_string());
            Msg::Watch(id, r)
        });
    }

    pub fn load_comments(&mut self, video_id: &str, more: bool) {
        let token = {
            let w = self.watch.get(video_id).and_then(|w| w.data.as_ref());
            let c = self.comments.entry(video_id.to_string()).or_default();
            if c.loading {
                return;
            }
            let t = if more { c.next.clone() } else if c.items.is_empty() && c.error.is_none() { w.and_then(|w| w.comments_token.clone()) } else { None };
            match t {
                Some(t) => {
                    c.loading = true;
                    t
                }
                None => return,
            }
        };
        let id = video_id.to_string();
        self.spawn(move || {
            let r = innertube::comments(&token).map_err(|e| e.to_string());
            Msg::Comments(id, more, r)
        });
    }

    pub fn load_channel(&mut self, id: &str, tab: &str) {
        let key = (id.to_string(), tab.to_string());
        let e = self.channels.entry(key).or_default();
        if e.loading || e.data.is_some() || e.error.is_some() {
            return;
        }
        e.loading = true;
        let (id, tab) = (id.to_string(), tab.to_string());
        self.spawn(move || {
            let r = youtube::channel_tab(&id, &tab).map_err(|e| e.to_string());
            Msg::Channel(id, tab, r)
        });
    }

    /// Follow live chat for `video_id` (None stops it). Polls while `active`.
    pub fn chat_tick(&mut self, video_id: Option<&str>, active: bool) {
        let vid = video_id.unwrap_or("");
        if self.chat.video_id != vid {
            self.chat = LiveChat { video_id: vid.to_string(), ..Default::default() };
            if demo() && !vid.is_empty() {
                let lines = ["first time catching this live", "the audio is so clean today", "hello from New Jersey", "LET'S GO", "can you play the one from last week?", "this is the best stream on the platform honestly", "lol", "gg"];
                for i in 0..24 {
                    self.chat.items.push_back(innertube::ChatItem { id: i.to_string(), author: format!("@viewer_{}", i * 7), text: lines[i % 8].into(), amount: (i == 17).then(|| "$5.00".into()), owner: false, moderator: i % 9 == 4, member: i % 5 == 2 });
                }
                self.chat.unavailable = false;
            }
        }
        if demo() {
            return;
        }
        if vid.is_empty() || !active || self.chat.in_flight {
            return;
        }
        if self.chat.next.is_none() && !self.chat.unavailable {
            match self.watch.get(vid).and_then(|w| w.data.as_ref()) {
                Some(w) => match &w.live_chat_token {
                    Some(t) => {
                        self.chat.next = Some(t.clone());
                        self.chat.due = Some(std::time::Instant::now());
                    }
                    None => self.chat.unavailable = true,
                },
                None => return,
            }
        }
        let (Some(tok), Some(due)) = (self.chat.next.clone(), self.chat.due) else { return };
        let now = std::time::Instant::now();
        if now < due {
            self.ctx.request_repaint_after(due - now);
            return;
        }
        self.chat.in_flight = true;
        let v = vid.to_string();
        self.spawn(move || Msg::Chat(v, innertube::live_chat(&tok).map_err(|e| e.to_string())));
    }

    /// Poll sooner (e.g. right after sending a message).
    pub fn chat_poll_soon(&mut self) {
        self.chat.due = Some(std::time::Instant::now() + std::time::Duration::from_millis(700));
    }

    /// Forget failed loads so the next visit retries them.
    pub fn clear_errors(&mut self) {
        self.home.error = None;
        self.topics.retain(|_, v| v.error.is_none());
        self.channels.retain(|_, v| v.error.is_none());
    }

    pub fn update(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Home(r) => self.home.set(r),
                Msg::Topic(n, r) => self.topics.entry(n).or_default().set(r),
                Msg::Search(seq, r) => {
                    if seq == self.search_seq {
                        self.search.set(r)
                    }
                }
                Msg::Watch(id, r) => {
                    self.watch.entry(id.clone()).or_default().set(r);
                    // Kick off the first page of comments automatically.
                    self.load_comments(&id, false);
                }
                Msg::Comments(id, more, r) => {
                    let c = self.comments.entry(id).or_default();
                    c.loading = false;
                    match r {
                        Ok((items, next)) => {
                            if !more {
                                c.items.clear();
                            }
                            c.items.extend(items);
                            c.next = next;
                        }
                        Err(e) => c.error = Some(e),
                    }
                }
                Msg::Channel(id, tab, r) => self.channels.entry((id, tab)).or_default().set(r),
                Msg::Chat(vid, r) => {
                    if vid != self.chat.video_id {
                        continue;
                    }
                    let c = &mut self.chat;
                    c.in_flight = false;
                    match r {
                        Ok((items, next, wait)) => {
                            c.error = None;
                            for it in items {
                                if it.id.is_empty() || c.seen.insert(it.id.clone()) {
                                    c.items.push_back(it);
                                }
                            }
                            while c.items.len() > 300 {
                                if let Some(it) = c.items.pop_front() {
                                    c.seen.remove(&it.id);
                                }
                            }
                            if next.is_none() {
                                c.unavailable = true;
                            }
                            c.next = next;
                            c.due = Some(std::time::Instant::now() + std::time::Duration::from_millis(wait.clamp(1000, 10000)));
                        }
                        Err(e) => {
                            c.error = Some(e);
                            c.due = Some(std::time::Instant::now() + std::time::Duration::from_secs(8));
                        }
                    }
                }
            }
        }
    }
}

fn demo() -> bool {
    std::env::var_os("WATCHWELL_DEMO").is_some()
}

fn demo_cards(n: usize, seed: usize) -> Vec<VideoCard> {
    let titles = ["Building a tiny house from scratch: the complete timelapse", "Late night jazz radio", "I tried every pizza in New York", "Full match highlights", "The Fed explained in 12 minutes", "Speedrun world record attempt", "Unboxing the new handheld", "Morning news live"];
    let chans = ["Field Notes", "Low Light Radio", "Slice Report", "Matchday", "Plain Money", "Frame Perfect", "Tech Desk", "Daybreak News"];
    (0..n)
        .map(|i| {
            let k = (i + seed) % 8;
            VideoCard {
                id: format!("demo{:07}", i + seed),
                title: titles[k].into(),
                channel: chans[k].into(),
                channel_id: Some(format!("UCdemo{k}")),
                live: k == 1 || k == 7,
                duration: if k == 1 || k == 7 { None } else { Some(180.0 + (i * 377 % 2400) as f64) },
                meta: Some(if k == 1 || k == 7 { format!("{},{:03} watching", 1 + i, i * 37 % 1000) } else { format!("{}K views · {} days ago", 12 + i * 31 % 900, 1 + i % 9) }),
                ..Default::default()
            }
        })
        .collect()
}

fn demo_shelves() -> Vec<Shelf> {
    vec![
        Shelf { title: "Live · Live Now".into(), videos: demo_cards(8, 1) },
        Shelf { title: "Music · New This Week".into(), videos: demo_cards(8, 10) },
        Shelf { title: "Sports · Highlights".into(), videos: demo_cards(8, 20) },
        Shelf { title: "News · Top stories".into(), videos: demo_cards(8, 30) },
    ]
}

/// Search-as-you-type suggestions (YouTube's public suggest endpoint).
#[derive(Default)]
pub struct Suggest {
    pub query: String,
    pub items: Vec<String>,
    pub selected: Option<usize>,
    pending: Option<(String, std::time::Instant)>,
    rx: Option<std::sync::mpsc::Receiver<(String, Vec<String>)>>,
}

impl Suggest {
    /// Call every frame with the current text; fetches after a short pause in typing.
    pub fn tick(&mut self, text: &str, ctx: &eframe::egui::Context) {
        let t = text.trim();
        if let Some(rx) = &self.rx {
            if let Ok((q, items)) = rx.try_recv() {
                if q == t {
                    self.items = items;
                    self.selected = None;
                }
                self.rx = None;
            }
        }
        if t.is_empty() || t.starts_with("http") {
            self.items.clear();
            self.query.clear();
            self.pending = None;
            return;
        }
        if t != self.query {
            self.query = t.to_string();
            self.pending = Some((t.to_string(), std::time::Instant::now()));
        }
        if let Some((q, at)) = &self.pending {
            if at.elapsed().as_millis() >= 110 {
                let q = q.clone();
                self.pending = None;
                let (tx, rx) = std::sync::mpsc::channel();
                self.rx = Some(rx);
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let items = fetch_suggestions(&q);
                    let _ = tx.send((q, items));
                    ctx.request_repaint();
                });
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
            }
        }
    }
}

pub fn fetch_suggestions(q: &str) -> Vec<String> {
    let q = crate::net::urlencode(q);
    for url in [
        format!("https://suggestqueries-clients6.youtube.com/complete/search?client=youtube&ds=yt&hl=en&gl=us&q={q}"),
        format!("https://suggestqueries.google.com/complete/search?client=youtube&ds=yt&hl=en&gl=us&q={q}"),
        format!("https://suggestqueries.google.com/complete/search?client=firefox&ds=yt&hl=en&q={q}"),
    ] {
        match suggest_raw(&url) {
            Ok(body) => {
                let items = parse_suggestions(&body);
                if !items.is_empty() {
                    return items;
                }
                log::warn!("suggest: no items from {url}: {}", body.chars().take(160).collect::<String>());
            }
            Err(e) => log::warn!("suggest: {url}: {e}"),
        }
    }
    Vec::new()
}

fn suggest_raw(url: &str) -> anyhow::Result<String> {
    crate::net::text(
        crate::net::agent()
            .get(url)
            .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
            .call()?,
    )
}

/// Accepts plain JSON (`["q",["a","b"]]`) or YouTube's JSONP (`window.google.ac.h(["q",[["a",0],...]])`).
pub fn parse_suggestions(body: &str) -> Vec<String> {
    let (Some(a), Some(b)) = (body.find('['), body.rfind(']')) else { return Vec::new() };
    if b <= a {
        return Vec::new();
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body[a..=b]) else { return Vec::new() };
    v.get(1)
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(String::from).or_else(|| x.get(0).and_then(|y| y.as_str()).map(String::from)))
                .take(8)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod suggest_tests {
    #[test]
    fn parses_both_formats() {
        assert_eq!(super::parse_suggestions(r#"["lofi",["lofi hip hop","lofi girl"]]"#), vec!["lofi hip hop", "lofi girl"]);
        let jsonp = r#"window.google.ac.h(["lofi",[["lofi hip hop",0,[512]],["lofi girl",0,[512]]],{"k":1,"q":"x"}])"#;
        assert_eq!(super::parse_suggestions(jsonp), vec!["lofi hip hop", "lofi girl"]);
    }
}
