//! Playback engine: libmpv core + OpenGL render into the egui frame.

use crate::extract::{self, Quality, Selection, VideoInfo};
use crate::metrics::{self, SessionReport};
use crate::mpv::{self, Event, Mpv, RenderContext};
use anyhow::Result;
use eframe::egui;
use eframe::glow::{self, HasContext};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum LiveDelay {
    Edge,
    Seconds(u32),
}

impl LiveDelay {
    pub const CHOICES: [LiveDelay; 5] =
        [LiveDelay::Edge, LiveDelay::Seconds(10), LiveDelay::Seconds(15), LiveDelay::Seconds(30), LiveDelay::Seconds(60)];
    pub fn label(&self) -> String {
        match self {
            LiveDelay::Edge => "At live edge (lowest delay)".into(),
            LiveDelay::Seconds(s) => format!("{s} s behind live"),
        }
    }
    pub fn short(&self) -> String {
        match self {
            LiveDelay::Edge => "0s".into(),
            LiveDelay::Seconds(s) => format!("{s}s"),
        }
    }
    fn secs(&self) -> f64 {
        match self {
            LiveDelay::Edge => 0.0,
            LiveDelay::Seconds(s) => *s as f64,
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PlaybackPrefs {
    pub max_height: u32,
    pub live_delay: LiveDelay,
    pub hwdec: String,
    pub volume: f64,
    pub muted: bool,
    /// Seconds of buffer mpv waits for before resuming after a stall.
    pub resume_buffer_s: f64,
    /// Browser to borrow YouTube cookies from (only if YouTube asks to "confirm you're not a bot").
    #[serde(default)]
    pub cookies_browser: Option<String>,
    /// Playback speed for regular videos (live always plays at 1x).
    #[serde(default = "one")]
    pub speed: f64,
    /// Sharper scaling + debanding (GPU work; free on any recent graphics card).
    #[serde(default = "yes")]
    pub enhanced: bool,
    /// Seconds to download ahead for regular videos.
    #[serde(default = "readahead_default")]
    pub readahead_s: u32,
}

fn one() -> f64 {
    1.0
}
fn yes() -> bool {
    true
}
fn readahead_default() -> u32 {
    45
}

pub const SPEEDS: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

impl Default for PlaybackPrefs {
    fn default() -> Self {
        Self {
            max_height: 1080,
            live_delay: LiveDelay::Seconds(15),
            hwdec: "auto-safe".into(),
            volume: 80.0,
            muted: false,
            resume_buffer_s: 3.0,
            cookies_browser: None,
            speed: 1.0,
            enhanced: true,
            readahead_s: 45,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Resolving,
    Buffering,
    Playing,
    Paused,
    Ended,
    Error(String),
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub hwdec: String,
    pub video_codec: String,
    pub width: i64,
    pub height: i64,
    pub fps: f64,
    pub buffer_s: f64,
    pub cache_speed_bps: f64,
    pub dropped: i64,
    pub decoder_dropped: i64,
    pub stalls: u32,
    pub stalled_s: f64,
    pub working_set: u64,
    pub private_bytes: u64,
    pub extract_ms: u64,
    pub first_frame_ms: Option<u64>,
    pub live_segment_s: Option<f64>,
    pub audio_codec: String,
}

/// GL-side video surface, shared with the egui paint callback.
pub struct GlVideo {
    rc: Option<RenderContext>,
    fbo: Option<glow::Framebuffer>,
    tex: Option<glow::Texture>,
    size: (i32, i32),
    pub frames: u64,
    pixel_check: bool,
    visible: f64,
}

impl GlVideo {
    fn paint(&mut self, info: &egui::PaintCallbackInfo, gl: &glow::Context) {
        let Some(rc) = &self.rc else { return };
        let vp = info.viewport_in_pixels();
        let (w, h) = (vp.width_px.max(1), vp.height_px.max(1));
        unsafe {
            let prev = gl.get_parameter_i32(glow::DRAW_FRAMEBUFFER_BINDING) as u32;
            if self.fbo.is_none() || self.size != (w, h) {
                if let Some(t) = self.tex.take() {
                    gl.delete_texture(t);
                }
                if let Some(f) = self.fbo.take() {
                    gl.delete_framebuffer(f);
                }
                log::debug!("video surface {}x{} (was {}x{})", w, h, self.size.0, self.size.1);
                let tex = gl.create_texture().unwrap();
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    w,
                    h,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                let fbo = gl.create_framebuffer().unwrap();
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
                gl.bind_texture(glow::TEXTURE_2D, None);
                self.tex = Some(tex);
                self.fbo = Some(fbo);
                self.size = (w, h);
            }
            let fbo = self.fbo.unwrap();
            gl.disable(glow::SCISSOR_TEST);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            // Give mpv a clean slate: egui leaves blending, its program/VAO and the
            // widget viewport bound, and mpv doesn't reset state it doesn't use.
            gl.viewport(0, 0, w, h);
            gl.disable(glow::BLEND);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::DEPTH_TEST);
            gl.use_program(None);
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, None);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, None);
            rc.render(fbo.0.get() as i32, w, h, true);
            if self.pixel_check && self.frames % 30 == 0 {
                // Self-test: confirm mpv actually produced a visible picture.
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                let mut all = vec![0u8; (w * h * 4) as usize];
                gl.read_pixels(0, 0, w, h, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut all)));
                let nb = all.chunks(4).filter(|p| p[0] > 10 || p[1] > 10 || p[2] > 10).count();
                self.visible = nb as f64 / (w as f64 * h as f64);
            }
            // mpv may leave its own GL state behind; reset what affects blits.
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::FRAMEBUFFER_SRGB);
            gl.color_mask(true, true, true, true);
            // Blit into egui's target at the callback rect.
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
            gl.bind_framebuffer(
                glow::DRAW_FRAMEBUFFER,
                std::num::NonZeroU32::new(prev).map(glow::NativeFramebuffer),
            );
            gl.blit_framebuffer(
                0,
                0,
                w,
                h,
                vp.left_px,
                vp.from_bottom_px,
                vp.left_px + w,
                vp.from_bottom_px + h,
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, std::num::NonZeroU32::new(prev).map(glow::NativeFramebuffer));
        }
        rc.report_swap();
        self.frames += 1;
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        self.rc = None;
        unsafe {
            if let Some(t) = self.tex.take() {
                gl.delete_texture(t);
            }
            if let Some(f) = self.fbo.take() {
                gl.delete_framebuffer(f);
            }
        }
    }
}

