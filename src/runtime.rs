//! Single-file distribution: release builds embed the runtime (libmpv, yt-dlp, deno)
//! as a zip and unpack it once to %LOCALAPPDATA%\Watchwell\runtime\<id>.

use std::path::PathBuf;
use std::sync::OnceLock;

#[cfg(feature = "bundled")]
static BUNDLE: &[u8] = include_bytes!(env!("WATCHWELL_RUNTIME_ZIP"));
#[cfg(feature = "bundled")]
const BUNDLE_ID: &str = env!("WATCHWELL_RUNTIME_ID");

static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Folder holding the unpacked runtime, if this build carries one.
pub fn dir() -> Option<PathBuf> {
    DIR.get_or_init(unpack).clone()
}

/// Call once at startup so the first-run unpack happens before the window opens.
pub fn ensure() {
    let _ = dir();
}

#[cfg(not(feature = "bundled"))]
fn unpack() -> Option<PathBuf> {
    None
}

#[cfg(feature = "bundled")]
fn unpack() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Watchwell").join("runtime");
    let target = base.join(BUNDLE_ID);
    if target.join(".complete").exists() {
        return Some(target);
    }
    let t0 = std::time::Instant::now();
    let staging = base.join(format!("{BUNDLE_ID}.partial"));
    let _ = std::fs::remove_dir_all(&staging);
    let result = (|| -> anyhow::Result<()> {
        std::fs::create_dir_all(&staging)?;
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(BUNDLE))?;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i)?;
            let Some(name) = f.enclosed_name() else { continue };
            let out = staging.join(name);
            if f.is_dir() {
                std::fs::create_dir_all(&out)?;
                continue;
            }
            if let Some(p) = out.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::io::copy(&mut f, &mut std::fs::File::create(&out)?)?;
        }
        std::fs::write(staging.join(".complete"), BUNDLE_ID)?;
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&staging, &target)?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            log::info!("runtime {BUNDLE_ID} unpacked in {:?}", t0.elapsed());
            // Remove runtimes left by older versions.
            if let Ok(rd) = std::fs::read_dir(&base) {
                for e in rd.flatten() {
                    if e.file_name().to_string_lossy() != BUNDLE_ID {
                        let _ = std::fs::remove_dir_all(e.path());
                    }
                }
            }
            Some(target)
        }
        Err(e) => {
            log::error!("couldn't unpack runtime: {e:#}");
            None
        }
    }
}
