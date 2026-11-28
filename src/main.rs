#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod account;
mod app;
mod browse;
mod innertube;
mod watch;
mod pages;
mod auth;
mod net;
mod youtube;
mod extract;
mod fastpath;
mod icons;
mod metrics;
mod mpv;
mod player;
mod runtime;
mod theme;
mod updater;

fn icon() -> eframe::egui::IconData {
    // Rounded mint square with a play glyph, drawn procedurally.
    let n = 64usize;
    let mut rgba = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let r = 14.0;
            let cx = fx.clamp(r, n as f32 - r);
            let cy = fy.clamp(r, n as f32 - r);
            let inside = (fx - cx).powi(2) + (fy - cy).powi(2) <= r * r;
            let tri = fx >= 24.0 && fx <= 46.0 && (fy - 32.0).abs() <= (46.0 - fx) * 0.62;
            let i = (y * n + x) * 4;
            if inside {
                let c = if tri { [255, 255, 255] } else { [46, 196, 166] };
                rgba[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
    }
    eframe::egui::IconData { rgba, width: n as u32, height: n as u32 }
}

pub struct SelfTest {
    pub url: String,
    pub seconds: f64,
    pub report: Option<std::path::PathBuf>,
}

pub static SELFTEST_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn init_logging() {
    let mut b = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,watchwell=info"));
    // Release builds on Windows have no console: log to a file in the data folder.
    if cfg!(all(windows, not(debug_assertions))) || std::env::var_os("WATCHWELL_LOGFILE").is_some() {
        let path = metrics::data_dir().join("watchwell.log");
        if let Ok(meta) = std::fs::metadata(&path) {
            if meta.len() > 5_000_000 {
                let _ = std::fs::rename(&path, path.with_extension("old.log"));
            }
        }
        if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            b.target(env_logger::Target::Pipe(Box::new(f)));
        }
    }
    b.init();
}