struct ExtractDone {
    req: u64,
    /// true = yt-dlp (slow, robust) result; false = fast path or the only resolver.
    slow: bool,
    result: Result<(extract::Extracted, Option<f64>), String>,
}

struct Pending {
    url: String,
    want: Option<Quality>,
    start: Option<f64>,
    requested_at: Instant,
    retry: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Resolver {
    Auto,
    YtDlp,
}

static SOFTWARE_GL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub struct Player {
    mpv: Arc<Mpv>,
    pub video: Arc<Mutex<GlVideo>>,
    pub status: Status,
    pub info: Option<VideoInfo>,
    pub selection: Option<Selection>,
    pub stats: Stats,
    pub time_pos: f64,
    pub duration: f64,
    pub url: Option<String>,
    egui_ctx: egui::Context,
    tx: Sender<ExtractDone>,
    rx: Receiver<ExtractDone>,
    req_counter: u64,
    pending: Option<Pending>,
    loaded_at: Option<Instant>,
    requested_at: Option<Instant>,
    first_frame: bool,
    paused_for_cache: bool,
    stall_started: Option<Instant>,
    last_sample: Instant,
    report: Option<SessionReport>,
    buf_samples: Vec<f64>,
    mem_samples: Vec<f64>,
    play_started: Option<Instant>,
    retries: u32,
    pub last_error_log: Vec<String>,
    /// Whether we already retried this item through mpv's own yt-dlp integration.
    fallback_tried: bool,
    resolver: Resolver,
    /// Fast path and yt-dlp run in parallel; whichever is usable first plays and the
    /// other is kept as an instant fallback.
    racing: bool,
    fast_failed: bool,
    slow_error: Option<String>,
    backup: Option<(extract::Extracted, Option<f64>)>,
    /// Which resolver produced the current streams ("fast", "yt-dlp", ...).
    pub source: &'static str,
    /// True when the current item is playing via mpv's yt-dlp hook.
    pub via_hook: bool,
    pub extract_warnings: Vec<String>,
}

unsafe extern "C" fn wakeup(d: *mut std::ffi::c_void) {
    let ctx = unsafe { &*(d as *const egui::Context) };
    ctx.request_repaint();
}

impl Player {
    pub fn new(cc: &eframe::CreationContext<'_>, prefs: &PlaybackPrefs) -> Result<Self> {
        let mpv = Mpv::new()?;
        let opts: &[(&str, &str)] = &[
            ("vo", "libmpv"),
            ("config", "no"),
            ("load-scripts", "no"),
            ("ytdl", "no"),
            ("terminal", "no"),
            ("osc", "no"),
            ("osd-level", "0"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("idle", "yes"),
            ("keep-open", "yes"),
            ("cache", "yes"),
            ("cache-pause-initial", "no"),
            // Enough for minutes of 1080p ahead without ballooning memory.
            ("demuxer-max-bytes", "192MiB"),
            ("demuxer-max-back-bytes", "48MiB"),
            ("demuxer-readahead-secs", "45"),
            // Keep audio pitch natural when playing faster/slower.
            ("audio-pitch-correction", "yes"),
            ("network-timeout", "20"),
            ("audio-client-name", "Watchwell"),
            ("hr-seek", "yes"),
        ];
        for (k, v) in opts {
            if let Err(e) = mpv.set_option(k, v) {
                log::warn!("{e}");
            }
        }
        mpv.set_option("hwdec", &prefs.hwdec).ok();
        mpv.set_option("demuxer-readahead-secs", &prefs.readahead_s.to_string()).ok();
        // mpv's own yt-dlp integration is kept as a fallback path (used via ytdl:// only).
        mpv.set_option("ytdl", "yes").ok();
        let mut sopts = vec!["ytdl_hook-exclude=googlevideo|127%.0%.0%.1".to_string()];
        if let Some(y) = extract::ytdlp_path() {
            sopts.push(format!("ytdl_hook-ytdl_path={}", y.display()));
        }
        mpv.set_option("script-opts", &sopts.join(",")).ok();
        // Extra mpv options for troubleshooting, e.g. WATCHWELL_MPVOPTS="gpu-debug=yes;dscale=bilinear"
        if let Ok(extra) = std::env::var("WATCHWELL_MPVOPTS") {
            for kv in extra.split(';').filter(|s| !s.is_empty()) {
                if let Some((k, v)) = kv.split_once('=') {
                    if let Err(e) = mpv.set_option(k.trim(), v.trim()) {
                        log::warn!("{e}");
                    }
                }
            }
        }
        mpv.set_option("cache-pause-wait", &format!("{}", prefs.resume_buffer_s)).ok();
        mpv.set_option("volume", &format!("{}", prefs.volume)).ok();
        mpv.set_option("mute", if prefs.muted { "yes" } else { "no" }).ok();
        // Software OpenGL (Mesa llvmpipe in VMs/CI, Microsoft basic renderer) intermittently
        // produces blank output with mpv's float intermediate buffers; use 8-bit there.
        if let Some(gl) = &cc.gl {
            let renderer = unsafe { gl.get_parameter_string(glow::RENDERER) };
            log::info!("OpenGL renderer: {renderer}");
            let r = renderer.to_lowercase();
            if ["llvmpipe", "softpipe", "gdi generic", "basic render", "swiftshader"].iter().any(|k| r.contains(k)) {
                log::warn!("software OpenGL detected; using 8-bit intermediate buffers");
                mpv.set_option("fbo-format", "rgba8").ok();
                SOFTWARE_GL.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        mpv.initialize()?;
        let lvl = std::env::var("WATCHWELL_MPVLOG").unwrap_or_else(|_| "warn".into());
        mpv.request_log_messages(&lvl).ok();

        let ctx_box = Box::leak(Box::new(cc.egui_ctx.clone()));
        unsafe { mpv.set_wakeup_callback(wakeup, ctx_box as *mut egui::Context as *mut _) };

        let gpa = cc.get_proc_address.clone().ok_or_else(|| anyhow::anyhow!("OpenGL renderer unavailable"))?;
        let repaint_ctx = cc.egui_ctx.clone();
        let rc = RenderContext::new(&mpv, Box::new(move |n| gpa(n)), Box::new(move || repaint_ctx.request_repaint()))?;

        let (tx, rx) = channel();
        Ok(Player {
            mpv: Arc::new(mpv),
            video: Arc::new(Mutex::new(GlVideo { rc: Some(rc), fbo: None, tex: None, size: (0, 0), frames: 0, pixel_check: false, visible: 0.0 })),
            status: Status::Idle,
            info: None,
            selection: None,
            stats: Stats::default(),
            time_pos: 0.0,
            duration: 0.0,
            url: None,
            egui_ctx: cc.egui_ctx.clone(),
            tx,
            rx,
            req_counter: 0,
            pending: None,
            loaded_at: None,
            requested_at: None,
            first_frame: false,
            paused_for_cache: false,
            stall_started: None,
            last_sample: Instant::now(),
            report: None,
            buf_samples: vec![],
            mem_samples: vec![],
            play_started: None,
            retries: 0,
            last_error_log: vec![],
            fallback_tried: false,
            resolver: Resolver::Auto,
            racing: false,
            fast_failed: false,
            slow_error: None,
            backup: None,
            source: "",
            via_hook: false,
            extract_warnings: vec![],
        })
    }

    pub fn paint_callback(&self, rect: egui::Rect) -> egui::PaintCallback {
        let video = self.video.clone();
        egui::PaintCallback {
            rect,
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                if let Ok(mut v) = video.lock() {
                    v.paint(&info, painter.gl());
                }
            })),
        }
    }

