// SPDX-License-Identifier: GPL-3.0-only
//! The persistent upload queue (UploadQueue.kt, UploadWorker.kt). Items and their files survive app
//! restarts; uploads run in the app's own process (also in the background with the window closed, and
//! from login when something is waiting), wait for the server to be reachable and resume on their own.
//!
//! The list (`queue.json`) and each waiting file of at most 16 MB are sealed with the data key
//! (data/sealed.rs). A sealed list that can't be opened turns `unreadable` on: nothing is written,
//! deleted or uploaded then, until it can be opened again or is set aside.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::api::models::{TaskState, UploadMeta};
use crate::api::find_upload::{self, Arrived};
use crate::api::{Kind, PaperlessError};
use crate::data::{sealed, servers};
use crate::i18n::{f, t};
use crate::intact;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Status {
    Waiting,
    Uploading,
    Consuming,
    Done,
    Failed,
}

/// One file on its way to Paperless. Its payload lives in app-private storage until it's consumed.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub server_id: String,
    /// File name sent to Paperless (and its title when none is set).
    pub file_name: String,
    pub mime_type: String,
    pub size_bytes: i64,
    #[serde(default)]
    pub meta: UploadMeta,
    pub status: Status,
    /// 0..1 while uploading.
    #[serde(default)]
    pub progress: f32,
    /// Set once the server accepted the file; from then on only its consumption is followed.
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub document_id: Option<i64>,
    #[serde(default)]
    pub document_title: Option<String>,
    /// Paperless' explanation when it failed, or why the app is waiting.
    #[serde(default)]
    pub message: Option<String>,
    /// (Up to 1.0.22: sending had started and no answer came. [load] turns it into `sent_at`.)
    #[serde(default, skip_serializing)]
    pub begun: bool,
    /// When sending began (ms), while it isn't known whether it arrived: it is looked for before it is sent again.
    #[serde(default)]
    pub sent_at: Option<i64>,
    /// It was looked for, and what the server says doesn't settle it: only your word sends it again.
    #[serde(default)]
    pub unsure: bool,
    /// It was sent again although it may have arrived before: Paperless may have the file already.
    #[serde(default)]
    pub maybe_there: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Item {
    pub fn is_active(&self) -> bool {
        matches!(self.status, Status::Waiting | Status::Uploading | Status::Consuming)
    }
    /// Details can still change: nothing has been sent yet, or it will be sent again.
    pub fn is_editable(&self) -> bool {
        self.task_id.is_none() && (self.sent_at.is_none() || self.unsure) && matches!(self.status, Status::Waiting | Status::Failed)
    }
}

struct State {
    items: Vec<Item>,
    loaded: bool,
    unreadable: bool,
    /// [unreadable] only because the keyring didn't answer.
    silent: bool,
    running: std::collections::HashMap<String, std::sync::Arc<tokio::sync::Notify>>,
    waiting_unlock: HashSet<String>,
}

static STATE: std::sync::LazyLock<Mutex<State>> = std::sync::LazyLock::new(|| Mutex::new(State { items: vec![], loaded: false, unreadable: false, silent: false, running: Default::default(), waiting_unlock: HashSet::new() }));

/// Waiting files up to this size are encrypted; larger ones would have to be held in memory twice.
const MAX_SEALED_PAYLOAD: u64 = 16 * 1024 * 1024;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const FOLLOW_MS: i64 = 10 * 60 * 1000;
/// How long an upload without an answer is looked for (the server may still be busy taking it), and after how long once is enough.
const LOOK_MS: i64 = 90 * 1000;
const LONG_AGO_MS: i64 = 30 * 60 * 1000;

fn dir() -> PathBuf {
    crate::data::prefs::data_dir().join("upload-queue")
}
pub fn index() -> PathBuf {
    dir().join("queue.json")
}
pub fn payload(id: &str) -> PathBuf {
    dir().join(id).join("payload")
}
/// A fresh folder for files being prepared (copied in, merged into a PDF) before they're queued.
pub fn new_staging_dir() -> PathBuf {
    let d = crate::data::prefs::data_dir().join("upload-staging").join(uuid::Uuid::new_v4().to_string());
    let _ = std::fs::create_dir_all(&d);
    d
}
pub fn discard_staging(d: &std::path::Path) {
    if d.parent() == Some(crate::data::prefs::data_dir().join("upload-staging").as_path()) {
        let _ = std::fs::remove_dir_all(d);
    }
}

fn now() -> i64 {
    crate::fmt::now_ms()
}

pub fn items() -> Vec<Item> {
    STATE.lock().map(|s| s.items.clone()).unwrap_or_default()
}
pub fn get(id: &str) -> Option<Item> {
    items().into_iter().find(|i| i.id == id)
}
pub fn loaded() -> bool {
    STATE.lock().map(|s| s.loaded).unwrap_or(false)
}
/// [unreadable] only because the keyring doesn't answer.
pub fn silent() -> bool {
    STATE.lock().map(|s| s.unreadable && s.silent).unwrap_or(false)
}
pub fn unreadable() -> bool {
    STATE.lock().map(|s| s.unreadable).unwrap_or(false)
}

// ---------------------------------------------------------------- watchers (main thread)

