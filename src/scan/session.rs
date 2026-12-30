// SPDX-License-Identifier: GPL-3.0-only
//! The document being scanned (ScanSession.kt): its pages, in order. Photos live in app-private storage
//! and survive the app being closed; they're deleted once the document is queued or discarded.
//!
//! The photos and processed previews are sealed with the data key (data/sealed.rs) and only ever
//! decrypted in memory. `pages.json` (order, corners, filter) holds nothing of the pages themselves.
//! Sealed photos that can't be opened turn `unreadable` on: nothing is added, changed or deleted then.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::data::sealed;
use crate::scan::engine::{self, Corner, Rgba, ScanFilter};

/// Phone cameras capture far more than a page needs.
pub const MAX_PHOTO_SIDE: usize = 3000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CornerJson {
    pub x: f32,
    pub y: f32,
}

/// One scanned page: the captured photo and how to turn it into a clean page.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ScanPage {
    pub id: String,
    pub corners: Vec<CornerJson>,
    #[serde(default)]
    pub rotation: i32,
    #[serde(default = "enhanced")]
    pub filter: String,
    /// Bumped on every change, so previews know to redraw.
    #[serde(default)]
    pub version: i64,
}

fn enhanced() -> String {
    "ENHANCED".into()
}

impl ScanPage {
    pub fn corners(&self) -> [Corner; 4] {
        if self.corners.len() != 4 {
            return engine::FULL_PAGE;
        }
        [0, 1, 2, 3].map(|i| Corner { x: self.corners[i].x, y: self.corners[i].y })
    }
    pub fn set_corners(&mut self, c: &[Corner; 4]) {
        self.corners = c.iter().map(|c| CornerJson { x: c.x, y: c.y }).collect();
    }
    pub fn filter(&self) -> ScanFilter {
        ScanFilter::from_name(&self.filter).unwrap_or(ScanFilter::Enhanced)
    }
}

struct State {
    pages: Vec<ScanPage>,
    unreadable: bool,
    /// [unreadable] only because the keyring didn't answer.
    silent: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn dir() -> PathBuf {
    crate::data::prefs::data_dir().join("scan-session")
}
pub fn index() -> PathBuf {
    dir().join("pages.json")
}
fn photo(id: &str) -> PathBuf {
    dir().join(format!("{id}.jpg"))
}
fn preview_path(p: &ScanPage, side: usize) -> PathBuf {
    dir().join(format!("{}.p{}-{side}.jpg", p.id, p.version))
}

/// Photos that aren't in the list (it was damaged) come back as pages, uncropped, in the order they were taken.
fn rescued(known: &[ScanPage]) -> Vec<ScanPage> {
    let mut v: Vec<(std::time::SystemTime, ScanPage)> = vec![];
    for e in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // (Previews are "<id>.p<version>-<side>.jpg".)
        let Some(id) = name.strip_suffix(".jpg").filter(|i| !i.contains('.')) else { continue };
        if known.iter().all(|p| p.id != id) {
            let at = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            v.push((at, ScanPage { id: id.into(), corners: vec![], rotation: 0, filter: enhanced(), version: 1 }));
        }
    }
    v.sort_by_key(|(at, _)| *at);
    v.into_iter().map(|(_, p)| p).collect()
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut g = STATE.lock().expect("scan state");
    if g.is_none() {
        // (Asked without holding the pages: nobody waits for them behind the keyring's question.)
        drop(g);
        let found = crate::data::keys::find(crate::data::keys::DATA, true);
        g = STATE.lock().expect("scan state");
        g.get_or_insert_with(|| read_all(found));
    }
    let s = g.as_mut().expect("just read");
    let (out, silent) = (f(s), s.silent);
    drop(g);
    if silent {
        again();
    }
    out
}

