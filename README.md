# Watchwell

A fast, lightweight, native Windows YouTube player written in Rust.

* **Native UI:** egui on OpenGL. No WebView2, Electron, or embedded browser.
* **Native playback:** libmpv (FFmpeg) with hardware decoding (`auto-safe`: NVDEC/D3D11VA/DXVA2), rendered into the app's own GL surface. Videos and livestreams always play inside the app. The browser is used only for Google sign-in.
* **Built for livestream reliability:** YouTube HLS live variants, a 400 MB demuxer cache, configurable **play-behind-live** (edge, 10, 15, 30, or 60 s, mapped to HLS segments from the stream's target duration), segment retries, automatic re-resolve/reconnect when a live URL drops or expires, and a configurable "resume after stall" buffer.
* **Playback health** (press **I** or the bars icon): buffer seconds with a health bar, decoder (hardware or software) and codec, resolution/fps, dropped frames (output and decoder), stalls, download rate, startup time (resolve vs. first frame), and memory.
* **Session reports:** each session appends a line to `sessions.jsonl` in the data folder (Settings → About → Open data folder). It records startup, stalls, buffer min/avg, drops, and memory, so you can compare runs at the same quality.
* **Library:** subscriptions feed, search (works signed out), your playlists, liked videos, and live chat (read and send).
* **Themes:** System/Dark/Light, 8 accent presets plus a custom color.
* **Updater:** checks GitHub Releases. It installs only zips whose Ed25519 signature over `watchwell <version> <sha256>` verifies against the key built into the app. It also keeps yt-dlp current.

## Install

Download `Watchwell.exe` from the latest release and run it. It is a single file; on first launch it unpacks its playback engine (libmpv, yt-dlp, deno) to `%LOCALAPPDATA%\Watchwell\runtime`.
`runtime\` holds `libmpv-2.dll`, `yt-dlp.exe`, and `deno.exe`. yt-dlp needs deno for YouTube's player challenges.

Keys: **Space/K** play/pause · **F** fullscreen · **Esc** leave fullscreen · **←/→** seek 5 s · **↑/↓** volume · **M** mute · **I** playback health · **Ctrl+L** link/search box.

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
| Regular videos, livestreams, premieres once live | ✅ | yt-dlp resolves streams; mpv plays them natively |
| Quality selector (up to 4K/HDR where offered) | ✅ | VOD: separate video and audio; live: HLS variants (usually up to 1080p60) |
| Subscriptions | ✅ | Data API `subscriptions.list` (1 unit/page) |
| Subscription feed | ✅ | Public channel RSS (no quota), 15 latest uploads per channel; no live/upcoming flags |
| Your playlists and their videos | ✅ | Data API |
| Liked videos | ✅ (latest 50) | Data API `videos.list?myRating=like` |
| Search | ✅ | yt-dlp search (no API key or quota) |
| Live chat: read and send | ✅ signed in | Data API: 5 units per read poll; sending costs more. The default 10,000 units/day allows about 2–4 h of chat per day at Watchwell's 6 s minimum poll. The panel shows usage. |
| **Watch Later, History** | ❌ | YouTube removed these from the API in 2016 (they return empty lists) |
| Home recommendations, Shorts feed, comments | ❌ / not yet | No API for recommendations; comments not built yet |
| Members-only, age-restricted, "confirm you're not a bot" | ⚠️ | Needs your browser's YouTube cookies (Settings → Playback → Browser cookies). Firefox works best; Chrome/Edge cookie encryption can block reading cookies while the browser is open. |
| YouTube Premium-only high-bitrate formats | ❌ | Not exposed to third-party players |
| Live chat replay on past streams | ❌ | Not in the official API |
| DVR seeking back in a live stream | ⚠️ | Only within what's buffered; rejoin live with the delay button |

## Building

`cargo build --release`. CI (`.github/workflows/build.yml`) builds on Windows, bundles the runtime, runs pixel-verified self-tests on Mesa software OpenGL, and uploads the zip. Pushing a `vX.Y.Z` tag that matches `Cargo.toml` publishes a GitHub release. The release is signed only if the repository secret `WATCHWELL_SIGNING_KEY` (base64 Ed25519 seed) is set.

Debug env vars: `WATCHWELL_DEBUG=1` (stats every 0.5 s to the log), `WATCHWELL_MPVLOG=v`, and `WATCHWELL_MPVOPTS="key=value;key=value"`. Logs go to `watchwell.log` in the data folder.