thread_local! {
    static WATCHERS: std::cell::RefCell<Vec<(gtk::glib::WeakRef<gtk::Widget>, std::rc::Weak<dyn Fn()>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn watch(owner: &impl gtk::prelude::IsA<gtk::Widget>, f: impl Fn() + 'static) {
    use gtk::prelude::*;
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    WATCHERS.with(|w| w.borrow_mut().push((weak, crate::ui::release::tie(owner, std::rc::Rc::new(f) as std::rc::Rc<dyn Fn()>))));
}

/// Tells the screens (on the main loop) that the queue changed.
fn changed() {
    gtk::glib::MainContext::default().invoke(|| {
        let list: Vec<_> = WATCHERS.with(|w| {
            let mut w = w.borrow_mut();
            w.retain(|(r, f)| r.upgrade().is_some() && f.strong_count() > 0);
            w.iter().filter_map(|(_, f)| f.upgrade()).collect()
        });
        for f in list {
            f();
        }
        crate::notify::queue_changed();
    });
}

// ---------------------------------------------------------------- storage

fn write_index(key: Option<&[u8; 32]>, list: &[Item]) {
    if let Ok(j) = serde_json::to_vec(list) {
        crate::saved::tell(sealed::write(key, &index(), &j));
    }
}

/// The saved queue, or None when it can't be opened now. [new_key]: the key was made in this run.
fn read_index(key: Option<&[u8; 32]>, new_key: bool) -> Option<Vec<Item>> {
    let Some(bytes) = intact::bytes(&index()).ok()? else { return Some(vec![]) };
    if !sealed::is_sealed(&bytes) {
        return Some(intact::parse(&index(), &bytes).0);
    }
    let key = key?;
    if let Ok(plain) = sealed::open(key, &bytes) {
        return Some(intact::parse(&index(), &plain).0);
    }
    // It is either the key or the list. A key that opens a file that waits is the right one, so then the list
    // is damaged: a copy of it is kept, and [rescued] brings the files back.
    let right = opens_a_payload(key).unwrap_or(!new_key);
    (right && intact::damaged(&index()) == intact::State::Damaged).then(Vec::new)
}

/// Whether `key` opens any of the sealed files that wait; None when there are none.
fn opens_a_payload(key: &[u8; 32]) -> Option<bool> {
    let mut any = None;
    for e in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let p = e.path().join("payload");
        if sealed::is_sealed_file(&p) {
            if sealed::read(Some(key), &p).is_ok() {
                return Some(true);
            }
            any = Some(false);
        }
    }
    any
}

/// Removes the folders of uploads that are over: those Paperless said it has (`saved`, and no longer in `now`), and
/// empty ones. Any other folder may hold a document nobody else has, also when it can't be read now: it stays.
fn tidy(saved: &[Item], now: &[Item]) {
    let ids: HashSet<&str> = now.iter().map(|i| i.id.as_str()).collect();
    for e in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let name = e.file_name();
        let id = name.to_string_lossy();
        if ids.contains(id.as_ref()) || !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        if saved.iter().any(|i| i.id == id && i.status == Status::Done) {
            let _ = std::fs::remove_dir_all(e.path());
        } else {
            // (This refuses a folder with anything in it.)
            let _ = std::fs::remove_dir(e.path());
        }
    }
}

/// Files that wait here but aren't in the list `known` (it was damaged, or PaperCtrl was stopped before it
/// was saved) come back in it. They aren't sent before you say so: where they were meant to go isn't known
/// for sure, and Paperless may have them already.
fn rescued(key: Option<&[u8; 32]>, known: &[Item], server: Option<String>) -> Vec<Item> {
    let mut out = vec![];
    for e in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let id = e.file_name().to_string_lossy().into_owned();
        let file = payload(&id);
        // (One that can't be read now stays where it is, and comes back when it can.)
        if known.iter().any(|i| i.id == id) || !file.is_file() || std::fs::File::open(&file).is_err() || beside_of(&id).is_some() {
            continue;
        }
        let start = if sealed::is_sealed_file(&file) { sealed::read(key, &file).unwrap_or_default() } else { first_bytes(&file) };
        let (ext, mime) = kind_of(&start);
        let at = file.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or_else(now, |d| d.as_millis() as i64);
        out.push(Item {
            id,
            server_id: server.clone().unwrap_or_default(),
            file_name: format!("PaperCtrl {}{ext}", crate::fmt::date_ts(at / 1000)),
            mime_type: mime.into(),
            size_bytes: file.metadata().map(|m| m.len() as i64).unwrap_or(0),
            meta: UploadMeta::default(),
            status: Status::Failed,
            progress: 0.0,
            task_id: None,
            document_id: None,
            document_title: None,
            message: Some(t("Its details were lost. Look whether Paperless has it already, then fill them in and try again.").into()),
            begun: false,
            sent_at: None,
            unsure: false,
            maybe_there: true,
            created_at: at,
            updated_at: now(),
        });
    }
    out
}

fn first_bytes(p: &std::path::Path) -> Vec<u8> {
    use std::io::Read;
    let mut b = vec![];
    let _ = std::fs::File::open(p).map(|f| f.take(16).read_to_end(&mut b));
    b
}

