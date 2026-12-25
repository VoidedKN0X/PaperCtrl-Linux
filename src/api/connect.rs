// SPDX-License-Identifier: GPL-3.0-only
//! Signing in (ServerConnector.kt): checks a server address step by step so each failure gets its own
//! explanation: reachable at all, certificate trusted, a Paperless-ngx API there, credentials valid,
//! API version new enough.

use std::collections::HashMap;

use anyhow::Result;

use super::models::UiSettings;
use super::tls::CertInfo;
use super::{Kind, MAX_API_VERSION, MIN_API_VERSION, PaperlessError, error_for, http_client, is_tls, origin_of, server_message};

/// How to sign in.
#[derive(Clone, Debug)]
pub enum Credentials {
    Password { username: String, password: String, code: Option<String> },
    Token(String),
}

/// The server presented a certificate the system doesn't trust. The UI shows `cert` and asks before
/// trusting it. `changed` is true when a different certificate was pinned for this address before.
#[derive(Clone, Debug)]
pub struct NeedsTrust {
    pub address: String,
    pub cert: CertInfo,
    pub changed: bool,
}
impl std::fmt::Display for NeedsTrust {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Certificate needs confirmation")
    }
}
impl std::error::Error for NeedsTrust {}

/// HTTPS couldn't be reached for an address typed without a scheme. The UI asks whether to try plain
/// HTTP (which sends the password and documents unencrypted) and retries with `http_url`.
#[derive(Clone, Debug)]
pub struct HttpFallbackNeeded {
    pub http_url: String,
}
impl std::fmt::Display for HttpFallbackNeeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HTTPS not reachable")
    }
}
impl std::error::Error for HttpFallbackNeeded {}

/// A verified sign-in, ready to save.
#[derive(Clone, Debug)]
pub struct Connected {
    pub base_url: String,
    pub token: String,
    pub api_version: u32,
    pub server_version: Option<String>,
    pub settings: UiSettings,
}

/// Normalises what the user typed into a base URL ending in "/": adds https:// when no scheme was
/// given, keeps a sub-path, and drops a trailing "/api". None for something that isn't an address.
pub fn normalise_address(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    let with = if t.contains("://") { t.to_string() } else { format!("https://{t}") };
    let mut u = url::Url::parse(&with).ok()?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none_or(|h| h.is_empty()) {
        return None;
    }
    let mut segs: Vec<String> = u.path_segments().map(|s| s.filter(|x| !x.is_empty()).map(str::to_string).collect()).unwrap_or_default();
    if segs.last().is_some_and(|l| l.eq_ignore_ascii_case("api")) {
        segs.pop();
    }
    let path = if segs.is_empty() { "/".to_string() } else { format!("/{}/", segs.join("/")) };
    u.set_path(&path);
    u.set_query(None);
    u.set_fragment(None);
    Some(u.to_string())
}

pub fn has_explicit_scheme(raw: &str) -> bool {
    raw.trim().contains("://")
}

const PROBE: &str = "ui_settings/";

fn api_url(base: &str, path: &str) -> Result<url::Url> {
    Ok(url::Url::parse(base).and_then(|b| b.join(&format!("api/{path}"))).map_err(|_| PaperlessError::new(Kind::Unreachable))?)
}

/// Runs the whole sign-in for `address`. `pins` holds certificates the user already confirmed, by
/// origin. Fails with NeedsTrust, HttpFallbackNeeded or PaperlessError.
pub async fn connect(address: &str, creds: &Credentials, pins: &HashMap<String, String>) -> Result<Connected> {
    let base = normalise_address(address).ok_or_else(|| PaperlessError::new(Kind::Unreachable))?;
    // A new server over plain HTTP only on your own network or VPN.
    if crate::nethost::public_plain_http(&base) {
        return Err(crate::ui::util::Message(crate::i18n::t(crate::nethost::REFUSED).to_string()).into());
    }
    let api = probe(&base, pins, !has_explicit_scheme(address)).await?;
    let token = match creds {
        Credentials::Token(t) => t.trim().trim_start_matches("Token ").trim().to_string(),
        Credentials::Password { username, password, code } => fetch_token(&api, pins, username, password, code.as_deref()).await?,
    };
    if token.is_empty() {
        return Err(PaperlessError::new(Kind::BadToken).into());
    }
    who_am_i(&api, &token, pins).await
}

