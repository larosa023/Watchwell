//! Built-in updater. Releases come from GitHub. A release is installed only when its
//! Ed25519 signature (over "watchwell <version> <sha256 of zip>") verifies against
//! the public key compiled into this binary.

use crate::net;
use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const REPO: &str = "larosa023/Watchwell";
const PUBLIC_KEY_B64: &str = "KIaUvvHFYefcwvTEaeKmjqD/NTBJakXoJDoqfQqudio=";
const ASSET: &str = "Watchwell-windows-x64.zip";

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub zip_url: String,
    pub sig_url: Option<String>,
    pub size: u64,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn parse_ver(v: &str) -> Vec<u64> {
    v.trim_start_matches('v').split(['.', '-']).take(3).map(|p| p.parse().unwrap_or(0)).collect()
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    parse_ver(candidate) > parse_ver(current)
}

/// Ask GitHub for the latest release. Ok(None) = already up to date.
pub fn check() -> Result<Option<Release>> {
    let body = net::text(
        net::agent()
            .get(&format!("https://api.github.com/repos/{REPO}/releases/latest"))
            .header("Accept", "application/vnd.github+json")
            .call()?,
    )?;
    let v: serde_json::Value = serde_json::from_str(&body)?;
    let tag = v["tag_name"].as_str().ok_or_else(|| anyhow!("no releases published yet"))?;
    if !is_newer(tag, current_version()) {
        return Ok(None);
    }
    let assets = v["assets"].as_array().cloned().unwrap_or_default();
    let find = |name: &str| {
        assets.iter().find(|a| a["name"].as_str() == Some(name)).map(|a| {
            (a["browser_download_url"].as_str().unwrap_or_default().to_string(), a["size"].as_u64().unwrap_or(0))
        })
    };
    let (zip_url, size) = find(ASSET).ok_or_else(|| anyhow!("release {tag} has no Windows build"))?;
    Ok(Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        notes: v["body"].as_str().unwrap_or_default().to_string(),
        zip_url,
        sig_url: find(&format!("{ASSET}.sig")).map(|x| x.0),
        size,
    }))
}

pub fn verify(zip: &[u8], version: &str, sig_b64: &str) -> Result<()> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let pk: [u8; 32] = b64.decode(PUBLIC_KEY_B64)?.try_into().map_err(|_| anyhow!("bad public key"))?;
    let key = VerifyingKey::from_bytes(&pk)?;
    let sig: [u8; 64] = b64.decode(sig_b64.trim())?.try_into().map_err(|_| anyhow!("malformed signature"))?;
    let hash: String = Sha256::digest(zip).iter().map(|b| format!("{b:02x}")).collect();
    let msg = format!("watchwell {} {hash}", version.trim_start_matches('v'));
    key.verify_strict(msg.as_bytes(), &Signature::from_bytes(&sig))
        .map_err(|_| anyhow!("signature check failed — update rejected"))
}

fn download(url: &str, progress: &dyn Fn(f32)) -> Result<Vec<u8>> {
    let mut resp = net::agent().get(url).call()?;
    if !resp.status().is_success() {
        bail!("download failed: HTTP {}", resp.status().as_u16());
    }
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok()).unwrap_or(0);
    let mut reader = resp.body_mut().with_config().limit(1 << 30).reader();
    let mut out = Vec::with_capacity(total as usize);
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        if total > 0 {
            progress(out.len() as f32 / total as f32);
        }
    }
    Ok(out)
}

fn install_dir() -> Result<PathBuf> {
    Ok(std::env::current_exe()?.parent().ok_or_else(|| anyhow!("no install dir"))?.to_path_buf())
}

/// Download, verify and swap in the new version. Returns the path of the new executable.
pub fn install(rel: &Release, progress: &dyn Fn(f32)) -> Result<PathBuf> {
    let sig_url = rel.sig_url.as_ref().ok_or_else(|| anyhow!("release {} is not signed — refusing to install", rel.version))?;
    let sig = net::get_text(sig_url)?;
    let zip = download(&rel.zip_url, progress)?;
    verify(&zip, &rel.version, &sig)?;

    let dir = install_dir()?;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).context("corrupt update archive")?;
    // Files in the zip live under "Watchwell/". Extract to a staging folder first.
    let staging = dir.join(".update-staging");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    for i in 0..archive.len() {
        let mut f = archive.by_index(i)?;
        let Some(name) = f.enclosed_name() else { continue };
        let rel_path: PathBuf = name.components().skip(1).collect();
        if rel_path.as_os_str().is_empty() {
            continue;
        }
        let out = staging.join(&rel_path);
        if f.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut w = std::fs::File::create(&out)?;
        std::io::copy(&mut f, &mut w)?;
    }
    // Swap: running files can be renamed (not overwritten) on Windows.
    swap_in(&staging, &dir)?;
    let _ = std::fs::remove_dir_all(&staging);
    Ok(dir.join(if cfg!(windows) { "Watchwell.exe" } else { "watchwell" }))
}

fn swap_in(src: &Path, dst: &Path) -> Result<()> {
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            std::fs::create_dir_all(&target)?;
            swap_in(&entry.path(), &target)?;
        } else {
            if target.exists() {
                let old = target.with_extension(format!(
                    "{}old",
                    target.extension().map(|e| format!("{}.", e.to_string_lossy())).unwrap_or_default()
                ));
                let _ = std::fs::remove_file(&old);
                std::fs::rename(&target, &old).with_context(|| format!("couldn't replace {}", target.display()))?;
            }
            std::fs::rename(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Remove leftovers (*.old) from a previous update. Call at startup.
pub fn cleanup() {
    fn walk(d: &Path) {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p);
                } else if p.extension().map(|x| x == "old").unwrap_or(false) {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
    }
    if let Ok(d) = install_dir() {
        walk(&d);
    }
}

pub fn restart(exe: &Path) {
    let _ = std::process::Command::new(exe).spawn();
    std::process::exit(0);
}

/// Keep yt-dlp current (YouTube changes often). yt-dlp verifies its own download.
pub fn update_ytdlp() -> Result<String> {
    let y = crate::extract::ytdlp_path().ok_or_else(|| anyhow!("yt-dlp not found"))?;
    let out = crate::extract::hidden_command(&y).arg("-U").output()?;
    let s = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    Ok(s.lines().last().unwrap_or("").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions() {
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
    }
    #[test]
    fn rejects_bad_signature() {
        let sig = base64::engine::general_purpose::STANDARD.encode([0u8; 64]);
        assert!(verify(b"zip", "0.2.0", &sig).is_err());
    }
}

#[cfg(test)]
mod roundtrip {
    /// Set WW_SIGTEST=<dir> containing t.zip and t.zip.sig signed for 0.2.0.
    #[test]
    fn verifies_ci_signature() {
        let Ok(dir) = std::env::var("WW_SIGTEST") else { return };
        let zip = std::fs::read(format!("{dir}/t.zip")).unwrap();
        let sig = std::fs::read_to_string(format!("{dir}/t.zip.sig")).unwrap();
        super::verify(&zip, "0.2.0", &sig).unwrap();
        assert!(super::verify(&zip, "0.2.1", &sig).is_err());
    }
}