    /// Start playing a URL (resolves streams on a background thread).
    pub fn open(&mut self, url: &str, want: Option<Quality>, start: Option<f64>, prefs: &PlaybackPrefs) {
        self.resolver = Resolver::Auto;
        self.open_inner(url, want, start, prefs, 0);
    }

    fn open_inner(&mut self, url: &str, want: Option<Quality>, start: Option<f64>, prefs: &PlaybackPrefs, retry: u32) {
        let cookies = prefs.cookies_browser.clone();
        let allow_fast = self.resolver == Resolver::Auto;
        self.finish_report("replaced");
        self.mpv.command(&["stop"]).ok();
        self.req_counter += 1;
        let req = self.req_counter;
        self.status = Status::Resolving;
        self.url = Some(url.to_string());
        self.selection = None;
        if retry == 0 {
            self.info = None;
            self.retries = 0;
        }
        self.fallback_tried = false;
        self.via_hook = false;
        self.extract_warnings.clear();
        self.stats = Stats::default();
        self.first_frame = false;
        self.last_error_log.clear();
        let now = Instant::now();
        self.requested_at = Some(now);
        self.pending = Some(Pending { url: url.to_string(), want, start, requested_at: now, retry });
        let id = extract::video_id_from_url(url);
        self.racing = allow_fast && cookies.is_none() && id.is_some();
        self.fast_failed = false;
        self.slow_error = None;
        self.backup = None;
        let with_td = |ex: extract::Extracted| {
            // For live HLS, read the segment duration so "seconds behind live" maps to segments.
            // Don't spend a round trip reading the segment length before starting: YouTube
            // live segments are normally 5 s (2 s or 1 s for low-latency streams).
            let td: Option<f64> = None;
            (ex, td)
        };
        if self.racing {
            let (tx, ctx, vid) = (self.tx.clone(), self.egui_ctx.clone(), id.clone().unwrap());
            std::thread::spawn(move || {
                let result = crate::fastpath::resolve(&vid)
                    .map(|f| extract::Extracted { info: f.info, took: f.took, warnings: vec![], source: "fast" })
                    .map(with_td)
                    .map_err(|e| e.to_string());
                if let Err(e) = &result {
                    log::warn!("fast path failed for {vid}: {e}");
                }
                let _ = tx.send(ExtractDone { req, slow: false, result });
                ctx.request_repaint();
            });
        }
        let (tx, ctx, url) = (self.tx.clone(), self.egui_ctx.clone(), url.to_string());
        let slow = self.racing;
        std::thread::spawn(move || {
            let result = extract::extract(&url, cookies.as_deref(), false).map_err(|e| e.to_string()).map(with_td);
            let _ = tx.send(ExtractDone { req, slow, result });
            ctx.request_repaint();
        });
    }

