//! YouTube's own web API (InnerTube) for browsing: home shelves, related videos,
//! search and comments. Quota-free and works signed out. Parsing is deliberately
//! generic (walks the JSON for known renderer shapes) so layout shuffles don't break it.

use crate::net;
use crate::youtube::VideoCard;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

const CLIENT_VERSION: &str = "2.20251120.01.00";

fn post(endpoint: &str, mut body: Value) -> Result<Value> {
    body["context"] = json!({
        "client": { "clientName": "WEB", "clientVersion": CLIENT_VERSION, "hl": "en", "gl": "US" }
    });
    let resp = net::agent()
        .post(&format!("https://www.youtube.com/youtubei/v1/{endpoint}?prettyPrint=false"))
        .header("Content-Type", "application/json")
        .header("X-Youtube-Client-Name", "1")
        .header("X-Youtube-Client-Version", CLIENT_VERSION)
        .header("Origin", "https://www.youtube.com")
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .send_json(body)?;
    Ok(serde_json::from_str(&net::text(resp)?)?)
}

// ---------- text helpers ----------

/// Text from {simpleText}, {runs:[{text}]}, {content} or a plain string.
pub fn txt(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.to_string();
    }
    if let Some(s) = v.get("simpleText").and_then(|x| x.as_str()) {
        return s.to_string();
    }
    if let Some(r) = v.get("runs").and_then(|x| x.as_array()) {
        return r.iter().filter_map(|x| x.get("text").and_then(|t| t.as_str())).collect();
    }
    if let Some(s) = v.get("content").and_then(|x| x.as_str()) {
        return s.to_string();
    }
    String::new()
}

fn parse_clock(s: &str) -> Option<f64> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() < 2 || parts.len() > 3 || !parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    Some(parts.iter().fold(0.0, |acc, p| acc * 60.0 + p.parse::<f64>().unwrap_or(0.0)))
}

fn first_browse_id(v: &Value) -> Option<String> {
    match v {
        Value::Object(m) => {
            if let Some(id) = m.get("browseId").and_then(|x| x.as_str()) {
                if id.starts_with("UC") {
                    return Some(id.to_string());
                }
            }
            m.values().find_map(first_browse_id)
        }
        Value::Array(a) => a.iter().find_map(first_browse_id),
        _ => None,
    }
}

fn all_strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Object(m) => m.values().for_each(|x| all_strings(x, out)),
        Value::Array(a) => a.iter().for_each(|x| all_strings(x, out)),
        _ => {}
    }
}

// ---------- video renderers ----------

fn from_classic(r: &Value) -> Option<VideoCard> {
    let id = r.get("videoId")?.as_str()?.to_string();
    let title = txt(r.get("title").unwrap_or(&Value::Null));
    let byline = ["ownerText", "longBylineText", "shortBylineText"].iter().find_map(|k| r.get(*k));
    let channel = byline.map(txt).unwrap_or_default();
    let views = r.get("viewCountText").or_else(|| r.get("shortViewCountText")).map(txt).unwrap_or_default();
    let when = r.get("publishedTimeText").map(txt).unwrap_or_default();
    let mut live = views.contains("watching");
    let mut strs = vec![];
    all_strings(r.get("badges").unwrap_or(&Value::Null), &mut strs);
    all_strings(r.get("thumbnailOverlays").unwrap_or(&Value::Null), &mut strs);
    if strs.iter().any(|s| *s == "LIVE" || *s == "BADGE_STYLE_TYPE_LIVE_NOW") {
        live = true;
    }
    let duration = r.get("lengthText").map(txt).and_then(|s| parse_clock(&s));
    let meta = [views, when].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    Some(VideoCard {
        id,
        title,
        channel,
        channel_id: byline.and_then(first_browse_id),
        duration,
        live,
        meta: (!meta.is_empty()).then_some(meta),
        ..Default::default()
    })
}

