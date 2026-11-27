#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod account;
mod app;
mod pages;
mod auth;
mod net;
mod youtube;
mod extract;
mod icons;
mod metrics;
mod mpv;
mod player;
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

fn main() {
    init_logging();
    let args: Vec<String> = std::env::args().skip(1).collect();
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
    let is_test = selftest.is_some();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Watchwell")
            .with_app_id("watchwell")
            .with_inner_size([1280.0, 800.0])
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
