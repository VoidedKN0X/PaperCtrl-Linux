// SPDX-License-Identifier: GPL-3.0-only
//! Saved servers and the one in use (SessionManager.kt). The list is a JSON file in ~/.config/paperctrl;
//! each API token in it is AES-GCM encrypted with the credentials key from the keyring, and with the app
//! lock on also sealed with the lock's vault key first, so a locked app can't read it.
//!
//! Each server is reached on the address the user picked (main or home-network); the app never probes
//! addresses or switches between them on its own.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::api::Client;
use crate::api::connect::Connected;
use crate::data::{keys, lock};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Server {
    pub id: String,
    /// Main address, used anywhere (usually the HTTPS domain). Ends in "/".
    pub url: String,
    /// Optional home-network address. Only used while the user has picked it. Ends in "/".
    pub lan_url: Option<String>,
    /// True when the user picked the home-network address.
    pub use_lan: bool,
    pub username: String,
    pub display_name: String,
    pub user_id: i64,
    pub is_superuser: bool,
    /// API token, encrypted (see the module comment).
    pub token_enc: String,
    /// Certificates the user confirmed by fingerprint, by origin ("https://host:port" → SHA-256).
    pub pins: HashMap<String, String>,
    pub api_version: u32,
    pub server_version: Option<String>,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            id: String::new(),
            url: String::new(),
            lan_url: None,
            use_lan: false,
            username: String::new(),
            display_name: String::new(),
            user_id: 0,
            is_superuser: false,
            token_enc: String::new(),
            pins: HashMap::new(),
            api_version: crate::api::MAX_API_VERSION,
            server_version: None,
        }
    }
}

impl Server {
    pub fn host(&self) -> String {
        url::Url::parse(&self.url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_else(|| self.url.clone())
    }
    /// The address the user picked: the home-network one when chosen (and saved), otherwise the main one.
    pub fn active_url(&self) -> &str {
        match &self.lan_url {
            Some(l) if self.use_lan => l,
            _ => &self.url,
        }
    }
    pub fn uses_lan(&self) -> bool {
        self.use_lan && self.lan_url.is_some()
    }
    pub fn is_encrypted(address: &str) -> bool {
        address.to_lowercase().starts_with("https://")
    }
    /// The address without "https://" and the trailing "/", for showing.
    pub fn short(address: &str) -> String {
        address.split("://").nth(1).unwrap_or(address).trim_end_matches('/').to_string()
    }
    pub fn initials(&self) -> String {
        initials(&self.display_name)
    }
}

/// One or two letters for a profile picture.
pub fn initials(name: &str) -> String {
    let parts: Vec<&str> = name.split_whitespace().filter(|p| !p.is_empty()).collect();
    let s: String = match parts.len() {
        0 => "?".into(),
        1 => parts[0].chars().next().map(|c| c.to_string()).unwrap_or_default(),
        _ => format!("{}{}", parts[0].chars().next().unwrap_or(' '), parts[parts.len() - 1].chars().next().unwrap_or(' ')),
    };
    s.to_uppercase()
}

/// PaperCtrl is locked: its tokens are sealed with the app lock's key.
#[derive(Debug)]
pub struct Locked;
impl std::fmt::Display for Locked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PaperCtrl is locked")
    }
}
impl std::error::Error for Locked {}

static LIST: Mutex<Option<Vec<Server>>> = Mutex::new(None);
static ACTIVE: Mutex<Option<Session>> = Mutex::new(None);

/// The server in use and a client for the address the user picked for it.
#[derive(Clone)]
pub struct Session {
    pub server: Server,
    pub client: Client,
}

impl Session {
    pub fn via_lan(&self) -> bool {
        self.server.uses_lan()
    }
    pub fn address(&self) -> &str {
        &self.client.base
    }
}

fn path() -> std::path::PathBuf {
    crate::data::prefs::dir().join("servers.json")
}

