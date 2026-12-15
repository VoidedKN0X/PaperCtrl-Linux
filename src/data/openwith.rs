// SPDX-License-Identifier: GPL-3.0-only
//! "Open with PaperCtrl" for PDFs and pictures (the Linux side of Android's "Share to PaperCtrl"),
//! only once it's chosen in Settings: a desktop entry of its own lists those types, so PaperCtrl's
//! main entry claims none and never becomes the phone's PDF or picture viewer by itself.

use std::path::PathBuf;

const TYPES: &str = "application/pdf;image/jpeg;image/png;image/webp;image/tiff;image/gif;image/heic;";

fn path() -> PathBuf {
    gtk::glib::user_data_dir().join("applications").join(format!("{}.Upload.desktop", crate::app_id()))
}

/// PaperCtrl is offered under "Open with" for PDFs and pictures.
pub fn enabled() -> bool {
    path().is_file()
}

/// Offers PaperCtrl under "Open with" (or stops offering it). False when the entry couldn't be written.
pub fn set(on: bool) -> bool {
    let p = path();
    let ok = if on {
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=PaperCtrl\nComment=Upload to Paperless-ngx\nExec={} %U\nIcon=com.vknxworks.PaperCtrl\nTerminal=false\nNoDisplay=true\nMimeType={TYPES}\n",
            crate::notify::installed_exe()
        );
        p.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(&p, entry).is_ok()
    } else {
        !p.exists() || std::fs::remove_file(&p).is_ok()
    };
    // The MIME cache of that folder, where the system keeps one.
    if let Some(d) = p.parent() {
        let _ = std::process::Command::new("update-desktop-database").arg("-q").arg(d).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(|mut c| std::thread::spawn(move || c.wait()));
    }
    ok
}

/// An entry left from an older install with a path that changed: written again.
pub fn refresh() {
    if enabled() {
        let now = std::fs::read_to_string(path()).unwrap_or_default();
        if !now.contains(&format!("Exec={} %U", crate::notify::installed_exe())) {
            set(true);
        }
    }
}
