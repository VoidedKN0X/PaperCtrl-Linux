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
    /// "Colour from wallpaper" (on by default since Ctrl Island): the tones come from the phone's accent
    /// colour instead of PaperCtrl's violet. A new key, so the old switch (off by default before)
    /// doesn't carry over, as on Android.
    pub wallpaper_colour: bool,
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
    /// "Run in the background": PaperCtrl keeps running after its window closes and starts at login
    /// (waiting uploads, the inbox reminder, ntfy). Off: nothing runs while it's closed.
    pub run_in_background: bool,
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
            wallpaper_colour: true,
            reduce_transparency: false,
            scan_filter: "ENHANCED".into(),
            auto_capture: true,
            pdf_quality: "STANDARD".into(),
            documents_grid: false,
            notify_added: true,
            notify_failed: true,
            inbox_digest: false,
            run_in_background: true,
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
}

pub fn dir() -> PathBuf {
    base(gtk::glib::user_config_dir(), "config").join("paperctrl")
}

fn base(_own: PathBuf, _kind: &str) -> PathBuf {
    // The unit tests have a folder of their own, on any machine.
    #[cfg(test)]
    let _own = std::env::temp_dir().join(format!("paperctrl-tests-{}", std::process::id())).join(_kind);
    _own
}

/// App-private data that isn't settings: the upload queue, scans, kept documents, list caches.
pub fn data_dir() -> PathBuf {
    base(gtk::glib::user_data_dir(), "data").join("paperctrl")
}

/// Viewed documents (deleted on start and when the app lock locks).
pub fn cache_dir() -> PathBuf {
    base(gtk::glib::user_cache_dir(), "cache").join("paperctrl")
}

pub fn path() -> PathBuf {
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
    let p = read();
    let _ = CACHE.try_with(|c| c.replace(Some(p.clone())));
    p
}

/// Reads the file from any thread (Tokio workers have no cache of their own).
pub fn read() -> Prefs {
    crate::intact::load(&path())
}

/// False: it couldn't be written (which is said, saved.rs); the change then lasts until the app stops.
pub fn save(p: &Prefs) -> bool {
    let ok = crate::saved::json(p, |b| crate::intact::write(&path(), b));
    let _ = CACHE.try_with(|c| c.replace(Some(p.clone())));
    let list: Vec<_> = WATCHERS.with(|w| {
        let mut w = w.borrow_mut();
        w.retain(|(r, _)| r.upgrade().is_some());
        w.iter().map(|(_, f)| f.clone()).collect()
    });
    for f in list {
        f(p);
    }
    ok
}

/// Changes the settings with `f` and saves them.
pub fn update(f: impl FnOnce(&mut Prefs)) -> Prefs {
    let mut p = load();
    f(&mut p);
    save(&p);
    p
}

