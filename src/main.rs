#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod extract;
mod icons;
mod metrics;
mod mpv;
mod player;
mod theme;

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

fn main() -> eframe::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,watchwell=info")).init();
    let url = std::env::args().nth(1);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Watchwell")
            .with_app_id("watchwell")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 420.0])
            .with_icon(icon()),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native("Watchwell", options, Box::new(move |cc| Ok(Box::new(app::WatchwellApp::new(cc, url)))))
}
