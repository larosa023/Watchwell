//! Shared HTTP helpers.

use anyhow::{bail, Result};
use std::sync::OnceLock;
use std::time::Duration;

pub fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(20)))
            .timeout_connect(Some(Duration::from_secs(6)))
            // Keep TLS connections to YouTube warm between requests.
            .max_idle_age(Duration::from_secs(120))
            .max_idle_connections_per_host(6)
            .user_agent(concat!("Watchwell/", env!("CARGO_PKG_VERSION")))
            .build()
            .into()
    })
}

/// Read a response body as text, turning HTTP errors into readable messages.
pub fn text(mut resp: ureq::http::Response<ureq::Body>) -> Result<String> {
    let status = resp.status();
    let body = resp.body_mut().read_to_string()?;
    if !status.is_success() {
        let msg = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| {
                v.pointer("/error/message")
                    .or_else(|| v.get("error_description"))
                    .or_else(|| v.get("error"))
                    .and_then(|m| m.as_str().map(String::from))
            })
            .unwrap_or_else(|| body.chars().take(200).collect());
        bail!("HTTP {}: {}", status.as_u16(), msg);
    }
    Ok(body)
}

pub fn get_text(url: &str) -> Result<String> {
    text(agent().get(url).call()?)
}

pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn urldecode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 2;
                } else {
                    out.push(b'%');
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Open a URL in the user's default browser.
pub fn open_browser(url: &str) {
    #[cfg(windows)]
    {
        let _ = crate::extract::hidden_command(std::path::Path::new("rundll32")).args(["url.dll,FileProtocolHandler", url]).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn roundtrip() {
        let s = "a b&c=d/é";
        assert_eq!(super::urldecode(&super::urlencode(s)), s);
        assert_eq!(super::urldecode("4%2F0Ab"), "4/0Ab");
    }
}

/// Pre-open connections and page in the extractor so the first video starts fast.
pub fn warm_up() {
    std::thread::spawn(|| {
        for u in ["https://www.youtube.com/generate_204", "https://i.ytimg.com/generate_204"] {
            let _ = agent().get(u).call();
        }
    });
    std::thread::spawn(|| {
        // Running yt-dlp once loads its files into the OS cache; later launches are much faster.
        if let Some(tool) = crate::extract::tool("yt-dlp") {
            let _ = crate::extract::hidden_command(&tool).arg("--version").output();
        }
    });
}
