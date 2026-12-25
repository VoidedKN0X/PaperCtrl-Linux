// SPDX-License-Identifier: GPL-3.0-only
//! Document files on the phone (DocumentFiles.kt, OfflineStore.kt, ListCache):
//!
//! - **Viewed documents** go to ~/.cache/paperctrl/docs, are downloaded once per app run and deleted when
//!   the app starts, when a server is removed and, with the app lock on, every time it locks. They're
//!   not encrypted: poppler and "Open with" need a real file.
//! - **The first page of the lists** per server is kept sealed (data/sealed.rs) so it can be browsed
//!   offline. Only a cache: one that can't be opened is deleted and fetched again.
//! - **Documents kept on the phone** (~/.local/share/paperctrl/offline/<server>/<id>.{json,bin}) are always
//!   sealed, at most 32 MB, and never deleted by the app on its own.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::api::Client;
use crate::api::models::{Document, Page};
use crate::data::prefs::{cache_dir, data_dir};
use crate::data::sealed;

/// A document file kept on the phone for viewing.
#[derive(Clone, Debug)]
pub struct LocalFile {
    pub path: PathBuf,
    pub name: String,
    pub mime: String,
}

fn hash(s: &str) -> String {
    hex::encode(&sha2::Sha256::digest(s.as_bytes())[..8])
}

fn viewed_root() -> PathBuf {
    cache_dir().join("docs")
}

/// Deletes every viewed document (start-up, a removed server, the app lock locking).
pub fn clear_viewed() {
    let _ = std::fs::remove_dir_all(viewed_root());
    let _ = std::fs::remove_dir_all(cache_dir().join("shared"));
}

/// A plain file name with the right extension, without path separators or control characters.
pub fn safe_name(raw: &str, mime: &str) -> String {
    let mut name: String = raw.chars().map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c }).collect();
    name = name.trim().trim_start_matches('.').chars().take(150).collect();
    if name.is_empty() {
        name = "document".into();
    }
    if !name.contains('.') {
        if let Some(ext) = extension_for(mime) {
            name = format!("{name}.{ext}");
        }
    }
    name
}

pub fn extension_for(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "application/pdf" => "pdf",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/tiff" => "tiff",
        "image/gif" => "gif",
        "image/heic" => "heic",
        "text/plain" => "txt",
        "text/csv" => "csv",
        "text/html" => "html",
        "text/rtf" => "rtf",
        "message/rfc822" => "eml",
        "application/zip" => "zip",
        "application/msword" => "doc",
        "application/vnd.ms-excel" => "xls",
        "application/vnd.ms-powerpoint" => "ppt",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "pptx",
        "application/vnd.oasis.opendocument.text" => "odt",
        "application/vnd.oasis.opendocument.spreadsheet" => "ods",
        "application/vnd.oasis.opendocument.presentation" => "odp",
        _ => return None,
    })
}

/// The MIME type for a file name (what Paperless accepts), "application/octet-stream" otherwise.
pub fn mime_for(name: &str) -> String {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    let m = match ext.as_str() {
        "pdf" => "application/pdf",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "tif" | "tiff" => "image/tiff",
        "gif" => "image/gif",
        "heic" | "heif" => "image/heic",
        "txt" | "md" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "rtf" => "text/rtf",
        "eml" => "message/rfc822",
        "doc" => "application/msword",
        "xls" => "application/vnd.ms-excel",
        "ppt" => "application/vnd.ms-powerpoint",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "odp" => "application/vnd.oasis.opendocument.presentation",
        _ => {
            return gtk::gio::content_type_guess(Some(name), None).0.as_str().to_string().pipe(|g| {
                let m = gtk::gio::content_type_get_mime_type(&g).map(|m| m.to_string()).unwrap_or_default();
                if m.is_empty() { "application/octet-stream".to_string() } else { m }
            });
        }
    };
    m.to_string()
}

trait Pipe: Sized {
    fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}