    fn start_extracted(&mut self, ex: extract::Extracted, td: Option<f64>, prefs: &PlaybackPrefs) {
        self.stats.extract_ms = self.requested_at.map(|t| t.elapsed().as_millis() as u64).unwrap_or(ex.took.as_millis() as u64);
        self.extract_warnings = ex.warnings.clone();
        self.source = ex.source;
        log::info!("playing via {} (resolved in {} ms)", ex.source, self.stats.extract_ms);
        let (want, start) = self.pending.as_ref().map(|p| (p.want, p.start)).unwrap_or((None, None));
        self.start_playback(ex.info, want, start, td, prefs);
    }

    fn resolve_error(&mut self, e: String) {
        let hint = if e.contains("not a bot") {
            "\n\nYouTube wants proof you're signed in. Pick a browser under Settings → Playback → Browser cookies and try again."
        } else {
            ""
        };
        self.status = Status::Error(format!("{e}{hint}"));
    }

    fn start_playback(&mut self, info: VideoInfo, want: Option<Quality>, start: Option<f64>, td: Option<f64>, prefs: &PlaybackPrefs) {
        let sel = match info.select(want, prefs.max_height) {
            Ok(s) => s,
            Err(e) => {
                log::warn!("format selection failed ({e}); trying mpv's yt-dlp path");
                self.info = Some(info);
                if !self.play_via_hook(None, prefs) {
                    self.status = Status::Error(self.error_text(&e.to_string()));
                }
                return;
            }
        };
        self.via_hook = false;
        let live = info.live();
        let m = &self.mpv;
        if let Some(ua) = sel.video.http_headers.get("User-Agent") {
            m.set_prop("user-agent", ua).ok();
        }
        // Send the same request headers yt-dlp used (some clients' URLs require them).
        m.command(&["change-list", "http-header-fields", "clr", ""]).ok();
        for (k, v) in &sel.video.http_headers {
            if k != "User-Agent" {
                m.command(&["change-list", "http-header-fields", "append", &format!("{k}: {v}")]).ok();
            }
        }
        if live {
            let seg = td.unwrap_or(5.0).max(0.5);
            let n = match prefs.live_delay {
                LiveDelay::Edge => 1,
                d => ((d.secs() / seg).ceil() as i64).max(2),
            };
            // http_multiple: fetch the next segment while the current one downloads.
            m.set_prop("demuxer-lavf-o", &format!("live_start_index=-{n},seg_max_retry=5,m3u8_hold_counters=30,http_multiple=1,http_persistent=1")).ok();
            // HLS segments are self-describing; don't spend seconds probing them.
            m.set_prop("demuxer-lavf-analyzeduration", "0.5").ok();
            m.set_prop("demuxer-lavf-probesize", "500000").ok();
            self.stats.live_segment_s = td;
        } else {
            m.set_prop("demuxer-lavf-o", "").ok();
            m.set_prop("demuxer-lavf-analyzeduration", "0").ok();
            m.set_prop("demuxer-lavf-probesize", "5000000").ok();
        }
        m.command(&["change-list", "audio-files", "clr", ""]).ok();
        if let Some(a) = &sel.audio {
            m.command(&["change-list", "audio-files", "append", &a.url]).ok();
        }
        m.set_prop("start", &start.map(|s| format!("{s}")).unwrap_or_else(|| "none".into())).ok();
        m.set_prop("force-media-title", &info.title).ok();
        m.set_flag("pause", false).ok();
        m.set_double("speed", if live { 1.0 } else { prefs.speed }).ok();
        if let Err(e) = m.command(&["loadfile", &sel.video.url, "replace"]) {
            self.status = Status::Error(e.to_string());
            return;
        }
        self.loaded_at = Some(Instant::now());
        self.status = Status::Buffering;
        self.paused_for_cache = false;
        self.stall_started = None;
        self.buf_samples.clear();
        self.mem_samples.clear();
        self.report = Some(SessionReport {
            started_at_unix: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
            url: self.url.clone().unwrap_or_default(),
            title: info.title.clone(),
            live,
            quality: sel.quality.to_string(),
            live_delay_target_s: live.then(|| prefs.live_delay.secs()),
            extract_ms: self.stats.extract_ms,
            ..Default::default()
        });
        self.selection = Some(sel);
        self.info = Some(info);
    }

