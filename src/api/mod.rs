// SPDX-License-Identifier: GPL-3.0-only
//! Talking to a Paperless-ngx server (PaperlessClient.kt, PaperlessException.kt): one client per server
//! and token, asking for an API version explicitly on every request. Nothing here logs: requests carry
//! the token, and responses carry document contents.
//!
//! The token only goes to the server's own address: a redirect that leaves the server (another host,
//! another port, or from https down to plain http) is refused before anything is sent there.

pub mod changes;
pub mod dial;
pub mod connect;
pub mod docs;
pub mod find_upload;
pub mod models;
pub mod tls;

use std::time::Duration;

use anyhow::Result;
use serde_json::Value;

use crate::i18n::{f, t};

pub const USER_AGENT: &str = concat!("PaperCtrl/", env!("CARGO_PKG_VERSION"), " (Linux)");

/// Lowest and highest Paperless-ngx REST API versions PaperCtrl is written against.
pub const MIN_API_VERSION: u32 = 9;
pub const MAX_API_VERSION: u32 = 10;

/// What went wrong talking to a Paperless-ngx server, in terms the UI can explain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Unreachable,
    Tls,
    CertChanged,
    BadCredentials,
    BadToken,
    MfaRequired,
    MfaInvalid,
    NotPaperless,
    ProxyLogin,
    TooOld,
    Forbidden,
    NotFound,
    Throttled,
    TooLarge,
    Server,
    Unexpected,
    CleartextBlocked,
    DifferentServer,
    TooManyRedirects,
    NoUploadTask,
    RedirectRefused,
    /// A change that would have gone on as a GET; the detail is the host.
    SentOn,
    /// A change went out and no answer came: it may have been carried out.
    NoAnswer,
}

/// An answer from (or about) the server that the app understands. `detail` is the server's own
/// message when it gave one; it never holds tokens, passwords or document contents.
#[derive(Clone, Debug)]
pub struct PaperlessError {
    pub kind: Kind,
    pub detail: Option<String>,
    pub code: Option<u16>,
}

impl PaperlessError {
    pub fn new(kind: Kind) -> Self {
        Self { kind, detail: None, code: None }
    }
    pub fn with(kind: Kind, detail: Option<String>, code: Option<u16>) -> Self {
        Self { kind, detail, code }
    }
    /// A sentence the user can act on (Errors.kt friendlyMessage).
    pub fn message(&self) -> String {
        let base = match self.kind {
            Kind::TooOld => return f("This server runs Paperless-ngx {v}, which is too old for PaperCtrl. Update it to a current version.", &[("v", &self.detail.clone().unwrap_or_else(|| "?".into()))]),
            Kind::ProxyLogin => return f("The address forwards to a sign-in page on {host} instead of to Paperless. If your reverse proxy protects Paperless with a login (Authelia, Authentik…), let the /api/ path through without it, or use the home-network address.", &[("host", &self.detail.clone().unwrap_or_else(|| "?".into()))]),
            Kind::SentOn => return f("The server sent this change on to another address ({host}), so it wasn't carried out. Check the server address in PaperCtrl.", &[("host", &self.detail.clone().unwrap_or_else(|| "?".into()))]),
            Kind::Unreachable => t("Couldn't reach the server. Check the address, and that your phone can reach it (Wi-Fi, VPN)."),
            Kind::Tls => t("The secure connection failed, so nothing was sent. The server's certificate wasn't accepted."),
            Kind::CertChanged => t("The server's certificate has changed since you trusted it. Remove the server and add it again to check the new one."),
            Kind::NoAnswer => t("The server didn't answer, so it isn't known whether this was done. Check first before you do it again."),
            Kind::BadCredentials => t("Wrong username or password."),
            Kind::BadToken => t("The server didn't accept the token. It may have been deleted or replaced; sign in again."),
            Kind::MfaRequired => t("This account uses two-factor authentication. Enter the code from your authenticator app."),
            Kind::MfaInvalid => t("That authentication code wasn't right. Codes change every 30 seconds; try the current one."),
            Kind::NotPaperless => t("Something answered at this address, but not Paperless-ngx's API. Check the address; if Paperless runs under a sub-path, include it (for example example.com/paperless)."),
            Kind::Forbidden => t("Your account isn't allowed to do this on the server."),
            Kind::NotFound => t("It's no longer on the server."),
            Kind::Throttled => t("Too many attempts. Wait a minute and try again."),
            Kind::TooLarge => t("The file is too large for the server. If Paperless runs behind a reverse proxy, raise its upload limit (client_max_body_size in Nginx)."),
            Kind::Server => t("The server ran into a problem. Check its logs."),
            Kind::Unexpected => t("Something unexpected went wrong."),
            Kind::CleartextBlocked => t("Blocked an unencrypted (HTTP) connection the server redirected to."),
            Kind::DifferentServer => t("This address leads to a different Paperless server."),
            Kind::TooManyRedirects => t("This address keeps redirecting, so Paperless-ngx couldn't be reached. Check the address."),
            Kind::NoUploadTask => t("The server didn't return a task for the upload."),
            Kind::RedirectRefused => t("The server redirected this request to another server, so PaperCtrl didn't send it on. Check the server address."),
        };
        let show = matches!(self.kind, Kind::BadCredentials | Kind::Forbidden | Kind::Server | Kind::Unexpected | Kind::Tls | Kind::NotPaperless);
        match &self.detail {
            Some(d) if show => format!("{base}\n\n{d}"),
            _ => base.to_string(),
        }
    }
}

