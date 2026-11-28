# Watchwell

A fast, lightweight, native Windows YouTube player written in Rust.

* **Native UI:** egui on OpenGL. No WebView2, Electron, or embedded browser. It looks and works like YouTube: Home, Live, Subscriptions, search with suggestions, channels, a watch page with Up next, comments, and live chat.
* **Native playback:** libmpv (FFmpeg) with hardware decoding (`auto-safe`: NVDEC/D3D11VA/DXVA2), rendered into the app's own GL surface. The browser is used only for Google sign-in.
* **Fast starts:** streams are resolved straight from YouTube's player API, racing yt-dlp in parallel; whichever is ready first plays. Videos you hover, the featured live stream, and the first Up next items are resolved ahead of time. Connections to YouTube are kept warm.
* **Built for livestream reliability:** HLS live variants with parallel, persistent segment downloads; segment retries; **play-behind-live** (edge, 10, 15, 30, or 60 s); automatic reconnect when a live URL drops or expires; and a configurable "resume after stall" buffer.
* **Player:** a YouTube-style settings menu (quality, playback speed 0.25×–2× with natural pitch, live delay, Enhanced/Standard picture, stats), theater mode, and a seek bar with buffered range and hover time.
* **Lightweight:** about 192 MB maximum forward cache (configurable "Buffer ahead"), and thumbnails that leave the screen are freed after 90 s.
* **Playback health** (press **I**): buffer, decoder and codec, resolution/fps, dropped frames, stalls, download rate, startup time, and memory. Each session appends a line to `sessions.jsonl` in the data folder.
* **Library:** subscriptions and feed, your playlists, liked videos, history, Watch later (saved in the app), subscribe/like, and live chat (read without signing in; send when signed in).
* **Themes:** System/Dark/Light, 8 accent presets plus a custom color.
* **Updater:** checks GitHub Releases and installs only an exe whose Ed25519 signature over `watchwell <version> <sha256>` verifies against the key built into the app. It also keeps yt-dlp current.

## Install

Download `Watchwell.exe` from the latest release and run it. It is a single file; on first launch it unpacks its playback engine (libmpv, yt-dlp, deno) to `%LOCALAPPDATA%\Watchwell\runtime`.
`runtime\` holds `libmpv-2.dll`, `yt-dlp.exe`, and `deno.exe`. yt-dlp needs deno for YouTube's player challenges.

Keys: **Space/K** play/pause · **J/L** back/forward 10 s · **←/→** 5 s · **0–9** jump to 0–90% · **< / >** slower/faster · **↑/↓** volume · **M** mute · **F** fullscreen · **T** theater · **I** playback health · **Ctrl+L** search.

## Measuring a stream (startup, memory, buffering)

```
Watchwell.exe --selftest https://www.youtube.com/@SomeChannel/live --seconds 120 --report live.json
```

This plays the stream, verifies frames are actually painted, then writes resolve time, time to first frame, stalls, stalled seconds, buffer, dropped frames, hardware decoder, and memory to `live.json`. Exit code 0 means it passed.
To compare against your browser at the same quality, set Settings → Default max quality to match (for example 720p). Then compare with Chrome's *Stats for nerds* and Task Manager.

## Google sign-in setup (one time)

YouTube's API needs an OAuth client. Google doesn't allow shipping one inside open-source apps without app verification, so you create your own for free:

1. In [Google Cloud Console](https://console.cloud.google.com/), create a project and enable **YouTube Data API v3**.
2. Under **OAuth consent screen**, choose External and add your Google account as a test user.
3. Under **Credentials**, choose Create credentials → OAuth client ID → **Desktop app**.
4. In Watchwell, open Settings → Account, paste the Client ID and secret, then click **Sign in with Google**. Your browser opens once, and you come back to the app.

The refresh token is stored encrypted with Windows DPAPI (current user only). CI can bake a client in at build time with the `WATCHWELL_GOOGLE_CLIENT_ID`/`_SECRET` env vars.

## What works with native playback, and YouTube's limits

| Feature | Status | How |
|---|---|---|
| Regular videos, livestreams, premieres once live | ✅ | YouTube player API (fast path) or yt-dlp; mpv plays them natively |
| Playback speed | ✅ (videos) | 0.25×–2×; livestreams always play at 1× |
| Quality selector (up to 4K/HDR where offered) | ✅ | VOD: separate video and audio; live: HLS variants (usually up to 1080p60) |
| Subscriptions | ✅ | Data API `subscriptions.list` (1 unit/page) |
| Subscription feed | ✅ | Public channel RSS (no quota), 15 latest uploads per channel; no live/upcoming flags |
| Your playlists and their videos | ✅ | Data API |
| Liked videos | ✅ (latest 50) | Data API `videos.list?myRating=like` |
| Home, Live, Music, Sports, News | ✅ | YouTube's web browse feeds (signed-out recommendations) |
| Search and suggestions | ✅ | YouTube's web search and suggest endpoints (no API key or quota); yt-dlp as fallback |
| Live chat: read | ✅ | YouTube's web chat feed (no sign-in, no quota) |
| Live chat: send | ✅ signed in | Data API (about 50 units per message) |
| Your YouTube Watch Later and History | ⚠️ | YouTube removed these from the API in 2016; Watchwell keeps its own History and Watch later |
| Personalized recommendations, Shorts | ❌ | No API; Home shows YouTube's general recommendations |
| Comments | ✅ read | YouTube's web comments feed |
| Members-only, age-restricted, "confirm you're not a bot" | ⚠️ | Needs your browser's YouTube cookies (Settings → Playback → Browser cookies). Firefox works best; Chrome/Edge cookie encryption can block reading cookies while the browser is open. |
| YouTube Premium-only high-bitrate formats | ❌ | Not exposed to third-party players |
| Live chat replay on past streams | ❌ | Not in the official API |
| DVR seeking back in a live stream | ⚠️ | Only within what's buffered; rejoin live with the delay button |

## Building

`cargo build --release`. CI (`.github/workflows/build.yml`) builds on Windows, bundles the runtime, runs pixel-verified self-tests on Mesa software OpenGL, and uploads the zip. Pushing a `vX.Y.Z` tag that matches `Cargo.toml` publishes a GitHub release. The release is signed only if the repository secret `WATCHWELL_SIGNING_KEY` (base64 Ed25519 seed) is set.

Debug env vars: `WATCHWELL_DEBUG=1` (stats every 0.5 s to the log), `WATCHWELL_MPVLOG=v`, and `WATCHWELL_MPVOPTS="key=value;key=value"`. Logs go to `watchwell.log` in the data folder.