fn read_list() -> Vec<Server> {
    std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn all() -> Vec<Server> {
    let mut g = LIST.lock().expect("servers");
    g.get_or_insert_with(read_list).clone()
}

pub fn by_id(id: &str) -> Option<Server> {
    all().into_iter().find(|s| s.id == id)
}

fn persist(list: &[Server]) {
    let p = path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(j) = serde_json::to_vec_pretty(list) {
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, j).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
    if let Ok(mut g) = LIST.lock() {
        *g = Some(list.to_vec());
    }
}

/// The token of `server`, or None while it's sealed by the app lock and the app is locked (or the
/// keyring can't open it any more).
pub fn token_of(server: &Server) -> Option<String> {
    let plain = keys::decrypt_secret(&server.token_enc);
    if plain.is_empty() {
        return None;
    }
    if lock::is_sealed(&plain) { lock::open(&plain) } else { Some(plain) }
}

/// Encrypts a token for saving: with the keyring key, and also with the app lock's key when it's on.
fn store_token(token: &str) -> anyhow::Result<String> {
    let inner = if lock::enabled() { lock::seal(token).ok_or(Locked)? } else { token.to_string() };
    keys::encrypt_secret(&inner)
}

/// True while the app lock keeps the tokens encrypted (locked, key wiped).
pub fn sealed_shut() -> bool {
    lock::enabled() && !lock::is_open()
}

fn client(server: &Server, token: &str) -> Client {
    let address = server.active_url();
    Client::new(&server.id, address, token, server.api_version, server.pins.get(&crate::api::origin_of(address)).cloned())
}

/// The session in use, opened again from the saved list when needed (after unlocking).
pub fn active() -> Option<Session> {
    if let Some(s) = ACTIVE.lock().ok().and_then(|a| a.clone()) {
        return Some(s);
    }
    let list = all();
    let want = crate::data::prefs::read().active_server;
    let server = list.iter().find(|s| s.id == want).or(list.first())?.clone();
    let token = token_of(&server)?;
    let s = Session { client: client(&server, &token), server };
    if let Ok(mut a) = ACTIVE.lock() {
        *a = Some(s.clone());
    }
    Some(s)
}

/// The active server (even while locked), without opening its token.
pub fn active_server() -> Option<Server> {
    let list = all();
    let want = crate::data::prefs::read().active_server;
    list.iter().find(|s| s.id == want).or(list.first()).cloned()
}

/// A client for server `id` on the address the user picked for it.
pub fn client_for(id: &str) -> Option<Client> {
    if let Some(s) = active().filter(|s| s.server.id == id) {
        return Some(s.client);
    }
    let s = by_id(id)?;
    let token = token_of(&s)?;
    Some(client(&s, &token))
}

/// Drops the open session (it's opened again on the next use).
pub fn reset_session() {
    if let Ok(mut a) = ACTIVE.lock() {
        *a = None;
    }
}

/// Saves a verified sign-in (replacing an earlier one for the same address and user) and makes it the
/// active server. `lan_url` and `pins` come from the setup screen, already verified.
pub fn save(c: &Connected, lan_url: Option<String>, pins: &HashMap<String, String>) -> anyhow::Result<Server> {
    let mut list = all();
    let user = &c.settings.user;
    let existing = list.iter().find(|s| s.url == c.base_url && s.username == user.username).cloned();
    let relevant: Vec<String> = [Some(c.base_url.clone()), lan_url.clone()].into_iter().flatten().map(|u| crate::api::origin_of(&u)).collect();
    let server = Server {
        id: existing.as_ref().map(|e| e.id.clone()).unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        url: c.base_url.clone(),
        use_lan: existing.as_ref().is_some_and(|e| e.use_lan && lan_url.is_some() && e.lan_url == lan_url),
        lan_url,
        username: user.username.clone(),
        display_name: user.display_name(),
        user_id: user.id,
        is_superuser: user.is_superuser,
        token_enc: store_token(&c.token)?,
        pins: pins.iter().filter(|(k, _)| relevant.contains(k)).map(|(k, v)| (k.clone(), v.clone())).collect(),
        api_version: c.api_version,
        server_version: c.server_version.clone(),
    };
    list.retain(|s| s.id != server.id);
    list.push(server.clone());
    persist(&list);
    crate::data::prefs::update(|p| p.active_server = server.id.clone());
    reset_session();
    changed();
    Ok(server)
}

pub fn switch_to(id: &str) {
    crate::data::prefs::update(|p| p.active_server = id.to_string());
    reset_session();
    changed();
}

/// Makes the home-network address (true) or the main address the one used for server `id`.
pub fn use_address(id: &str, lan: bool) {
    let mut list = all();
    let Some(s) = list.iter_mut().find(|s| s.id == id) else { return };
    if (lan && s.lan_url.is_none()) || s.use_lan == lan {
        return;
    }
    s.use_lan = lan;
    persist(&list);
    reset_session();
    changed();
}

/// Forgets a server and its token on this phone. The token itself stays valid on the server.
pub fn remove(id: &str) {
    let mut list = all();
    list.retain(|s| s.id != id);
    persist(&list);
    if crate::data::prefs::load().active_server == id {
        crate::data::prefs::update(|p| p.active_server = list.first().map(|s| s.id.clone()).unwrap_or_default());
    }
    reset_session();
    changed();
}

/// Refreshes the saved name, rights and version after the server reports them again.
pub fn refresh_details(id: &str, display_name: &str, is_superuser: bool, version: Option<String>) {
    let mut list = all();
    let Some(s) = list.iter_mut().find(|s| s.id == id) else { return };
    let before = s.clone();
    s.display_name = display_name.to_string();
    s.is_superuser = is_superuser;
    if version.is_some() {
        s.server_version = version;
    }
    if *s != before {
        let updated = s.clone();
        persist(&list);
        if let Ok(mut a) = ACTIVE.lock() {
            if let Some(x) = a.as_mut().filter(|x| x.server.id == id) {
                x.server = updated;
            }
        }
        changed();
    }
}

/// The app lock was turned on (or the app unlocked): seal every token that isn't sealed yet.
pub fn seal_tokens() -> anyhow::Result<()> {
    if !lock::enabled() || !lock::is_open() {
        return Ok(());
    }
    let mut list = all();
    let mut any = false;
    for s in list.iter_mut() {
        let inner = keys::decrypt_secret(&s.token_enc);
        if !inner.is_empty() && !lock::is_sealed(&inner) {
            s.token_enc = store_token(&inner)?;
            any = true;
        }
    }
    if any {
        persist(&list);
    }
    Ok(())
}

/// The app lock is being turned off (while unlocked): back to keyring-only encryption.
pub fn unseal_tokens() -> anyhow::Result<()> {
    let mut list = all();
    for s in list.iter_mut() {
        if let Some(t) = token_of(s) {
            s.token_enc = keys::encrypt_secret(&t)?;
        }
    }
    persist(&list);
    Ok(())
}

/// "Forgot PIN": every server goes, with its queue and caches.
pub fn remove_all() {
    persist(&[]);
    crate::data::prefs::update(|p| p.active_server.clear());
    reset_session();
    changed();
}

thread_local! {
    static WATCHERS: std::cell::RefCell<Vec<(gtk::glib::WeakRef<gtk::Widget>, std::rc::Rc<dyn Fn()>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Calls the watchers (main thread only).
pub fn changed() {
    let list: Vec<_> = WATCHERS
        .try_with(|w| {
            let mut w = w.borrow_mut();
            w.retain(|(r, _)| r.upgrade().is_some());
            w.iter().map(|(_, f)| f.clone()).collect()
        })
        .unwrap_or_default();
    for f in list {
        f();
    }
}

pub fn watch(owner: &impl gtk::prelude::IsA<gtk::Widget>, f: impl Fn() + 'static) {
    use gtk::prelude::*;
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    WATCHERS.with(|w| w.borrow_mut().push((weak, std::rc::Rc::new(f))));
}