/// Checks a second address (the home-network one) for the same server with a token we already have.
/// Returns the normalised address.
pub async fn verify_alternate(address: &str, token: &str, pins: &HashMap<String, String>, expected: &Connected) -> Result<String> {
    let base = normalise_address(address).ok_or_else(|| PaperlessError::new(Kind::Unreachable))?;
    if crate::nethost::public_plain_http(&base) {
        return Err(crate::ui::util::Message(crate::i18n::t(crate::nethost::REFUSED).to_string()).into());
    }
    let api = probe(&base, pins, false).await?;
    let other = who_am_i(&api, token, pins).await?;
    // Same user on a server of the same version: close enough to be sure it's the same Paperless.
    if other.settings.user.id != expected.settings.user.id || other.server_version != expected.server_version {
        return Err(PaperlessError::new(Kind::DifferentServer).into());
    }
    Ok(api)
}

fn pin_for(pins: &HashMap<String, String>, url: &str) -> Option<String> {
    pins.get(&origin_of(url)).cloned()
}

/// Checks that a Paperless-ngx API answers at `base` and returns the base to use (a same-server
/// redirect moves it). Probes /api/ui_settings/, which answers anonymous requests with a JSON 401.
/// Redirects are followed by hand so a proxy's sign-in portal gets its own explanation.
async fn probe(base: &str, pins: &HashMap<String, String>, allow_http_fallback: bool) -> Result<String> {
    let mut current = base.to_string();
    for _ in 0..4 {
        let url = api_url(&current, PROBE)?;
        let http = http_client(&current, pin_for(pins, &current), super::Follow::Nothing, 30);
        let resp = match http.get(url.clone()).header("Accept", "application/json").send().await {
            Ok(r) => r,
            Err(e) => {
                let e = anyhow::Error::from(e);
                if is_tls(&e) && current.starts_with("https://") {
                    let c = current.clone();
                    if let Ok(Ok(cert)) = tokio::task::spawn_blocking(move || super::tls::fetch_cert(&c)).await {
                        if pin_for(pins, &current).is_some_and(|p| p.eq_ignore_ascii_case(&cert.sha256)) {
                            return Err(PaperlessError::with(Kind::Tls, None, None).into());
                        }
                        return Err(NeedsTrust { address: current.clone(), changed: pins.contains_key(&origin_of(&current)), cert }.into());
                    }
                    return Err(PaperlessError::new(Kind::Tls).into());
                }
                // Plain HTTP is only offered for an address on your own network or VPN.
                let http_url = format!("http://{}", base.trim_start_matches("https://"));
                if allow_http_fallback && current == base && base.starts_with("https://") && !crate::nethost::public_plain_http(&http_url) {
                    return Err(HttpFallbackNeeded { http_url }.into());
                }
                return Err(PaperlessError::new(Kind::Unreachable).into());
            }
        };
        let code = resp.status().as_u16();
        let ctype = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        if matches!(code, 200 | 401 | 403) && ctype.to_lowercase().contains("json") {
            return Ok(current);
        }
        if (300..400).contains(&code) {
            let target = resp.headers().get("location").and_then(|v| v.to_str().ok()).and_then(|l| url.join(l).ok());
            if let Some(t) = &target {
                let tpath = t.path().to_string();
                let suffix = format!("api/{PROBE}");
                if t.host_str().is_some_and(|h| url.host_str().is_some_and(|u| u.eq_ignore_ascii_case(h))) && tpath.ends_with(&format!("/{suffix}")) {
                    if t.scheme() != "https" && url.scheme() == "https" {
                        return Err(PaperlessError::with(Kind::CleartextBlocked, t.host_str().map(str::to_string), None).into());
                    }
                    let mut next = t.clone();
                    next.set_path(&tpath[..tpath.len() - suffix.len()]);
                    next.set_query(None);
                    current = next.to_string();
                    continue;
                }
            }
            let host = target.as_ref().and_then(|t| t.host_str().map(str::to_string)).or_else(|| url.host_str().map(str::to_string));
            return Err(PaperlessError::with(Kind::ProxyLogin, host, Some(code)).into());
        }
        // What answered instead of Paperless: status, content type and server software.
        let mut parts = vec![format!("HTTP {code}")];
        let ct = ctype.split(';').next().unwrap_or("").trim().to_string();
        if !ct.is_empty() {
            parts.push(ct);
        }
        let server = resp.headers().get("server").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        if resp.headers().contains_key("cf-ray") || server.to_lowercase().contains("cloudflare") {
            parts.push("Cloudflare".into());
        } else if !server.is_empty() {
            parts.push(server.chars().take(40).collect());
        }
        return Err(PaperlessError::with(Kind::NotPaperless, Some(parts.join(", ")), Some(code)).into());
    }
    Err(PaperlessError::new(Kind::TooManyRedirects).into())
}