    /// Error text with the most useful technical detail (mpv/yt-dlp) appended.
    fn error_text(&self, head: &str) -> String {
        let mut lines = vec![head.to_string()];
        for l in self.last_error_log.iter().rev().take(2).rev() {
            lines.push(format!("mpv: {l}"));
        }
        for w in self.extract_warnings.iter().rev().take(2).rev() {
            lines.push(format!("yt-dlp: {w}"));
        }
        lines.join("\n")
    }

    /// Retry the current URL through mpv's built-in yt-dlp integration, which handles
    /// fragmented/DASH formats, cookies and headers itself. Returns false if not applicable.
    fn play_via_hook(&mut self, sel: Option<Selection>, prefs: &PlaybackPrefs) -> bool {
        let Some(url) = self.url.clone() else { return false };
        if self.fallback_tried || !(url.contains("youtube.com") || url.contains("youtu.be")) {
            return false;
        }
        self.fallback_tried = true;
        self.via_hook = true;
        let h = prefs.max_height;
        let fmt = match &sel {
            Some(s) => match &s.audio {
                Some(a) => format!("{}+{}/bestvideo[height<=?{h}]+bestaudio/best[height<=?{h}]/best", s.video.format_id, a.format_id),
                None => format!("{}/best[height<=?{h}]/best", s.video.format_id),
            },
            None => format!("bestvideo[height<=?{h}]+bestaudio/best[height<=?{h}]/best"),
        };
        let mut raw = vec![];
        if let Some(d) = extract::deno_path() {
            raw.push(format!("js-runtimes=deno:{}", d.display()));
        }
        if let Some(b) = &prefs.cookies_browser {
            raw.push(format!("cookies-from-browser={b}"));
        }
        let m = &self.mpv;
        m.set_prop("ytdl-format", &fmt).ok();
        m.set_prop("ytdl-raw-options", &raw.join(",")).ok();
        m.command(&["change-list", "audio-files", "clr", ""]).ok();
        m.command(&["change-list", "http-header-fields", "clr", ""]).ok();
        if self.is_live() {
            let n = match prefs.live_delay {
                LiveDelay::Edge => 1,
                d => ((d.secs() / self.stats.live_segment_s.unwrap_or(5.0)).ceil() as i64).max(2),
            };
            m.set_prop("demuxer-lavf-o", &format!("live_start_index=-{n},seg_max_retry=5")).ok();
        }
        self.last_error_log.clear();
        if m.command(&["loadfile", &format!("ytdl://{url}"), "replace"]).is_err() {
            return false;
        }
        self.loaded_at = Some(Instant::now());
        self.status = Status::Buffering;
        true
    }

    pub fn is_live(&self) -> bool {
        self.info.as_ref().map(|i| i.live()).unwrap_or(false)
    }

    pub fn set_quality(&mut self, q: Option<Quality>, prefs: &PlaybackPrefs) {
        let Some(info) = self.info.clone() else { return };
        let start = (!info.live()).then_some(self.time_pos);
        self.finish_report("quality change");
        self.stats.first_frame_ms = None;
        self.first_frame = false;
        self.requested_at = Some(Instant::now());
        self.start_playback(info, q, start, self.stats.live_segment_s, prefs);
    }