/// The name's ending and the type of a file that starts with `b`.
fn kind_of(b: &[u8]) -> (&'static str, &'static str) {
    match b {
        [b'%', b'P', b'D', b'F', ..] => (".pdf", "application/pdf"),
        [0xFF, 0xD8, 0xFF, ..] => (".jpg", "image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => (".png", "image/png"),
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => (".tif", "image/tiff"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => (".webp", "image/webp"),
        _ => ("", "application/octet-stream"),
    }
}

fn seal_payload(key: &[u8; 32], id: &str) {
    let p = payload(id);
    if p.metadata().is_ok_and(|m| m.len() <= MAX_SEALED_PAYLOAD) && !sealed::is_sealed_file(&p) {
        sealed::seal_in_place(key, &p);
    }
}

fn mutate(f: impl FnOnce(&mut Vec<Item>)) {
    if unreadable() || !loaded() {
        return;
    }
    // (Asked for before the list is held: nobody waits for it behind the keyring's question.)
    let key = sealed::key(true);
    {
        let Ok(mut s) = STATE.lock() else { return };
        // Nothing is changed or written while the saved queue can't be opened.
        if s.unreadable || !s.loaded {
            return;
        }
        f(&mut s.items);
        write_index(key.as_ref(), &s.items);
    }
    changed();
}

fn update(id: &str, f: impl FnOnce(&mut Item)) -> Option<Item> {
    let mut out = None;
    mutate(|list| {
        if let Some(i) = list.iter_mut().find(|i| i.id == id) {
            f(i);
            i.updated_at = now();
            out = Some(i.clone());
        }
    });
    out
}

/// One at a time: reading the saved queue and writing it back, and "Start empty". Else the old queue could come back after it.
static ON_DISK: Mutex<()> = Mutex::new(());

/// Reads the saved queue (once per app start, and again for "Try again"). Finished items older than a
/// week and folders no longer listed are removed, anything that was mid-upload starts over, and every
/// unfinished item is scheduled. A sealed queue that can't be opened is left exactly as it is.
fn load() {
    let found = crate::data::keys::find(crate::data::keys::DATA, true);
    let silent = sealed::silent(&found);
    let key = found.ok().flatten();
    // (Not while the keyring is asked: "Start empty" would stand still behind its question.)
    let one = ON_DISK.lock().unwrap_or_else(|e| e.into_inner());
    // "Start empty" was tapped meanwhile: nothing is left to read back, and what was added since stays.
    if STATE.lock().is_ok_and(|s| s.loaded && !s.unreadable) {
        return;
    }
    let saved = read_index(key.as_ref(), crate::data::keys::made_now(crate::data::keys::DATA));
    let Some(saved) = saved else {
        if let Ok(mut s) = STATE.lock() {
            s.items.clear();
            s.unreadable = true;
            s.silent = silent;
            s.loaded = true;
        }
        drop(one);
        changed();
        if silent {
            again();
        }
        return;
    };
    let n = now();
    let back = rescued(key.as_ref(), &saved, servers::active_server().map(|s| s.id));
    let fixed: Vec<Item> = saved
        .iter()
        .filter(|i| !(i.status == Status::Done && n - i.updated_at > 7 * DAY_MS))
        .cloned()
        .map(|mut i| {
            if i.status == Status::Uploading {
                i.status = Status::Waiting;
                i.progress = 0.0;
            }
            if std::mem::take(&mut i.begun) && i.task_id.is_none() && i.sent_at.is_none() {
                i.sent_at = Some(i.created_at);
            }
            i
        })
        .chain(back)
        .collect();
    // (Also when nothing came back of a damaged list: the next start reads a good one.)
    if fixed != saved || (fixed.is_empty() && !intact::complete(&index())) || (key.is_some() && index().exists() && !sealed::is_sealed_file(&index())) {
        write_index(key.as_ref(), &fixed);
    }
    tidy(&saved, &fixed);
    if let Some(k) = &key {
        for i in &fixed {
            seal_payload(k, &i.id);
        }
    }
    let active: Vec<String> = fixed.iter().filter(|i| i.is_active()).map(|i| i.id.clone()).collect();
    if let Ok(mut s) = STATE.lock() {
        s.items = fixed;
        s.unreadable = false;
        s.loaded = true;
    }
    drop(one);
    changed();
    for id in active {
        schedule(id, 0);
    }
    take_in();
}

/// The keyring didn't answer: the queue is read as soon as it does (its password question isn't shown again for that,
/// see guard.rs).
fn again() {
    static AGAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if AGAIN.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    crate::rt::rt().spawn_blocking(|| {
        let mut wait = 3;
        while silent() {
            std::thread::sleep(std::time::Duration::from_secs(wait));
            load_again();
            wait = (wait * 2).min(30);
        }
        AGAIN.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

/// Reads the queue once more when it couldn't be opened; one at a time.
fn load_again() {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if unreadable() {
        load();
    }
}

/// Reads the queue in the background when the app starts. Leftover staging folders belong to shares
/// that never finished and are deleted.
pub fn start() {
    let _ = std::fs::remove_dir_all(crate::data::prefs::data_dir().join("upload-staging"));
    crate::rt::rt().spawn_blocking(load);
}

/// "Try again" on the unreadable-queue notice, and when the keyring answers again.
pub fn reload() {
    crate::rt::rt().spawn_blocking(load_again);
}

/// "Start empty": moves the queue that can't be opened aside (kept, not deleted).
pub fn set_aside() -> bool {
    let _one = ON_DISK.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(mut s) = STATE.lock() else { return false };
    if !s.unreadable {
        return true;
    }
    if s.silent {
        return false;
    }
    let aside = crate::data::prefs::data_dir().join(format!("upload-queue.unreadable-{}", now()));
    if std::fs::rename(dir(), &aside).is_ok() {
        let _ = std::fs::create_dir_all(dir());
        // (What was added since belongs to the new list.)
        for e in std::fs::read_dir(&aside).into_iter().flatten().flatten().filter(|e| e.path().join("item.json").is_file()) {
            let _ = std::fs::rename(e.path(), dir().join(e.file_name()));
        }
        s.items.clear();
        s.unreadable = false;
        drop(s);
        changed();
        take_in();
        true
    } else {
        false
    }
}

/// Moves `file` into the queue and starts uploading it as soon as the server can be reached.
pub fn enqueue(server_id: &str, file: &std::path::Path, file_name: &str, mime: &str, meta: UploadMeta) -> anyhow::Result<Item> {
    if unreadable() && !silent() {
        anyhow::bail!(crate::i18n::t("the upload queue can't be opened"));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let target = payload(&id);
    std::fs::create_dir_all(target.parent().expect("parent"))?;
    if std::fs::rename(file, &target).is_err() {
        if let Err(e) = std::fs::copy(file, &target) {
            // Half a copy isn't something that waits.
            let _ = std::fs::remove_dir_all(target.parent().expect("parent"));
            return Err(e.into());
        }
        let _ = std::fs::remove_file(file);
    }
    let size = target.metadata().map(|m| m.len() as i64).unwrap_or(0);
    let read = loaded() && !unreadable();
    if let Some(k) = read.then(|| sealed::key(true)).flatten() {
        seal_payload(&k, &id);
    }
    let item = Item {
        id: id.clone(),
        server_id: server_id.to_string(),
        file_name: file_name.to_string(),
        mime_type: mime.to_string(),
        size_bytes: size,
        meta,
        status: Status::Waiting,
        progress: 0.0,
        task_id: None,
        document_id: None,
        document_title: None,
        message: None,
        begun: false,
        sent_at: None,
        unsure: false,
        maybe_there: false,
        created_at: now(),
        updated_at: now(),
    };
    if !read {
        // The list can't be added to yet (the keyring's question can be up for minutes): it waits beside its file, also
        // when PaperCtrl is closed before that.
        if let Err(e) = serde_json::to_vec(&item).map_err(anyhow::Error::from).and_then(|j| Ok(sealed::write_atomic(&beside(&id), &j)?)) {
            // (Back to where it was, to try again.)
            let _ = std::fs::rename(&target, file).or_else(|_| std::fs::copy(&target, file).map(|_| ()));
            let _ = std::fs::remove_dir_all(target.parent().expect("parent"));
            return Err(e);
        }
        take_in();
        return Ok(item);
    }
    let it = item.clone();
    mutate(move |l| l.push(it));
    schedule(id, 0);
    Ok(item)
}

/// What [enqueue] knows of a file, as long as the list can't be added to.
fn beside(id: &str) -> PathBuf {
    dir().join(id).join("item.json")
}

/// Puts what [enqueue] left beside its files in the list, once that has been read.
fn take_in() {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if !loaded() || unreadable() {
        return;
    }
    let mut new: Vec<Item> = std::fs::read_dir(dir()).into_iter().flatten().flatten().filter_map(|e| beside_of(&e.file_name().to_string_lossy())).collect();
    if new.is_empty() {
        return;
    }
    new.sort_by_key(|i| i.created_at);
    let key = sealed::key(true);
    for i in &new {
        if let Some(k) = &key {
            seal_payload(k, &i.id);
        }
    }
    let list = new.clone();
    mutate(move |l| {
        for i in list {
            if !l.iter().any(|x| x.id == i.id) {
                l.push(i);
            }
        }
    });
    // (Only when the list with them is on the disk.)
    let saved = read_index(key.as_ref(), false).unwrap_or_default();
    for i in new {
        if saved.iter().any(|x| x.id == i.id) {
            let _ = std::fs::remove_file(beside(&i.id));
        }
        if get(&i.id).is_some_and(|i| i.status == Status::Waiting) {
            schedule(i.id, 0);
        }
    }
}

fn beside_of(id: &str) -> Option<Item> {
    let i: Item = serde_json::from_slice(&std::fs::read(beside(id)).ok()?).ok()?;
    (i.id == id && payload(id).is_file()).then_some(i)
}

pub fn update_meta(id: &str, meta: UploadMeta) {
    update(id, |i| {
        if i.is_editable() {
            i.meta = meta;
        }
    });
}

/// Tries a failed or waiting item again now. A failed upload is sent again from the start.
pub fn retry(id: &str) {
    let Some(item) = get(id) else { return };
    if matches!(payload(id).try_exists(), Ok(false)) && item.task_id.is_none() {
        update(id, |i| {
            i.status = Status::Failed;
            i.message = Some(t("The file is no longer on this phone. Remove this item and share or scan it again.").into());
        });
        return;
    }
    update(id, |i| {
        let restart = i.status == Status::Failed;
        // Its server isn't known any more, because a list was damaged: the one in use, now that you ask for it.
        if servers::by_id(&i.server_id).is_none() && (i.server_id.is_empty() || !intact::complete(&servers::path())) {
            i.server_id = servers::active_server().map(|s| s.id).unwrap_or_default();
        }
        i.status = if restart || i.task_id.is_none() { Status::Waiting } else { Status::Consuming };
        if restart {
            i.task_id = None;
        }
        if std::mem::take(&mut i.unsure) {
            // "Send again": you know better than the server's lists.
            i.sent_at = None;
            i.maybe_there = true;
        }
        i.progress = 0.0;
        i.message = None;
    });
    if item.status != Status::Done {
        schedule(id.to_string(), 0);
    }
}

pub fn remove(id: &str) {
    if unreadable() {
        return;
    }
    let _ = std::fs::remove_dir_all(dir().join(id));
    mutate(|l| l.retain(|i| i.id != id));
    crate::notify::cancel_item(id);
}

/// Drops everything queued for a server that was removed from the phone.
pub fn remove_server(server_id: &str) {
    let gone: Vec<String> = items().into_iter().filter(|i| i.server_id == server_id).map(|i| i.id).collect();
    if gone.is_empty() {
        return;
    }
    mutate(|l| l.retain(|i| i.server_id != server_id));
    for id in gone {
        let _ = std::fs::remove_dir_all(dir().join(&id));
        crate::notify::cancel_item(&id);
    }
}

pub fn clear_finished() {
    let done: Vec<String> = items().into_iter().filter(|i| i.status == Status::Done).map(|i| i.id).collect();
    for id in &done {
        let _ = std::fs::remove_dir_all(dir().join(id));
    }
    mutate(|l| l.retain(|i| i.status != Status::Done));
}

/// Sends the uploads that were waiting for an unlock right away. A queue that couldn't be opened while the
/// keyring was silent is read again: it has answered now.
pub fn resume_after_unlock() {
    reload();
    let ids: Vec<String> = STATE.lock().map(|mut s| s.waiting_unlock.drain().collect()).unwrap_or_default();
    for id in ids {
        if get(&id).is_some_and(|i| i.is_active()) {
            schedule(id, 0);
        }
    }
}

// ---------------------------------------------------------------- the worker

/// Runs the upload of `id` on Tokio after `delay` seconds (one worker per item).
fn schedule(id: String, delay: u64) {
    let wake = {
        let Ok(mut s) = STATE.lock() else { return };
        if let Some(waiting) = s.running.get(&id) {
            // "Try now" while it waits for its next try: that is now.
            if delay == 0 {
                waiting.notify_one();
            }
            return;
        }
        let wake = std::sync::Arc::new(tokio::sync::Notify::new());
        s.running.insert(id.clone(), wake.clone());
        wake
    };
    crate::rt::rt().spawn(async move {
        if delay > 0 {
            let _ = tokio::time::timeout(Duration::from_secs(delay), wake.notified()).await;
        }
        let next = work(&id).await;
        if let Ok(mut s) = STATE.lock() {
            s.running.remove(&id);
        }
        match next {
            Next::Done => {}
            Next::Retry(after) => schedule(id, after),
            Next::Unlock => {
                if let Ok(mut s) = STATE.lock() {
                    s.waiting_unlock.insert(id);
                }
            }
        }
    });
}

enum Next {
    Done,
    Retry(u64),
    Unlock,
}

fn backoff(item: &Item) -> u64 {
    // 30 s, doubling with every try that found the server away, up to 10 minutes.
    let tries = item.message.as_deref().map(|_| 1).unwrap_or(0);
    (30u64 << tries.min(4)).min(600)
}

async fn work(id: &str) -> Next {
    let Some(start) = get(id) else { return Next::Done };
    if !start.is_active() {
        return Next::Done;
    }
    // The server was removed from the phone: nothing may be sent anywhere, and its file goes too.
    let list = servers::all();
    if !list.is_empty() && !list.iter().any(|s| s.id == start.server_id) && !start.server_id.is_empty() && intact::complete(&servers::path()) {
        remove_server(&start.server_id);
        return Next::Done;
    }
    if servers::sealed_shut() {
        // The app lock keeps the token encrypted until PaperCtrl is unlocked again: wait, don't fail.
        update(id, |i| i.message = Some(t("Waiting for you to unlock PaperCtrl").into()));
        return Next::Unlock;
    }
    let Some(client) = servers::client_for(&start.server_id) else {
        if let Some(s) = servers::by_id(&start.server_id) {
            // The server is still there and its sign-in can't be opened (now, or any more).
            return match servers::unread(&s) {
                Some(why) => fail(&start, why),
                None => Next::Retry(30),
            };
        }
        return fail(&start, t("The server this was meant for was removed from PaperCtrl."));
    };
    let mut item = start;
    if item.task_id.is_none() {
        let p = payload(id);
        if matches!(p.try_exists(), Ok(false)) {
            return fail(&item, t("The file is no longer on this phone. Remove this item and share or scan it again."));
        }
        let data = match std::fs::read(&p).map_err(anyhow::Error::from).and_then(|b| if sealed::is_sealed(&b) { sealed::key(false).ok_or_else(|| anyhow::anyhow!("no key")).and_then(|k| Ok(sealed::open(&k, &b)?)) } else { Ok(b) }) {
            Ok(d) => d,
            // Kept on the phone, not deleted: "Try again" reads it once more.
            Err(_) => return fail(&item, t("This file is stored encrypted on this phone and couldn't be opened. It has been kept: tap Retry to try again, or remove this item and share or scan it again.")),
        };
        if let Some(sent_at) = item.sent_at {
            match look(&client, &item, sent_at, &data).await {
                Ok(Arrived::Document(doc, title)) => return done(&item, Some(doc), title, None),
                Ok(Arrived::Task(task)) => {
                    let Some(i) = update(id, |i| {
                        i.sent_at = None;
                        i.status = Status::Consuming;
                        i.task_id = Some(task);
                        i.progress = 1.0;
                        i.message = None;
                    }) else {
                        return Next::Done;
                    };
                    crate::notify::progress(&i, false);
                    return follow(&client, i).await;
                }
                Ok(Arrived::Unclear) => {
                    update(id, |i| i.unsure = true);
                    return fail(&item, t("It isn't known whether this arrived. Check Paperless first."));
                }
                Ok(Arrived::No) => {}
                Err(e) => return handle_error(&item, e),
            }
        }
        let Some(i) = update(id, |i| {
            i.status = Status::Uploading;
            i.progress = 0.0;
            i.message = None;
            // Saved before the first byte: also after a stop it is looked for first.
            i.sent_at = Some(now());
        }) else {
            return Next::Done;
        };
        item = i;
        crate::notify::progress(&item, true);
        let pid = id.to_string();
        let last = std::sync::Arc::new(Mutex::new(0i64));
        // The last byte is on its way. Before that the server can't have taken the file.
        let whole = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let w = whole.clone();
        let r = client
            .post_document(data, &item.file_name, &item.mime_type, &item.meta, move |sent, total| {
                let p = if total > 0 { sent as f32 / total as f32 } else { 0.0 };
                if sent >= total {
                    w.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                if let Ok(mut s) = STATE.lock() {
                    if let Some(i) = s.items.iter_mut().find(|i| i.id == pid) {
                        i.progress = p;
                    }
                }
                let n = now();
                if let Ok(mut l) = last.lock() {
                    if n - *l > 500 {
                        *l = n;
                        changed();
                    }
                }
            })
            .await;
        let task = match r {
            Ok(t) => t,
            Err(e) => {
                if !may_have_arrived(&e, whole.load(std::sync::atomic::Ordering::Relaxed)) {
                    update(id, |i| i.sent_at = None);
                }
                return handle_error(&item, e);
            }
        };
        let Some(i) = update(id, |i| {
            i.sent_at = None;
            i.status = Status::Consuming;
            i.task_id = Some(task);
            i.progress = 1.0;
        }) else {
            return Next::Done;
        };
        item = i;
    }
    crate::notify::progress(&item, false);
    follow(&client, item).await
}

/// Polls the consumption task: quickly at first, then less often, for up to 10 minutes.
async fn follow(client: &crate::api::Client, start: Item) -> Next {
    let Some(task_id) = start.task_id.clone() else { return Next::Retry(30) };
    let until = now() + FOLLOW_MS;
    let mut wait = 1500u64;
    while now() < until {
        let status = match client.task(&task_id).await {
            Ok(s) => s,
            Err(e) => return handle_error(&start, e),
        };
        match status.as_ref().map(|s| s.state) {
            Some(st) if st == TaskState::Success || (start.maybe_there && status.as_ref().is_some_and(|s| s.already_there().is_some())) => {
                // A lost answer: the file was sent once more, and Paperless had it from the first time.
                let there = status.as_ref().and_then(|s| s.already_there());
                let doc = there.unwrap_or_else(|| status.as_ref().and_then(|s| s.document_id));
                let title = match doc {
                    Some(d) => client.document_title(d).await,
                    None => None,
                };
                return done(&start, doc, title, there.map(|_| t("Paperless already had it: the first try had arrived.").into()));
            }
            Some(TaskState::Failure) => {
                let s = status.expect("status");
                let msg = s.message.or_else(|| s.duplicate_of.map(|d| f("It is a duplicate of document #{n}.", &[("n", &d)]))).unwrap_or_else(|| t("Paperless couldn't add this document.").into());
                return fail(&start, &msg);
            }
            _ => {}
        }
        tokio::time::sleep(Duration::from_millis(wait)).await;
        wait = ((wait as f64 * 1.5) as u64).min(15_000);
    }
    // Still processing (a long OCR run, or a busy server): check again later.
    update(&start.id, |i| i.message = Some(t("Paperless is still processing it; checking again shortly").into()));
    Next::Retry(60)
}

fn done(item: &Item, doc: Option<i64>, title: Option<String>, message: Option<String>) -> Next {
    let done = update(&item.id, |i| {
        i.status = Status::Done;
        i.document_id = doc;
        i.document_title = title.clone();
        i.sent_at = None;
        i.progress = 1.0;
        i.message = message;
    })
    .unwrap_or(item.clone());
    // Scans and shared files don't linger on the phone once Paperless has them.
    let _ = std::fs::remove_file(payload(&item.id));
    crate::notify::added(&done, title);
    Next::Done
}

/// Looks for an upload that got no answer. The server may still be busy taking it, so "not there" only counts after
/// [LOOK_MS] of looking, or when it was sent long ago.
async fn look(client: &crate::api::Client, item: &Item, sent_at: i64, data: &[u8]) -> anyhow::Result<Arrived> {
    if let Some(i) = update(&item.id, |i| {
        i.status = Status::Consuming;
        i.message = Some(t("Checking whether it arrived").into());
    }) {
        crate::notify::progress(&i, false);
    }
    let sums = find_upload::sums(data);
    let until = if now() - sent_at > LONG_AGO_MS { 0 } else { now() + LOOK_MS };
    loop {
        let others: Vec<String> = items().into_iter().filter(|i| i.id != item.id).filter_map(|i| i.task_id).collect();
        let found = client.find_upload(sent_at / 1000, &item.file_name, &sums, &others).await?;
        // (Removed meanwhile: nothing is sent.)
        if found != Arrived::No || now() >= until || get(&item.id).is_none() {
            return Ok(found);
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}

/// After `e`, with the file sent `whole` or not, the server may have it. A refusal by Paperless itself says that it doesn't.
fn may_have_arrived(e: &anyhow::Error, whole: bool) -> bool {
    whole
        && match e.downcast_ref::<PaperlessError>() {
            // Sent, and then nothing.
            None => true,
            // An answer without the task, or from something in between that got none itself.
            Some(p) => matches!(p.kind, Kind::NoAnswer | Kind::NoUploadTask | Kind::NotPaperless) || matches!(p.code, Some(502 | 504)),
        }
}

fn handle_error(item: &Item, e: anyhow::Error) -> Next {
    let p = crate::api::classify(&e);
    // The page of a proxy or of the Wi-Fi that wants a sign-in first: later it may go through (looked for first, as ever).
    let in_between = p.kind == Kind::NotPaperless && matches!(p.code, Some(401 | 403));
    let permanent = !in_between
        && e.downcast_ref::<PaperlessError>().is_some()
        && matches!(p.kind, Kind::BadToken | Kind::Forbidden | Kind::TooLarge | Kind::Unexpected | Kind::NotFound | Kind::NotPaperless | Kind::CleartextBlocked | Kind::TooOld | Kind::NoUploadTask | Kind::DifferentServer | Kind::TooManyRedirects | Kind::SentOn);
    if permanent {
        return fail(item, &p.message());
    }
    // Offline, server down, certificate trouble, throttled, 5xx: wait and try again.
    let waiting = if e.downcast_ref::<PaperlessError>().is_none() { t("Waiting for the server to be reachable").to_string() } else { p.message() };
    let after = backoff(item);
    update(&item.id, |i| {
        i.status = if i.task_id.is_none() { Status::Waiting } else { Status::Consuming };
        i.progress = 0.0;
        i.message = Some(waiting);
    });
    crate::notify::progress_done(&item.id);
    Next::Retry(after)
}

fn fail(item: &Item, message: &str) -> Next {
    let failed = update(&item.id, |i| {
        i.status = Status::Failed;
        i.progress = 0.0;
        i.message = Some(message.to_string());
    })
    .unwrap_or(item.clone());
    crate::notify::failed(&failed, message);
    Next::Done
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests share one folder.
    static FOLDER: Mutex<()> = Mutex::new(());

    /// A damaged list doesn't lose the files that wait: they are back in it, and nothing is sent by itself.
    #[test]
    fn waiting_files_survive_a_damaged_list() {
        let _one = FOLDER.lock().unwrap_or_else(|e| e.into_inner());
        let d = dir();
        assert!(d.starts_with(std::env::temp_dir()), "only in a test folder");
        let _ = std::fs::remove_dir_all(&d);
        for (id, start) in [("a", &b"%PDF-1.4"[..]), ("b", &[0xFF, 0xD8, 0xFF, 0xE0]), ("known", b"%PDF-1.4")] {
            std::fs::create_dir_all(d.join(id)).unwrap();
            std::fs::write(payload(id), start).unwrap();
        }
        std::fs::create_dir_all(d.join("sent")).unwrap();
        let row = |id: &str, size: &str| format!(r#"{{"id":"{id}","serverId":"s","fileName":"x.pdf","mimeType":"application/pdf","sizeBytes":{size},"status":"WAITING","createdAt":1,"updatedAt":1}}"#);
        std::fs::write(index(), format!("[{},{}]", row("a", "\"broken\""), row("known", "8"))).unwrap();
        let list = read_index(None, false).unwrap();
        assert_eq!(list.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["known"]);
        assert!(!intact::complete(&index()));
        let mut back = rescued(None, &list, Some("s".into()));
        back.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(back.iter().map(|i| (i.id.as_str(), i.mime_type.as_str(), i.is_active(), i.maybe_there)).collect::<Vec<_>>(), [("a", "application/pdf", false, true), ("b", "image/jpeg", false, true)]);
        assert!(back[0].file_name.ends_with(".pdf"));
        // A list that is there but can't be opened says so, instead of being empty.
        std::fs::remove_file(index()).unwrap();
        std::fs::create_dir(index()).unwrap();
        assert!(read_index(None, false).is_none());
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(read_index(None, false), Some(vec![]));
    }

    /// Queued before the list was read, and PaperCtrl was closed before it could be: in the list under its own name.
    #[test]
    fn what_was_queued_before_the_list_was_read_is_in_it() {
        let _one = FOLDER.lock().unwrap_or_else(|e| e.into_inner());
        let d = dir();
        assert!(d.starts_with(std::env::temp_dir()), "only in a test folder");
        let _ = std::fs::remove_dir_all(&d);
        // (The test with a damaged list leaves its file marked as one that is never written over.)
        std::fs::create_dir_all(d.join("old")).unwrap();
        intact::forget(&d);
        std::fs::write(payload("old"), b"%PDF-1.4").unwrap();
        let old = r#"[{"id":"old","serverId":"s","fileName":"x.pdf","mimeType":"application/pdf","sizeBytes":8,"status":"FAILED","createdAt":1,"updatedAt":1}]"#;
        std::fs::write(index(), old).unwrap();
        let shared = std::env::temp_dir().join(format!("paperctrl-shared-{}", std::process::id()));
        std::fs::write(&shared, b"%PDF-1.4 new").unwrap();
        STATE.lock().unwrap().loaded = false;
        let new = enqueue("s", &shared, "Bill.pdf", "application/pdf", UploadMeta { title: Some("Bill".into()), ..Default::default() }).unwrap();
        assert!(!shared.exists() && items().is_empty() && std::fs::read_to_string(index()).unwrap() == old);
        // The next start: it isn't one whose details were lost.
        let list = read_index(None, false).unwrap();
        assert!(rescued(None, &list, None).is_empty());
        {
            let mut s = STATE.lock().unwrap();
            // (Not sent here.)
            s.running.insert(new.id.clone(), Default::default());
            (s.items, s.loaded) = (list, true);
        }
        take_in();
        let saved = read_index(sealed::key(false).as_ref(), false).unwrap();
        for l in [items(), saved] {
            assert_eq!(l.iter().map(|i| i.file_name.as_str()).collect::<Vec<_>>(), ["x.pdf", "Bill.pdf"]);
            assert!(l[1] == new && l[1].meta.title.as_deref() == Some("Bill"));
        }
        assert!(!beside(&new.id).exists() && payload(&new.id).exists());
        // Removed: nothing brings it back.
        remove(&new.id);
        take_in();
        assert_eq!(items().len(), 1);
        {
            let mut s = STATE.lock().unwrap();
            s.running.clear();
            (s.items, s.loaded) = (vec![], false);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// "Start empty" while the saved queue is being read back waits for that, so that nothing is written after it.
    #[test]
    fn starting_empty_waits_for_the_reading() {
        let _one = FOLDER.lock().unwrap_or_else(|e| e.into_inner());
        let d = dir();
        assert!(d.starts_with(std::env::temp_dir()), "only in a test folder");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        {
            let mut s = STATE.lock().unwrap();
            (s.items, s.loaded, s.unreadable, s.silent) = (vec![], true, true, false);
        }
        let reading = ON_DISK.lock().unwrap_or_else(|e| e.into_inner());
        let empty = std::thread::spawn(set_aside);
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!empty.is_finished() && unreadable());
        // What the reading writes last goes aside with the rest.
        std::fs::write(index(), b"old").unwrap();
        drop(reading);
        assert!(empty.join().unwrap() && !unreadable() && !index().exists());
        STATE.lock().unwrap().loaded = false;
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A reading that comes after "Start empty" changes neither the new list nor its file.
    #[test]
    fn a_late_reading_leaves_the_new_queue_alone() {
        let _one = FOLDER.lock().unwrap_or_else(|e| e.into_inner());
        let d = dir();
        assert!(d.starts_with(std::env::temp_dir()), "only in a test folder");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let old = r#"[{"id":"new","serverId":"s","fileName":"new.pdf","mimeType":"application/pdf","sizeBytes":8,"status":"FAILED","createdAt":1,"updatedAt":1}]"#;
        std::fs::write(index(), old).unwrap();
        let list = read_index(None, false).unwrap();
        // (What the file holds differs from the list, so that a reading would show.)
        let other = old.replace("new", "old");
        std::fs::write(index(), &other).unwrap();
        {
            let mut s = STATE.lock().unwrap();
            (s.items, s.loaded, s.unreadable, s.silent) = (list.clone(), true, false, false);
        }
        load();
        assert!(list.len() == 1 && items() == list && std::fs::read_to_string(index()).unwrap() == other);
        {
            let mut s = STATE.lock().unwrap();
            (s.items, s.loaded) = (vec![], false);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// An upload the server sent on to another address has failed: it keeps its document, and only a tap sends it again.
    #[test]
    fn a_refused_upload_keeps_its_document() {
        let _one = FOLDER.lock().unwrap_or_else(|e| e.into_inner());
        let d = dir();
        assert!(d.starts_with(std::env::temp_dir()), "only in a test folder");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("r")).unwrap();
        std::fs::write(payload("r"), b"%PDF-1.4").unwrap();
        let item: Item = serde_json::from_str(r#"{"id":"r","serverId":"s","fileName":"x.pdf","mimeType":"application/pdf","sizeBytes":8,"status":"UPLOADING","createdAt":1,"updatedAt":1}"#).unwrap();
        {
            let mut s = STATE.lock().unwrap();
            (s.items, s.loaded) = (vec![item.clone()], true);
        }
        let refused = PaperlessError::with(Kind::SentOn, Some("example.org".into()), None);
        assert!(matches!(handle_error(&item, refused.into()), Next::Done));
        let now = STATE.lock().unwrap().items.clone();
        assert!(now.len() == 1 && now[0].status == Status::Failed && !now[0].is_active() && now[0].is_editable());
        assert!(now[0].message.as_ref().unwrap().contains("(example.org)"));
        assert_eq!(std::fs::read(payload("r")).unwrap(), b"%PDF-1.4");
        {
            let mut s = STATE.lock().unwrap();
            (s.items, s.loaded) = (vec![], false);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn what_may_have_arrived() {
        let e = |k, code| anyhow::Error::new(PaperlessError::with(k, None, code));
        for e in [anyhow::anyhow!("cut off"), e(Kind::NoAnswer, None), e(Kind::NoUploadTask, None), e(Kind::NotPaperless, Some(200)), e(Kind::NotPaperless, Some(401)), e(Kind::Server, Some(502)), e(Kind::Server, Some(504))] {
            assert!(may_have_arrived(&e, true), "{e:?}");
            assert!(!may_have_arrived(&e, false), "{e:?}");
        }
        for e in [e(Kind::Server, Some(500)), e(Kind::TooLarge, Some(413)), e(Kind::SentOn, None), e(Kind::BadToken, Some(401))] {
            assert!(!may_have_arrived(&e, true), "{e:?}");
        }
    }

    /// Only what is over is removed: a folder or a file that can't be read now stays, and comes back later.
    #[test]
    fn what_cannot_be_read_stays() {
        use std::os::unix::fs::PermissionsExt;
        // (The build machine is root, whom a file without rights doesn't stop: only this thread isn't.)
        unsafe extern "C" {
            fn setfsuid(uid: u32) -> i32;
        }
        let _one = FOLDER.lock().unwrap_or_else(|e| e.into_inner());
        let d = dir();
        assert!(d.starts_with(std::env::temp_dir()), "only in a test folder");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // (Root gives it away; for anybody else this does nothing, and it is theirs already.)
        let _ = std::os::unix::fs::chown(&d, Some(65534), None);
        let me = unsafe { setfsuid(65534) };
        let rights = |p: &std::path::Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        for id in ["listed", "over", "shut", "secret", "other"] {
            std::fs::create_dir(d.join(id)).unwrap();
            std::fs::write(payload(id), b"%PDF-1.4").unwrap();
        }
        std::fs::rename(payload("other"), d.join("other").join("something")).unwrap();
        std::fs::create_dir(d.join("empty")).unwrap();
        let item = |id: &str, status: Status| Item { id: id.into(), status, ..rescued(None, &[], None).into_iter().find(|i| i.id == "listed").unwrap() };
        let saved = [item("listed", Status::Waiting), item("over", Status::Done)];
        rights(&d.join("shut"), 0);
        rights(&payload("secret"), 0);
        assert!(std::fs::read_dir(d.join("shut")).is_err() && std::fs::read(payload("secret")).is_err(), "can't be read");
        assert_eq!(rescued(None, &saved, None).len(), 0);
        tidy(&saved, &saved[..1]);
        let left = || {
            let mut v: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
            v.sort();
            v
        };
        assert_eq!(left(), ["listed", "other", "secret", "shut"]);
        // They can be read again: both are back.
        rights(&d.join("shut"), 0o700);
        rights(&payload("secret"), 0o600);
        let mut back: Vec<_> = rescued(None, &saved, None).into_iter().map(|i| (i.id, i.mime_type)).collect();
        back.sort();
        assert_eq!(back, [("secret".to_string(), "application/pdf".to_string()), ("shut".into(), "application/pdf".into())]);
        // The queue's folder itself can't be listed: nothing happens.
        rights(&d, 0o300);
        tidy(&saved, &[]);
        rights(&d, 0o700);
        assert_eq!(left(), ["listed", "other", "secret", "shut"]);
        unsafe { setfsuid(me as u32) };
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A sealed list that doesn't open: the key or the list? Files that wait and open say that it is the list.
    #[test]
    fn a_damaged_sealed_list_or_another_key() {
        let _one = FOLDER.lock().unwrap_or_else(|e| e.into_inner());
        let d = dir();
        assert!(d.starts_with(std::env::temp_dir()), "only in a test folder");
        let _ = std::fs::remove_dir_all(&d);
        let (key, other) = ([7u8; 32], [8u8; 32]);
        let good = sealed::seal(&key, b"[]");
        let cut = good[..good.len() - 5].to_vec();
        let mut changed = good.clone();
        changed[30] ^= 1;
        let copies = || std::fs::read_dir(dir()).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("queue.json.unreadable-")).count();
        for bad in [&cut, &changed, &sealed::seal(&key, b"")[..15].to_vec()] {
            std::fs::create_dir_all(d.join("a")).unwrap();
            std::fs::create_dir_all(d.join("b")).unwrap();
            std::fs::write(payload("a"), sealed::seal(&key, b"%PDF-1.4")).unwrap();
            // (One of the files may be damaged too.)
            std::fs::write(payload("b"), &sealed::seal(&key, b"%PDF-1.4")[..40]).unwrap();
            std::fs::write(index(), bad).unwrap();
            // Another key, a new one, or none: nothing is touched.
            for (k, new) in [(Some(&other), false), (Some(&other), true), (None, false)] {
                assert!(read_index(k, new).is_none());
                assert_eq!((copies(), &std::fs::read(index()).unwrap()), (0, bad));
            }
            // The right one: the list is kept and the files come back.
            assert_eq!(read_index(Some(&key), false), Some(vec![]));
            assert_eq!((copies(), &std::fs::read(index()).unwrap()), (1, bad));
            let back = rescued(Some(&key), &[], None);
            assert_eq!(back.len(), 2);
            assert!(back.iter().any(|i| i.id == "a" && i.mime_type == "application/pdf"));
            std::fs::remove_dir_all(&d).unwrap();
            // Nothing waits: nothing to lose, unless the key was made just now.
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(index(), bad).unwrap();
            assert!(read_index(Some(&key), true).is_none());
            assert_eq!(copies(), 0);
            assert_eq!(read_index(Some(&key), false), Some(vec![]));
            assert_eq!(copies(), 1);
            std::fs::remove_dir_all(&d).unwrap();
        }
    }
}