impl std::fmt::Display for PaperlessError {
    fn fmt(&self, fm: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(fm, "{:?}", self.kind)
    }
}
impl std::error::Error for PaperlessError {}

/// A request was redirected to another address; it was stopped before anything was sent there.
#[derive(Debug)]
pub struct RedirectBlocked;
impl std::fmt::Display for RedirectBlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("redirect to another host blocked")
    }
}
impl std::error::Error for RedirectBlocked {}

/// A change was answered with 301, 302 or 303: it would have gone on as a GET (to this host), and the "200 OK" of
/// that would only say that the page is there.
#[derive(Debug)]
pub struct SentOn(String);
impl std::fmt::Display for SentOn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "change sent on to {}", self.0)
    }
}
impl std::error::Error for SentOn {}

/// An error of sending. A redirect that was refused is an answer of the server, so nothing tries again by itself.
fn not_sent(e: reqwest::Error) -> anyhow::Error {
    let e = anyhow::Error::from(e);
    let c = classify(&e);
    if matches!(c.kind, Kind::SentOn | Kind::RedirectRefused) { c.into() } else { e }
}

/// What a failed change means: only a connection that couldn't be made says that it wasn't carried out.
fn of_change(e: anyhow::Error) -> anyhow::Error {
    let unknown = e.downcast_ref::<reqwest::Error>().is_some_and(|e| !e.is_connect() && !e.is_redirect() && !e.is_builder());
    if unknown { PaperlessError::new(Kind::NoAnswer).into() } else { e }
}

/// The error `e` as a PaperlessError: an answer the app understands, or a network failure.
pub fn classify(e: &anyhow::Error) -> PaperlessError {
    if let Some(p) = e.downcast_ref::<PaperlessError>() {
        return p.clone();
    }
    if let Some(SentOn(host)) = e.chain().find_map(|c| c.downcast_ref::<SentOn>()) {
        return PaperlessError::with(Kind::SentOn, Some(host.clone()), None);
    }
    let text: String = e.chain().map(|c| c.to_string()).collect::<Vec<_>>().join(" | ");
    if e.chain().any(|c| c.downcast_ref::<RedirectBlocked>().is_some()) || text.contains("redirect to another host blocked") {
        return PaperlessError::new(Kind::RedirectRefused);
    }
    if text.contains(tls::PIN_MISMATCH) {
        return PaperlessError::new(Kind::CertChanged);
    }
    if is_tls(e) {
        return PaperlessError::with(Kind::Tls, None, None);
    }
    PaperlessError::new(Kind::Unreachable)
}

/// True when `e` (or a cause) is a TLS handshake or certificate failure rather than a network one.
pub fn is_tls(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        if c.downcast_ref::<rustls::Error>().is_some() {
            return true;
        }
        let s = c.to_string().to_lowercase();
        s.contains("certificate") || s.contains("tls handshake") || s.contains("invalid peer") || s.contains("unknownissuer") || s.contains("unknown issuer")
    })
}

/// Network failures that mean "couldn't reach the server" (as opposed to an answer from it).
pub fn is_unreachable(e: &anyhow::Error) -> bool {
    e.downcast_ref::<PaperlessError>().is_none() && !is_tls(e) && e.chain().any(|c| c.downcast_ref::<reqwest::Error>().is_some() || c.downcast_ref::<std::io::Error>().is_some())
}

