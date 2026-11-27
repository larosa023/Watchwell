//! Google sign-in: OAuth 2.0 for installed apps (loopback redirect + PKCE).
//! The browser is used only for sign-in; the refresh token is stored encrypted
//! with Windows DPAPI (current-user scope).

use crate::net::{self, urldecode, urlencode};
use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Read-only scope covers subscriptions/playlists/liked/live-chat reading.
/// force-ssl is added only so you can post in live chat.
pub const SCOPES: &str = "https://www.googleapis.com/auth/youtube.force-ssl";

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct ClientConfig {
    pub client_id: String,
    pub client_secret: String,
}

impl ClientConfig {
    /// Values baked in at build time (CI secrets) are used when the user hasn't entered their own.
    pub fn effective(&self) -> Option<ClientConfig> {
        if !self.client_id.trim().is_empty() {
            return Some(ClientConfig { client_id: self.client_id.trim().into(), client_secret: self.client_secret.trim().into() });
        }
        let id = option_env!("WATCHWELL_GOOGLE_CLIENT_ID")?;
        Some(ClientConfig { client_id: id.into(), client_secret: option_env!("WATCHWELL_GOOGLE_CLIENT_SECRET").unwrap_or("").into() })
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: Option<u64>,
    refresh_token: Option<String>,
}

pub struct Session {
    client: ClientConfig,
    refresh_token: String,
    access: Mutex<Option<(String, Instant)>>,
}

fn b64(data: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

fn random(n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n];
    getrandom::fill(&mut v).expect("OS RNG");
    v
}

fn token_path() -> PathBuf {
    crate::metrics::data_dir().join("account.bin")
}

impl Session {
    /// Interactive sign-in. Blocks until the browser redirect arrives (or 5 minutes pass).
    pub fn sign_in(client: ClientConfig) -> Result<Session> {
        let listener = TcpListener::bind("127.0.0.1:0").context("could not open local sign-in port")?;
        let port = listener.local_addr()?.port();
        let redirect = format!("http://127.0.0.1:{port}");
        let verifier = b64(&random(48));
        let challenge = b64(&Sha256::digest(verifier.as_bytes()));
        let state = b64(&random(16));
        let url = format!(
            "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&code_challenge={}&code_challenge_method=S256&state={}&access_type=offline&prompt=consent",
            urlencode(&client.client_id),
            urlencode(&redirect),
            urlencode(SCOPES),
            challenge,
            state
        );
        net::open_browser(&url);

        listener.set_nonblocking(true)?;
        let deadline = Instant::now() + Duration::from_secs(300);
        let code = loop {
            if Instant::now() > deadline {
                bail!("Sign-in timed out.");
            }
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false)?;
                    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
                    let mut buf = [0u8; 8192];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("");
                    let query = path.split_once('?').map(|(_, q)| q).unwrap_or("");
                    let params: Vec<(String, String)> = query
                        .split('&')
                        .filter_map(|kv| kv.split_once('='))
                        .map(|(k, v)| (k.to_string(), urldecode(v)))
                        .collect();
                    let get = |k: &str| params.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
                    if get("code").is_none() && get("error").is_none() {
                        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                        continue; // favicon etc.
                    }
                    let ok = get("state").as_deref() == Some(state.as_str()) && get("code").is_some();
                    let body = if ok {
                        "<html><body style='font-family:Segoe UI,sans-serif;background:#0d0f13;color:#eaecf1;display:flex;align-items:center;justify-content:center;height:90vh'><div><h2>You're signed in to Watchwell.</h2><p>You can close this tab and go back to the app.</p></div></body></html>"
                    } else {
                        "<html><body style='font-family:Segoe UI,sans-serif'><h2>Sign-in was cancelled or failed.</h2><p>Return to Watchwell and try again.</p></body></html>"
                    };
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    if let Some(e) = get("error") {
                        bail!("Google returned: {e}");
                    }
                    if !ok {
                        bail!("Sign-in response didn't match this request.");
                    }
                    break get("code").unwrap();
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
                Err(e) => return Err(e.into()),
            }
        };

        let resp = net::agent().post("https://oauth2.googleapis.com/token").send_form([
            ("code", code.as_str()),
            ("client_id", client.client_id.as_str()),
            ("client_secret", client.client_secret.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier.as_str()),
        ])?;
        let tok: TokenResponse = serde_json::from_str(&net::text(resp)?)?;
        let refresh = tok.refresh_token.ok_or_else(|| anyhow!("Google didn't return a refresh token"))?;
        let s = Session {
            client,
            refresh_token: refresh,
            access: Mutex::new(Some((tok.access_token, Instant::now() + Duration::from_secs(tok.expires_in.unwrap_or(3600).saturating_sub(60))))),
        };
        s.persist()?;
        Ok(s)
    }

    /// Restore a saved session (no network).
    pub fn load(client: &ClientConfig) -> Option<Session> {
        let blob = std::fs::read(token_path()).ok()?;
        let plain = unprotect(&blob).ok()?;
        let refresh_token = String::from_utf8(plain).ok()?;
        Some(Session { client: client.clone(), refresh_token, access: Mutex::new(None) })
    }

    fn persist(&self) -> Result<()> {
        std::fs::write(token_path(), protect(self.refresh_token.as_bytes())?)?;
        Ok(())
    }

    pub fn access_token(&self) -> Result<String> {
        if let Some((t, exp)) = self.access.lock().unwrap().as_ref() {
            if Instant::now() < *exp {
                return Ok(t.clone());
            }
        }
        let resp = net::agent().post("https://oauth2.googleapis.com/token").send_form([
            ("client_id", self.client.client_id.as_str()),
            ("client_secret", self.client.client_secret.as_str()),
            ("refresh_token", self.refresh_token.as_str()),
            ("grant_type", "refresh_token"),
        ])?;
        let tok: TokenResponse = serde_json::from_str(&net::text(resp).context("refreshing Google sign-in")?)?;
        let exp = Instant::now() + Duration::from_secs(tok.expires_in.unwrap_or(3600).saturating_sub(60));
        *self.access.lock().unwrap() = Some((tok.access_token.clone(), exp));
        Ok(tok.access_token)
    }

    pub fn sign_out(self) {
        let _ = net::agent()
            .post(&format!("https://oauth2.googleapis.com/revoke?token={}", urlencode(&self.refresh_token)))
            .send_empty();
        let _ = std::fs::remove_file(token_path());
    }
}

#[cfg(windows)]
fn protect(data: &[u8]) -> Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        if CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out) == 0 {
            bail!("DPAPI encrypt failed");
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Ok(v)
    }
}

#[cfg(windows)]
fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        if CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out) == 0 {
            bail!("DPAPI decrypt failed");
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Ok(v)
    }
}

// Non-Windows builds are for development only; the token file is stored as-is.
#[cfg(not(windows))]
fn protect(data: &[u8]) -> Result<Vec<u8>> {
    Ok(data.to_vec())
}
#[cfg(not(windows))]
fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
    Ok(data.to_vec())
}
