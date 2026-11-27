# Watchwell

A fast, lightweight, native Windows YouTube player written in Rust.

* **Native UI:** egui on OpenGL. No WebView2, Electron, or embedded browser.
* **Native playback:** libmpv (FFmpeg) with hardware decoding (D3D11VA / NVDEC / DXVA2) rendered straight into the app's own GL surface.
* **Built for livestream reliability:** HLS live playback with a large demuxer cache, a configurable delay behind live (edge, 10/15/30/60 s), segment retries, automatic reconnect, and a live buffer-health readout.
* **Playback health overlay** (press **I**): buffer seconds, decoder (hardware or software), dropped frames, stalls, download rate, startup time, and memory.
* Every viewing session is written to `sessions.jsonl` in the data folder (shown under Settings, About). Each entry records startup time, stalls, buffer min/avg, dropped frames, and memory, so you can compare runs at the same quality.

## Running

Download `Watchwell-windows-x64.zip` from the latest GitHub Actions run or release, unzip it, and run `Watchwell.exe`.
The `runtime` folder holds `libmpv-2.dll`, `yt-dlp.exe`, and `deno.exe`. yt-dlp uses deno to solve YouTube's player challenges.

Keys: **Space/K** play/pause, **F** fullscreen, **Esc** exit fullscreen, **←/→** seek 5 s, **↑/↓** volume, **M** mute, **I** playback health, **Ctrl+L** focus the link box.

You can also pass a link on the command line: `Watchwell.exe https://www.youtube.com/watch?v=...`

## Building

`cargo build --release` produces the executable. At runtime it needs `libmpv-2.dll` next to it or in `runtime/`, plus `yt-dlp` on PATH or in `runtime/`.
CI (`.github/workflows/build.yml`) builds on Windows, bundles the runtime, smoke-tests the executable, and uploads the zip.

Debug env vars: `WATCHWELL_DEBUG=1` logs playback stats every 0.5 s. `WATCHWELL_MPVLOG=v` turns on verbose mpv logs. On Windows the release build has no console, so for these, use a debug build or `RUST_LOG`.
