//! Account and discovery data: YouTube Data API v3 (signed in), channel RSS feeds,
//! and yt-dlp for quota-free search.

use crate::auth::Session;
use crate::extract::{hidden_command, ytdlp_path};
use crate::net::{self, urlencode};
use anyhow::{anyhow, Result};
use serde_json::Value;

const API: &str = "https://www.googleapis.com/youtube/v3";

#[derive(Clone, Debug, Default)]
pub struct VideoCard {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub channel_id: Option<String>,
    pub published: Option<String>,
    pub duration: Option<f64>,
    pub live: bool,
    pub views: Option<u64>,
    /// Pre-formatted "1.2M views · 3 days ago" line from YouTube, when available.
    pub meta: Option<String>,
}

impl VideoCard {
    pub fn thumb(&self) -> String {
        format!("https://i.ytimg.com/vi/{}/mqdefault{}.jpg", self.id, if self.live { "_live" } else { "" })
    }
    pub fn url(&self) -> String {
        format!("https://www.youtube.com/watch?v={}", self.id)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Channel {
    pub id: String,
    pub title: String,
    pub thumb: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Playlist {
    pub id: String,
    pub title: String,
    pub count: u64,
    pub thumb: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub id: String,
    pub author: String,
    pub text: String,
    pub is_owner: bool,
    pub is_mod: bool,
    pub is_member: bool,
    pub super_chat: Option<String>,
}

fn api_get(s: &Session, path: &str) -> Result<Value> {
    let tok = s.access_token()?;
    let resp = net::agent().get(&format!("{API}/{path}")).header("Authorization", &format!("Bearer {tok}")).call()?;
    Ok(serde_json::from_str(&net::text(resp)?)?)
}

fn s(v: &Value, p: &str) -> String {
    v.pointer(p).and_then(|x| x.as_str()).unwrap_or_default().to_string()
}

fn best_thumb(v: &Value) -> Option<String> {
    for k in ["medium", "high", "default"] {
        if let Some(u) = v.pointer(&format!("/{k}/url")).and_then(|x| x.as_str()) {
            return Some(u.to_string());
        }
    }
    None
}

pub fn me(sess: &Session) -> Result<Channel> {
    let v = api_get(sess, "channels?part=snippet&mine=true")?;
    let it = v.pointer("/items/0").ok_or_else(|| anyhow!("This Google account has no YouTube channel"))?;
    Ok(Channel { id: s(it, "/id"), title: s(it, "/snippet/title"), thumb: it.pointer("/snippet/thumbnails").and_then(best_thumb) })
}

pub fn subscriptions(sess: &Session) -> Result<Vec<Channel>> {
    let mut out = vec![];
    let mut page = String::new();
    loop {
        let v = api_get(sess, &format!("subscriptions?part=snippet&mine=true&maxResults=50&order=alphabetical&pageToken={page}"))?;
        for it in v["items"].as_array().cloned().unwrap_or_default() {
            out.push(Channel {
                id: s(&it, "/snippet/resourceId/channelId"),
                title: s(&it, "/snippet/title"),
                thumb: it.pointer("/snippet/thumbnails").and_then(best_thumb),
            });
        }
        match v["nextPageToken"].as_str() {
            Some(t) if out.len() < 2000 => page = t.to_string(),
            _ => break,
        }
    }
    Ok(out)
}

pub fn my_playlists(sess: &Session) -> Result<Vec<Playlist>> {
    let mut out = vec![];
    let mut page = String::new();
    loop {
        let v = api_get(sess, &format!("playlists?part=snippet,contentDetails&mine=true&maxResults=50&pageToken={page}"))?;
        for it in v["items"].as_array().cloned().unwrap_or_default() {
            out.push(Playlist {
                id: s(&it, "/id"),
                title: s(&it, "/snippet/title"),
                count: it.pointer("/contentDetails/itemCount").and_then(|x| x.as_u64()).unwrap_or(0),
                thumb: it.pointer("/snippet/thumbnails").and_then(best_thumb),
            });
        }
        match v["nextPageToken"].as_str() {
            Some(t) if out.len() < 500 => page = t.to_string(),
            _ => break,
        }
    }
    Ok(out)
}

pub fn playlist_items(sess: &Session, id: &str) -> Result<Vec<VideoCard>> {
    let mut out = vec![];
    let mut page = String::new();
    loop {
        let v = api_get(sess, &format!("playlistItems?part=snippet&maxResults=50&playlistId={}&pageToken={page}", urlencode(id)))?;
        for it in v["items"].as_array().cloned().unwrap_or_default() {
            let title = s(&it, "/snippet/title");
            if title == "Private video" || title == "Deleted video" {
                continue;
            }
            out.push(VideoCard {
                id: s(&it, "/snippet/resourceId/videoId"),
                title,
                channel: s(&it, "/snippet/videoOwnerChannelTitle"),
                channel_id: Some(s(&it, "/snippet/videoOwnerChannelId")),
                published: Some(s(&it, "/snippet/publishedAt")),
                ..Default::default()
            });
        }
        match v["nextPageToken"].as_str() {
            Some(t) if out.len() < 500 => page = t.to_string(),
            _ => break,
        }
    }
    Ok(out)
}

pub fn liked(sess: &Session) -> Result<Vec<VideoCard>> {
    let v = api_get(sess, "videos?part=snippet,contentDetails,liveStreamingDetails&myRating=like&maxResults=50")?;
    Ok(v["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|it| VideoCard {
            id: s(it, "/id"),
            title: s(it, "/snippet/title"),
            channel: s(it, "/snippet/channelTitle"),
            channel_id: Some(s(it, "/snippet/channelId")),
            published: Some(s(it, "/snippet/publishedAt")),
            duration: parse_iso_duration(&s(it, "/contentDetails/duration")),
            live: s(it, "/snippet/liveBroadcastContent") == "live",
            views: None,
            meta: None,
        })
        .collect())
}

/// Latest uploads from each channel via public RSS (no API quota), newest first.
pub fn feed(channels: &[Channel]) -> Vec<VideoCard> {
    let ids: Vec<String> = channels.iter().map(|c| c.id.clone()).collect();
    let chunks: Vec<Vec<String>> = ids.chunks(ids.len().div_ceil(8).max(1)).map(|c| c.to_vec()).collect();
    let handles: Vec<_> = chunks
        .into_iter()
        .map(|chunk| {
            std::thread::spawn(move || {
                let mut v = vec![];
                for id in chunk {
                    if let Ok(xml) = net::get_text(&format!("https://www.youtube.com/feeds/videos.xml?channel_id={id}")) {
                        v.extend(parse_rss(&xml));
                    }
                }
                v
            })
        })
        .collect();
    let mut all: Vec<VideoCard> = handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect();
    all.sort_by(|a, b| b.published.cmp(&a.published));
    all.truncate(300);
    all
}

fn tag<'a>(s: &'a str, t: &str) -> Option<&'a str> {
    let open = format!("<{t}>");
    let a = s.find(&open)? + open.len();
    let b = s[a..].find(&format!("</{t}>"))? + a;
    Some(&s[a..b])
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

pub fn parse_rss(xml: &str) -> Vec<VideoCard> {
    xml.split("<entry>")
        .skip(1)
        .filter_map(|e| {
            let id = tag(e, "yt:videoId")?.to_string();
            let views = e
                .find("<media:statistics views=\"")
                .and_then(|i| e[i + 25..].split('"').next())
                .and_then(|v| v.parse().ok());
            Some(VideoCard {
                id,
                title: unescape(tag(e, "title").unwrap_or_default()),
                channel: unescape(tag(e, "name").unwrap_or_default()),
                channel_id: tag(e, "yt:channelId").map(String::from),
                published: tag(e, "published").map(String::from),
                views,
                ..Default::default()
            })
        })
        .collect()
}

#[derive(Clone, Debug, Default)]
pub struct ChannelPage {
    pub id: String,
    pub title: String,
    pub followers: Option<u64>,
    pub avatar: Option<String>,
    pub banner: Option<String>,
    pub description: String,
    pub videos: Vec<VideoCard>,
}

/// A channel tab ("videos", "streams", "shorts") via yt-dlp flat listing.
pub fn channel_tab(channel_id: &str, tab: &str) -> Result<ChannelPage> {
    let ytdlp = ytdlp_path().ok_or_else(|| anyhow!("yt-dlp not found"))?;
    let url = if channel_id.starts_with("UC") {
        format!("https://www.youtube.com/channel/{channel_id}/{tab}")
    } else {
        format!("https://www.youtube.com/{}/{tab}", channel_id.trim_end_matches('/'))
    };
    let out = hidden_command(&ytdlp)
        .args(["-J", "--flat-playlist", "--no-warnings", "--playlist-end", "60"])
        .arg(&url)
        .output()?;
    if !out.status.success() {
        return Err(anyhow!("{}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("channel failed")));
    }
    let v: Value = serde_json::from_slice(&out.stdout)?;
    let thumbs = v["thumbnails"].as_array().cloned().unwrap_or_default();
    let pick = |id: &str| thumbs.iter().find(|t| t["id"].as_str() == Some(id)).and_then(|t| t["url"].as_str()).map(String::from);
    let title = v["channel"].as_str().or(v["uploader"].as_str()).or(v["title"].as_str()).unwrap_or_default();
    let title = title.trim_end_matches(&format!(" - {}", tab.chars().next().map(|c| c.to_uppercase().collect::<String>() + &tab[1..]).unwrap_or_default())).to_string();
    let videos = v["entries"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|e| {
            Some(VideoCard {
                id: e["id"].as_str()?.to_string(),
                title: e["title"].as_str().unwrap_or_default().to_string(),
                channel: title.clone(),
                channel_id: v["channel_id"].as_str().map(String::from),
                published: None,
                duration: e["duration"].as_f64(),
                live: e["live_status"].as_str() == Some("is_live"),
                views: e["view_count"].as_u64(),
                meta: None,
            })
        })
        .collect();
    Ok(ChannelPage {
        id: v["channel_id"].as_str().unwrap_or(channel_id).to_string(),
        title,
        followers: v["channel_follower_count"].as_u64(),
        avatar: pick("avatar_uncropped").or_else(|| thumbs.iter().rev().find(|t| t["width"].as_u64() == t["height"].as_u64()).and_then(|t| t["url"].as_str()).map(String::from)),
        banner: pick("banner_uncropped"),
        description: v["description"].as_str().unwrap_or_default().to_string(),
        videos,
    })
}

/// Search via yt-dlp (no API key or quota needed, works signed out).
pub fn search(q: &str, n: u32) -> Result<Vec<VideoCard>> {
    let ytdlp = ytdlp_path().ok_or_else(|| anyhow!("yt-dlp not found"))?;
    let out = hidden_command(&ytdlp)
        .args(["-J", "--flat-playlist", "--no-warnings"])
        .arg(format!("ytsearch{n}:{q}"))
        .output()?;
    if !out.status.success() {
        return Err(anyhow!("search failed: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("")));
    }
    let v: Value = serde_json::from_slice(&out.stdout)?;
    Ok(v["entries"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|e| e["ie_key"].as_str().map(|k| k == "Youtube").unwrap_or(true))
        .filter_map(|e| {
            Some(VideoCard {
                id: e["id"].as_str()?.to_string(),
                title: e["title"].as_str().unwrap_or_default().to_string(),
                channel: e["channel"].as_str().or(e["uploader"].as_str()).unwrap_or_default().to_string(),
                channel_id: e["channel_id"].as_str().map(String::from),
                published: None,
                duration: e["duration"].as_f64(),
                live: e["live_status"].as_str() == Some("is_live"),
                views: e["view_count"].as_u64(),
                meta: None,
            })
        })
        .collect())
}

pub fn parse_iso_duration(d: &str) -> Option<f64> {
    let d = d.strip_prefix("PT").or_else(|| d.strip_prefix("P0DT"))?;
    let (mut total, mut num) = (0.0, String::new());
    for c in d.chars() {
        match c {
            '0'..='9' | '.' => num.push(c),
            'H' => total += num.drain(..).collect::<String>().parse::<f64>().ok()? * 3600.0,
            'M' => total += num.drain(..).collect::<String>().parse::<f64>().ok()? * 60.0,
            'S' => total += num.drain(..).collect::<String>().parse::<f64>().ok()?,
            _ => return None,
        }
    }
    Some(total)
}

// ---------- Live chat (official API; needs sign-in) ----------

pub fn live_chat_id(sess: &Session, video_id: &str) -> Result<Option<String>> {
    let v = api_get(sess, &format!("videos?part=liveStreamingDetails&id={}", urlencode(video_id)))?;
    Ok(v.pointer("/items/0/liveStreamingDetails/activeLiveChatId").and_then(|x| x.as_str()).map(String::from))
}

pub struct ChatPage {
    pub messages: Vec<ChatMessage>,
    pub next: Option<String>,
    pub poll_ms: u64,
}

pub fn chat_messages(sess: &Session, chat_id: &str, page: Option<&str>) -> Result<ChatPage> {
    let mut path = format!("liveChat/messages?liveChatId={}&part=snippet,authorDetails&maxResults=200", urlencode(chat_id));
    if let Some(p) = page {
        path.push_str(&format!("&pageToken={}", urlencode(p)));
    }
    let v = api_get(sess, &path)?;
    let messages = v["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|it| ChatMessage {
            id: s(it, "/id"),
            author: s(it, "/authorDetails/displayName"),
            text: {
                let t = s(it, "/snippet/displayMessage");
                if t.is_empty() { s(it, "/snippet/textMessageDetails/messageText") } else { t }
            },
            is_owner: it.pointer("/authorDetails/isChatOwner").and_then(|x| x.as_bool()).unwrap_or(false),
            is_mod: it.pointer("/authorDetails/isChatModerator").and_then(|x| x.as_bool()).unwrap_or(false),
            is_member: it.pointer("/authorDetails/isChatSponsor").and_then(|x| x.as_bool()).unwrap_or(false),
            super_chat: it.pointer("/snippet/superChatDetails/amountDisplayString").and_then(|x| x.as_str()).map(String::from),
        })
        .collect();
    Ok(ChatPage {
        messages,
        next: v["nextPageToken"].as_str().map(String::from),
        poll_ms: v["pollingIntervalMillis"].as_u64().unwrap_or(5000),
    })
}

pub fn send_chat(sess: &Session, chat_id: &str, text: &str) -> Result<()> {
    let tok = sess.access_token()?;
    let body = serde_json::json!({
        "snippet": { "liveChatId": chat_id, "type": "textMessageEvent", "textMessageDetails": { "messageText": text } }
    });
    let resp = net::agent()
        .post(&format!("{API}/liveChat/messages?part=snippet"))
        .header("Authorization", &format!("Bearer {tok}"))
        .send_json(body)?;
    net::text(resp)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rss() {
        let xml = r#"<feed><entry><id>yt:video:abc</id><yt:videoId>abcdefghijk</yt:videoId><yt:channelId>UC1</yt:channelId><title>Tom &amp; Jerry</title><author><name>Chan</name></author><published>2026-11-01T00:00:00+00:00</published><media:group><media:community><media:statistics views="1234"/></media:community></media:group></entry></feed>"#;
        let v = parse_rss(xml);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].title, "Tom & Jerry");
        assert_eq!(v[0].views, Some(1234));
        assert_eq!(v[0].channel, "Chan");
    }
    #[test]
    fn iso() {
        assert_eq!(parse_iso_duration("PT1H2M3S"), Some(3723.0));
        assert_eq!(parse_iso_duration("PT45S"), Some(45.0));
    }
}

pub fn subscribe(sess: &Session, channel_id: &str) -> Result<()> {
    let tok = sess.access_token()?;
    let body = serde_json::json!({ "snippet": { "resourceId": { "kind": "youtube#channel", "channelId": channel_id } } });
    let resp = net::agent()
        .post(&format!("{API}/subscriptions?part=snippet"))
        .header("Authorization", &format!("Bearer {tok}"))
        .send_json(body)?;
    net::text(resp)?;
    Ok(())
}

pub fn like(sess: &Session, video_id: &str) -> Result<()> {
    let tok = sess.access_token()?;
    let resp = net::agent()
        .post(&format!("{API}/videos/rate?id={}&rating=like", urlencode(video_id)))
        .header("Authorization", &format!("Bearer {tok}"))
        .send_empty()?;
    net::text(resp)?;
    Ok(())
}