    /// Re-open a live stream at the configured delay (re-resolves URLs).
    pub fn reload_live(&mut self, prefs: &PlaybackPrefs) {
        if let Some(url) = self.url.clone() {
            let q = self.selection.as_ref().map(|s| s.quality);
            self.open(&url, q, None, prefs);
        }
    }

    pub fn toggle_pause(&mut self) {
        let p = self.mpv.get_bool("pause").unwrap_or(false);
        self.mpv.set_flag("pause", !p).ok();
    }
    pub fn paused(&self) -> bool {
        self.mpv.get_bool("pause").unwrap_or(false)
    }
    pub fn seek_abs(&self, t: f64) {
        self.mpv.command_async(&["seek", &format!("{t}"), "absolute+exact"]).ok();
    }
    pub fn seek_rel(&self, t: f64) {
        self.mpv.command_async(&["seek", &format!("{t}"), "relative"]).ok();
    }
    pub fn set_volume(&self, v: f64) {
        self.mpv.set_double("volume", v).ok();
    }
    pub fn set_muted(&self, m: bool) {
        self.mpv.set_flag("mute", m).ok();
    }
    pub fn set_hwdec(&self, h: &str) {
        self.mpv.set_prop("hwdec", h).ok();
    }
    pub fn set_speed(&self, speed: f64) {
        self.mpv.set_double("speed", speed).ok();
    }

    pub fn set_readahead(&self, secs: u32) {
        self.mpv.set_prop("demuxer-readahead-secs", &secs.to_string()).ok();
    }

    /// Standard (mpv defaults) vs Enhanced (high-quality scalers + debanding).
    pub fn set_enhanced(&self, on: bool) {
        // Multi-pass scaling through 8-bit buffers garbles on software GL; keep it simple there.
        let on = on && !SOFTWARE_GL.load(std::sync::atomic::Ordering::Relaxed);
        let opts: &[(&str, &str)] = if on {
            &[
                // Sharp but cheap (separable) scalers; polar EWA is too heavy for iGPUs.
                ("scale", "spline36"),
                ("cscale", "spline36"),
                ("dscale", "mitchell"),
                ("deband", "yes"),
                ("correct-downscaling", "yes"),
                // Linear-light scaling needs float FBOs; skip it so it's safe on every GPU.
                ("linear-downscaling", "no"),
                ("sigmoid-upscaling", "no"),
            ]
        } else {
            &[
                ("scale", "lanczos"),
                ("cscale", "lanczos"),
                ("dscale", "hermite"),
                ("deband", "no"),
                ("correct-downscaling", "yes"),
                ("linear-downscaling", "no"),
                ("sigmoid-upscaling", "no"),
            ]
        };
        for (k, v) in opts {
            if let Err(e) = self.mpv.set_prop(k, v) {
                log::debug!("{e}");
            }
        }
    }

    pub fn set_resume_buffer(&self, s: f64) {
        self.mpv.set_prop("cache-pause-wait", &format!("{s}")).ok();
    }
    pub fn stop(&mut self) {
        self.finish_report("stopped");
        self.mpv.command(&["stop"]).ok();
        self.status = Status::Idle;
        self.info = None;
        self.selection = None;
        self.url = None;
        self.req_counter += 1;
    }
    pub fn has_media(&self) -> bool {
        !matches!(self.status, Status::Idle | Status::Resolving | Status::Error(_))
    }
    fn played_secs_inner(&self) -> f64 {
        self.play_started.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0)
    }
    /// What the player is waiting on right now, with seconds since the click.
    pub fn load_stage(&self) -> Option<(String, f64)> {
        let t = self.requested_at?.elapsed().as_secs_f64();
        match self.status {
            Status::Resolving => Some((if self.fast_failed { "Finding the stream (backup method)".into() } else { "Finding the stream".into() }, t)),
            Status::Buffering if !self.first_frame => Some((format!("Loading video{}", match self.source {
                "fast" => "",
                "yt-dlp" => " (backup method)",
                _ => "",
            }), t)),
            _ => None,
        }
    }

    /// Seconds from click to first frame for the current video.
    pub fn startup_secs(&self) -> Option<f64> {
        self.stats.first_frame_ms.map(|m| m as f64 / 1000.0)
    }

    pub fn played_secs_opt(&self) -> Option<f64> {
        self.play_started.map(|t| t.elapsed().as_secs_f64())
    }

