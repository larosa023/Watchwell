//! Stream extraction via yt-dlp (`-J`), plus format selection.

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Format {
    pub format_id: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub protocol: String,
    #[serde(default)]
    pub vcodec: Option<String>,
    #[serde(default)]
    pub acodec: Option<String>,
    pub height: Option<u32>,
    pub width: Option<u32>,
    pub fps: Option<f64>,
    pub tbr: Option<f64>,
    pub abr: Option<f64>,
    #[serde(default)]
    pub http_headers: BTreeMap<String, String>,
    #[serde(default)]
    pub format_note: Option<String>,
    #[serde(default)]
    pub dynamic_range: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
}

impl Format {
    pub fn has_video(&self) -> bool {
        matches!(&self.vcodec, Some(v) if v != "none") || (self.vcodec.is_none() && self.height.is_some())
    }
    pub fn has_audio(&self) -> bool {
        matches!(&self.acodec, Some(a) if a != "none")
    }
    fn usable(&self) -> bool {
        !self.url.is_empty() && !self.protocol.contains("mhtml") && self.format_note.as_deref() != Some("storyboard")
    }
    fn codec_rank(&self) -> i32 {
        let v = self.vcodec.as_deref().unwrap_or("");
        // Every codec here is hardware-decodable on recent GPUs; prefer efficiency.
        if v.starts_with("vp09") || v.starts_with("vp9") {
            3
        } else if v.starts_with("av01") {
            2
        } else if v.starts_with("avc1") || v.starts_with("h264") {
            1
        } else {
            0
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct VideoInfo {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub uploader: Option<String>,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub is_live: Option<bool>,
    #[serde(default)]
    pub live_status: Option<String>,
    pub duration: Option<f64>,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub webpage_url: Option<String>,
    #[serde(default)]
    pub formats: Vec<Format>,
    #[serde(default)]
    pub view_count: Option<u64>,
    #[serde(default)]
    pub concurrent_view_count: Option<u64>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub like_count: Option<u64>,
    #[serde(default)]
    pub channel_follower_count: Option<u64>,
    #[serde(default)]
    pub upload_date: Option<String>,
}

impl VideoInfo {
    pub fn live(&self) -> bool {
        self.is_live.unwrap_or(false) || self.live_status.as_deref() == Some("is_live")
    }
    pub fn author(&self) -> String {
        self.channel.clone().or(self.uploader.clone()).unwrap_or_default()
    }

    /// Quality ladder offered to the user, best first.
    pub fn qualities(&self) -> Vec<Quality> {
        let mut q: Vec<Quality> = self
            .candidates()
            .iter()
            .filter_map(|f| {
                let h = f.height.filter(|h| *h > 0)?;
                Some(Quality { height: h, fps: f.fps.unwrap_or(30.0).round() as u32 })
            })
            .collect();
        q.sort_by(|a, b| b.cmp(a));
        q.dedup();
        q
    }

    fn candidates(&self) -> Vec<&Format> {
        let fs = self.formats.iter().filter(|f| f.usable() && f.has_video());
        if self.live() {
            // Live: prefer HLS variants with muxed audio+video. Newer YouTube manifests
            // often split them (video-only HLS + separate audio HLS) — accept those next,
            // then anything with video as a last resort.
            let hls: Vec<&Format> = fs.clone().filter(|f| f.protocol.starts_with("m3u8")).collect();
            let muxed: Vec<&Format> = hls.iter().copied().filter(|f| f.has_audio()).collect();
            if !muxed.is_empty() {
                muxed
            } else if !hls.is_empty() {
                hls
            } else {
                fs.collect()
            }
        } else {
            let v: Vec<&Format> = fs.clone().filter(|f| !f.has_audio() && f.protocol.starts_with("http")).collect();
            if v.is_empty() {
                fs.collect()
            } else {
                v
            }
        }
    }

    /// Pick the stream(s) for a requested quality (None = best up to `max_h`).
    pub fn select(&self, want: Option<Quality>, max_h: u32) -> Result<Selection> {
        let cands = self.candidates();
        if cands.is_empty() {
            bail!("No playable formats were returned for this video.");
        }
        let score = |f: &&Format| {
            let h = f.height.unwrap_or(0);
            let fps = f.fps.unwrap_or(30.0).round() as u32;
            let exact = want.map(|w| w.height == h && w.fps == fps).unwrap_or(false);
            let fits = match want {
                Some(w) => h <= w.height,
                None => h <= max_h,
            };
            let hdr = f.dynamic_range.as_deref().map(|d| d != "SDR").unwrap_or(false);
            (exact, fits, if fits { h } else { u32::MAX - h }, fps, !hdr, f.codec_rank(), f.tbr.unwrap_or(0.0) as i64)
        };
        let video = *cands.iter().max_by_key(|f| score(f)).unwrap();
        let audio = if video.has_audio() {
            None
        } else {
            let want_hls = video.protocol.starts_with("m3u8");
            let audio_only: Vec<&Format> = self.formats.iter().filter(|f| f.usable() && f.has_audio() && !f.has_video()).collect();
            let same_proto: Vec<&Format> =
                audio_only.iter().copied().filter(|f| f.protocol.starts_with("m3u8") == want_hls).collect();
            let pool = if same_proto.is_empty() { audio_only } else { same_proto };
            pool.into_iter()
                // Prefer original-language track, then opus, then bitrate.
                .max_by_key(|f| {
                    let orig = f.format_note.as_deref().map(|n| n.contains("original")).unwrap_or(false);
                    let drc = f.format_id.contains("drc");
                    let opus = f.acodec.as_deref().map(|a| a.starts_with("opus")).unwrap_or(false);
                    (orig, !drc, opus, f.abr.or(f.tbr).unwrap_or(0.0) as i64)
                })
                .cloned()
        };
        if self.live() && audio.is_none() && !video.has_audio() && video.acodec.is_some() {
            log::warn!("live stream {} has no separate audio track; playing video-only format", video.format_id);
        }
        Ok(Selection {
            quality: Quality { height: video.height.unwrap_or(0), fps: video.fps.unwrap_or(30.0).round() as u32 },
            video: video.clone(),
            audio,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub struct Quality {
    pub height: u32,
    pub fps: u32,
}

impl std::fmt::Display for Quality {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.fps > 30 {
            write!(f, "{}p{}", self.height, self.fps)
        } else {
            write!(f, "{}p", self.height)
        }
    }
}

#[derive(Debug, Clone)]
pub struct Selection {
    pub quality: Quality,
    pub video: Format,
    pub audio: Option<Format>,
}

/// Directory containing bundled helper tools (yt-dlp, deno).
pub fn tools_dir() -> Option<PathBuf> {
    if let Some(d) = crate::runtime::dir() {
        return Some(d);
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    let t = dir.join("runtime");
    Some(if t.exists() { t } else { dir })
}

pub fn tool(name: &str) -> Option<PathBuf> {
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    if let Some(d) = tools_dir() {
        for p in [d.join(&file), d.join(name.replace('-', "")).join(&file), d.join(name.replace('-', "")).join("yt-dlp_win").join(&file)] {
            if p.exists() {
                return Some(p);
            }
        }
    }
    // Fall back to PATH.
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(&file)).find(|p| p.exists())
}

pub fn ytdlp_path() -> Option<PathBuf> {
    tool("yt-dlp")
}

pub fn deno_path() -> Option<PathBuf> {
    tool("deno")
}

pub fn hidden_command(prog: &std::path::Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(prog);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Normalise what the user pasted: full URLs, youtu.be links, bare IDs, @handles.
pub fn normalize_input(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if s.starts_with("http://") || s.starts_with("https://") || s.starts_with("av://") || std::path::Path::new(s).exists() {
        return Some(s.to_string());
    }
    if s.contains("youtube.com") || s.contains("youtu.be") {
        return Some(format!("https://{s}"));
    }
    if s.len() == 11 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Some(format!("https://www.youtube.com/watch?v={s}"));
    }
    if let Some(h) = s.strip_prefix('@') {
        return Some(format!("https://www.youtube.com/@{h}/live"));
    }
    None
}

/// Pull an 11-character video id out of a YouTube URL (watch?v=, youtu.be/, /live/, /shorts/).
pub fn video_id_from_url(u: &str) -> Option<String> {
    let ok = |s: &str| s.len() == 11 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if let Some(i) = u.find("v=") {
        let id: String = u[i + 2..].chars().take_while(|c| *c != '&' && *c != '#').collect();
        if ok(&id) {
            return Some(id);
        }
    }
    for pre in ["youtu.be/", "/live/", "/shorts/", "/embed/"] {
        if let Some(i) = u.find(pre) {
            let id: String = u[i + pre.len()..].chars().take_while(|c| *c != '?' && *c != '&' && *c != '/').collect();
            if ok(&id) {
                return Some(id);
            }
        }
    }
    None
}

pub struct Extracted {
    pub info: VideoInfo,
    pub took: Duration,
    pub warnings: Vec<String>,
    /// "direct", "fast" (YouTube player API) or "yt-dlp".
    pub source: &'static str,
}

/// Non-YouTube inputs (local files, direct stream URLs, mpv `av://` sources) skip yt-dlp.
fn direct_info(url: &str) -> Option<VideoInfo> {
    let is_yt = url.contains("youtube.com") || url.contains("youtu.be");
    let direct = url.starts_with("av://")
        || std::path::Path::new(url).exists()
        || (!is_yt && [".m3u8", ".mp4", ".mkv", ".webm", ".ts"].iter().any(|e| url.split('?').next().unwrap_or("").ends_with(e)));
    if !direct {
        return None;
    }
    let live = url.contains(".m3u8") || url.contains("live");
    Some(VideoInfo {
        id: url.into(),
        title: url.rsplit('/').next().unwrap_or(url).into(),
        is_live: Some(live),
        formats: vec![Format {
            format_id: "direct".into(),
            url: url.into(),
            protocol: if url.contains(".m3u8") { "m3u8_native".into() } else { "https".into() },
            vcodec: Some("unknown".into()),
            acodec: Some("unknown".into()),
            height: Some(0),
            ..Default::default()
        }],
        ..Default::default()
    })
}

pub fn extract(url: &str, cookies_browser: Option<&str>, allow_fast: bool) -> Result<Extracted> {
    if let Some(info) = direct_info(url) {
        return Ok(Extracted { info, took: Duration::ZERO, warnings: vec![], source: "direct" });
    }
    // Fast path: one request to YouTube's player API (~0.3 s) instead of yt-dlp (several seconds).
    if allow_fast && cookies_browser.is_none() {
        if let Some(id) = video_id_from_url(url) {
            match crate::fastpath::resolve(&id) {
                Ok(f) => {
                    log::info!("fast path: {} formats for {id} in {:?}", f.info.formats.len(), f.took);
                    return Ok(Extracted { info: f.info, took: f.took, warnings: vec![], source: "fast" });
                }
                Err(e) => log::warn!("fast path unavailable for {id}: {e:#}; using yt-dlp"),
            }
        }
    }
    let ytdlp = ytdlp_path().ok_or_else(|| anyhow!("yt-dlp was not found next to Watchwell or on PATH."))?;
    let t0 = Instant::now();
    let mut cmd = hidden_command(&ytdlp);
    cmd.args(["-J", "--no-playlist", "--no-progress", "--no-check-formats"]);
    if let Some(deno) = tool("deno") {
        cmd.arg("--js-runtimes").arg(format!("deno:{}", deno.display()));
    }
    if let Some(b) = cookies_browser {
        cmd.args(["--cookies-from-browser", b]);
    }
    cmd.arg("--").arg(url);
    let out = cmd.output().context("failed to run yt-dlp")?;
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let warnings: Vec<String> = stderr.lines().filter(|l| l.contains("WARNING")).map(|l| l.replace("WARNING: ", "")).collect();
    for w in &warnings {
        log::warn!("yt-dlp: {w}");
    }
    if !out.status.success() {
        log::error!("yt-dlp failed for {url}:\n{stderr}");
        let err = &stderr;
        let line = err
            .lines()
            .rev()
            .find(|l| l.contains("ERROR"))
            .unwrap_or_else(|| err.lines().last().unwrap_or("unknown error"));
        bail!("{}", line.trim_start_matches("ERROR: ").trim());
    }
    let info: VideoInfo = serde_json::from_slice(&out.stdout).context("could not parse yt-dlp output")?;
    log::info!(
        "yt-dlp: {} formats for {} (live={}) in {:?}: {}",
        info.formats.len(),
        info.id,
        info.live(),
        t0.elapsed(),
        info.formats
            .iter()
            .map(|f| format!("{}[{} {}x{} v={} a={}]", f.format_id, f.protocol, f.width.unwrap_or(0), f.height.unwrap_or(0),
                f.vcodec.as_deref().unwrap_or("?"), f.acodec.as_deref().unwrap_or("?")))
            .collect::<Vec<_>>()
            .join(" ")
    );
    Ok(Extracted { info, took: t0.elapsed(), warnings, source: "yt-dlp" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        assert_eq!(video_id_from_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(video_id_from_url("https://youtu.be/dQw4w9WgXcQ?si=x").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(video_id_from_url("https://www.youtube.com/live/dQw4w9WgXcQ").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(video_id_from_url("https://www.youtube.com/@x/live"), None);
    }

    #[test]
    fn normalize() {
        assert_eq!(normalize_input("dQw4w9WgXcQ").unwrap(), "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!(normalize_input("youtu.be/abc").unwrap(), "https://youtu.be/abc");
        assert!(normalize_input("hello world").is_none());
    }

    fn f(id: &str, proto: &str, v: &str, a: &str, h: Option<u32>, fps: f64) -> Format {
        Format {
            format_id: id.into(),
            url: format!("https://x/{id}"),
            protocol: proto.into(),
            vcodec: Some(v.into()),
            acodec: Some(a.into()),
            height: h,
            fps: Some(fps),
            tbr: Some(h.unwrap_or(0) as f64),
            ..Default::default()
        }
    }

    #[test]
    fn live_selection_prefers_hls_muxed() {
        let info = VideoInfo {
            is_live: Some(true),
            formats: vec![
                f("93", "m3u8_native", "avc1", "mp4a", Some(360), 30.0),
                f("95", "m3u8_native", "avc1", "mp4a", Some(720), 30.0),
                f("300", "m3u8_native", "avc1", "mp4a", Some(720), 60.0),
                f("301", "m3u8_native", "avc1", "mp4a", Some(1080), 60.0),
            ],
            ..Default::default()
        };
        let q = info.qualities();
        assert_eq!(q[0], Quality { height: 1080, fps: 60 });
        let s = info.select(Some(Quality { height: 720, fps: 60 }), 1080).unwrap();
        assert_eq!(s.video.format_id, "300");
        assert!(s.audio.is_none());
        let s = info.select(None, 720).unwrap();
        assert_eq!(s.video.format_id, "300");
    }

    #[test]
    fn live_split_hls_pairs_hls_audio() {
        let info = VideoInfo {
            is_live: Some(true),
            formats: vec![
                f("232", "m3u8_native", "avc1", "none", Some(720), 30.0),
                f("270", "m3u8_native", "avc1", "none", Some(1080), 30.0),
                f("234", "m3u8_native", "none", "mp4a", None, 0.0),
                f("140", "https", "none", "mp4a", None, 0.0),
            ],
            ..Default::default()
        };
        let s = info.select(None, 720).unwrap();
        assert_eq!(s.video.format_id, "232");
        assert_eq!(s.audio.unwrap().format_id, "234");
    }

    #[test]
    fn vod_selection_pairs_audio() {
        let info = VideoInfo {
            formats: vec![
                f("18", "https", "avc1", "mp4a", Some(360), 30.0),
                f("136", "https", "avc1", "none", Some(720), 30.0),
                f("247", "https", "vp09", "none", Some(720), 30.0),
                f("137", "https", "avc1", "none", Some(1080), 30.0),
                f("251", "https", "none", "opus", None, 0.0),
                f("140", "https", "none", "mp4a", None, 0.0),
            ],
            ..Default::default()
        };
        let s = info.select(None, 720).unwrap();
        assert_eq!(s.video.format_id, "247");
        assert_eq!(s.audio.unwrap().format_id, "251");
    }
}