async fn fetch_token(base: &str, pins: &HashMap<String, String>, username: &str, password: &str, code: Option<&str>) -> Result<String> {
    let http = http_client(base, pin_for(pins, base), super::Follow::Changes, 30);
    let mut form: Vec<(&str, String)> = vec![("username", username.trim().to_string()), ("password", password.to_string())];
    if let Some(c) = code.map(str::trim).filter(|c| !c.is_empty()) {
        form.push(("code", c.to_string()));
    }
    let resp = http.post(api_url(base, "token/")?).header("Accept", "application/json").form(&form).send().await?;
    let status = resp.status().as_u16();
    let ok = resp.status().is_success();
    let text = resp.text().await.unwrap_or_default();
    if ok {
        let v: serde_json::Value = serde_json::from_str(&text).map_err(|_| PaperlessError::new(Kind::NotPaperless))?;
        return Ok(v.get("token").and_then(|t| t.as_str()).unwrap_or("").to_string());
    }
    let msg = server_message(&text);
    let m = msg.clone().unwrap_or_default().to_lowercase();
    Err(match status {
        400 if m.contains("mfa code is required") => PaperlessError::with(Kind::MfaRequired, None, Some(400)),
        400 if m.contains("invalid mfa") => PaperlessError::with(Kind::MfaInvalid, None, Some(400)),
        400 | 401 => PaperlessError::with(Kind::BadCredentials, msg, Some(status)),
        404 | 405 => PaperlessError::with(Kind::NotPaperless, None, Some(status)),
        _ => error_for(status, &text),
    }
    .into())
}

/// Signed-in request without an API version, so any Paperless answers; its version headers then say
/// which API versions it speaks (they're only sent to signed-in users).
async fn who_am_i(base: &str, token: &str, pins: &HashMap<String, String>) -> Result<Connected> {
    let http = http_client(base, pin_for(pins, base), super::Follow::Reads, 30);
    let url = api_url(base, "ui_settings/")?;
    let resp = http.get(url.clone()).header("Authorization", format!("Token {token}")).header("Accept", "application/json").send().await?;
    let status = resp.status().as_u16();
    let server_version = resp.headers().get("x-version").and_then(|v| v.to_str().ok()).map(str::to_string);
    let max = resp.headers().get("x-api-version").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u32>().ok());
    let ok = resp.status().is_success();
    let text = resp.text().await.unwrap_or_default();
    if status == 401 || status == 403 {
        return Err(PaperlessError::with(Kind::BadToken, server_message(&text), Some(status)).into());
    }
    if !ok {
        return Err(error_for(status, &text).into());
    }
    let max = max.ok_or_else(|| PaperlessError::new(Kind::NotPaperless))?;
    if max < MIN_API_VERSION {
        return Err(PaperlessError::with(Kind::TooOld, server_version, None).into());
    }
    let api_version = max.min(MAX_API_VERSION);
    // Read who we are again in the version we'll use: older servers default to an older format.
    let resp = http.get(url).header("Authorization", format!("Token {token}")).header("Accept", format!("application/json; version={api_version}")).send().await?;
    let status = resp.status().as_u16();
    let ok = resp.status().is_success();
    let text = resp.text().await.unwrap_or_default();
    if status == 406 {
        return Err(PaperlessError::with(Kind::TooOld, server_version, Some(406)).into());
    }
    if !ok {
        return Err(error_for(status, &text).into());
    }
    let settings: UiSettings = serde_json::from_str(&text).map_err(|_| PaperlessError::new(Kind::NotPaperless))?;
    Ok(Connected { base_url: base.to_string(), token: token.to_string(), api_version, server_version, settings })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(normalise_address("paperless.example.com").as_deref(), Some("https://paperless.example.com/"));
        assert_eq!(normalise_address("http://192.168.0.20:8000/api/").as_deref(), Some("http://192.168.0.20:8000/"));
        assert_eq!(normalise_address("example.com/paperless").as_deref(), Some("https://example.com/paperless/"));
        assert_eq!(normalise_address("  "), None);
    }
}