/// The keyring didn't answer: the pages are looked at again as soon as it does (its password question isn't shown
/// again for that, see guard.rs).
fn again() {
    static AGAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if AGAIN.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let mut wait = 3;
        while silent() {
            std::thread::sleep(std::time::Duration::from_secs(wait));
            check();
            wait = (wait * 2).min(30);
        }
        AGAIN.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

/// Asks for the key once more, when the pages couldn't be opened without it.
fn check() {
    if !STATE.lock().is_ok_and(|g| g.as_ref().is_some_and(|s| s.unreadable)) {
        return;
    }
    let found = crate::data::keys::find(crate::data::keys::DATA, true);
    if let Ok(mut g) = STATE.lock()
        && g.as_ref().is_some_and(|s| s.unreadable)
    {
        *g = Some(read_all(found));
    }
    changed();
}

/// The scanned pages on the disk; [found] is what the keyring says about their key.
fn read_all(found: Result<Option<[u8; 32]>, crate::data::keys::NoAnswer>) -> State {
    let silent = sealed::silent(&found);
    let key = found.ok().flatten();
    let pages: Vec<ScanPage> = crate::intact::load(&index());
    let mut pages: Vec<ScanPage> = pages.into_iter().filter(|p| photo(&p.id).exists()).collect();
    // (Only then: a page removed just before PaperCtrl was stopped stays removed.)
    if !crate::intact::complete(&index()) || !index().exists() {
        pages.extend(rescued(&pages));
    }
    // Can the sealed photos be opened? A key that opens one opens them all.
    // (One that doesn't open while another does is a damaged photo, not another key.)
    let mut shut = pages.iter().map(|p| photo(&p.id)).filter(|p| sealed::is_sealed_file(p)).peekable();
    let unreadable = shut.peek().is_some() && !shut.any(|p| sealed::read(key.as_ref(), &p).is_ok());
    if !unreadable {
        if let (Some(k), Ok(rd)) = (key, std::fs::read_dir(dir())) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().ends_with(".jpg") && !sealed::is_sealed_file(&e.path()) {
                    sealed::seal_in_place(&k, &e.path());
                }
            }
        }
    }
    State { pages, unreadable, silent: unreadable && silent }
}

pub fn pages() -> Vec<ScanPage> {
    with(|s| s.pages.clone())
}
pub fn unreadable() -> bool {
    with(|s| s.unreadable)
}

/// [unreadable] only because the keyring doesn't answer.
pub fn silent() -> bool {
    STATE.lock().is_ok_and(|g| g.as_ref().is_some_and(|s| s.silent))
}

thread_local! {
    static WATCHERS: std::cell::RefCell<Vec<(gtk::glib::WeakRef<gtk::Widget>, std::rc::Weak<dyn Fn()>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn watch(owner: &impl gtk::prelude::IsA<gtk::Widget>, f: impl Fn() + 'static) {
    use gtk::prelude::*;
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    WATCHERS.with(|w| w.borrow_mut().push((weak, crate::ui::release::tie(owner, std::rc::Rc::new(f) as std::rc::Rc<dyn Fn()>))));
}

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
    });
}

fn mutate(f: impl FnOnce(&mut Vec<ScanPage>)) {
    let ok = with(|s| {
        if s.unreadable {
            return false;
        }
        f(&mut s.pages);
        if let Ok(j) = serde_json::to_vec(&s.pages) {
            crate::saved::tell(sealed::write_atomic(&index(), &j));
        }
        true
    });
    if ok {
        changed();
    }
}

fn read_image(p: &Path) -> anyhow::Result<Vec<u8>> {
    sealed::read(sealed::key(true).as_ref(), p)
}

fn write_image(p: &Path, jpeg: &[u8]) -> std::io::Result<()> {
    sealed::write(sealed::key(true).as_ref(), p, jpeg)
}

/// The captured photo of page `id`, decoded with its longest side at most `max_side`.
pub fn decode_photo(id: &str, max_side: usize) -> anyhow::Result<Rgba> {
    let img = crate::pdf::decode_bytes(&read_image(&photo(id))?)?;
    Ok(engine::scale_rgba(&img, max_side))
}

/// Adds a photo (already upright) as a page, or replaces `replace`'s photo. Off the main thread.
pub fn add_photo(img: Rgba, filter: ScanFilter, replace: Option<&str>) -> anyhow::Result<ScanPage> {
    anyhow::ensure!(!unreadable(), "the scanned pages can't be opened");
    let img = engine::scale_rgba(&img, MAX_PHOTO_SIDE);
    let corners = engine::detect_rgba(&img).unwrap_or(engine::FULL_PAGE);
    let id = replace.map(str::to_string).unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let jpeg = crate::pdf::jpeg(&img, 90)?;
    std::fs::create_dir_all(dir())?;
    write_image(&photo(&id), &jpeg)?;
    let existing = replace.and_then(|r| pages().into_iter().find(|p| p.id == r));
    let mut page = existing.clone().unwrap_or(ScanPage { id: id.clone(), corners: vec![], rotation: 0, filter: filter.name().into(), version: 0 });
    page.set_corners(&corners);
    page.rotation = 0;
    page.version += 1;
    let p2 = page.clone();
    mutate(move |list| {
        if existing.is_some() {
            for p in list.iter_mut() {
                if p.id == p2.id {
                    *p = p2.clone();
                }
            }
        } else {
            list.push(p2);
        }
    });
    Ok(page)
}

/// Adds an image file (from "Add from gallery") as a page.
pub fn add_file(path: &Path, filter: ScanFilter) -> anyhow::Result<ScanPage> {
    let img = crate::pdf::decode(path, Some(MAX_PHOTO_SIDE))?;
    add_photo(img, filter, None)
}

