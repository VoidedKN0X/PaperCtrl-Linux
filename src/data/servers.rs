// SPDX-License-Identifier: GPL-3.0-only
//! Saved servers and the one in use (SessionManager.kt). The list is a JSON file in ~/.config/paperctrl;
//! each API token in it is AES-GCM encrypted with the credentials key from the keyring, and with the app
//! lock on also sealed with the lock's vault key first, so a locked app can't read it.
//!
//! Each server is reached on the address the user picked (main or home-network); the app never probes
//! addresses or switches between them on its own.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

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
}

pub fn path() -> std::path::PathBuf {
    crate::data::prefs::dir().join("servers.json")
}

fn read_list() -> Vec<Server> {
    usable(crate::intact::load(&path()))
}

/// Of a damaged row there may be too little left to be a server.
fn usable(mut list: Vec<Server>) -> Vec<Server> {
    list.retain(|s| !s.id.is_empty() && !s.url.is_empty());
    list
}

pub fn all() -> Vec<Server> {
    let mut g = LIST.lock().expect("servers");
    g.get_or_insert_with(read_list).clone()
}

pub fn by_id(id: &str) -> Option<Server> {
    all().into_iter().find(|s| s.id == id)
}

/// It couldn't be written down (a full phone): what is on the phone is as it was.
#[derive(Debug)]
pub struct NotSaved;
impl std::fmt::Display for NotSaved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(crate::i18n::t("This couldn't be saved. Is this phone's storage full?"))
    }
}
impl std::error::Error for NotSaved {}

fn write_list(path: &std::path::Path, list: &[Server]) -> Result<(), NotSaved> {
    let j = serde_json::to_vec_pretty(list).map_err(|_| NotSaved)?;
    crate::intact::write(path, &j).map_err(|_| NotSaved)
}

/// Saves the list. Err: it isn't on the phone, and the list in use is as it was too.
fn persist(list: &[Server]) -> Result<(), NotSaved> {
    write_list(&path(), list)?;
    if let Ok(mut g) = LIST.lock() {
        *g = Some(list.to_vec());
    }
    Ok(())
}

/// The token of `server`, or None while it's sealed by the app lock and the app is locked (or the
/// keyring can't open it any more).
pub fn token_of(server: &Server) -> Option<String> {
    // (Not even asked for: a keyring that doesn't answer would hold up the window, and its lock page.)
    if sealed_shut() {
        return None;
    }
    let plain = keys::decrypt_secret(&server.token_enc);
    if plain.is_empty() {
        return None;
    }
    if lock::is_sealed(&plain) { lock::open(&plain) } else { Some(plain) }
}

pub const DAMAGED: &str = "This sign-in can't be read any more. Sign in again.";
const SILENT: &str = "This phone's keyring doesn't answer, so the saved sign-in can't be read now. Try again in a moment.";

/// Why the saved token of `server` can't be used although PaperCtrl isn't locked, in words. None: it can, or it is locked.
pub fn unread(server: &Server) -> Option<&'static str> {
    let at = lock::locks();
    if sealed_shut() || token_of(server).is_some() {
        return None;
    }
    let key = keys::find(keys::CREDENTIALS, false);
    // (Locked while it was tried: that is the reason then.)
    if sealed_shut() || lock::locks() != at {
        return None;
    }
    Some(crate::i18n::t(if matches!(key, Err(keys::NoAnswer::Silent)) { SILENT } else { DAMAGED }))
}

/// [unread] of the server in use.
pub fn active_unread() -> Option<&'static str> {
    if active().is_some() {
        return None;
    }
    unread(&active_server()?)
}

/// The app lock is being turned off: nothing may be sealed with it any more, as its key goes in a moment.
static LEAVING: AtomicBool = AtomicBool::new(false);

/// [LEAVING] for as long as this lives. Made on the main thread, as every sign-in is saved there: one saved meanwhile is
/// stored without the lock too.
pub struct Leaving;

impl Leaving {
    pub fn new() -> Leaving {
        LEAVING.store(true, SeqCst);
        Leaving
    }
}

impl Drop for Leaving {
    fn drop(&mut self) {
        LEAVING.store(false, SeqCst);
    }
}

/// Whether a token saved now is sealed.
fn seal_now() -> bool {
    lock::enabled() && !LEAVING.load(SeqCst)
}

/// Encrypts a token for saving: with the keyring key, and also with the app lock's key when it's on.
fn store_token(token: &str) -> anyhow::Result<String> {
    let inner = if seal_now() { lock::seal(token).ok_or(Locked)? } else { token.to_string() };
    keys::encrypt_secret(&inner)
}

/// True while the app lock keeps the tokens encrypted (locked, key wiped).
pub fn sealed_shut() -> bool {
    lock::enabled() && !lock::is_open()
}

