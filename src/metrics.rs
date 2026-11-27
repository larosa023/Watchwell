//! Process memory sampling and per-session playback reports.

use serde::Serialize;
use std::io::Write;
use std::path::PathBuf;

/// (working set / RSS bytes, private bytes) of this process.
pub fn process_memory() -> (u64, u64) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut _, c.cb) != 0 {
            return (c.WorkingSetSize as u64, c.PrivateUsage as u64);
        }
        (0, 0)
    }
    #[cfg(not(windows))]
    {
        let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let kb = |key: &str| {
            s.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0)
                * 1024
        };
        (kb("VmRSS:"), kb("RssAnon:"))
    }
}

pub fn data_dir() -> PathBuf {
    let d = eframe::storage_dir("Watchwell").unwrap_or_else(|| std::env::temp_dir().join("Watchwell"));
    let _ = std::fs::create_dir_all(&d);
    d
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct SessionReport {
    pub started_at_unix: u64,
    pub url: String,
    pub title: String,
    pub live: bool,
    pub quality: String,
    pub live_delay_target_s: Option<f64>,
    pub hwdec: String,
    pub video_codec: String,
    pub extract_ms: u64,
    pub first_frame_ms: Option<u64>,
    pub total_startup_ms: Option<u64>,
    pub watched_s: f64,
    pub stalls: u32,
    pub stalled_s: f64,
    pub dropped_frames: i64,
    pub decoder_dropped_frames: i64,
    pub min_buffer_s: Option<f64>,
    pub avg_buffer_s: Option<f64>,
    pub peak_working_set_mb: f64,
    pub avg_working_set_mb: f64,
    pub end_reason: String,
}

pub fn append_report(r: &SessionReport) {
    let path = data_dir().join("sessions.jsonl");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        if let Ok(line) = serde_json::to_string(r) {
            let _ = writeln!(f, "{line}");
        }
    }
    log::info!("session report: {}", serde_json::to_string(r).unwrap_or_default());
}
