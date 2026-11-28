//! Fast stream resolution straight from YouTube's player API (no yt-dlp process,
//! no JavaScript challenge). Uses the Android VR client, whose stream URLs don't
//! need signature/n-parameter deciphering. Falls back to yt-dlp when this fails.

use crate::extract::{Format, VideoInfo};
use crate::net;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub const USER_AGENT: &str =
    "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip";
const IOS_UA: &str = "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)";
const WEB_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// A YouTube app identity to ask the player API as. Android VR gives direct (unciphered)
/// URLs for regular videos; the iPhone app is the one that reliably gets livestream HLS.
#[derive(Clone, Copy)]
struct Client {
    name: &'static str,
    id: &'static str,
    version: &'static str,
    ua: &'static str,
}

const ANDROID_VR: Client = Client { name: "ANDROID_VR", id: "28", version: "1.65.10", ua: USER_AGENT };
const IOS: Client = Client { name: "IOS", id: "5", version: "20.10.4", ua: IOS_UA };
const WEB: Client = Client { name: "WEB", id: "1", version: "2.20251120.01.00", ua: WEB_UA };

impl Client {
    fn context(&self) -> Value {
        match self.name {
            "ANDROID_VR" => json!({ "clientName": self.name, "clientVersion": self.version, "deviceMake": "Oculus", "deviceModel": "Quest 3",
                "androidSdkVersion": 32, "userAgent": self.ua, "osName": "Android", "osVersion": "12L", "hl": "en", "gl": "US" }),
            "IOS" => json!({ "clientName": self.name, "clientVersion": self.version, "deviceMake": "Apple", "deviceModel": "iPhone16,2",
                "userAgent": self.ua, "osName": "iPhone", "osVersion": "18.3.2.22D82", "hl": "en", "gl": "US" }),
            _ => json!({ "clientName": self.name, "clientVersion": self.version, "hl": "en", "gl": "US" }),
        }
    }
}

fn headers_for(ua: &str) -> BTreeMap<String, String> {
    BTreeMap::from([("User-Agent".to_string(), ua.to_string())])
}

fn codecs_of(mime: &str) -> Vec<String> {
    mime.split("codecs=\"").nth(1).and_then(|c| c.split('"').next()).map(|c| c.split(',').map(|x| x.trim().to_string()).collect()).unwrap_or_default()
}

fn format_from(f: &Value, ua: &str) -> Option<Format> {
    let url = f.get("url")?.as_str()?.to_string(); // ciphered formats have no url: skip
    let mime = f.get("mimeType").and_then(|m| m.as_str()).unwrap_or_default();
    let codecs = codecs_of(mime);
    let is_video = mime.starts_with("video/");
    let is_audio = mime.starts_with("audio/");
    let (vcodec, acodec) = if is_video && codecs.len() >= 2 {
        (codecs[0].clone(), codecs[1].clone())
    } else if is_video {
        (codecs.first().cloned().unwrap_or_default(), "none".into())
    } else if is_audio {
        ("none".into(), codecs.first().cloned().unwrap_or_default())
    } else {
        return None;
    };
    let track = f.get("audioTrack");
    let note = match track {
        Some(t) if t.get("audioIsDefault").and_then(|d| d.as_bool()).unwrap_or(false) => Some("original (default)".to_string()),
        Some(t) => t.get("displayName").and_then(|d| d.as_str()).map(String::from),
        None => f.get("qualityLabel").and_then(|q| q.as_str()).map(String::from),
    };
    let br = f.get("bitrate").and_then(|b| b.as_f64()).map(|b| b / 1000.0);
    Some(Format {
        format_id: f.get("itag").map(|i| i.to_string()).unwrap_or_default(),
        url,
        protocol: "https".into(),
        vcodec: Some(vcodec),
        acodec: Some(acodec),
        height: f.get("height").and_then(|h| h.as_u64()).map(|h| h as u32),
        width: f.get("width").and_then(|h| h.as_u64()).map(|h| h as u32),
        fps: f.get("fps").and_then(|h| h.as_f64()),
        tbr: br,
        abr: if is_audio { br } else { None },
        http_headers: headers_for(ua),
        format_note: note,
        dynamic_range: f.get("colorInfo").and_then(|c| c.get("transferCharacteristics")).and_then(|t| t.as_str()).map(|t| {
            if t.contains("SMPTEST2084") || t.contains("ARIB") { "HDR".to_string() } else { "SDR".to_string() }
        }),
        language: None,
    })
}

fn attrs(line: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut rest = line;
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else { break };
        let key = rest[..eq].trim().to_string();
        rest = &rest[eq + 1..];
        let val;
        if let Some(r) = rest.strip_prefix('"') {
            let end = r.find('"').unwrap_or(r.len());
            val = r[..end].to_string();
            rest = r.get(end + 1..).unwrap_or("");
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            val = rest[..end].to_string();
            rest = &rest[end..];
        }
        rest = rest.trim_start_matches(',');
        out.insert(key, val);
    }
    out
}