impl<T> Pipe for T {}

/// The document's file: the archived (searchable PDF) version, or the original. Downloaded once per
/// app run; `progress` reports 0..1 while downloading.
pub async fn fetch(client: &Client, doc: &Document, original: bool, version: Option<i64>, progress: impl Fn(f64) + Send) -> Result<LocalFile> {
    let use_original = original || !doc.has_archive();
    let name = if use_original { doc.original_file_name.clone().unwrap_or_else(|| format!("document-{}", doc.id)) } else { doc.archived_file_name.clone().unwrap_or_else(|| format!("document-{}.pdf", doc.id)) };
    let mime = if use_original { doc.mime_type.clone().unwrap_or_else(|| "application/octet-stream".into()) } else { "application/pdf".into() };
    let dir = viewed_root().join(hash(&client.base));
    let target = dir.join(format!("{}-{}{}-{}", doc.id, if use_original { "o" } else { "a" }, version.map(|v| format!("-v{v}")).unwrap_or_default(), hash(doc.modified.as_deref().unwrap_or(""))));
    if target.metadata().is_ok_and(|m| m.len() > 0) {
        return Ok(LocalFile { path: target, name: safe_name(&name, &mime), mime });
    }
    client.download(client.download_url(doc.id, use_original, version), &target, progress).await?;
    Ok(LocalFile { path: target, name: safe_name(&name, &mime), mime })
}

/// Drops the cached files of document `id`, after its pages were changed on the server.
pub fn forget(client: &Client, id: i64) {
    let dir = viewed_root().join(hash(&client.base));
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with(&format!("{id}-")) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// ~/Downloads/PaperCtrl (the XDG download folder).
pub fn downloads_dir() -> PathBuf {
    gtk::glib::user_special_dir(gtk::glib::UserDirectory::Downloads).unwrap_or_else(|| gtk::glib::home_dir().join("Downloads")).join("PaperCtrl")
}

/// Saves a copy to Downloads/PaperCtrl under a name that isn't taken yet. Returns the name.
pub fn save_to_downloads(src: &Path, name: &str) -> Result<String> {
    let dir = downloads_dir();
    std::fs::create_dir_all(&dir)?;
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    let mut target = dir.join(name);
    let mut n = 1;
    while target.exists() {
        target = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    std::fs::copy(src, &target)?;
    Ok(target.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default())
}

/// A copy under the document's own name, for "Open with…" and sharing (in the cache, emptied with it).
pub fn shareable(file: &LocalFile) -> Result<PathBuf> {
    let dir = cache_dir().join("shared");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let target = dir.join(&file.name);
    std::fs::copy(&file.path, &target)?;
    Ok(target)
}

// ---------------------------------------------------------------- list cache

fn list_file(server: &str, key: &str) -> PathBuf {
    data_dir().join("list-cache").join(format!("{}-{}.json", server.chars().take(36).collect::<String>(), hash(key)))
}

pub fn list_save(server: &str, key: &str, page: &Page<Document>) {
    let mut p = page.clone();
    for d in p.results.iter_mut() {
        d.content = None;
    }
    if let Ok(j) = serde_json::to_vec(&p) {
        let _ = sealed::write(sealed::key(true).as_ref(), &list_file(server, key), &j);
    }
}

pub fn list_load(server: &str, key: &str) -> Option<Page<Document>> {
    let f = list_file(server, key);
    if !f.exists() {
        return None;
    }
    match sealed::read(sealed::key(false).as_ref(), &f) {
        Ok(b) => serde_json::from_slice(&b).ok(),
        Err(_) => {
            // Only a cache: one that can't be opened is dropped and fetched again.
            let _ = std::fs::remove_file(f);
            None
        }
    }
}

pub fn list_clear(server: &str) {
    let prefix: String = server.chars().take(36).collect();
    if let Ok(rd) = std::fs::read_dir(data_dir().join("list-cache")) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

// ---------------------------------------------------------------- kept on this phone

/// What is kept on the phone about one document: its details (with the OCR text) and which file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OfflineEntry {
    pub doc: Document,
    #[serde(rename = "fileName")]
    pub file_name: String,
    #[serde(rename = "mimeType")]
    pub mime_type: String,
    pub original: bool,
    /// Milliseconds since 1970.
    #[serde(rename = "savedAt")]
    pub saved_at: i64,
    pub size: i64,
}

/// GCM needs the whole file in memory, so larger files aren't kept.
pub const OFFLINE_MAX: u64 = 32 * 1024 * 1024;

#[derive(Debug)]
pub enum KeepError {
    TooLarge,
    NoKey,
    /// An older copy that can't be opened couldn't be moved aside.
    InTheWay,
}
impl std::fmt::Display for KeepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            KeepError::TooLarge => "too large to keep offline",
            KeepError::NoKey => "no data key",
            KeepError::InTheWay => "an older copy is in the way",
        })
    }
}
impl std::error::Error for KeepError {}