pub fn update(page: &ScanPage) {
    let mut p = page.clone();
    p.version += 1;
    mutate(move |list| {
        for x in list.iter_mut() {
            if x.id == p.id {
                *x = p.clone();
            }
        }
    });
}

pub fn remove(id: &str) {
    if unreadable() {
        return;
    }
    mutate(|list| list.retain(|p| p.id != id));
    if let Ok(rd) = std::fs::read_dir(dir()) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with(id) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

pub fn reorder(ids: &[String]) {
    let ids = ids.to_vec();
    mutate(move |list| {
        let mut out: Vec<ScanPage> = ids.iter().filter_map(|id| list.iter().find(|p| &p.id == id).cloned()).collect();
        out.extend(list.iter().filter(|p| !ids.contains(&p.id)).cloned());
        *list = out;
    });
}

pub fn apply_filter_to_all(filter: ScanFilter) {
    mutate(move |list| {
        for p in list.iter_mut() {
            p.filter = filter.name().into();
            p.version += 1;
        }
    });
}

/// Deletes every page and photo.
pub fn clear() {
    if unreadable() {
        return;
    }
    mutate(|list| list.clear());
    if let Ok(rd) = std::fs::read_dir(dir()) {
        for e in rd.flatten() {
            if e.path() != index() {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// A small processed image of `page` (a JPEG) for lists and the editor, kept per page version.
pub fn preview(page: &ScanPage, max_side: usize) -> Option<Vec<u8>> {
    let out = preview_path(page, max_side);
    if out.exists() {
        if let Ok(b) = read_image(&out) {
            return Some(b);
        }
    }
    let src = read_image(&photo(&page.id)).ok()?;
    let img = engine::scale_rgba(&crate::pdf::decode_bytes(&src).ok()?, max_side * 2);
    let r = engine::render(&img, &page.corners(), page.filter(), page.rotation, max_side);
    let jpeg = crate::pdf::jpeg(&r, 80).ok()?;
    if let Ok(rd) = std::fs::read_dir(dir()) {
        let prefix = format!("{}.p", page.id);
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) && e.file_name().to_string_lossy().ends_with(&format!("-{max_side}.jpg")) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let _ = write_image(&out, &jpeg);
    Some(jpeg)
}

/// Builds the PDF of all pages into `target`, one page at a time.
pub fn write_pdf(target: &Path, q: crate::data::prefs::PdfQuality) -> anyhow::Result<()> {
    let list = pages();
    crate::pdf::write_pdf(target, list.len(), q.dpi, |i| {
        let p = &list[i];
        let img = crate::pdf::decode_bytes(&read_image(&photo(&p.id))?)?;
        let img = engine::scale_rgba(&img, MAX_PHOTO_SIDE);
        let r = engine::render(&img, &p.corners(), p.filter(), p.rotation, q.max_side);
        Ok(crate::pdf::JpegPage { jpeg: crate::pdf::jpeg(&r, q.jpeg_quality)?, width: r.width, height: r.height })
    })
}

/// "Try again", and when the keyring answers again: checks once more whether the sealed photos can be opened.
pub fn reload() {
    crate::rt::rt().spawn_blocking(check);
}

/// "Start empty": moves the pages that can't be opened aside (kept, not deleted).
pub fn set_aside() -> bool {
    if !unreadable() {
        return true;
    }
    if silent() {
        return false;
    }
    let aside = crate::data::prefs::data_dir().join(format!("scan-session.unreadable-{}", crate::fmt::now_ms()));
    let ok = std::fs::rename(dir(), aside).is_ok();
    if ok {
        let _ = std::fs::create_dir_all(dir());
        if let Ok(mut g) = STATE.lock() {
            *g = Some(State { pages: vec![], unreadable: false, silent: false });
        }
        changed();
    }
    ok
}

/// True when a page preview is (almost) one flat tone: nothing written on it.
pub fn looks_blank(jpeg: &[u8]) -> bool {
    let Ok(img) = crate::pdf::decode_bytes(jpeg) else { return false };
    let (w, h) = (img.width, img.height);
    // Skip the outer 8 % where shadows and paper edges sit.
    let (x0, y0) = (w * 8 / 100, h * 8 / 100);
    let (mut n, mut sum, mut sq) = (0f64, 0f64, 0f64);
    let mut y = y0;
    while y < h.saturating_sub(y0) {
        let mut x = x0;
        while x < w.saturating_sub(x0) {
            let o = (y * w + x) * 4;
            let l = 0.299 * img.px[o] as f64 + 0.587 * img.px[o + 1] as f64 + 0.114 * img.px[o + 2] as f64;
            sum += l;
            sq += l * l;
            n += 1.0;
            x += 8;
        }
        y += 8;
    }
    if n == 0.0 {
        return false;
    }
    let mean = sum / n;
    let sd = (sq / n - mean * mean).max(0.0).sqrt();
    mean > 150.0 && sd < 6.0
}
