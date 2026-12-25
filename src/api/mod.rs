// SPDX-License-Identifier: GPL-3.0-only
//! Talking to a Paperless-ngx server (PaperlessClient.kt, PaperlessException.kt): one client per server
//! and token, asking for an API version explicitly on every request. Nothing here logs: requests carry
//! the token, and responses carry document contents.
//!
//! The token only goes to the server's own address: a redirect that leaves the server (another host,
//! another port, or from https down to plain http) is refused before anything is sent there.

pub mod dial;
pub mod connect;
pub mod docs;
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
            Kind::Unreachable => t("Couldn't reach the server. Check the address, and that your phone can reach it (Wi-Fi, VPN)."),
            Kind::Tls => t("The secure connection failed, so nothing was sent. The server's certificate wasn't accepted."),
            Kind::CertChanged => t("The server's certificate has changed since you trusted it. Remove the server and add it again to check the new one."),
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

/// The error `e` as a PaperlessError: an answer the app understands, or a network failure.
pub fn classify(e: &anyhow::Error) -> PaperlessError {
    if let Some(p) = e.downcast_ref::<PaperlessError>() {
        return p.clone();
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

/// An HTTP client for `base` that trusts the system's certificates plus `pin`, and refuses redirects
/// that leave the server.
pub fn http_client(base: &str, pin: Option<String>, follow: bool, read_timeout: u64) -> reqwest::Client {
    let parsed = url::Url::parse(base).ok();
    let policy = if follow {
        reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() > 10 {
                return attempt.error(RedirectBlocked);
            }
            match &parsed {
                Some(b) if same_server(b, attempt.url()) => attempt.follow(),
                _ => attempt.error(RedirectBlocked),
            }
        })
    } else {
        reqwest::redirect::Policy::none()
    };
    reqwest::Client::builder()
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
}

pub type Query<'a> = &'a [(&'a str, String)];

impl Client {
    pub fn new(server_id: &str, base: &str, token: &str, api_version: u32, pin: Option<String>) -> Client {
        Client {
            base: base.to_string(),
            token: token.to_string(),
            api_version,
            server_id: server_id.to_string(),
            http: http_client(base, pin.clone(), true, 60),
            slow: http_client(base, pin, true, 600),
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

    fn accept(&self) -> String {
        format!("application/json; version={}", self.api_version)
    }

    /// A request with the token and the API version.
    pub fn request(&self, method: reqwest::Method, url: url::Url, slow: bool) -> reqwest::RequestBuilder {
        let c = if slow { &self.slow } else { &self.http };
        c.request(method, url).header("Authorization", format!("Token {}", self.token)).header("Accept", self.accept())
    }

    /// Sends `req` and parses a successful JSON answer, or turns an error answer into a PaperlessError.
    pub async fn execute(&self, req: reqwest::RequestBuilder) -> Result<Value> {
        let resp = req.send().await?;
        let code = resp.status().as_u16();
        let ok = resp.status().is_success();
        let text = resp.text().await?;
        if ok {
            if text.trim().is_empty() {
                return Ok(Value::Object(Default::default()));
            }
            return serde_json::from_str(&text).map_err(|_| PaperlessError::with(Kind::NotPaperless, None, Some(code)).into());
        }
        Err(error_for(code, &text).into())
    }

    pub async fn get(&self, path: &str, query: Query<'_>) -> Result<Value> {
        self.execute(self.request(reqwest::Method::GET, self.url(path, query), false)).await
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        self.execute(self.request(reqwest::Method::POST, self.url(path, &[]), false).json(body)).await
    }

    pub async fn patch(&self, path: &str, body: &Value) -> Result<Value> {
        self.execute(self.request(reqwest::Method::PATCH, self.url(path, &[]), false).json(body)).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value> {
        self.execute(self.request(reqwest::Method::DELETE, self.url(path, &[]), false)).await
    }

    /// Downloads `url` (an API URL) into `target`, reporting 0..1 to `progress`. Written to a ".part"
    /// file first and renamed when complete.
    pub async fn download(&self, url: url::Url, target: &std::path::Path, progress: impl Fn(f64) + Send) -> Result<()> {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;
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