/// Turn an HLS master playlist into formats (one per variant, plus audio renditions).
pub fn parse_master(base: &str, body: &str) -> Vec<Format> {
    parse_master_ua(base, body, USER_AGENT)
}

fn parse_master_ua(base: &str, body: &str, ua: &str) -> Vec<Format> {
    let resolve = |u: &str| -> String {
        if u.starts_with("http") {
            u.to_string()
        } else {
            let root = base.rsplit_once('/').map(|(a, _)| a).unwrap_or(base);
            format!("{root}/{u}")
        }
    };
    let mut out = vec![];
    let mut pending: Option<BTreeMap<String, String>> = None;
    let mut audio_n = 0;
    for line in body.lines().map(str::trim) {
        if let Some(a) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            pending = Some(attrs(a));
        } else if let Some(a) = line.strip_prefix("#EXT-X-MEDIA:") {
            let m = attrs(a);
            if m.get("TYPE").map(|t| t == "AUDIO").unwrap_or(false) {
                if let Some(u) = m.get("URI") {
                    audio_n += 1;
                    out.push(Format {
                        format_id: format!("hls-audio-{audio_n}"),
                        url: resolve(u),
                        protocol: "m3u8_native".into(),
                        vcodec: Some("none".into()),
                        acodec: Some("mp4a".into()),
                        format_note: m.get("DEFAULT").filter(|d| *d == "YES").map(|_| "original (default)".to_string()),
                        http_headers: headers_for(ua),
                        ..Default::default()
                    });
                }
            }
        } else if !line.is_empty() && !line.starts_with('#') {
            if let Some(a) = pending.take() {
                let codecs: Vec<&str> = a.get("CODECS").map(|c| c.split(',').collect()).unwrap_or_default();
                let has_audio = codecs.iter().any(|c| c.starts_with("mp4a") || c.starts_with("opus")) && !a.contains_key("AUDIO");
                let (w, h) = a
                    .get("RESOLUTION")
                    .and_then(|r| r.split_once('x'))
                    .map(|(w, h)| (w.parse().ok(), h.parse().ok()))
                    .unwrap_or((None, None));
                out.push(Format {
                    format_id: format!("hls-{}", h.unwrap_or(0)),
                    url: resolve(line),
                    protocol: "m3u8_native".into(),
                    vcodec: codecs.iter().find(|c| !c.starts_with("mp4a") && !c.starts_with("opus")).map(|c| c.to_string()).or(Some("avc1".into())),
                    acodec: Some(if has_audio { "mp4a".into() } else { "none".into() }),
                    width: w,
                    height: h,
                    fps: a.get("FRAME-RATE").and_then(|f| f.parse().ok()),
                    tbr: a.get("BANDWIDTH").and_then(|b| b.parse::<f64>().ok()).map(|b| b / 1000.0),
                    http_headers: headers_for(ua),
                    ..Default::default()
                });
            }
        }
    }
    out
}

pub struct Fast {
    pub info: VideoInfo,
    pub took: Duration,
}

type Cache = std::sync::Mutex<std::collections::HashMap<String, (Instant, VideoInfo)>>;
fn cache() -> &'static Cache {
    static C: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}
fn inflight() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static F: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    F.get_or_init(Default::default)
}

/// Resolve in the background (e.g. when the pointer rests on a thumbnail) so a click starts instantly.
pub fn prefetch(video_id: &str) {
    if video_id.len() != 11 {
        return;
    }
    if let Some((t, _)) = cache().lock().unwrap().get(video_id) {
        if t.elapsed() < Duration::from_secs(240) {
            return;
        }
    }
    if !inflight().lock().unwrap().insert(video_id.to_string()) {
        return;
    }
    let id = video_id.to_string();
    std::thread::spawn(move || {
        let _ = resolve_uncached(&id);
        inflight().lock().unwrap().remove(&id);
    });
}