    pub fn played_secs(&self) -> f64 {
        self.play_started.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0)
    }
    pub fn set_pixel_check(&self, on: bool) {
        if let Ok(mut v) = self.video.lock() {
            v.pixel_check = on;
        }
    }
    /// Fraction of non-black pixels in the last checked frame (self-test only).
    pub fn visible_fraction(&self) -> f64 {
        self.video.lock().map(|v| v.visible).unwrap_or(0.0)
    }
    pub fn frames_painted(&self) -> u64 {
        self.video.lock().map(|v| v.frames).unwrap_or(0)
    }
    pub fn has_frame(&self) -> bool {
        self.first_frame
    }

    /// Process mpv events and refresh stats. Call once per UI frame.
    pub fn update(&mut self, prefs: &PlaybackPrefs) {
        while let Ok(done) = self.rx.try_recv() {
            if done.req != self.req_counter {
                continue;
            }
            let waiting = self.status == Status::Resolving && self.selection.is_none();
            match (done.slow, done.result) {
                (false, Ok((ex, td))) => {
                    if waiting {
                        self.start_extracted(ex, td, prefs);
                    }
                }
                (false, Err(e)) => {
                    if self.racing {
                        self.fast_failed = true;
                        if let Some((ex, td)) = self.backup.take() {
                            if waiting {
                                self.start_extracted(ex, td, prefs);
                            }
                        } else if let Some(se) = self.slow_error.clone() {
                            self.resolve_error(se);
                        }
                    } else {
                        self.resolve_error(e);
                    }
                }
                (true, Ok((ex, td))) => {
                    // If yt-dlp beat the fast path, the fast path is stuck: just play.
                    if waiting {
                        self.start_extracted(ex, td, prefs);
                    } else {
                        self.backup = Some((ex, td));
                    }
                }
                (true, Err(e)) => {
                    self.slow_error = Some(e.clone());
                    if waiting && self.fast_failed {
                        self.resolve_error(e);
                    }
                }
            }
        }

        while let Some(ev) = self.mpv.poll_event() {
            match ev {
                Event::PlaybackRestart => {
                    if !self.first_frame && self.loaded_at.is_some() {
                        self.first_frame = true;
                        self.play_started = Some(Instant::now());
                        let ms = self.requested_at.map(|t| t.elapsed().as_millis() as u64);
                        self.stats.first_frame_ms = ms;
                        log::info!("first frame: {:?} ms after request (resolve {} ms)", ms, self.stats.extract_ms);
                        if let Some(r) = &mut self.report {
                            r.total_startup_ms = ms;
                            r.first_frame_ms = self.loaded_at.map(|t| t.elapsed().as_millis() as u64);
                        }
                    }
                }
                Event::EndFile { reason, error } => {
                    if reason == mpv::END_FILE_ERROR || (reason == mpv::END_FILE_EOF && self.is_live()) {
                        let watched = self.play_started.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
                        if self.is_live() && watched > 10.0 && self.retries < 3 {
                            // Live stream hiccup or expired URL: re-resolve and resume at the configured delay.
                            self.retries += 1;
                            let r = self.retries;
                            self.finish_report("reconnect");
                            if let Some(url) = self.url.clone() {
                                let q = self.selection.as_ref().map(|s| s.quality);
                                self.open_inner(&url, q, None, prefs, r);
                            }
                        } else if reason == mpv::END_FILE_ERROR && !self.first_frame && self.source == "fast" && self.slow_error.is_none() {
                            // Fast-path URLs were rejected: switch to the yt-dlp result (already
                            // resolved in parallel, or arriving shortly).
                            log::warn!("fast-path stream failed ({:?}); switching to yt-dlp result", error);
                            self.fast_failed = true;
                            self.source = "";
                            self.selection = None;
                            self.status = Status::Resolving;
                            if let Some((ex, td)) = self.backup.take() {
                                self.start_extracted(ex, td, prefs);
                            }
                        } else if reason == mpv::END_FILE_ERROR && !self.first_frame && !self.fallback_tried && self.play_via_hook(self.selection.clone(), prefs) {
                            log::warn!("direct stream failed ({:?}); retrying through mpv's yt-dlp path", error);
                        } else if reason == mpv::END_FILE_ERROR {
                            let msg = format!("Playback failed: {}", error.unwrap_or_default());
                            self.status = Status::Error(self.error_text(&msg));
                            self.finish_report("error");
                        } else {
                            self.status = Status::Ended;
                            self.finish_report("stream ended");
                        }
                    }
                }
                Event::Log { prefix, level, text } => {
                    log::warn!("mpv [{prefix}] {level}: {text}");
                    if level == "error" || level == "fatal" {
                        self.last_error_log.push(text);
                        if self.last_error_log.len() > 20 {
                            self.last_error_log.remove(0);
                        }
                    }
                }
                _ => {}
            }
        }

        if matches!(self.status, Status::Buffering | Status::Playing | Status::Paused) {
            let m = &self.mpv;
            self.time_pos = m.get_f64("time-pos").unwrap_or(0.0);
            self.duration = m.get_f64("duration").unwrap_or(0.0);
            let pfc = m.get_bool("paused-for-cache").unwrap_or(false);
            let paused = m.get_bool("pause").unwrap_or(false);
            let eof = m.get_bool("eof-reached").unwrap_or(false);

            if self.first_frame {
                if pfc && !self.paused_for_cache {
                    self.stats.stalls += 1;
                    self.stall_started = Some(Instant::now());
                } else if !pfc && self.paused_for_cache {
                    if let Some(s) = self.stall_started.take() {
                        self.stats.stalled_s += s.elapsed().as_secs_f64();
                    }
                }
            }
            self.paused_for_cache = pfc;
            self.status = if eof && !self.is_live() {
                Status::Ended
            } else if !self.first_frame || pfc {
                Status::Buffering
            } else if paused {
                Status::Paused
            } else {
                Status::Playing
            };

            if self.last_sample.elapsed() >= Duration::from_millis(500) {
                self.last_sample = Instant::now();
                let s = &mut self.stats;
                s.hwdec = m.get_str("hwdec-current").unwrap_or_default();
                s.video_codec = m.get_str("video-format").unwrap_or_default();
                s.audio_codec = m.get_str("audio-codec-name").unwrap_or_default();
                s.width = m.get_i64("video-params/w").unwrap_or(0);
                s.height = m.get_i64("video-params/h").unwrap_or(0);
                s.fps = m.get_f64("estimated-vf-fps").or_else(|| m.get_f64("container-fps")).unwrap_or(0.0);
                s.buffer_s = m.get_f64("demuxer-cache-duration").unwrap_or(0.0);
                s.cache_speed_bps = m.get_f64("cache-speed").unwrap_or(0.0);
                s.dropped = m.get_i64("frame-drop-count").unwrap_or(0);
                s.decoder_dropped = m.get_i64("decoder-frame-drop-count").unwrap_or(0);
                let (ws, pb) = metrics::process_memory();
                s.working_set = ws;
                s.private_bytes = pb;
                if let Ok(path) = std::env::var("WATCHWELL_SHOT") {
                    if self.play_started.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0) > 4.0 && !std::path::Path::new(&path).exists() {
                        m.command(&["screenshot-to-file", &path, "video"]).ok();
                    }
                }
                if std::env::var_os("WATCHWELL_DEBUG").is_some() {
                    log::info!(
                        "frames={} vis={:.2} status={:?} t={:.1} buf={:.1}s hw={} {}x{} fps={:.1} drop={}/{} stalls={} mem={}MB",
                        self.video.lock().map(|v| v.frames).unwrap_or(0), self.video.lock().map(|v| v.visible).unwrap_or(0.0), self.status, self.time_pos, s.buffer_s, s.hwdec, s.width, s.height, s.fps, s.dropped,
                        s.decoder_dropped, s.stalls, ws / 1048576
                    );
                }
                if self.first_frame && !paused {
                    self.buf_samples.push(s.buffer_s);
                    self.mem_samples.push(ws as f64 / 1048576.0);
                }
            }
        }
    }

    fn finish_report(&mut self, reason: &str) {
        let Some(mut r) = self.report.take() else { return };
        if let Some(s) = self.stall_started.take() {
            self.stats.stalled_s += s.elapsed().as_secs_f64();
        }
        let s = &self.stats;
        r.hwdec = s.hwdec.clone();
        r.video_codec = s.video_codec.clone();
        r.watched_s = self.play_started.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
        r.stalls = s.stalls;
        r.stalled_s = s.stalled_s;
        r.dropped_frames = s.dropped;
        r.decoder_dropped_frames = s.decoder_dropped;
        if !self.buf_samples.is_empty() {
            r.min_buffer_s = self.buf_samples.iter().cloned().reduce(f64::min);
            r.avg_buffer_s = Some(self.buf_samples.iter().sum::<f64>() / self.buf_samples.len() as f64);
        }
        if !self.mem_samples.is_empty() {
            r.peak_working_set_mb = self.mem_samples.iter().cloned().fold(0.0, f64::max);
            r.avg_working_set_mb = self.mem_samples.iter().sum::<f64>() / self.mem_samples.len() as f64;
        }
        r.end_reason = reason.into();
        self.play_started = None;
        metrics::append_report(&r);
    }

    pub fn shutdown(&mut self, gl: Option<&glow::Context>) {
        self.finish_report("app closed");
        if let (Some(gl), Ok(mut v)) = (gl, self.video.lock()) {
            v.destroy(gl);
        }
    }
}

/// Fetch an HLS media playlist and return its #EXT-X-TARGETDURATION.
fn target_duration(url: &str) -> Option<f64> {
    let mut resp = ureq::get(url).call().ok()?;
    let body = resp.body_mut().read_to_string().ok()?;
    body.lines()
        .find_map(|l| l.strip_prefix("#EXT-X-TARGETDURATION:"))
        .and_then(|v| v.trim().parse::<f64>().ok())
}