/// The failure `e` in plain words.
pub fn humanize(e: &anyhow::Error) -> String {
    if let Some(m) = e.downcast_ref::<crate::ui::util::Message>() {
        return m.0.clone();
    }
    if e.downcast_ref::<crate::data::servers::Locked>().is_some() {
        return t("PaperCtrl is locked. Unlock it and try again.").into();
    }
    if let Some(n) = e.downcast_ref::<crate::data::servers::NotSaved>() {
        return n.to_string();
    }
    classify(e).message()
}

/// Paperless (Django REST framework) explains errors as {"detail": "…"}, {"non_field_errors": […]}
/// or {"field": ["…"]}. Picks the first readable sentence; HTML error pages give nothing.
pub fn server_message(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    fn first(v: &Value) -> Option<String> {
        match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            Value::Array(a) => a.iter().find_map(first),
            Value::Object(o) => o
                .get("detail")
                .and_then(first)
                .or_else(|| o.get("non_field_errors").and_then(first))
                .or_else(|| o.iter().find_map(|(k, v)| first(v).map(|m| if k == "error" { m } else { format!("{k}: {m}") }))),
            Value::Null => None,
        }
    }
    first(&v).map(|s| s.chars().take(300).collect())
}

pub fn error_for(code: u16, body: &str) -> PaperlessError {
    let detail = server_message(body);
    let kind = match code {
        // A proxy's or the Wi-Fi's page: Paperless says it in JSON.
        401 | 403 if body.trim_start().starts_with('<') => Kind::NotPaperless,
        401 => Kind::BadToken,
        403 => Kind::Forbidden,
        404 => Kind::NotFound,
        406 => Kind::TooOld,
        413 => Kind::TooLarge,
        429 => Kind::Throttled,
        500..=599 => Kind::Server,
        _ => Kind::Unexpected,
    };
    PaperlessError::with(kind, detail, Some(code))
}

/// Paperless itself refuses the token: it says why in JSON ({"detail": ...}). A 401 of something in between doesn't
/// count: the token may be good.
fn refusal(code: u16, body: &str) -> bool {
    code == 401 && serde_json::from_str::<Value>(body).is_ok_and(|v| v.get("detail").is_some())
}

/// True when `url` is the server at `base`: same host and port, or an http → https upgrade on the
/// same host. Never https → http.
pub fn same_server(base: &url::Url, url: &url::Url) -> bool {
    let (Some(bh), Some(uh)) = (base.host_str(), url.host_str()) else { return false };
    if !bh.eq_ignore_ascii_case(uh) {
        return false;
    }
    let base_https = base.scheme() == "https";
    let url_https = url.scheme() == "https";
    if base_https && !url_https {
        return false;
    }
    url.port_or_known_default() == base.port_or_known_default() || (!base_https && url_https)
}

/// Which redirects a client follows, on the same server.
#[derive(Clone, Copy, PartialEq)]
pub enum Follow {
    Nothing,
    /// For what is read (GET).
    Reads,
    /// For everything else: only 307 and 308, which keep the change.
    Changes,
}

/// An HTTP client for `base` that trusts the system's certificates plus `pin`, and refuses redirects
/// that leave the server.
pub fn http_client(base: &str, pin: Option<String>, follow: Follow, read_timeout: u64) -> reqwest::Client {
    let parsed = url::Url::parse(base).ok();
    let policy = if follow != Follow::Nothing {
        reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() > 10 {
                return attempt.error(RedirectBlocked);
            }
            match &parsed {
                Some(b) if same_server(b, attempt.url()) => {
                    if follow == Follow::Changes && !matches!(attempt.status().as_u16(), 307 | 308) {
                        let host = attempt.url().host_str().unwrap_or("").to_string();
                        return attempt.error(SentOn(host));
                    }
                    attempt.follow()
                }
                _ => attempt.error(RedirectBlocked),
            }
        })
    } else {
        reqwest::redirect::Policy::none()
    };
    reqwest::Client::builder()
        // (No Referer: after a redirect it would give the full address here to the other server.)
        .referer(false)
        .use_preconfigured_tls(tls::client_config(pin))
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(read_timeout))
        .redirect(policy)
        .build()
        .expect("http client")
}

/// "scheme://host:port", the key under which a pinned certificate is saved.
pub fn origin_of(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(u) => format!("{}://{}:{}", u.scheme(), u.host_str().unwrap_or("").to_lowercase(), u.port_or_known_default().unwrap_or(0)),
        Err(_) => url.to_string(),
    }
}