fn client(server: &Server, token: &str) -> Client {
    let address = server.active_url();
    Client::new(&server.id, address, token, server.api_version, server.pins.get(&crate::api::origin_of(address)).cloned()).saved(&server.token_enc)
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
    persist(&list)?;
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
pub fn use_address(id: &str, lan: bool) -> Result<(), NotSaved> {
    let mut list = all();
    let Some(s) = list.iter_mut().find(|s| s.id == id) else { return Ok(()) };
    if (lan && s.lan_url.is_none()) || s.use_lan == lan {
        return Ok(());
    }
    s.use_lan = lan;
    persist(&list)?;
    reset_session();
    changed();
    Ok(())
}

/// Forgets a server and its token on this phone. The token itself stays valid on the server. Err: it is still
/// here, and would be back at the next start.
pub fn remove(id: &str) -> Result<(), NotSaved> {
    let mut list = all();
    list.retain(|s| s.id != id);
    persist(&list)?;
    if list.is_empty() {
        // (Copies of a damaged list hold sign-ins too.)
        crate::intact::forget(&crate::data::prefs::dir());
    }
    crate::refused::forget(id);
    if crate::data::prefs::load().active_server == id {
        crate::data::prefs::update(|p| p.active_server = list.first().map(|s| s.id.clone()).unwrap_or_default());
    }
    reset_session();
    changed();
    Ok(())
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
        // (Asked again at the next start.)
        let _ = persist(&list);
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
    if !seal_now() || !lock::is_open() {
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
        persist(&list)?;
    }
    Ok(())
}

/// Whether a saved login can still only be read with the lock's key.
pub fn needs_lock() -> bool {
    read_list().iter().any(|s| lock::needs_key(&keys::decrypt_secret(&s.token_enc)))
}

/// The app lock is being turned off (while unlocked): back to keyring-only encryption.
pub fn unseal_tokens() -> anyhow::Result<()> {
    let mut list = all();
    for s in list.iter_mut() {
        if let Some(t) = token_of(s) {
            s.token_enc = keys::encrypt_secret(&t)?;
        }
    }
    persist(&list)?;
    Ok(())
}

thread_local! {
    static WATCHERS: std::cell::RefCell<Vec<(gtk::glib::WeakRef<gtk::Widget>, std::rc::Weak<dyn Fn()>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Calls the watchers (main thread only).
pub fn changed() {
    let list: Vec<_> = WATCHERS
        .try_with(|w| {
            let mut w = w.borrow_mut();
            w.retain(|(r, f)| r.upgrade().is_some() && f.strong_count() > 0);
            w.iter().filter_map(|(_, f)| f.upgrade()).collect()
        })
        .unwrap_or_default();
    for f in list {
        f();
    }
}

pub fn watch(owner: &impl gtk::prelude::IsA<gtk::Widget>, f: impl Fn() + 'static) {
    use gtk::prelude::*;
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    WATCHERS.with(|w| w.borrow_mut().push((weak, crate::ui::release::tie(owner, std::rc::Rc::new(f) as std::rc::Rc<dyn Fn()>))));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Turning the lock off: a token stored meanwhile isn't left behind sealed with a key that goes.
    #[test]
    fn a_token_saved_while_the_lock_goes_off_stays_readable() {
        let _one = lock::ONE.lock().unwrap_or_else(|e| e.into_inner());
        keys::remember(keys::CREDENTIALS, [3; 32]);
        lock::on_with([5; 32]);
        let plain = |e: &str| keys::decrypt_secret(e);
        let sealed = |e: &str| lock::is_sealed(&plain(e));
        let save = || store_token("first").unwrap();
        assert!(sealed(&save()));
        let leaving = Leaving::new();
        let e = save();
        assert!(!sealed(&e) && lock::enabled());
        // It stays on: sealed again.
        drop(leaving);
        assert!(sealed(&save()));
        assert!(lock::off_now() && !sealed(&save()));
        assert_eq!(plain(&e), "first");
    }

    /// The build machine runs the tests as root, whom a folder without write permission doesn't stop.
    fn not_as_root() {
        unsafe extern "C" {
            fn setfsuid(uid: u32) -> i32;
        }
        unsafe { setfsuid(65534) };
    }

    #[test]
    fn a_list_that_is_not_written_says_so() {
        not_as_root();
        let d = std::env::temp_dir().join(format!("paperctrl-servers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("servers.json");
        let two = [Server { id: "a".into(), ..Default::default() }, Server { id: "b".into(), ..Default::default() }];
        write_list(&f, &two).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o500)).unwrap();
        assert!(std::fs::write(d.join("x"), "x").is_err(), "the write has to fail for this test");
        assert!(write_list(&f, &two[..1]).is_err());
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(crate::intact::load::<Vec<Server>>(&f), two);
        write_list(&f, &two[..1]).unwrap();
        assert_eq!(crate::intact::load::<Vec<Server>>(&f), two[..1]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Of a damaged row there is nothing left that could be shown or taken for the server in use.
    #[test]
    fn a_damaged_row_is_no_server() {
        let l: Vec<Server> = vec![serde_json::from_str("{}").unwrap(), Server { id: "a".into(), url: "https://example.org/".into(), ..Default::default() }];
        assert_eq!(usable(l).iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["a"]);
    }

    #[test]
    fn a_server_that_can_not_be_removed_stays() {
        assert!(path().starts_with(std::env::temp_dir()), "only in a test folder");
        std::fs::create_dir_all(path().parent().unwrap()).unwrap();
        persist(&[Server { id: "a".into(), ..Default::default() }]).unwrap();
        // (Something in the way that nobody can write over.)
        std::fs::remove_file(path()).unwrap();
        std::fs::create_dir(path()).unwrap();
        assert!(remove("a").is_err());
        assert!(by_id("a").is_some());
        std::fs::remove_dir(path()).unwrap();
        assert!(remove("a").is_ok());
        assert!(by_id("a").is_none());
    }
}