fn from_lockup(r: &Value) -> Option<VideoCard> {
    if r.get("contentType").and_then(|x| x.as_str()) != Some("LOCKUP_CONTENT_TYPE_VIDEO") {
        return None;
    }
    let id = r.get("contentId")?.as_str()?.to_string();
    let md = r.pointer("/metadata/lockupMetadataViewModel")?;
    let title = txt(md.get("title").unwrap_or(&Value::Null));
    let rows: Vec<String> = md
        .pointer("/metadata/contentMetadataViewModel/metadataRows")
        .and_then(|x| x.as_array())
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    row.get("metadataParts")
                        .and_then(|p| p.as_array())
                        .map(|parts| parts.iter().map(|p| txt(p.get("text").unwrap_or(&Value::Null))).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "))
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default();
    let channel = rows.first().cloned().unwrap_or_default();
    let meta = rows.get(1).cloned().unwrap_or_default();
    let mut strs = vec![];
    all_strings(r.get("contentImage").unwrap_or(&Value::Null), &mut strs);
    let live = strs.iter().any(|s| *s == "LIVE") || meta.contains("watching");
    let duration = strs.iter().find_map(|s| parse_clock(s));
    Some(VideoCard {
        id,
        title,
        channel,
        channel_id: first_browse_id(md),
        duration,
        live,
        meta: (!meta.is_empty()).then_some(meta),
        ..Default::default()
    })
}

/// Collect every video in a response, in document order, de-duplicated.
pub fn collect_videos(v: &Value) -> Vec<VideoCard> {
    fn walk(v: &Value, out: &mut Vec<VideoCard>, seen: &mut std::collections::HashSet<String>) {
        match v {
            Value::Object(m) => {
                for (k, child) in m {
                    let card = match k.as_str() {
                        "videoRenderer" | "compactVideoRenderer" | "gridVideoRenderer" | "videoWithContextRenderer" => from_classic(child),
                        "lockupViewModel" => from_lockup(child),
                        _ => None,
                    };
                    match card {
                        Some(c) => {
                            if !c.id.is_empty() && seen.insert(c.id.clone()) {
                                out.push(c);
                            }
                        }
                        None => walk(child, out, seen),
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out, seen)),
            _ => {}
        }
    }
    let mut out = vec![];
    walk(v, &mut out, &mut Default::default());
    out
}

// ---------- public calls ----------

pub struct Shelf {
    pub title: String,
    pub videos: Vec<VideoCard>,
}

/// Browse a page (home feed or a YouTube destination channel) as titled shelves.
pub fn browse_shelves(browse_id: &str) -> Result<Vec<Shelf>> {
    let v = post("browse", json!({ "browseId": browse_id }))?;
    let mut shelves = vec![];
    // Shelves: richSectionRenderer/shelfRenderer/itemSectionRenderer with a title.
    fn walk(v: &Value, out: &mut Vec<Shelf>) {
        match v {
            Value::Object(m) => {
                for (k, child) in m {
                    if k == "shelfRenderer" || k == "richShelfRenderer" || k == "reelShelfRenderer" {
                        let title = txt(child.get("title").unwrap_or(&Value::Null));
                        let videos = collect_videos(child);
                        if !videos.is_empty() && k != "reelShelfRenderer" {
                            out.push(Shelf { title, videos });
                        }
                    } else {
                        walk(child, out);
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    walk(&v, &mut shelves);
    if shelves.is_empty() {
        let all = collect_videos(&v);
        if !all.is_empty() {
            shelves.push(Shelf { title: String::new(), videos: all });
        }
    }
    Ok(shelves)
}

pub fn search(q: &str) -> Result<Vec<VideoCard>> {
    let v = post("search", json!({ "query": q }))?;
    Ok(collect_videos(&v))
}

#[derive(Clone, Debug, Default)]
pub struct WatchExtras {
    pub related: Vec<VideoCard>,
    pub channel_avatar: Option<String>,
    pub subscriber_text: Option<String>,
    pub date_text: Option<String>,
    pub comments_token: Option<String>,
    pub comment_count: Option<String>,
    pub live_chat_token: Option<String>,
    pub like_count: Option<u64>,
}

pub fn watch_next(video_id: &str) -> Result<WatchExtras> {
    let v = post("next", json!({ "videoId": video_id }))?;
    let twocol = v.pointer("/contents/twoColumnWatchNextResults").ok_or_else(|| anyhow!("unexpected watch page"))?;
    let mut ex = WatchExtras {
        related: collect_videos(twocol.get("secondaryResults").unwrap_or(&Value::Null)),
        ..Default::default()
    };
    ex.related.retain(|c| c.id != video_id);
    if let Some(items) = twocol.pointer("/results/results/contents").and_then(|x| x.as_array()) {
        for it in items {
            if let Some(p) = it.get("videoPrimaryInfoRenderer") {
                let d = txt(p.get("dateText").unwrap_or(&Value::Null));
                ex.date_text = (!d.is_empty()).then_some(d);
            }
            if let Some(o) = it.pointer("/videoSecondaryInfoRenderer/owner/videoOwnerRenderer") {
                let s = txt(o.get("subscriberCountText").unwrap_or(&Value::Null));
                ex.subscriber_text = (!s.is_empty()).then_some(s);
                ex.channel_avatar = o
                    .pointer("/thumbnail/thumbnails")
                    .and_then(|t| t.as_array())
                    .and_then(|t| t.last())
                    .and_then(|t| t.get("url"))
                    .and_then(|u| u.as_str())
                    .map(|u| if u.starts_with("//") { format!("https:{u}") } else { u.to_string() });
            }
            if let Some(sec) = it.get("itemSectionRenderer") {
                if sec.get("sectionIdentifier").and_then(|x| x.as_str()).map(|s| s.contains("comment")).unwrap_or(false) {
                    ex.comments_token = find_continuation(sec);
                }
            }
        }
    }
    // Like count only appears inside accessibility text ("…along with 26,432 other people").
    let mut strs = vec![];
    all_strings(twocol.pointer("/results/results/contents").unwrap_or(&Value::Null), &mut strs);
    ex.like_count = strs.iter().find_map(|s| {
        let i = s.find("along with ")?;
        let num: String = s[i + 11..].chars().take_while(|c| c.is_ascii_digit() || *c == ',').filter(|c| *c != ',').collect();
        num.parse::<u64>().ok().map(|n| n + 1)
    });
    ex.live_chat_token = twocol
        .pointer("/conversationBar/liveChatRenderer/continuations")
        .and_then(|c| c.as_array())
        .and_then(|c| c.iter().find_map(|x| x.pointer("/reloadContinuationData/continuation").and_then(|t| t.as_str())))
        .map(String::from);
    // Comment count shows up in the engagement panel header.
    if let Some(panels) = v.get("engagementPanels").and_then(|x| x.as_array()) {
        for p in panels {
            if let Some(h) = p.pointer("/engagementPanelSectionListRenderer/header/engagementPanelTitleHeaderRenderer") {
                if txt(h.get("title").unwrap_or(&Value::Null)).to_lowercase().contains("comment") {
                    let c = txt(h.get("contextualInfo").unwrap_or(&Value::Null));
                    ex.comment_count = (!c.is_empty()).then_some(c);
                    if ex.comments_token.is_none() {
                        ex.comments_token = find_continuation(p);
                    }
                }
            }
        }
    }
    Ok(ex)
}

fn find_continuation(v: &Value) -> Option<String> {
    match v {
        Value::Object(m) => {
            if let Some(t) = m.get("continuationCommand").and_then(|c| c.get("token")).and_then(|t| t.as_str()) {
                return Some(t.to_string());
            }
            m.values().find_map(find_continuation)
        }
        Value::Array(a) => a.iter().find_map(find_continuation),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct Comment {
    pub author: String,
    pub avatar: Option<String>,
    pub text: String,
    pub published: String,
    pub likes: String,
    pub replies: String,
}

/// Fetch one page of comments. Returns the comments and the next-page token.
pub fn comments(token: &str) -> Result<(Vec<Comment>, Option<String>)> {
    let v = post("next", json!({ "continuation": token }))?;
    let mut out = vec![];
    // Current layout: entity payloads in frameworkUpdates.
    if let Some(muts) = v.pointer("/frameworkUpdates/entityBatchUpdate/mutations").and_then(|x| x.as_array()) {
        for m in muts {
            if let Some(c) = m.pointer("/payload/commentEntityPayload") {
                out.push(Comment {
                    author: txt(c.pointer("/author/displayName").unwrap_or(&Value::Null)),
                    avatar: c.pointer("/author/avatarThumbnailUrl").and_then(|x| x.as_str()).map(String::from),
                    text: txt(c.pointer("/properties/content").unwrap_or(&Value::Null)),
                    published: txt(c.pointer("/properties/publishedTime").unwrap_or(&Value::Null)),
                    likes: txt(c.pointer("/toolbar/likeCountNotliked").unwrap_or(&Value::Null)),
                    replies: txt(c.pointer("/toolbar/replyCount").unwrap_or(&Value::Null)),
                });
            }
        }
    }
    // Older layout: commentRenderer objects.
    if out.is_empty() {
        fn walk(v: &Value, out: &mut Vec<Comment>) {
            match v {
                Value::Object(m) => {
                    if let Some(c) = m.get("commentRenderer") {
                        out.push(Comment {
                            author: txt(c.get("authorText").unwrap_or(&Value::Null)),
                            avatar: None,
                            text: txt(c.get("contentText").unwrap_or(&Value::Null)),
                            published: txt(c.get("publishedTimeText").unwrap_or(&Value::Null)),
                            likes: txt(c.get("voteCount").unwrap_or(&Value::Null)),
                            replies: c.get("replyCount").map(|x| x.to_string()).unwrap_or_default(),
                        });
                        return;
                    }
                    m.values().for_each(|x| walk(x, out));
                }
                Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
                _ => {}
            }
        }
        walk(&v, &mut out);
    }
    // The next page token is the last continuationItemRenderer in the appended items.
    let mut next = None;
    if let Some(eps) = v.get("onResponseReceivedEndpoints").and_then(|x| x.as_array()) {
        for ep in eps {
            let items = ep
                .pointer("/appendContinuationItemsAction/continuationItems")
                .or_else(|| ep.pointer("/reloadContinuationItemsCommand/continuationItems"));
            if let Some(items) = items.and_then(|x| x.as_array()) {
                if let Some(last) = items.last() {
                    if last.get("continuationItemRenderer").is_some() {
                        next = find_continuation(last);
                    }
                }
            }
        }
    }
    Ok((out, next))
}

#[derive(Clone, Debug)]
pub struct ChatItem {
    pub id: String,
    pub author: String,
    pub text: String,
    pub amount: Option<String>,
    pub owner: bool,
    pub moderator: bool,
    pub member: bool,
}

/// One poll of YouTube's web live chat. Returns new items, the next token and the wait (ms).
pub fn live_chat(token: &str) -> Result<(Vec<ChatItem>, Option<String>, u64)> {
    let v = post("live_chat/get_live_chat", json!({ "continuation": token }))?;
    let lc = v.pointer("/continuationContents/liveChatContinuation").ok_or_else(|| anyhow!("live chat ended or unavailable"))?;
    let mut items = vec![];
    for a in lc.get("actions").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
        let Some(item) = a.pointer("/addChatItemAction/item") else { continue };
        let (r, amount) = if let Some(r) = item.get("liveChatTextMessageRenderer") {
            (r, None)
        } else if let Some(r) = item.get("liveChatPaidMessageRenderer") {
            (r, Some(txt(r.get("purchaseAmountText").unwrap_or(&Value::Null))))
        } else {
            continue;
        };
        let mut badges = vec![];
        all_strings(r.get("authorBadges").unwrap_or(&Value::Null), &mut badges);
        let has = |k: &str| badges.iter().any(|b| b.to_lowercase().contains(k));
        // Emoji come through as runs with an "emoji" object; use their shortcut text.
        let text = r
            .pointer("/message/runs")
            .and_then(|x| x.as_array())
            .map(|runs| {
                runs.iter()
                    .map(|run| {
                        run.get("text").and_then(|t| t.as_str()).map(String::from).unwrap_or_else(|| {
                            run.pointer("/emoji/emojiId")
                                .and_then(|e| e.as_str())
                                .filter(|e| e.chars().count() <= 4)
                                .map(String::from)
                                .or_else(|| run.pointer("/emoji/shortcuts/0").and_then(|e| e.as_str()).map(String::from))
                                .unwrap_or_default()
                        })
                    })
                    .collect::<String>()
            })
            .unwrap_or_default();
        items.push(ChatItem {
            id: r.get("id").and_then(|x| x.as_str()).unwrap_or_default().to_string(),
            author: txt(r.get("authorName").unwrap_or(&Value::Null)),
            text,
            amount,
            owner: has("owner"),
            moderator: has("moderator"),
            member: has("member"),
        });
    }
    let next = lc.get("continuations").and_then(|c| c.as_array()).and_then(|c| c.first()).and_then(|c| {
        c.as_object()?.values().find_map(|d| {
            let tok = d.get("continuation")?.as_str()?.to_string();
            let wait = d.get("timeoutMs").and_then(|t| t.as_u64()).unwrap_or(2000);
            Some((tok, wait))
        })
    });
    let (next, wait) = match next {
        Some((t, w)) => (Some(t), w),
        None => (None, 5000),
    };
    Ok((items, next, wait))
}

/// YouTube's built-in destination pages, used for the signed-out home feed.
pub const DESTINATIONS: [(&str, &str); 4] = [
    ("Live", "UC4R8DWoMoI7CAwX8_LjQHig"),
    ("Music", "UC-9-kyTW8ZkZNDHQJ6FgpwQ"),
    ("Sports", "UCEgdi0XIXXZ-qJOFPf4JSKw"),
    ("News", "UCYfdidRxbB8Qhf0Nx7ioOYw"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_and_lockup() {
        let v = json!({
          "contents": [
            {"videoRenderer": {"videoId": "aaaaaaaaaaa", "title": {"runs": [{"text": "Hello"}]},
              "ownerText": {"runs": [{"text": "Chan", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCxyz"}}}]},
              "viewCountText": {"simpleText": "1,234 views"}, "publishedTimeText": {"simpleText": "2 days ago"},
              "lengthText": {"simpleText": "12:34"}}},
            {"lockupViewModel": {"contentId": "bbbbbbbbbbb", "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
              "contentImage": {"thumbnailViewModel": {"overlays": [{"thumbnailOverlayBadgeViewModel": {"thumbnailBadges": [{"thumbnailBadgeViewModel": {"text": "LIVE"}}]}}]}},
              "metadata": {"lockupMetadataViewModel": {"title": {"content": "Live thing"},
                 "metadata": {"contentMetadataViewModel": {"metadataRows": [
                    {"metadataParts": [{"text": {"content": "Streamer"}}]},
                    {"metadataParts": [{"text": {"content": "5K watching"}}]}]}}}}}},
            {"lockupViewModel": {"contentId": "PLx", "contentType": "LOCKUP_CONTENT_TYPE_PLAYLIST"}},
            {"videoRenderer": {"videoId": "aaaaaaaaaaa"}}
          ]
        });
        let v = collect_videos(&v);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].title, "Hello");
        assert_eq!(v[0].channel, "Chan");
        assert_eq!(v[0].channel_id.as_deref(), Some("UCxyz"));
        assert_eq!(v[0].duration, Some(754.0));
        assert_eq!(v[0].meta.as_deref(), Some("1,234 views · 2 days ago"));
        assert!(v[1].live);
        assert_eq!(v[1].channel, "Streamer");
    }

    #[test]
    fn clock() {
        assert_eq!(parse_clock("1:02:03"), Some(3723.0));
        assert_eq!(parse_clock("LIVE"), None);
    }
}