fn offline_dir(server: &str) -> PathBuf {
    let s: String = server.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(36).collect();
    data_dir().join("offline").join(if s.is_empty() { "server".into() } else { s })
}

pub fn offline_ids(server: &str) -> Vec<i64> {
    std::fs::read_dir(offline_dir(server))
        .map(|rd| rd.flatten().filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".json").and_then(|x| x.parse().ok())).collect())
        .unwrap_or_default()
}

pub fn is_kept(server: &str, id: i64) -> bool {
    offline_dir(server).join(format!("{id}.json")).exists()
}

/// Puts a copy that `key` can't open next to itself. Err: that failed, so nothing may be written in its place.
fn set_aside_if_unreadable(key: &[u8; 32], f: &Path) -> std::io::Result<Option<PathBuf>> {
    match std::fs::symlink_metadata(f) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        r => r?,
    };
    if std::fs::read(f).is_ok_and(|b| sealed::open(key, &b).is_ok()) {
        return Ok(None);
    }
    let to = PathBuf::from(format!("{}.unreadable-{}", f.display(), crate::fmt::now_ms()));
    std::fs::rename(f, &to).map(|_| Some(to))
}

/// Keeps `doc` and its downloaded `file` on the phone, encrypted.
pub fn keep(server: &str, doc: &Document, file: &LocalFile, original: bool) -> Result<OfflineEntry> {
    let size = std::fs::metadata(&file.path)?.len();
    if size > OFFLINE_MAX {
        return Err(KeepError::TooLarge.into());
    }
    let k = sealed::key(true).ok_or(KeepError::NoKey)?;
    let dir = offline_dir(server);
    std::fs::create_dir_all(&dir)?;
    let entry = OfflineEntry { doc: doc.clone(), file_name: file.name.clone(), mime_type: file.mime.clone(), original, saved_at: crate::fmt::now_ms(), size: size as i64 };
    let plain = std::fs::read(&file.path)?;
    let data = sealed::seal_checked(&k, &plain).ok_or(KeepError::NoKey)?;
    let meta = sealed::seal_checked(&k, &serde_json::to_vec(&entry)?).ok_or(KeepError::NoKey)?;
    let (df, mf) = (dir.join(format!("{}.bin", doc.id)), dir.join(format!("{}.json", doc.id)));
    // An older copy this key can't open isn't overwritten: it's moved aside.
    let old = set_aside_if_unreadable(&k, &df).map_err(|_| KeepError::InTheWay)?;
    if set_aside_if_unreadable(&k, &mf).is_err() {
        if let Some(o) = old {
            let _ = std::fs::rename(o, &df);
        }
        return Err(KeepError::InTheWay.into());
    }
    sealed::write_atomic(&df, &data)?;
    sealed::write_atomic(&mf, &meta)?;
    Ok(entry)
}