pub fn resolve(video_id: &str) -> Result<Fast> {
    // Wait briefly for an in-flight prefetch instead of issuing a duplicate request.
    let t0 = Instant::now();
    while inflight().lock().unwrap().contains(video_id) && t0.elapsed() < Duration::from_secs(4) {
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some((t, info)) = cache().lock().unwrap().get(video_id) {
        // Live manifests stay valid for hours, but keep live entries short-lived anyway.
        let ttl = if info.live() { 90 } else { 240 };
        if t.elapsed() < Duration::from_secs(ttl) {
            return Ok(Fast { info: info.clone(), took: t0.elapsed() });
        }
    }
    resolve_uncached(video_id)
}

fn player(client: Client, video_id: &str) -> Result<Value> {
    let body = json!({
        "context": { "client": client.context() },
        "videoId": video_id,
        "contentCheckOk": true,
        "racyCheckOk": true,
        "playbackContext": { "contentPlaybackContext": { "html5Preference": "HTML5_PREF_WANTS" } }
    });
    let resp = net::agent()
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .header("Content-Type", "application/json")
        .header("User-Agent", client.ua)
        .header("X-YouTube-Client-Name", client.id)
        .header("X-YouTube-Client-Version", client.version)
        .header("Origin", "https://www.youtube.com")
        .send_json(body)?;
    let v: Value = serde_json::from_str(&net::text(resp)?)?;
    let status = v.pointer("/playabilityStatus/status").and_then(|s| s.as_str()).unwrap_or("?");
    if status != "OK" {
        let reason = v.pointer("/playabilityStatus/reason").and_then(|s| s.as_str()).unwrap_or("");
        bail!("{} player status {status}: {reason}", client.name);
    }
    Ok(v)
}

fn build(client: Client, video_id: &str, v: &Value) -> Result<VideoInfo> {
    let vd = v.get("videoDetails").ok_or_else(|| anyhow!("no video details"))?;
    let s = |p: &str| vd.get(p).and_then(|x| x.as_str()).map(String::from);
    let live = vd.get("isLive").and_then(|x| x.as_bool()).unwrap_or(false);
    let sd = v.get("streamingData").ok_or_else(|| anyhow!("{}: no streaming data", client.name))?;
    let mut formats: Vec<Format> = vec![];
    if live {
        let master = sd
            .get("hlsManifestUrl")
            .and_then(|u| u.as_str())
            .ok_or_else(|| anyhow!("{}: live stream without HLS manifest", client.name))?;
        let body = net::text(net::agent().get(master).header("User-Agent", client.ua).call()?)?;
        formats = parse_master_ua(master, &body, client.ua);
    } else {
        for key in ["adaptiveFormats", "formats"] {
            for f in sd.get(key).and_then(|x| x.as_array()).cloned().unwrap_or_default() {
                if let Some(fm) = format_from(&f, client.ua) {
                    formats.push(fm);
                }
            }
        }
    }
    if !formats.iter().any(|f| f.has_video()) {
        bail!("{}: no direct stream URLs", client.name);
    }
    Ok(VideoInfo {
        id: video_id.to_string(),
        title: s("title").unwrap_or_default(),
        channel: s("author"),
        channel_id: s("channelId"),
        is_live: Some(live),
        live_status: Some(if live { "is_live".into() } else { "not_live".into() }),
        duration: s("lengthSeconds").and_then(|l| l.parse().ok()).filter(|d: &f64| *d > 0.0),
        view_count: s("viewCount").and_then(|l| l.parse().ok()),
        description: s("shortDescription"),
        webpage_url: Some(format!("https://www.youtube.com/watch?v={video_id}")),
        formats,
        ..Default::default()
    })
}

/// Ask the Android VR and iPhone clients at the same time; use whichever yields playable
/// streams (Android VR preferred for regular videos, iPhone for livestreams), then fall
/// back to the web client.
fn resolve_uncached(video_id: &str) -> Result<Fast> {
    let t0 = Instant::now();
    let (a_id, i_id) = (video_id.to_string(), video_id.to_string());
    let ios = std::thread::spawn(move || player(IOS, &i_id).and_then(|v| build(IOS, &i_id, &v)));
    let android = player(ANDROID_VR, &a_id).and_then(|v| build(ANDROID_VR, &a_id, &v));
    let mut errors = vec![];
    let info = match android {
        Ok(info) if !info.live() => Some(info),
        other => {
            if let Err(e) = &other {
                errors.push(e.to_string());
            }
            match ios.join().unwrap_or_else(|_| Err(anyhow!("IOS: thread failed"))) {
                Ok(i) => Some(i),
                Err(e) => {
                    errors.push(e.to_string());
                    match other {
                        Ok(i) => Some(i),
                        Err(_) => match player(WEB, video_id).and_then(|v| build(WEB, video_id, &v)) {
                            Ok(i) => Some(i),
                            Err(e) => {
                                errors.push(e.to_string());
                                None
                            }
                        },
                    }
                }
            }
        }
    };
    let Some(info) = info else { bail!("{}", errors.join("; ")) };
    if !errors.is_empty() {
        log::info!("fast path for {video_id} used a fallback client ({})", errors.join("; "));
    }
    cache().lock().unwrap().insert(video_id.to_string(), (Instant::now(), info.clone()));
    Ok(Fast { info, took: t0.elapsed() })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn master() {
        let body = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"en\",DEFAULT=YES,URI=\"https://x/a.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=2500000,CODECS=\"avc1.4d401f,mp4a.40.2\",RESOLUTION=1280x720,FRAME-RATE=30\nhttps://x/720.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=900000,CODECS=\"avc1.4d401e\",RESOLUTION=640x360,FRAME-RATE=30,AUDIO=\"a\"\nv/360.m3u8\n";
        let f = parse_master("https://x/master.m3u8", body);
        assert_eq!(f.len(), 3);
        assert_eq!(f[1].height, Some(720));
        assert!(f[1].has_audio());
        assert_eq!(f[2].url, "https://x/v/360.m3u8");
        assert!(!f[2].has_audio());
        assert_eq!(f[0].acodec.as_deref(), Some("mp4a"));
    }
    #[test]
    fn codecs() {
        assert_eq!(codecs_of("video/mp4; codecs=\"avc1.640028\""), vec!["avc1.640028"]);
    }
}