/// One Paperless-ngx server with one token. `base` ends in "/" and may include a path prefix.
#[derive(Clone)]
pub struct Client {
    pub base: String,
    token: String,
    pub api_version: u32,
    pub server_id: String,
    http: reqwest::Client,
    slow: reqwest::Client,
    changes: reqwest::Client,
    slow_changes: reqwest::Client,
    /// How far the server's clock is before the phone's, in seconds, by its last answer.
    ahead: std::sync::Arc<std::sync::Mutex<Option<i64>>>,
    /// Of a saved server ([Client::saved]).
    sign_in: Option<std::sync::Arc<SignIn>>,
}

/// What the server said to a saved token.
#[derive(Default)]
struct SignIn {
    /// The token as it stands in the file (refused.rs).
    stored: String,
    /// When it was taken last, and how often a request that went ahead ended.
    said: std::sync::Mutex<(Option<std::time::Instant>, u32)>,
    ahead: tokio::sync::Mutex<()>,
}

pub type Query<'a> = &'a [(&'a str, String)];

impl Client {
    pub fn new(server_id: &str, base: &str, token: &str, api_version: u32, pin: Option<String>) -> Client {
        Client {
            base: base.to_string(),
            token: token.to_string(),
            api_version,
            server_id: server_id.to_string(),
            http: http_client(base, pin.clone(), Follow::Reads, 60),
            slow: http_client(base, pin.clone(), Follow::Reads, 600),
            changes: http_client(base, pin.clone(), Follow::Changes, 60),
            slow_changes: http_client(base, pin, Follow::Changes, 600),
            ahead: Default::default(),
            sign_in: None,
        }
    }

    /// With the saved token as it stands in the file.
    pub fn saved(self, stored: &str) -> Client {
        Client { sign_in: Some(std::sync::Arc::new(SignIn { stored: stored.into(), ..Default::default() })), ..self }
    }

    /// The server refused exactly this token before: it isn't sent again by itself.
    fn known_refused(&self) -> Result<()> {
        match &self.sign_in {
            Some(s) if crate::refused::is(&self.server_id, &s.stored) => Err(PaperlessError::with(Kind::BadToken, None, Some(401)).into()),
            _ => Ok(()),
        }
    }

    /// Before a request. When the token wasn't taken lately, one question goes ahead (while the guard lives) and the others
    /// wait for its answer: a wrong one goes out once. (Nobody waits for a change or a long one.)
    async fn turn(&self, waits: bool) -> Result<Option<tokio::sync::MutexGuard<'_, ()>>> {
        self.known_refused()?;
        let Some(s) = self.sign_in.as_ref().filter(|_| waits) else { return Ok(None) };
        let said = || *s.said.lock().unwrap_or_else(|e| e.into_inner());
        let before = said();
        if before.0.is_some_and(|t| t.elapsed().as_secs() < 60) {
            return Ok(None);
        }
        let ahead = s.ahead.lock().await;
        self.known_refused()?;
        // (Taken, or not reached: nobody waits for that one by one.)
        Ok(if said().1 != before.1 { None } else { Some(ahead) })
    }

    /// The server answered with `code`, or not at all.
    fn told(&self, code: Option<u16>, body: &str) {
        let Some(s) = &self.sign_in else { return };
        let ok = code.is_some_and(|c| (200..300).contains(&c)) && !body.trim_start().starts_with('<');
        let first = {
            let mut said = s.said.lock().unwrap_or_else(|e| e.into_inner());
            said.1 += 1;
            if ok { said.0.replace(std::time::Instant::now()).is_none() } else { false }
        };
        if first {
            crate::refused::forget(&self.server_id);
        } else if code.is_some_and(|c| refusal(c, body)) && self.known_refused().is_ok() {
            s.said.lock().unwrap_or_else(|e| e.into_inner()).0 = None;
            crate::refused::remember(&self.server_id, &s.stored);
            crate::notify::post_refused();
        }
    }

    /// Resolves an API path such as "documents/" under /api/.
    pub fn url(&self, path: &str, query: Query) -> url::Url {
        let mut u = url::Url::parse(&self.base).and_then(|b| b.join(&format!("api/{path}"))).unwrap_or_else(|_| url::Url::parse("http://invalid/").expect("url"));
        if !query.is_empty() {
            let mut q = u.query_pairs_mut();
            for (k, v) in query {
                q.append_pair(k, v);
            }
        }
        u
    }

    pub fn server_ahead(&self) -> Option<i64> {
        self.ahead.lock().ok().and_then(|a| *a)
    }

    fn accept(&self) -> String {
        format!("application/json; version={}", self.api_version)
    }

    /// A request with the token and the API version.
    pub fn request(&self, method: reqwest::Method, url: url::Url, slow: bool) -> reqwest::RequestBuilder {
        let c = match (method == reqwest::Method::GET, slow) {
            (true, false) => &self.http,
            (true, true) => &self.slow,
            (false, false) => &self.changes,
            (false, true) => &self.slow_changes,
        };
        c.request(method, url).header("Authorization", format!("Token {}", self.token)).header("Accept", self.accept())
    }

    /// Sends `req` and parses a successful JSON answer, or turns an error answer into a PaperlessError.
    pub async fn execute(&self, req: reqwest::RequestBuilder) -> Result<Value> {
        self.known_refused()?;
        self.answered(req).await
    }

    async fn answered(&self, req: reqwest::RequestBuilder) -> Result<Value> {
        let resp = req.send().await.map_err(|e| {
            self.told(None, "");
            not_sent(e)
        })?;
        let code = resp.status().as_u16();
        let ok = resp.status().is_success();
        if let Ok(mut a) = self.ahead.lock() {
            *a = resp.headers().get("date").and_then(|d| d.to_str().ok()).and_then(find_upload::http_date).map(|d| d - crate::fmt::now());
        }
        let text = resp.text().await?;
        self.told(Some(code), &text);
        if ok {
            if text.trim().is_empty() {
                return Ok(Value::Object(Default::default()));
            }
            return serde_json::from_str(&text).map_err(|_| PaperlessError::with(Kind::NotPaperless, None, Some(code)).into());
        }
        Err(error_for(code, &text).into())
    }

    /// [execute] for a change. (The upload queue has its own way: it asks Paperless whether the file is there.)
    pub async fn change(&self, req: reqwest::RequestBuilder) -> Result<Value> {
        self.execute(req).await.map_err(of_change)
    }

    pub async fn get(&self, path: &str, query: Query<'_>) -> Result<Value> {
        let _ahead = self.turn(true).await?;
        self.answered(self.request(reqwest::Method::GET, self.url(path, query), false)).await
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        self.change(self.request(reqwest::Method::POST, self.url(path, &[]), false).json(body)).await
    }

    pub async fn patch(&self, path: &str, body: &Value) -> Result<Value> {
        self.change(self.request(reqwest::Method::PATCH, self.url(path, &[]), false).json(body)).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value> {
        self.change(self.request(reqwest::Method::DELETE, self.url(path, &[]), false)).await
    }

    /// Downloads `url` (an API URL) into `target`, reporting 0..1 to `progress`. Written to a ".part"
    /// file first and renamed when complete.
    pub async fn download(&self, url: url::Url, target: &std::path::Path, progress: impl Fn(f64) + Send) -> Result<()> {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;
        self.known_refused()?;
        let resp = self.slow.get(url).header("Authorization", format!("Token {}", self.token)).header("Accept", "*/*").send().await?;
        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            return Err(error_for(code, &body).into());
        }
        let total = resp.content_length().unwrap_or(0);
        if let Some(d) = target.parent() {
            tokio::fs::create_dir_all(d).await?;
        }
        let part = target.with_extension("part");
        let mut file = tokio::fs::File::create(&part).await?;
        let mut done = 0u64;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            file.write_all(&chunk).await?;
            done += chunk.len() as u64;
            if total > 0 {
                progress(done as f64 / total as f64);
            }
        }
        file.flush().await?;
        drop(file);
        tokio::fs::rename(&part, target).await?;
        Ok(())
    }

    /// GET of raw bytes (thumbnails), with the token.
    pub async fn bytes(&self, path: &str, query: Query<'_>) -> Result<Vec<u8>> {
        self.known_refused()?;
        let resp = self.http.get(self.url(path, query)).header("Authorization", format!("Token {}", self.token)).header("Accept", "*/*").send().await?;
        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            return Err(error_for(code, "").into());
        }
        Ok(resp.bytes().await?.to_vec())
    }

    /// The document page in the Paperless web app.
    pub fn web_url(&self, id: i64) -> String {
        format!("{}documents/{id}/details", self.base)
    }

    pub fn share_url(&self, slug: &str) -> String {
        format!("{}share/{slug}", self.base)
    }
}

