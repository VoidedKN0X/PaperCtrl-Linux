// SPDX-License-Identifier: GPL-3.0-only
//! The app's settings (AppSettings.kt): a JSON file in ~/.config/paperctrl. Not secret: the
//! servers' tokens live in servers.rs, the lock's keys in lock.rs.

use std::cell::RefCell;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Prefs {
    /// "system", "light", "dark" or "black".
    pub theme: String,
    /// The phone's accent colour instead of PaperCtrl's violet (Android: colour from wallpaper).
    pub system_accent: bool,
    /// Solid panels instead of glass.
    pub reduce_transparency: bool,
    /// Last filter picked in the scanner, used for new pages (ScanFilter name).
    pub scan_filter: String,
    pub auto_capture: bool,
    /// "COMPACT", "STANDARD" or "HIGH".
    pub pdf_quality: String,
    pub documents_grid: bool,
    pub notify_added: bool,
    pub notify_failed: bool,
    pub inbox_digest: bool,
    /// Push from Paperless through ntfy.
    pub push_enabled: bool,
    /// Your ntfy server, e.g. https://ntfy.example.com.
    pub push_server: String,
    /// The topic PaperCtrl listens on (made once, "up" + random letters, as ntfy's UnifiedPush topics).
    pub push_topic: String,
    /// App lock: "IMMEDIATELY", "MINUTE_1", "MINUTES_5", "MINUTES_15", "HOUR_1" or "RESTART".
    pub lock_timeout: String,
    /// "Hide in screenshots" (kept for the settings file; Phosh can't hide windows from screenshots).
    pub hide_screenshots: bool,
    /// "Hide in recent apps" (kept for the settings file; Phosh's overview has no blank cards).
    pub hide_recents: bool,
    /// Open lists and documents check the server again every 30 seconds.
    pub live_updates: bool,
    /// The server in use (its id).
    pub active_server: String,
    /// The day the inbox reminder last came (yyyy-mm-dd), so it comes once a day.
    pub digest_day: String,
    /// The notification permission was asked about once (Linux: the first-run notice).
    pub notify_asked: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            system_accent: false,
            reduce_transparency: false,
            scan_filter: "ENHANCED".into(),
            auto_capture: true,
            pdf_quality: "STANDARD".into(),
            documents_grid: false,
            notify_added: true,
            notify_failed: true,
            inbox_digest: false,
            push_enabled: false,
            push_server: String::new(),
            push_topic: String::new(),
            lock_timeout: "IMMEDIATELY".into(),
            hide_screenshots: false,
            hide_recents: false,
            live_updates: true,
            active_server: String::new(),
            digest_day: String::new(),
            notify_asked: false,
        }
    }
}

/// How large and sharp scanned pages are in the PDF (PdfQualityChoice).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PdfQuality {
    /// Longest side of a page image, in pixels. 2339 px is an A4 page at 200 dpi.
    pub max_side: usize,
    pub jpeg_quality: u8,
    /// Resolution the page size is calculated from, so pages come out at their real paper size.
    pub dpi: u32,
}

pub const QUALITIES: [(&str, &str); 3] = [("COMPACT", "Compact (150 dpi)"), ("STANDARD", "Standard (200 dpi)"), ("HIGH", "High (300 dpi)")];

pub fn quality(name: &str) -> PdfQuality {
    match name {
        "COMPACT" => PdfQuality { max_side: 1754, jpeg_quality: 72, dpi: 150 },
        "HIGH" => PdfQuality { max_side: 3508, jpeg_quality: 88, dpi: 300 },
        _ => PdfQuality { max_side: 2339, jpeg_quality: 82, dpi: 200 },
    }
}

pub fn quality_label(name: &str) -> &'static str {
    crate::i18n::t(QUALITIES.iter().find(|(k, _)| *k == name).map(|(_, l)| *l).unwrap_or(QUALITIES[1].1))
}

impl Prefs {
    /// Seconds away before the app lock asks again; None = only after a restart.
    pub fn lock_timeout_secs(&self) -> Option<i64> {
        match self.lock_timeout.as_str() {
            "MINUTE_1" => Some(60),
            "MINUTES_5" => Some(300),
            "MINUTES_15" => Some(900),
            "HOUR_1" => Some(3600),
            "RESTART" => None,
            _ => Some(0),
        }
    }
    /// The push address Paperless posts to: <server>/<topic> (as ntfy hands out for UnifiedPush).
    pub fn push_endpoint(&self) -> Option<String> {
        if self.push_server.is_empty() || self.push_topic.is_empty() {
            return None;
        }
        Some(format!("{}/{}?up=1", self.push_server.trim_end_matches('/'), self.push_topic))
    }
}

pub fn dir() -> PathBuf {
    gtk::glib::user_config_dir().join("paperctrl")
}

/// App-private data that isn't settings: the upload queue, scans, kept documents, list caches.
pub fn data_dir() -> PathBuf {
    gtk::glib::user_data_dir().join("paperctrl")
}

/// Viewed documents (deleted on start and when the app lock locks).
pub fn cache_dir() -> PathBuf {
    gtk::glib::user_cache_dir().join("paperctrl")
}

fn path() -> PathBuf {
    dir().join("settings.json")
}

thread_local! {
    static CACHE: RefCell<Option<Prefs>> = const { RefCell::new(None) };
    static WATCHERS: RefCell<Vec<(gtk::glib::WeakRef<gtk::Widget>, std::rc::Rc<dyn Fn(&Prefs)>)>> = const { RefCell::new(Vec::new()) };
}

pub fn load() -> Prefs {
    if let Some(p) = CACHE.try_with(|c| c.borrow().clone()).ok().flatten() {
        return p;
    }
    let p: Prefs = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let _ = CACHE.try_with(|c| c.replace(Some(p.clone())));
    p
}

/// Reads the file from any thread (Tokio workers have no cache of their own).
pub fn read() -> Prefs {
    std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(p: &Prefs) {
    let path = path();
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(j) = serde_json::to_vec_pretty(p) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, j).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
    let _ = CACHE.try_with(|c| c.replace(Some(p.clone())));
    let list: Vec<_> = WATCHERS.with(|w| {
        let mut w = w.borrow_mut();
        w.retain(|(r, _)| r.upgrade().is_some());
        w.iter().map(|(_, f)| f.clone()).collect()
    });
    for f in list {
        f(p);
    }
}

/// Changes the settings with `f` and saves them.
pub fn update(f: impl FnOnce(&mut Prefs)) -> Prefs {
    let mut p = load();
    f(&mut p);
    save(&p);
    p
}

/// Calls `f` after every change while `owner` is alive.
pub fn watch(owner: &impl gtk::prelude::IsA<gtk::Widget>, f: impl Fn(&Prefs) + 'static) {
    use gtk::prelude::*;
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    WATCHERS.with(|w| w.borrow_mut().push((weak, std::rc::Rc::new(f))));
}