/// The kept details of document `id`, or None when it isn't kept or can't be opened.
pub fn offline_entry(server: &str, id: i64) -> Option<OfflineEntry> {
    let f = offline_dir(server).join(format!("{id}.json"));
    let b = std::fs::read(f).ok()?;
    if !sealed::is_sealed(&b) {
        return None;
    }
    let k = sealed::key(false)?;
    serde_json::from_slice(&sealed::open(&k, &b).ok()?).ok()
}

/// Every kept document of `server`, newest copy first; unreadable ones last.
pub fn offline_list(server: &str) -> Vec<(i64, Option<OfflineEntry>)> {
    let mut v: Vec<_> = offline_ids(server).into_iter().map(|id| (id, offline_entry(server, id))).collect();
    v.sort_by_key(|(_, e)| (e.is_none(), -e.as_ref().map(|e| e.saved_at).unwrap_or(0)));
    v
}

/// The kept file, decrypted into the viewer's cache folder so it can be shown, shared or opened.
pub fn offline_open(server: &str, id: i64) -> Result<LocalFile> {
    let e = offline_entry(server, id).ok_or_else(|| anyhow::anyhow!("not kept"))?;
    let k = sealed::key(false).ok_or_else(|| anyhow::anyhow!("no key"))?;
    let src = std::fs::read(offline_dir(server).join(format!("{id}.bin")))?;
    let dir = viewed_root().join("offline");
    std::fs::create_dir_all(&dir)?;
    let target = dir.join(format!("{}-{id}-{}", hash(server), e.saved_at));
    if target.metadata().map(|m| m.len() as i64 != e.size).unwrap_or(true) {
        let plain = sealed::open(&k, &src)?;
        sealed::write_atomic(&target, &plain)?;
    }
    Ok(LocalFile { path: target, name: safe_name(&e.file_name, &e.mime_type), mime: e.mime_type })
}

/// Deletes a decrypted copy that offline_open made, when the screen that showed it is gone.
pub fn discard_opened(path: &Path) {
    if path.parent() == Some(viewed_root().join("offline").as_path()) {
        let _ = std::fs::remove_file(path);
    }
}

/// The user took document `id` off the phone (the document on the server isn't touched).
pub fn offline_remove(server: &str, id: i64) {
    let d = offline_dir(server);
    let _ = std::fs::remove_file(d.join(format!("{id}.bin")));
    let _ = std::fs::remove_file(d.join(format!("{id}.json")));
}

/// The server was removed from the app: everything kept for it goes too.
pub fn offline_clear(server: &str) {
    let _ = std::fs::remove_dir_all(offline_dir(server));
}

#[cfg(test)]
mod keep_tests {
    use super::*;

    /// An older copy that doesn't open is moved aside, and when that fails nothing is changed.
    #[test]
    fn an_older_copy_is_never_written_over() {
        use std::os::unix::fs::PermissionsExt;
        unsafe extern "C" {
            fn setfsuid(uid: u32) -> i32;
        }
        unsafe { setfsuid(65534) };
        let d = std::env::temp_dir().join(format!("paperctrl-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (key, f) = ([7u8; 32], d.join("5.bin"));
        assert_eq!(set_aside_if_unreadable(&key, &f).unwrap(), None);
        std::fs::write(&f, sealed::seal(&key, b"mine")).unwrap();
        assert_eq!(set_aside_if_unreadable(&key, &f).unwrap(), None);
        std::fs::write(&f, b"damaged").unwrap();
        let rights = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        // The folder can't be changed, or not even looked into.
        for m in [0o500, 0] {
            rights(&d, m);
            assert!(set_aside_if_unreadable(&key, &f).is_err());
            rights(&d, 0o700);
            assert_eq!(std::fs::read(&f).unwrap(), b"damaged");
        }
        let to = set_aside_if_unreadable(&key, &f).unwrap().unwrap();
        assert!(!f.exists() && std::fs::read(to).unwrap() == b"damaged");
        std::fs::remove_dir_all(&d).ok();
    }
}