#[cfg(test)]
mod no_answer_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[tokio::test]
    async fn a_change_without_an_answer_is_unknown_and_goes_out_once() {
        use std::io::{Read, Write};
        // (Nothing at all, and an answer that breaks off.)
        for answer in ["", "HTTP/1.1 200 OK\r\nContent-Length: 90\r\n\r\n{\"id\""] {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let (at, n) = (l.local_addr().unwrap(), Arc::new(AtomicU32::new(0)));
            let n2 = n.clone();
            std::thread::spawn(move || {
                for mut c in l.incoming().flatten() {
                    let (mut all, mut b) = (Vec::<u8>::new(), [0u8; 4096]);
                    while !all.windows(4).any(|w| w == b"\r\n\r\n") {
                        match c.read(&mut b) {
                            Ok(k @ 1..) => all.extend(&b[..k]),
                            _ => break,
                        }
                    }
                    n2.fetch_add(1, Ordering::SeqCst);
                    let _ = c.write_all(answer.as_bytes());
                }
            });
            let c = Client::new("s", &format!("http://{at}/"), "t", 9, None);
            for e in [c.post("trash/", &Value::Null).await, c.delete("documents/1/").await] {
                assert_eq!(classify(&e.unwrap_err()).kind, Kind::NoAnswer, "{answer}");
            }
            assert_eq!(n.load(Ordering::SeqCst), 2);
            assert_eq!(classify(&c.get("documents/", &[]).await.unwrap_err()).kind, Kind::Unreachable);
        }
        // Nobody there: it never went out.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let c = Client::new("s", &format!("http://{closed}/"), "t", 9, None);
        assert_eq!(classify(&c.delete("documents/1/").await.unwrap_err()).kind, Kind::Unreachable);
    }
}