/// `--probe`: exercise the browse APIs against live YouTube and print a summary.
fn probe() {
    let out = |name: &str, v: serde_json::Value| println!("== {name}\n{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    let shelves = |r: anyhow::Result<Vec<innertube::Shelf>>| match r {
        Ok(s) => serde_json::json!(s.iter().map(|s| serde_json::json!({"title": s.title, "count": s.videos.len(),
            "first": s.videos.first().map(|v| format!("{} | {} | {:?} | live={} | dur={:?} | ch={:?}", v.title, v.channel, v.meta, v.live, v.duration, v.channel_id))})).collect::<Vec<_>>()),
        Err(e) => serde_json::json!({"error": e.to_string()}),
    };
    out("home FEwhat_to_watch", shelves(innertube::browse_shelves("FEwhat_to_watch")));
    for (n, id) in innertube::DESTINATIONS {
        out(&format!("destination {n}"), shelves(innertube::browse_shelves(id)));
    }
    out("suggest", serde_json::json!(browse::fetch_suggestions("lofi")));
    for u in ["https://suggestqueries-clients6.youtube.com/complete/search?client=youtube&ds=yt&hl=en&gl=us&q=lofi", "https://suggestqueries.google.com/complete/search?client=firefox&ds=yt&hl=en&q=lofi"] {
        let raw = net::agent().get(u).call().map(|mut r| format!("{} {}", r.status(), r.body_mut().read_to_string().unwrap_or_default().chars().take(200).collect::<String>()));
        println!("   raw {u}: {:?}", raw.map_err(|e| e.to_string()));
    }
    match innertube::search("lofi hip hop") {
        Ok(v) => out("search", serde_json::json!({"count": v.len(), "first3": v.iter().take(3).map(|c| format!("{} | {} | {:?} | live={}", c.title, c.channel, c.meta, c.live)).collect::<Vec<_>>()})),
        Err(e) => out("search", serde_json::json!({"error": e.to_string()})),
    }
    match innertube::watch_next("aqz-KE-bpKQ") {
        Ok(w) => {
            out("watch_next", serde_json::json!({"related": w.related.len(), "first": w.related.first().map(|c| format!("{} | {} | {:?}", c.title, c.channel, c.meta)),
                "avatar": w.channel_avatar, "subs": w.subscriber_text, "date": w.date_text, "comment_count": w.comment_count, "has_comments_token": w.comments_token.is_some()}));
            if let Some(t) = w.comments_token {
                match innertube::comments(&t) {
                    Ok((c, next)) => out("comments", serde_json::json!({"count": c.len(), "next": next.is_some(), "first": c.first().map(|c| format!("{} | {} | {} | likes {} | replies {}", c.author, c.published, c.text.chars().take(80).collect::<String>(), c.likes, c.replies))})),
                    Err(e) => out("comments", serde_json::json!({"error": e.to_string()})),
                }
            }
        }
        Err(e) => out("watch_next", serde_json::json!({"error": e.to_string()})),
    }
    // Live chat on the first live stream from the Live destination.
    let live_id = innertube::browse_shelves(innertube::DESTINATIONS[0].1)
        .ok()
        .and_then(|sh| sh.into_iter().flat_map(|s| s.videos).find(|v| v.live))
        .map(|v| v.id);
    match live_id.as_deref().map(innertube::watch_next) {
        Some(Ok(w)) => match w.live_chat_token {
            Some(t) => match innertube::live_chat(&t) {
                Ok((items, next, wait)) => {
                    let second = next.as_deref().map(|n| {
                        std::thread::sleep(std::time::Duration::from_millis(wait.min(5000)));
                        innertube::live_chat(n).map(|(i, n2, _)| (i.len(), n2.is_some())).map_err(|e| e.to_string())
                    });
                    out("live_chat", serde_json::json!({"video": live_id, "items": items.len(), "next": next.is_some(), "wait_ms": wait,
                        "sample": items.iter().take(3).map(|i| format!("{}: {}", i.author, i.text)).collect::<Vec<_>>(),
                        "second_poll": format!("{second:?}")}))
                }
                Err(e) => out("live_chat", serde_json::json!({"video": live_id, "error": e.to_string()})),
            },
            None => out("live_chat", serde_json::json!({"video": live_id, "error": "no live_chat_token"})),
        },
        Some(Err(e)) => out("live_chat", serde_json::json!({"error": e.to_string()})),
        None => out("live_chat", serde_json::json!({"error": "no live video found"})),
    }
    for id in ["aqz-KE-bpKQ".to_string(), live_id.clone().unwrap_or_default()] {
        if id.is_empty() {
            continue;
        }
        match fastpath::resolve(&id) {
            Ok(f) => {
                let sel = f.info.select(None, 1080);
                // Check the stream URL actually serves bytes (not 403).
                let check = sel.as_ref().ok().map(|s| {
                    net::agent().get(&s.video.url).header("User-Agent", fastpath::USER_AGENT).header("Range", "bytes=0-1023").call()
                        .map(|r| r.status().as_u16()).map_err(|e| e.to_string())
                });
                out("fastpath", serde_json::json!({"id": id, "live": f.info.live(), "formats": f.info.formats.len(), "took_ms": f.took.as_millis() as u64,
                    "title": f.info.title, "selected": sel.as_ref().map(|s| format!("{} {} {:?} + {:?}", s.video.format_id, s.video.protocol, s.video.height, s.audio.as_ref().map(|a| a.format_id.clone()))).map_err(|e| e.to_string()),
                    "url_check": format!("{check:?}")}))
            }
            Err(e) => out("fastpath", serde_json::json!({"id": id, "error": e.to_string()})),
        }
    }
    // yt-dlp format listings (CI IPs are often bot-checked; informational).
    for u in ["https://www.youtube.com/watch?v=aqz-KE-bpKQ".to_string(), live_id.map(|i| format!("https://www.youtube.com/watch?v={i}")).unwrap_or_default()] {
        if u.is_empty() {
            continue;
        }
        match extract::extract(&u, None, false) {
            Ok(ex) => {
                let sel = ex.info.select(None, 1080);
                out("yt-dlp", serde_json::json!({"url": u, "live": ex.info.live(), "formats": ex.info.formats.len(), "warnings": ex.warnings,
                    "selected": sel.as_ref().map(|s| format!("{} {} + {:?}", s.video.format_id, s.video.protocol, s.audio.as_ref().map(|a| a.format_id.clone()))).map_err(|e| e.to_string()),
                    "took_ms": ex.took.as_millis() as u64}))
            }
            Err(e) => out("yt-dlp", serde_json::json!({"url": u, "error": e.to_string()})),
        }
    }
    match youtube::channel_tab("UCBR8-60-B28hp2BmDPdntcQ", "videos") {
        Ok(c) => out("channel", serde_json::json!({"title": c.title, "followers": c.followers, "avatar": c.avatar.is_some(), "banner": c.banner.is_some(), "videos": c.videos.len()})),
        Err(e) => out("channel", serde_json::json!({"error": e.to_string()})),
    }
}

fn main() {
    init_logging();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(|a| a == "--probe").unwrap_or(false) {
        runtime::ensure();
        probe();
        return;
    }
    let mut url = None;
    let mut selftest = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--selftest" => {
                selftest = Some(SelfTest { url: args.get(i + 1).cloned().unwrap_or_default(), seconds: 10.0, report: None });
                i += 1;
            }
            "--seconds" => {
                if let (Some(t), Some(v)) = (selftest.as_mut(), args.get(i + 1)) {
                    t.seconds = v.parse().unwrap_or(10.0);
                }
                i += 1;
            }
            "--report" => {
                if let (Some(t), Some(v)) = (selftest.as_mut(), args.get(i + 1)) {
                    t.report = Some(v.into());
                }
                i += 1;
            }
            a => url = Some(a.to_string()),
        }
        i += 1;
    }
    log::info!("Watchwell {} starting", env!("CARGO_PKG_VERSION"));
    runtime::ensure();
    net::warm_up();
    let is_test = selftest.is_some();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Watchwell")
            .with_app_id("watchwell")
            .with_inner_size([1600.0, 960.0])
            .with_min_inner_size([640.0, 420.0])
            .with_icon(icon()),
        renderer: eframe::Renderer::Glow,
        persist_window: !is_test,
        ..Default::default()
    };
    let r = eframe::run_native(
        "Watchwell",
        options,
        Box::new(move |cc| Ok(Box::new(app::WatchwellApp::new(cc, url, selftest)))),
    );
    if let Err(e) = &r {
        log::error!("fatal: {e}");
        eprintln!("fatal: {e}");
        std::process::exit(2);
    }
    if is_test {
        std::process::exit(if SELFTEST_OK.load(std::sync::atomic::Ordering::SeqCst) { 0 } else { 1 });
    }
}