#[cfg(test)]
mod redirect_tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A server on this computer that sends "/api/old" on to "/api/new" with `status` and says yes there; and the
    /// requests it got.
    fn moved(status: u16) -> (Client, Arc<Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (at, seen) = (l.local_addr().unwrap(), Arc::new(Mutex::new(vec![])));
        let log = seen.clone();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut b = [0u8; 4096];
                let n = c.read(&mut b).unwrap_or(0);
                let line = String::from_utf8_lossy(&b[..n]).lines().next().unwrap_or("").replace(" HTTP/1.1", "");
                let head = if line.ends_with("/old") { format!("{status} Moved\r\nLocation: /api/new") } else { "200 OK".into() };
                log.lock().unwrap().push(line);
                let _ = write!(c, "HTTP/1.1 {head}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        (Client::new("s", &format!("http://{at}/"), "t", 9, None), seen)
    }

    #[tokio::test]
    async fn a_change_that_would_go_on_as_a_get_isnt_done() {
        use reqwest::Method;
        for status in [301, 302, 303] {
            for (m, slow) in [(Method::DELETE, false), (Method::POST, false), (Method::POST, true), (Method::PATCH, false)] {
                let (c, seen) = moved(status);
                let e = c.execute(c.request(m.clone(), c.url("old", &[]), slow)).await.unwrap_err();
                assert_eq!(classify(&e).kind, Kind::SentOn, "{status} {m}: {e:?}");
                assert!(humanize(&e).contains("(127.0.0.1), so it wasn't carried out"));
                // The queue doesn't take it for a server that is away, which it would try again by itself.
                assert!(!is_unreachable(&e));
                // Sent once, and nothing went on.
                assert_eq!(*seen.lock().unwrap(), [format!("{m} /api/old")]);
            }
        }
        // With 307 and 308 the change itself goes on, and what is only read may always go on.
        for (status, m) in [(307, Method::DELETE), (308, Method::POST), (302, Method::GET)] {
            let (c, seen) = moved(status);
            assert!(c.execute(c.request(m.clone(), c.url("old", &[]), false)).await.is_ok());
            assert_eq!(*seen.lock().unwrap(), [format!("{m} /api/old"), format!("{m} /api/new")]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_paperless_refuses() {
        assert!(refusal(401, r#"{"detail": "Invalid token."}"#));
        for body in ["", "Unauthorized", "<html>401</html>", r#"{"error": "sign in to the Wi-Fi"}"#, r#""detail""#] {
            assert!(!refusal(401, body), "{body}");
        }
        assert!(!refusal(403, r#"{"detail": "You do not have permission to perform this action."}"#));
    }
}
