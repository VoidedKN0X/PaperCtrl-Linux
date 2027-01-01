// SPDX-License-Identifier: GPL-3.0-only
//! One document (DocumentScreen.kt, DocumentModel.kt): preview (searchable PDF or original, older
//! versions), details with custom fields, the OCR text with find, notes and history; and from the menu:
//! save to Downloads, share, open with, the web app, more like this, keep on this phone, e-mail, versions,
//! remove a password, manage pages, reprocess, permissions and delete. Without a connection the copy kept
//! on this phone is shown, read-only.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use serde_json::{Value, json};

use crate::api::Client;
use crate::api::models::{CustomField, Document, HistoryEntry, Note, Permissions, ShareLink, TaskState};
use crate::data::files::{self, LocalFile, OfflineEntry};
use crate::data::metadata::Metadata;
use crate::data::servers;
use crate::i18n::{f, p, t};
use crate::rt;
use crate::ui::details::{self, DocEdit};
use crate::ui::widgets::{self, Group, PickOption};
use crate::ui::window::Window;

/// One document and everything around it, loaded when its screen opens.
pub struct Model {
    pub id: i64,
    pub doc: RefCell<Option<Document>>,
    pub edit: RefCell<Option<Rc<RefCell<DocEdit>>>>,
    pub error: RefCell<Option<String>>,
    pub fields: RefCell<Vec<CustomField>>,
    pub link_titles: RefCell<HashMap<i64, String>>,
    pub links: RefCell<Vec<ShareLink>>,
    pub file: RefCell<Option<LocalFile>>,
    pub file_error: RefCell<Option<String>>,
    pub progress: Cell<f64>,
    pub original: Cell<bool>,
    pub version: Cell<Option<i64>>,
    pub working: RefCell<Option<&'static str>>,
    pub offline: RefCell<Option<OfflineEntry>>,
    pub saving: Cell<bool>,
    pub md: RefCell<Rc<Metadata>>,
    file_gen: Cell<u64>,
    opened_offline: RefCell<Vec<std::path::PathBuf>>,
    listeners: RefCell<Vec<Rc<dyn Fn(&str)>>>,
    pub win: Window,
}

impl Drop for Model {
    fn drop(&mut self) {
        // The plaintext copy of a kept document doesn't stay in the cache once nobody looks at it.
        for p in self.opened_offline.borrow().iter() {
            files::discard_opened(p);
        }
    }
}

impl Model {
    fn client(&self) -> Option<Client> {
        servers::active().map(|s| s.client)
    }
    fn server_id(&self) -> Option<String> {
        servers::active_server().map(|s| s.id)
    }
    /// What changed: "doc", "file", "links", "working".
    fn emit(&self, what: &str) {
        // A copy: a listener may add another one.
        let all: Vec<Rc<dyn Fn(&str)>> = self.listeners.borrow().clone();
        for l in all {
            l(what);
        }
    }
    pub fn on(&self, f: impl Fn(&str) + 'static) {
        self.listeners.borrow_mut().push(Rc::new(f));
    }
    /// Whether what stands in the fields can be saved.
    fn right(&self) -> bool {
        self.edit.borrow().as_ref().is_none_or(|e| details::right(&e.borrow(), &self.fields.borrow()))
    }
    pub fn dirty(&self) -> bool {
        match (self.doc.borrow().as_ref(), self.edit.borrow().as_ref()) {
            (Some(d), Some(e)) => *e.borrow() != DocEdit::of(d),
            _ => false,
        }
    }
    fn toast(&self, s: &str) {
        self.win.toast(s);
    }

    pub fn load(self: &Rc<Self>) {
        let Some(c) = self.client() else {
            // The sign-in can't be read: say so instead of waiting for ever.
            if let Some(why) = servers::active_unread() {
                *self.error.borrow_mut() = Some(why.to_string());
                self.emit("doc");
            }
            return;
        };
        let me = self.clone();
        rt::spawn_local(async move {
            let (cl, id) = (c.clone(), me.id);
            let r = rt::run(async move { cl.document(id, true).await }).await;
            match r {
                Ok(d) => {
                    let was_offline = me.offline.borrow_mut().take().is_some();
                    me.set_doc(d.clone());
                    *me.error.borrow_mut() = None;
                    if me.file.borrow().is_none() || was_offline {
                        *me.file.borrow_mut() = None;
                        me.load_file();
                    }
                    me.emit("doc");
                    let (cl, d2) = (c.clone(), d.clone());
                    let (fields, titles, links) = rt::run(async move {
                        let fields = cl.custom_fields().await.unwrap_or_default();
                        let ids: Vec<i64> = d2.custom_fields.iter().filter_map(|cf| cf.value.as_ref().and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_i64().or_else(|| x.as_str().and_then(|s| s.parse().ok()))).collect::<Vec<_>>())).flatten().collect();
                        let titles: HashMap<i64, String> = if ids.is_empty() {
                            HashMap::new()
                        } else {
                            let list = ids.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
                            cl.documents(&[("id__in".into(), list)], 1, 100).await.map(|p| p.results.into_iter().map(|d| (d.id, d.title)).collect()).unwrap_or_default()
                        };
                        let links = cl.share_links(d2.id).await.unwrap_or_default();
                        (fields, titles, links)
                    })
                    .await;
                    *me.fields.borrow_mut() = fields;
                    me.link_titles.borrow_mut().extend(titles);
                    *me.links.borrow_mut() = links;
                    me.emit("doc");
                    me.emit("links");
                    me.refresh_kept_copy(d);
                }
                Err(e) => {
                    // The server can't be reached: show the copy kept on this phone, when there is one.
                    let pe = crate::api::classify(&e);
                    let kept = if me.doc.borrow().is_none() && (crate::api::is_unreachable(&e) || pe.kind == crate::api::Kind::Unreachable) {
                        me.server_id().and_then(|s| files::offline_entry(&s, me.id))
                    } else {
                        None
                    };
                    match kept {
                        Some(k) => {
                            // Shown read-only: nothing can be saved to the server from here.
                            let mut d = k.doc.clone();
                            d.user_can_change = false;
                            me.set_doc(d);
                            *me.offline.borrow_mut() = Some(k);
                            *me.error.borrow_mut() = None;
                            me.load_file();
                        }
                        None => *me.error.borrow_mut() = Some(crate::api::humanize(&e)),
                    }
                    me.emit("doc");
                }
            }
        });
    }

    fn set_doc(&self, d: Document) {
        *self.edit.borrow_mut() = Some(Rc::new(RefCell::new(DocEdit::of(&d))));
        *self.doc.borrow_mut() = Some(d);
    }

    pub fn load_file(self: &Rc<Self>) {
        let Some(d) = self.doc.borrow().clone() else { return };
        let g = self.file_gen.get() + 1;
        self.file_gen.set(g);
        *self.file_error.borrow_mut() = None;
        *self.file.borrow_mut() = None;
        self.progress.set(0.0);
        self.emit("file");
        let me = self.clone();
        if self.offline.borrow().is_some() {
            let Some(sid) = self.server_id() else { return };
            let id = self.id;
            rt::spawn_local(async move {
                let r = rt::run(async move { files::offline_open(&sid, id) }).await;
                if me.file_gen.get() != g {
                    return;
                }
                match r {
                    Ok(f) => {
                        me.opened_offline.borrow_mut().push(f.path.clone());
                        *me.file.borrow_mut() = Some(f);
                    }
                    Err(_) => *me.file_error.borrow_mut() = Some(t("This kept copy can't be opened any more.").into()),
                }
                me.emit("file");
            });
            return;
        }
        let Some(c) = self.client() else { return };
        let (orig, ver) = (self.original.get(), self.version.get());
        let (tx, rx) = async_channel::unbounded::<f64>();
        {
            let me = me.clone();
            glib::spawn_future_local(async move {
                while let Ok(p) = rx.recv().await {
                    if me.file_gen.get() != g {
                        break;
                    }
                    me.progress.set(p);
                    me.emit("progress");
                }
            });
        }
        rt::spawn_local(async move {
            let r = rt::run(async move { files::fetch(&c, &d, orig, ver, move |p| { let _ = tx.try_send(p); }).await }).await;
            if me.file_gen.get() != g {
                return;
            }
            match r {
                Ok(f) => *me.file.borrow_mut() = Some(f),
                Err(e) => *me.file_error.borrow_mut() = Some(crate::api::humanize(&e)),
            }
            me.emit("file");
        });
    }

    pub fn show_original(self: &Rc<Self>, v: bool) {
        if v != self.original.get() {
            self.original.set(v);
            self.load_file();
        }
    }

    /// Shows version `v` of the file; None (or the newest one) goes back to the current file.
    pub fn show_version(self: &Rc<Self>, v: Option<i64>) {
        let newest = self.doc.borrow().as_ref().and_then(|d| d.versions.first().map(|x| x.id));
        let pick = v.filter(|x| Some(*x) != newest);
        if pick != self.version.get() {
            self.version.set(pick);
            self.load_file();
        }
    }

    /// A kept copy follows the document: when it changed on the server since it was saved, it's saved again.
    fn refresh_kept_copy(self: &Rc<Self>, d: Document) {
        let (Some(sid), Some(c)) = (self.server_id(), self.client()) else { return };
        if !files::is_kept(&sid, self.id) {
            return;
        }
        rt::spawn_local(async move {
            let _ = rt::run(async move {
                let saved = files::offline_entry(&sid, d.id);
                if saved.is_some_and(|s| s.doc.modified == d.modified) {
                    return Ok::<(), anyhow::Error>(());
                }
                let f = files::fetch(&c, &d, false, None, |_| {}).await?;
                files::keep(&sid, &d, &f, !d.has_archive())?;
                Ok(())
            })
            .await;
        });
    }

    pub fn set_kept(self: &Rc<Self>, keep: bool) {
        let (Some(sid), Some(d)) = (self.server_id(), self.doc.borrow().clone()) else { return };
        let me = self.clone();
        let id = self.id;
        if !keep {
            files::offline_remove(&sid, id);
            me.toast(t("Removed from this phone. The document on your server isn't touched."));
            return;
        }
        let Some(c) = self.client() else { return };
        rt::spawn_local(async move {
            let r = rt::run(async move {
                let f = files::fetch(&c, &d, false, None, |_| {}).await?;
                files::keep(&sid, &d, &f, !d.has_archive())?;
                Ok::<(), anyhow::Error>(())
            })
            .await;
            match r {
                Ok(()) => me.toast(t("Kept on this phone, encrypted. You can read it without a connection.")),
                Err(e) => match e.downcast_ref::<files::KeepError>() {
                    Some(files::KeepError::TooLarge) => me.toast(t("This document is too large to keep on the phone (the limit is 32 MB).")),
                    Some(files::KeepError::NoKey) => me.toast(t("The phone couldn't encrypt the document, so it wasn't kept.")),
                    Some(files::KeepError::InTheWay) => me.toast(t("An older copy that can't be opened couldn't be moved aside, so nothing was changed.")),
                    None => me.toast(&crate::api::humanize(&e)),
                },
            }
        });
    }

    pub fn save(self: &Rc<Self>) {
        let (Some(c), Some(e), Some(d)) = (self.client(), self.edit.borrow().clone(), self.doc.borrow().clone()) else { return };
        if !self.right() {
            return;
        }
        self.saving.set(true);
        self.emit("saving");
        let (patch, lists) = e.borrow().changes(&DocEdit::of(&d));
        let me = self.clone();
        rt::spawn_local(async move {
            let id = d.id;
            let r = rt::run(async move { c.save_document(id, patch, &lists).await }).await;
            me.saving.set(false);
            match r {
                Ok(mut u) => {
                    u.permissions = d.permissions.clone();
                    me.set_doc(u);
                    me.toast(t("Saved"));
                    me.emit("doc");
                }
                Err(err) => {
                    me.toast(&crate::api::humanize(&err));
                    me.emit("saving");
                }
            }
        });
    }

    async fn refresh_after_edit(self: &Rc<Self>) {
        let Some(c) = self.client() else { return };
        files::forget(&c, self.id);
        let id = self.id;
        if let Ok(d) = rt::run(async move { c.document(id, true).await }).await {
            self.set_doc(d);
            self.emit("doc");
            self.load_file();
        }
    }

    fn set_working(&self, w: Option<&'static str>) {
        *self.working.borrow_mut() = w;
        self.emit("working");
    }

    /// Sends a page edit and follows it: the consume tasks Paperless starts for it are found in the task
    /// list by their file names, then the document is loaded again (or the screen closes when the
    /// original was deleted after a split).
    pub fn apply_page_edit(self: &Rc<Self>, plan: crate::ui::pages::Plan, support: crate::api::models::PageEditSupport) {
        use crate::ui::pages::Plan;
        let Some(c) = self.client() else { return };
        if self.working.borrow().is_some() {
            return;
        }
        self.set_working(Some("Paperless is working on the pages…"));
        let me = self.clone();
        rt::spawn_local(async move {
            let id = me.id;
            let expected = match &plan {
                Plan::Edit { outputs, .. } => {
                    if *outputs > 1 {
                        *outputs
                    } else if support.consumes_edits {
                        1
                    } else {
                        0
                    }
                }
                Plan::DeletePages(_) => usize::from(support.consumes_edits),
                Plan::Split { count, .. } => *count,
            };
            let (outputs, delete_original) = (plan.outputs(), plan.delete_original());
            let c2 = c.clone();
            let r: anyhow::Result<Option<Vec<(String, crate::api::models::TaskStatus)>>> = rt::run(async move {
                let before: Vec<String> = if expected > 0 { c2.page_edit_tasks(id).await.map(|v| v.into_iter().map(|(t, _)| t).collect()).unwrap_or_default() } else { vec![] };
                match &plan {
                    Plan::Edit { ops, outputs, delete_original } => c2.edit_pdf(id, ops, *outputs == 1, *outputs > 1 && *delete_original).await?,
                    Plan::DeletePages(pages) => c2.delete_pages(id, pages).await?,
                    Plan::Split { groups, delete_original, .. } => c2.split_document(id, groups, *delete_original).await?,
                }
                if expected == 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                    return Ok(Some(vec![]));
                }
                let until = std::time::Instant::now() + std::time::Duration::from_secs(300);
                while std::time::Instant::now() < until {
                    tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
                    let Ok(all) = c2.page_edit_tasks(id).await else { continue };
                    let fresh: Vec<_> = all.into_iter().filter(|(t, _)| !before.contains(t)).collect();
                    if fresh.len() >= expected && fresh.iter().all(|(_, s)| matches!(s.state, TaskState::Success | TaskState::Failure)) {
                        return Ok(Some(fresh));
                    }
                }
                Ok(None)
            })
            .await;
            me.set_working(None);
            match r {
                Err(e) => me.toast(&crate::api::humanize(&e)),
                Ok(None) => me.toast(t("Paperless is still working on the pages. Open the document again in a while to see the result.")),
                Ok(Some(done)) => {
                    let replaces = outputs > 1;
                    if let Some((_, s)) = done.iter().find(|(_, s)| s.state == TaskState::Failure) {
                        let why = s.message.clone().map(|m| format!("\n\n{m}")).unwrap_or_default();
                        me.toast(&format!("{}{why}", t("Paperless couldn't change the pages.")));
                        if !replaces {
                            me.refresh_after_edit().await;
                        }
                    } else if replaces {
                        me.toast(&p("{n} new document added.", "{n} new documents added.", done.len() as i64, &[]));
                        if delete_original {
                            // A split replaced this document: nothing left to show.
                            me.win.pop();
                        }
                    } else {
                        me.refresh_after_edit().await;
                        me.toast(t("Pages saved."));
                    }
                }
            }
        });
    }

    /// Waits for a consume task (a new version) to finish.
    pub fn add_version(self: &Rc<Self>, path: std::path::PathBuf, name: String, mime: String, label: String) {
        let Some(c) = self.client() else { return };
        if self.working.borrow().is_some() {
            return;
        }
        self.set_working(Some("Paperless is working on the document…"));
        let me = self.clone();
        rt::spawn_local(async move {
            let id = me.id;
            let r = rt::run(async move {
                let data = std::fs::read(&path)?;
                let task = c.upload_version(id, data, &name, &mime, Some(&label)).await?;
                let until = std::time::Instant::now() + std::time::Duration::from_secs(300);
                while std::time::Instant::now() < until {
                    tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
                    if let Ok(Some(t)) = c.task(&task).await {
                        if matches!(t.state, TaskState::Success | TaskState::Failure) {
                            return Ok::<_, anyhow::Error>(Some(t));
                        }
                    }
                }
                Ok(None)
            })
            .await;
            me.set_working(None);
            match r {
                Err(e) => me.toast(&crate::api::humanize(&e)),
                Ok(None) => me.toast(t("Paperless is still working on the document. Open it again in a while to see the result.")),
                Ok(Some(s)) if s.state == TaskState::Failure => me.toast(&format!("{}{}", t("Paperless couldn't add the new version."), s.message.map(|m| format!("\n\n{m}")).unwrap_or_default())),
                Ok(Some(_)) => {
                    me.version.set(None);
                    me.refresh_after_edit().await;
                    me.toast(t("The new version is in."));
                }
            }
        });
    }

    pub fn label_version(self: &Rc<Self>, version: i64, label: String) {
        let Some(c) = self.client() else { return };
        let me = self.clone();
        rt::spawn_local(async move {
            let id = me.id;
            let c2 = c.clone();
            match rt::run(async move { c2.label_version(id, version, Some(&label)).await }).await {
                Ok(()) => {
                    if let Ok(d) = rt::run(async move { c.document(id, true).await }).await {
                        let untouched = !me.dirty();
                        let edit = me.edit.borrow().clone();
                        *me.doc.borrow_mut() = Some(d.clone());
                        if untouched || edit.is_none() {
                            me.set_doc(d);
                        }
                        me.emit("doc");
                    }
                }
                Err(e) => me.toast(&crate::api::humanize(&e)),
            }
        });
    }

    pub fn delete_version(self: &Rc<Self>, version: i64) {
        let Some(c) = self.client() else { return };
        let me = self.clone();
        rt::spawn_local(async move {
            let id = me.id;
            match rt::run(async move { c.delete_version(id, version).await }).await {
                Ok(()) => {
                    me.version.set(None);
                    me.refresh_after_edit().await;
                    me.toast(t("Version deleted."));
                }
                Err(e) => me.toast(&crate::api::humanize(&e)),
            }
        });
    }

    /// Asks Paperless to remove the PDF's password; the unprotected file comes back as a new version.
    pub fn remove_password(self: &Rc<Self>, password: String) {
        let Some(c) = self.client() else { return };
        if self.working.borrow().is_some() {
            return;
        }
        self.set_working(Some("Paperless is working on the document…"));
        let me = self.clone();
        rt::spawn_local(async move {
            let id = me.id;
            enum Out {
                Wrong,
                Nothing,
                Still,
                Failed(Option<String>),
                Done,
            }
            let r = rt::run(async move {
                let before: Vec<String> = c.page_edit_tasks(id).await.map(|v| v.into_iter().map(|(t, _)| t).collect()).unwrap_or_default();
                if let Err(e) = c.remove_password(id, &password).await {
                    // Paperless answers a wrong password with a plain "check the logs" error.
                    if crate::api::classify(&e).code == Some(400) {
                        return Ok(Out::Wrong);
                    }
                    return Err(e);
                }
                let until = std::time::Instant::now() + std::time::Duration::from_secs(300);
                let mut polls = 0;
                while std::time::Instant::now() < until {
                    tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
                    polls += 1;
                    let Ok(all) = c.page_edit_tasks(id).await else { continue };
                    let fresh: Vec<_> = all.into_iter().filter(|(t, _)| !before.contains(t)).collect();
                    if let Some((_, s)) = fresh.iter().find(|(_, s)| matches!(s.state, TaskState::Success | TaskState::Failure)) {
                        return Ok(if s.state == TaskState::Failure { Out::Failed(s.message.clone()) } else { Out::Done });
                    }
                    // No task at all after a while: the PDF had no password, so Paperless left it alone.
                    if fresh.is_empty() && polls >= 6 {
                        return Ok(Out::Nothing);
                    }
                }
                Ok::<_, anyhow::Error>(Out::Still)
            })
            .await;
            me.set_working(None);
            match r {
                Err(e) => me.toast(&crate::api::humanize(&e)),
                Ok(Out::Wrong) => me.toast(t("Paperless couldn't remove the password. Check the password and try again.")),
                Ok(Out::Nothing) => me.toast(t("Paperless didn't change anything: this PDF doesn't seem to have a password.")),
                Ok(Out::Still) => me.toast(t("Paperless is still working on the document. Open it again in a while to see the result.")),
                Ok(Out::Failed(m)) => me.toast(&format!("{}{}", t("Paperless couldn't remove the password. Check the password and try again."), m.map(|m| format!("\n\n{m}")).unwrap_or_default())),
                Ok(Out::Done) => {
                    me.version.set(None);
                    me.refresh_after_edit().await;
                    me.toast(t("Password removed. The unprotected file is the new version."));
                }
            }
        });
    }

    /// Live updates: reloads when the document changed on the server, unless something is being edited.
    pub fn quiet_refresh(self: &Rc<Self>) {
        let (Some(c), Some(d)) = (self.client(), self.doc.borrow().clone()) else { return };
        if self.dirty() || self.saving.get() || self.working.borrow().is_some() || self.offline.borrow().is_some() {
            return;
        }
        let me = self.clone();
        rt::spawn_local(async move {
            let (c2, id) = (c.clone(), me.id);
            let Ok(j) = rt::run(async move { c2.get(&format!("documents/{id}/"), &[("fields", "id,modified".into())]).await }).await else { return };
            let modified = j.get("modified").and_then(|m| m.as_str()).map(str::to_string);
            if modified.is_none() || modified == d.modified || me.dirty() || me.saving.get() || me.working.borrow().is_some() {
                return;
            }
            files::forget(&c, id);
            if let Ok(fresh) = rt::run(async move { c.document(id, true).await }).await {
                if me.dirty() {
                    return;
                }
                me.set_doc(fresh.clone());
                me.emit("doc");
                if me.version.get().is_none() {
                    me.load_file();
                }
                me.refresh_kept_copy(fresh);
            }
        });
    }

    fn refresh_links(self: &Rc<Self>) {
        let Some(c) = self.client() else { return };
        let me = self.clone();
        rt::spawn_local(async move {
            let id = me.id;
            if let Ok(l) = rt::run(async move { c.share_links(id).await }).await {
                *me.links.borrow_mut() = l;
                me.emit("links");
            }
        });
    }
}

// ---------------------------------------------------------------- the screen

pub fn open(win: &Window, id: i64) {
    open_at(win, id, None);
}

/// Opens document `id` on a tab ("details", "content", "notes", "history") or with a sheet open
/// ("share", "versions", "email", "permissions", "pages"; for checking screens on a device).
pub fn open_at(win: &Window, id: i64, at: Option<String>) {
    let model = Rc::new(Model {
        id,
        doc: RefCell::new(None),
        edit: RefCell::new(None),
        error: RefCell::new(None),
        fields: RefCell::new(vec![]),
        link_titles: RefCell::new(HashMap::new()),
        links: RefCell::new(vec![]),
        file: RefCell::new(None),
        file_error: RefCell::new(None),
        progress: Cell::new(0.0),
        original: Cell::new(false),
        version: Cell::new(None),
        working: RefCell::new(None),
        offline: RefCell::new(None),
        saving: Cell::new(false),
        md: RefCell::new(Rc::new(Metadata::default())),
        file_gen: Cell::new(0),
        opened_offline: RefCell::new(vec![]),
        listeners: RefCell::new(vec![]),
        win: win.clone(),
    });
    let outer = gtk::Stack::builder().vhomogeneous(false).build();
    outer.add_named(&widgets::loading(), Some("loading"));
    // The listeners hold the screen's widgets and the model: let go once it's closed (release.rs).
    {
        let m = Rc::downgrade(&model);
        crate::ui::release::on_close(&outer, move || {
            if let Some(m) = m.upgrade() {
                m.listeners.borrow_mut().clear();
            }
        });
    }
    let (page, header) = widgets::page("", &outer);
    // (On its side with the keyboard open there is no room for it: a note's field was below the screen's edge.)
    crate::ui::room::only_with(win.widget(), &header);
    let share_btn = widgets::icon_button("insert-link-symbolic", t("Share links"), {
        let (w, m) = (win.clone(), model.clone());
        move |_| share_links_sheet(&w, &m)
    });
    share_btn.set_visible(false);
    let menu_btn = gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text(t("More")).css_classes(["flat"]).visible(false).build();
    header.pack_end(&menu_btn);
    header.pack_end(&share_btn);

    // The body, built once the document is there.
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    outer.add_named(&body, Some("doc"));
    let stack = adw::ViewStack::builder().vhomogeneous(false).build();
    stack.set_vexpand(true);
    // A scrollable row of tabs (PrimaryScrollableTabRow), labels never cut short.
    let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    switcher.add_css_class("filter-chips");
    switcher.set_margin_start(12);
    switcher.set_margin_end(12);
    switcher.set_margin_top(4);
    switcher.set_margin_bottom(4);
    let tabs_sc = gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&switcher).build();
    body.append(&tabs_sc);
    crate::ui::room::only_with(win.widget(), &tabs_sc);
    let offline_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    offline_row.set_margin_start(20);
    offline_row.set_margin_end(8);
    body.append(&offline_row);
    let working = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    working.set_margin_start(20);
    working.set_margin_top(6);
    working.set_margin_bottom(6);
    working.append(&adw::Spinner::new());
    let working_label = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["caption", "dim-label"]).build();
    working.append(&working_label);
    working.set_visible(false);
    body.append(&working);
    body.append(&stack);

    // Preview
    let preview = gtk::Box::new(gtk::Orientation::Vertical, 0);
    stack.add_titled(&preview, Some("preview"), t("Preview"));
    let details_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let details_overlay = gtk::Overlay::new();
    details_overlay.set_child(Some(&widgets::scroll(&details_box)));
    let save_btn = widgets::cta(t("Save"), None, {
        let m = model.clone();
        move |_| m.save()
    });
    save_btn.set_halign(gtk::Align::End);
    save_btn.set_valign(gtk::Align::End);
    save_btn.set_margin_end(18);
    save_btn.set_margin_bottom(18);
    save_btn.set_visible(false);
    details_overlay.add_overlay(&save_btn);
    stack.add_titled(&details_overlay, Some("details"), t("Details"));
    let content_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    stack.add_titled(&content_box, Some("content"), t("Text"));
    let notes_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    stack.add_titled(&notes_box, Some("notes"), t("Notes"));
    let history_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    stack.add_titled(&history_box, Some("history"), t("History"));
    let notes_btn = gtk::ToggleButton::with_label(t("Notes"));
    {
        let mut first: Option<gtk::ToggleButton> = None;
        for (name, label) in [("preview", t("Preview")), ("details", t("Details")), ("content", t("Text")), ("notes", ""), ("history", t("History"))] {
            let b = if name == "notes" { notes_btn.clone() } else { gtk::ToggleButton::with_label(label) };
            if let Some(f0) = &first {
                b.set_group(Some(f0));
            } else {
                first = Some(b.clone());
                b.set_active(true);
            }
            let st = stack.clone();
            b.connect_toggled(move |b| {
                if b.is_active() {
                    st.set_visible_child_name(name);
                }
            });
            let b2 = b.clone();
            stack.connect_visible_child_name_notify(move |s| {
                if s.visible_child_name().as_deref() == Some(name) && !b2.is_active() {
                    b2.set_active(true);
                }
            });
            switcher.append(&b);
        }
    }

    let update_save = {
        let (m, b) = (model.clone(), save_btn.clone());
        move || {
            b.set_visible(m.dirty() || m.saving.get());
            // (Not while a number field holds something that is no number.)
            b.set_sensitive(m.right());
        }
    };
    let draw_details: Rc<dyn Fn()> = {
        let (win, model, details_box, update_save) = (win.clone(), model.clone(), details_box.clone(), update_save.clone());
        Rc::new(move || {
            widgets::clear_box(&details_box);
            let (Some(d), Some(e)) = (model.doc.borrow().clone(), model.edit.borrow().clone()) else { return };
            let start = e.borrow().clone();
            let us = update_save.clone();
            let pick_doc: details::PickDocument = {
                let (w, m) = (win.clone(), model.clone());
                Rc::new(move |done: Box<dyn Fn(i64)>| {
                    let m2 = m.clone();
                    document_search(&w, m.id, move |picked| {
                        m2.link_titles.borrow_mut().insert(picked.id, picked.title.clone());
                        done(picked.id);
                    });
                })
            };
            let ed = details::editor(&win, start, model.md.borrow().clone(), model.fields.borrow().clone(), d.user_can_change, model.link_titles.borrow().clone(), Some(pick_doc), Rc::new(move || us()));
            // The editor works on its own copy; keep the model's edit in step.
            *model.edit.borrow_mut() = Some(ed.edit.clone());
            details_box.append(&ed.root);
            let mut info = vec![];
            if let Some(a) = &d.added {
                info.push(f("Added {date}", &[("date", &crate::fmt::date(a))]));
            }
            if let Some(n) = d.page_count {
                info.push(p("{n} page", "{n} pages", n as i64, &[]));
            }
            if let Some(o) = &d.original_file_name {
                info.push(o.clone());
            }
            let l = widgets::text(&info.join("  ·  "), &["caption", "dim-label"]);
            l.set_margin_start(22);
            l.set_margin_end(22);
            l.set_margin_top(8);
            l.set_margin_bottom(96);
            details_box.append(&l);
            update_save();
        })
    };
    let draw_preview: Rc<dyn Fn()> = {
        let (win, model, preview) = (win.clone(), model.clone(), preview.clone());
        Rc::new(move || {
            widgets::clear_box(&preview);
            let Some(d) = model.doc.borrow().clone() else { return };
            if d.has_archive() && model.offline.borrow().is_none() {
                let (seg, _) = segmented(&[t("Searchable PDF"), t("Original")], usize::from(model.original.get()), {
                    let m = model.clone();
                    move |i| m.show_original(i == 1)
                });
                seg.set_margin_start(20);
                seg.set_margin_end(20);
                seg.set_margin_top(8);
                seg.set_margin_bottom(8);
                widgets::stack_when_tight(&seg, 40);
                preview.append(&seg);
            }
            if let Some(v) = model.version.get().and_then(|v| d.versions.iter().find(|x| x.id == v).cloned()) {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                row.set_margin_start(20);
                row.set_margin_end(8);
                row.append(&gtk::Label::builder().label(f("Showing: {name}", &[("name", &version_name(&d.versions, &v))])).xalign(0.0).hexpand(true).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["accent-text", "caption"]).build());
                let m = model.clone();
                let b = gtk::Button::builder().label(t("Current version")).css_classes(["flat"]).build();
                b.connect_clicked(move |_| m.show_version(None));
                row.append(&b);
                preview.append(&row);
            }
            let file = model.file.borrow().clone().filter(|f| f.path.exists());
            if model.file.borrow().is_some() && file.is_none() {
                // Deleted when PaperCtrl locked: download it again.
                let m = model.clone();
                glib::idle_add_local_once(move || m.load_file());
                return;
            }
            if let Some(f) = file {
                let v = crate::ui::viewer::viewer(&win, &f);
                v.set_vexpand(true);
                preview.append(&v);
            } else if let Some(err) = { let v = model.file_error.borrow().clone(); v } {
                let m = model.clone();
                preview.append(&widgets::empty_with_button("x-office-document-symbolic", t("Couldn't load this"), Some(&err), t("Retry"), move || m.load_file()));
            } else {
                let b = gtk::Box::new(gtk::Orientation::Vertical, 16);
                b.set_valign(gtk::Align::Center);
                b.set_vexpand(true);
                b.append(&adw::Spinner::builder().height_request(32).build());
                let pb = widgets::progress(model.progress.get(), "accent");
                pb.set_margin_start(24);
                pb.set_margin_end(24);
                pb.set_visible(model.progress.get() > 0.0);
                pb.set_widget_name("file-progress");
                b.append(&pb);
                preview.append(&b);
            }
        })
    };
    let draw_content: Rc<dyn Fn()> = {
        let (model, content_box) = (model.clone(), content_box.clone());
        Rc::new(move || {
            widgets::clear_box(&content_box);
            let text = model.doc.borrow().as_ref().and_then(|d| d.content.clone()).unwrap_or_default();
            content_box.append(&content_tab(&text));
        })
    };
    let notes_loaded = Rc::new(Cell::new(false));
    let draw_notes: Rc<dyn Fn()> = {
        let (win, model, notes_box) = (win.clone(), model.clone(), notes_box.clone());
        Rc::new(move || {
            widgets::clear_box(&notes_box);
            notes_box.append(&notes_tab(&win, &model));
        })
    };
    let draw_history: Rc<dyn Fn()> = {
        let (model, history_box) = (model.clone(), history_box.clone());
        Rc::new(move || {
            widgets::clear_box(&history_box);
            history_box.append(&history_tab(&model));
        })
    };
    {
        let (dn, dh, nl) = (draw_notes.clone(), draw_history.clone(), notes_loaded.clone());
        let hl = Rc::new(Cell::new(false));
        stack.connect_visible_child_name_notify(move |s| match s.visible_child_name().as_deref() {
            Some("notes") if !nl.replace(true) => dn(),
            Some("history") if !hl.replace(true) => dh(),
            _ => {}
        });
    }

    let draw_all: Rc<dyn Fn()> = {
        let (win, model, outer, page, share_btn, menu_btn, offline_row, draw_details, draw_preview, draw_content, notes_btn) =
            (win.clone(), model.clone(), outer.clone(), page.clone(), share_btn.clone(), menu_btn.clone(), offline_row.clone(), draw_details.clone(), draw_preview.clone(), draw_content.clone(), notes_btn.clone());
        Rc::new(move || {
            if let Some(c) = outer.child_by_name("error") {
                outer.remove(&c);
            }
            let Some(d) = model.doc.borrow().clone() else {
                let e_now = model.error.borrow().clone();
                if let Some(e) = e_now {
                    let m = model.clone();
                    outer.add_named(&widgets::load_failed(&e, move || m.load()), Some("error"));
                    outer.set_visible_child_name("error");
                }
                return;
            };
            outer.set_visible_child_name("doc");
            page.set_title(&d.title);
            share_btn.set_visible(true);
            menu_btn.set_visible(true);
            menu_btn.set_popover(Some(&menu(&win, &model)));
            notes_btn.set_label(&if d.note_count() > 0 { format!("{} ({})", t("Notes"), d.note_count()) } else { t("Notes").to_string() });
            widgets::clear_box(&offline_row);
            let k_now = model.offline.borrow().clone();
            if let Some(k) = k_now.as_ref() {
                offline_row.append(&gtk::Label::builder().label(f("Your server can't be reached. This is the copy kept on this phone on {date}.", &[("date", &crate::fmt::date_ts(k.saved_at / 1000))])).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).hexpand(true).css_classes(["caption", "dim-label"]).build());
                let m = model.clone();
                let b = gtk::Button::builder().label(t("Retry")).css_classes(["flat"]).build();
                b.connect_clicked(move |_| {
                    crate::refused::start_anew();
                    m.load();
                });
                offline_row.append(&b);
            }
            draw_details();
            draw_preview();
            draw_content();
        })
    };
    {
        let (draw_all, draw_preview, model, working, working_label, update_save, draw_notes, notes_loaded) = (draw_all.clone(), draw_preview.clone(), model.clone(), working.clone(), working_label.clone(), update_save.clone(), draw_notes.clone(), notes_loaded.clone());
        let preview2 = preview.clone();
        let mw = Rc::downgrade(&model);
        model.on(move |what| match what {
            "doc" => {
                draw_all();
                if notes_loaded.get() {
                    draw_notes();
                }
            }
            "file" => draw_preview(),
            "progress" => {
                if let Some(m) = mw.upgrade() {
                    let mut c = preview2.first_child();
                    while let Some(w) = c {
                        if let Some(b) = w.downcast_ref::<gtk::Box>() {
                            let mut cc = b.first_child();
                            while let Some(x) = cc {
                                if let Some(pb) = x.downcast_ref::<gtk::ProgressBar>() {
                                    pb.set_fraction(m.progress.get());
                                    pb.set_visible(m.progress.get() > 0.0);
                                }
                                cc = x.next_sibling();
                            }
                        }
                        c = w.next_sibling();
                    }
                }
            }
            "working" => {
                if let Some(m) = mw.upgrade() {
                    let w = *m.working.borrow();
                    working.set_visible(w.is_some());
                    working_label.set_label(w.map(t).unwrap_or(""));
                }
            }
            "saving" => update_save(),
            _ => {}
        });
    }
    let _ = model.clone();
    {
        let (m, d) = (model.clone(), draw_all.clone());
        crate::ui::doclist::metadata(false, move |md| {
            *m.md.borrow_mut() = md;
            if m.doc.borrow().is_some() {
                d();
            }
        });
    }
    model.load();
    {
        let m = model.clone();
        widgets::live(&outer, move || m.quiet_refresh());
    }
    if let Some(at) = at {
        let (w, m, st) = (win.clone(), model.clone(), stack.clone());
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || match at.as_str() {
            "share" => share_links_sheet(&w, &m),
            "versions" => versions_sheet(&w, &m),
            "email" => email_sheet(&w, &m),
            "permissions" => permissions_sheet(&w, &m),
            "pages" => crate::ui::pages::open(&w, &m),
            "keep" => m.set_kept(true),
            "menu" => {}
            other => st.set_visible_child_name(other),
        });
    }
    // The screen owns the model; it goes when the page does.
    let keep = RefCell::new(Some(model.clone()));
    win.on_left(&page, move || drop(keep.take()));
    drop(model);
    win.push(&page);
}

/// A row of linked toggle buttons, one active.
pub fn segmented(labels: &[&str], active: usize, on: impl Fn(usize) + 'static) -> (gtk::Box, Vec<gtk::ToggleButton>) {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.add_css_class("linked");
    b.add_css_class("segmented");
    let on = Rc::new(on);
    let mut first: Option<gtk::ToggleButton> = None;
    let mut out = vec![];
    for (i, l) in labels.iter().enumerate() {
        // The choices share the width and shorten when they must ("Durchsuchbares PDF").
        let lbl = gtk::Label::builder().label(*l).ellipsize(gtk::pango::EllipsizeMode::End).build();
        let tb = gtk::ToggleButton::builder().child(&lbl).tooltip_text(*l).hexpand(true).active(i == active).build();
        if let Some(f0) = &first {
            tb.set_group(Some(f0));
        } else {
            first = Some(tb.clone());
        }
        let on = on.clone();
        tb.connect_toggled(move |tb| {
            if tb.is_active() {
                on(i);
            }
        });
        b.append(&tb);
        out.push(tb);
    }
    (b, out)
}

fn menu(win: &Window, model: &Rc<Model>) -> gtk::Popover {
    let pop = gtk::Popover::new();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    crate::ui::menus::fill(&pop, &col);
    let Some(d) = model.doc.borrow().clone() else { return pop };
    let server = servers::active_server();
    let feats = server.as_ref().map(|s| crate::api::models::server_features(s.api_version, s.server_version.as_deref())).unwrap_or(crate::api::models::server_features(9, None));
    let item = |label: &str, icon: &str, destructive: bool, sensitive: bool, f: Box<dyn Fn()>| {
        let b = gtk::Button::builder().css_classes(["flat", "menu-item"]).sensitive(sensitive).build();
        b.set_child(Some(&crate::ui::menus::line(label, icon)));
        if destructive {
            b.add_css_class("error-text");
        }
        let pop = pop.clone();
        b.connect_clicked(move |_| {
            pop.popdown();
            f();
        });
        col.append(&b);
    };
    let with_file = |m: &Rc<Model>, w: &Window, f: Box<dyn Fn(LocalFile)>| {
        match m.file.borrow().clone() {
            Some(file) => f(file),
            None => w.toast(t("The file is still loading.")),
        }
    };
    {
        let (m, w) = (model.clone(), win.clone());
        item(t("Save to Downloads"), "folder-download-symbolic", false, true, Box::new(move || {
            let w2 = w.clone();
            with_file(&m, &w, Box::new(move |file| match files::save_to_downloads(&file.path, &file.name) {
                Ok(n) => w2.toast(&f("Saved to Downloads/PaperCtrl as {name}", &[("name", &n)])),
                Err(e) => w2.toast(&crate::api::humanize(&e)),
            }));
        }));
    }
    {
        let (m, w) = (model.clone(), win.clone());
        item(t("Share file"), "send-to-symbolic", false, true, Box::new(move || {
            let w2 = w.clone();
            with_file(&m, &w, Box::new(move |file| crate::ui::viewer::open_with(&w2, &file)));
        }));
    }
    {
        let (m, w) = (model.clone(), win.clone());
        item(t("Open with…"), "document-open-symbolic", false, true, Box::new(move || {
            let w2 = w.clone();
            with_file(&m, &w, Box::new(move |file| crate::ui::viewer::open_with(&w2, &file)));
        }));
    }
    {
        let (w, id) = (win.clone(), d.id);
        item(t("Open in browser"), "web-browser-symbolic", false, true, Box::new(move || {
            if let Some(s) = servers::active() {
                widgets::open_url(&w, &s.client.web_url(id));
            }
        }));
    }
    {
        let (w, d2) = (win.clone(), d.clone());
        item(t("More like this"), "edit-find-symbolic", false, true, Box::new(move || {
            w.pop();
            crate::ui::documents::show_query(&w, crate::data::query::Query { more_like: Some(d2.id), more_like_title: Some(d2.title.clone()), sort: crate::data::query::SortField::Score, ..Default::default() });
        }));
    }
    if model.offline.borrow().is_none() {
        if let Some(s) = &server {
            let kept = files::is_kept(&s.id, d.id);
            let m = model.clone();
            item(if kept { t("Remove from this phone") } else { t("Keep on this phone") }, if kept { "user-trash-symbolic" } else { "folder-download-symbolic" }, false, true, Box::new(move || m.set_kept(!kept)));
        }
    }
    {
        let (w, m) = (win.clone(), model.clone());
        item(t("E-mail from Paperless"), "mail-send-symbolic", false, true, Box::new(move || email_sheet(&w, &m)));
    }
    if feats.versions {
        let (w, m) = (win.clone(), model.clone());
        item(t("Versions"), "document-open-recent-symbolic", false, true, Box::new(move || versions_sheet(&w, &m)));
    }
    let busy = model.working.borrow().is_some();
    let pdf = d.mime_type.as_deref() == Some("application/pdf");
    if feats.remove_password && d.user_can_change && pdf {
        let (w, m) = (win.clone(), model.clone());
        item(t("Remove password"), "changes-allow-symbolic", false, !busy, Box::new(move || {
            let m = m.clone();
            let pw = gtk::PasswordEntry::builder().show_peek_icon(true).placeholder_text(t("The PDF's password")).activates_default(true).build();
            crate::ui::hint::fits(&pw);
            crate::ui::widgets::said_as(&pw, t("The PDF's password"));
            let d = adw::AlertDialog::new(Some(t("Remove the PDF's password")), Some(t("Paperless opens the PDF with its password and saves a copy without one as a new version of this document. The password is sent to your server for that and isn't kept on this phone.")));
            d.set_extra_child(Some(&pw));
            d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Remove"))]);
            d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
            d.set_response_enabled("ok", false);
            let d2 = d.clone();
            pw.connect_changed(move |e| d2.set_response_enabled("ok", !e.text().is_empty()));
            let pw2 = pw.clone();
            d.connect_response(None, move |_, r| {
                if r == "ok" {
                    m.remove_password(pw2.text().to_string());
                }
            });
            d.present(Some(w.widget()));
        }));
    }
    if d.user_can_change && pdf {
        let (w, m) = (win.clone(), model.clone());
        item(t("Manage pages"), "view-paged-symbolic", false, !busy, Box::new(move || crate::ui::pages::open(&w, &m)));
    }
    if d.user_can_change {
        let (w, id) = (win.clone(), d.id);
        item(t("Reprocess"), "view-refresh-symbolic", false, true, Box::new(move || {
            let Some(s) = servers::active() else { return };
            let w2 = w.clone();
            widgets::spawn(&w, async move { s.client.document_operation("reprocess", &[id], json!({})).await }, move |_| w2.toast(t("Paperless is reading the document again.")));
        }));
    }
    if let Some(me) = &server {
        if d.owner.is_none() || d.owner == Some(me.user_id) || me.is_superuser {
            let (w, m) = (win.clone(), model.clone());
            item(t("Permissions"), "system-lock-screen-symbolic", false, true, Box::new(move || permissions_sheet(&w, &m)));
        }
    }
    if d.user_can_change {
        col.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let (w, id) = (win.clone(), d.id);
        item(t("Delete"), "user-trash-symbolic", true, true, Box::new(move || {
            let Some(s) = servers::active() else { return };
            let w2 = w.clone();
            let c = s.client.clone();
            rt::spawn_local(async move {
                let days = rt::run(async move { c.ui_settings().await.ok().and_then(|u| u.settings.get("trash_delay").and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))) }).await;
                let body = match days {
                    Some(n) => f("It goes to Paperless' trash, where it stays for {n} days before it's deleted for good.", &[("n", &n)]),
                    None => t("Deleted documents go to Paperless' trash, where you can restore them until it's emptied.").to_string(),
                };
                let w3 = w2.clone();
                widgets::confirm(&w2, t("Delete this document?"), Some(&body), t("Delete"), true, move || {
                    let s = s.clone();
                    let w4 = w3.clone();
                    widgets::spawn(&w3, async move { s.client.document_operation("delete", &[id], json!({})).await }, move |_| w4.pop());
                });
            });
        }));
    }
    pop
}

fn content_tab(content: &str) -> gtk::Widget {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let find = gtk::SearchEntry::builder().placeholder_text(t("Find in text")).margin_start(20).margin_end(20).margin_top(8).build();
    crate::ui::hint::fits(&find);
    crate::ui::widgets::said_as(&find, t("Find in text"));
    b.append(&find);
    let matches = gtk::Label::builder().xalign(0.0).css_classes(["caption", "dim-label"]).margin_start(22).margin_top(4).visible(false).build();
    b.append(&matches);
    if content.trim().is_empty() {
        b.append(&widgets::empty("x-office-document-symbolic", t("No text"), Some(t("Paperless found no text in this document."))));
        return b.upcast();
    }
    let tv = gtk::TextView::builder().editable(false).cursor_visible(false).wrap_mode(gtk::WrapMode::WordChar).left_margin(16).right_margin(16).top_margin(8).bottom_margin(24).build();
    let buf = tv.buffer();
    buf.set_text(content);
    let tag = buf.create_tag(Some("match"), &[("background", &"#A78BFA60")]).expect("tag");
    let sc = gtk::ScrolledWindow::builder().child(&tv).vexpand(true).build();
    b.append(&sc);
    let text = content.to_string();
    find.connect_search_changed(move |e| {
        buf.remove_tag(&tag, &buf.start_iter(), &buf.end_iter());
        let q = e.text().to_lowercase();
        if q.chars().count() < 2 {
            matches.set_visible(false);
            return;
        }
        let mut n = 0;
        let mut first = None;
        for (sc_, ec) in find_all(&text, &q) {
            buf.apply_tag(&tag, &buf.iter_at_offset(sc_), &buf.iter_at_offset(ec));
            if first.is_none() {
                first = Some(sc_);
            }
            n += 1;
        }
        matches.set_label(&p("{n} match", "{n} matches", n, &[]));
        matches.set_visible(true);
        if let Some(o) = first {
            let mut it = buf.iter_at_offset(o);
            tv.scroll_to_iter(&mut it, 0.1, false, 0.0, 0.0);
        }
    });
    b.upcast()
}

/// Where `q` (lowercase) is in `text`, ignoring case, as (start, end) character offsets in `text`
/// itself: a lowercased copy can have more characters than the original (İ), so its offsets can't be used.
fn find_all(text: &str, q: &str) -> Vec<(i32, i32)> {
    let q: Vec<char> = q.chars().collect();
    // Each lowercased character with the offset of the character it came from.
    let low: Vec<(char, usize)> = text.chars().enumerate().flat_map(|(i, c)| c.to_lowercase().map(move |l| (l, i))).collect();
    let mut out = vec![];
    let mut i = 0;
    while !q.is_empty() && i + q.len() <= low.len() {
        if low[i..i + q.len()].iter().map(|x| x.0).eq(q.iter().copied()) {
            out.push((low[i].1 as i32, low[i + q.len() - 1].1 as i32 + 1));
            i += q.len();
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod find_tests {
    #[test]
    fn find_all_non_ascii() {
        assert_eq!(super::find_all("İstanbul invoice", "invoice"), vec![(9, 16)]);
        assert_eq!(super::find_all("Abc abc", "abc"), vec![(0, 3), (4, 7)]);
    }
}

/// Reads the notes for [notes_tab]. When that fails it says so, with "Retry".
fn read_notes(id: i64, show: &Rc<dyn Fn(Vec<Note>)>, stack: &gtk::Stack) {
    let Some(s) = servers::active() else { return };
    stack.set_visible_child_name("loading");
    let (show, stack) = (show.clone(), stack.clone());
    rt::spawn_local(async move {
        match rt::run(async move { s.client.notes(id).await }).await {
            Ok(notes) => show(notes),
            Err(e) => {
                if let Some(old) = stack.child_by_name("failed") {
                    stack.remove(&old);
                }
                let (sh, st) = (show.clone(), stack.downgrade());
                let page = widgets::empty_with_button("dialog-warning-symbolic", t("The notes couldn't be read"), Some(&crate::api::humanize(&e)), t("Retry"), move || {
                    if let Some(st) = st.upgrade() {
                        read_notes(id, &sh, &st);
                    }
                });
                stack.add_named(&page, Some("failed"));
                stack.set_visible_child_name("failed");
            }
        }
    });
}

fn notes_tab(win: &Window, model: &Rc<Model>) -> gtk::Widget {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    stack.add_named(&widgets::loading(), Some("loading"));
    b.append(&stack);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 10);
    list.set_margin_start(20);
    list.set_margin_end(20);
    list.set_margin_top(12);
    stack.add_named(&gtk::ScrolledWindow::builder().child(&list).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build(), Some("list"));
    stack.add_named(&widgets::empty("paper-note-symbolic", t("No notes"), Some(t("Add a note below; everyone who can see the document can read it."))), Some("empty"));
    let input = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    input.set_margin_start(20);
    input.set_margin_end(20);
    input.set_margin_top(8);
    input.set_margin_bottom(12);
    let (sc, tv) = widgets::text_view("", 44);
    sc.set_hexpand(true);
    sc.set_max_content_height(140);
    sc.set_propagate_natural_height(true);
    input.append(&sc);
    let send = gtk::Button::builder().icon_name("mail-send-symbolic").tooltip_text(t("Add note")).valign(gtk::Align::End).css_classes(["circular", "suggested-action"]).build();
    input.append(&send);
    b.append(&input);
    let editable = model.offline.borrow().is_none();
    input.set_visible(editable);
    // The notes as the server last said them; None while that isn't known.
    let known: Rc<RefCell<Option<Vec<Note>>>> = Default::default();
    let show: Rc<dyn Fn(Vec<Note>)> = {
        let known = known.clone();
        let (win, model, list, stack) = (win.clone(), model.clone(), list.clone(), stack.clone());
        let me: Rc<RefCell<Option<Rc<dyn Fn(Vec<Note>)>>>> = Rc::new(RefCell::new(None));
        let f: Rc<dyn Fn(Vec<Note>)> = {
            let me = me.clone();
            Rc::new(move |mut notes: Vec<Note>| {
                known.replace(Some(notes.clone()));
                widgets::clear_box(&list);
                notes.sort_by(|a, b| b.created.cmp(&a.created));
                stack.set_visible_child_name(if notes.is_empty() { "empty" } else { "list" });
                for n in notes {
                    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
                    card.add_css_class("ctrl-card");
                    let top = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                    let meta = [n.author(), n.created.as_deref().map(crate::fmt::date)].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
                    top.append(&gtk::Label::builder().label(meta).xalign(0.0).hexpand(true).css_classes(["caption", "dim-label"]).build());
                    if editable {
                        let (w, m, nid, again) = (win.clone(), model.clone(), n.id, me.clone());
                        top.append(&widgets::icon_button("user-trash-symbolic", t("Delete"), move |_| {
                            let (m, again, w2) = (m.clone(), again.clone(), w.clone());
                            widgets::confirm(&w, t("Delete this note?"), Some(t("The note is removed for everyone.")), t("Delete"), true, move || {
                                let Some(s) = servers::active() else { return };
                                let (again, id) = (again.clone(), m.id);
                                widgets::spawn(&w2, async move { s.client.delete_note(id, nid).await }, move |notes| {
                                    let f_now = again.borrow().clone();
                                    if let Some(f) = f_now {
                                        f(notes);
                                    }
                                });
                            });
                        }));
                    }
                    card.append(&top);
                    card.append(&gtk::Label::builder().label(&n.note).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).selectable(true).build());
                    list.append(&card);
                }
            })
        };
        me.replace(Some(f.clone()));
        // `f` refers to itself through `me`: let go of it with the screen (release.rs).
        crate::ui::release::on_close(&b, move || drop(me.take()));
        f
    };
    {
        let (win, model, show, tv, known) = (win.clone(), model.clone(), show.clone(), tv.clone(), known.clone());
        send.connect_clicked(move |b| {
            let text = widgets::buffer_text(&tv).trim().to_string();
            if text.is_empty() {
                return;
            }
            let Some(s) = servers::active() else { return };
            let (id, show) = (model.id, show.clone());
            let (win, tv, b, known) = (win.clone(), tv.clone(), b.clone(), known.borrow().clone());
            // What was typed stays there until it is saved.
            b.set_sensitive(false);
            tv.set_editable(false);
            rt::spawn_local(async move {
                let r = rt::run(async move {
                    match s.client.add_note(id, &text).await {
                        Err(e) if crate::api::classify(&e).kind == crate::api::Kind::NoAnswer => {
                            // Did it arrive? Then there is one more with this text than before.
                            let same = |l: &[Note]| l.iter().filter(|n| n.note.trim() == text).count();
                            match (known, s.client.notes(id).await) {
                                (Some(before), Ok(now)) if same(&now) > same(&before) => Ok(now),
                                _ => Err(e),
                            }
                        }
                        r => r,
                    }
                })
                .await;
                b.set_sensitive(true);
                tv.set_editable(true);
                match r {
                    Ok(notes) => {
                        tv.buffer().set_text("");
                        show(notes);
                    }
                    Err(e) => win.toast(&crate::api::humanize(&e)),
                }
            });
        });
    }
    if editable && servers::active().is_some() {
        read_notes(model.id, &show, &stack);
    } else {
        // The kept copy: its notes as they were.
        let notes: Vec<Note> = model.doc.borrow().as_ref().and_then(|d| d.notes.clone()).and_then(|n| serde_json::from_value(n).ok()).unwrap_or_default();
        show(notes);
    }
    b.upcast()
}

/// The audit log's action in the phone's language; anything else as Paperless wrote it.
fn history_action(a: Option<&str>) -> Option<String> {
    let a = a?;
    Some(match a.to_lowercase().as_str() {
        "create" => t("Created").into(),
        "update" => t("Changed").into(),
        "delete" => t("Deleted").into(),
        _ => {
            let mut c = a.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    })
}

fn history_field(f: &str) -> String {
    match f {
        "title" => t("Title").into(),
        "correspondent" => t("Correspondent").into(),
        "document_type" => t("Document type").into(),
        "storage_path" => t("Storage path").into(),
        "tags" => t("Tags").into(),
        "created" => t("Date").into(),
        "archive_serial_number" => t("Archive serial number (ASN)").into(),
        other => other.into(),
    }
}

/// "old → new" for an audit log change, with names for tags and other labels where they're known.
fn describe_change(field: &str, change: &Value, md: &Metadata) -> String {
    let name = |v: Option<&Value>| -> String {
        let Some(v) = v else { return "–".into() };
        let s = match v {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Null => return "–".into(),
            other => return other.to_string().chars().take(120).collect(),
        };
        let id = s.parse::<i64>().ok();
        match (s.as_str(), id, field) {
            ("None" | "null", _, _) => "–".into(),
            (_, Some(i), "correspondent") => md.correspondent(Some(i)).map(|o| o.name.clone()).unwrap_or(s),
            (_, Some(i), "document_type") => md.document_type(Some(i)).map(|o| o.name.clone()).unwrap_or(s),
            (_, Some(i), "storage_path") => md.storage_path(Some(i)).map(|o| o.name.clone()).unwrap_or(s),
            _ => s.chars().take(120).collect(),
        }
    };
    match change {
        Value::Array(a) if a.len() == 2 => format!("{} → {}", name(a.first()), name(a.get(1))),
        Value::Array(_) => change.to_string().chars().take(160).collect(),
        Value::Object(o) => match o.get("objects").and_then(|x| x.as_array()) {
            Some(objs) => {
                let names: Vec<String> = objs.iter().filter_map(|x| x.as_str().map(str::to_string).or_else(|| x.as_i64().map(|i| i.to_string()))).map(|s| s.parse::<i64>().ok().and_then(|i| md.tag(i).map(|t| t.name.clone())).unwrap_or(s)).collect();
                let list = names.join(", ");
                match o.get("operation").and_then(|x| x.as_str()) {
                    Some("add") => f("{names} added", &[("names", &list)]),
                    Some("remove") => f("{names} removed", &[("names", &list)]),
                    other => format!("{} {list}", other.unwrap_or("")).trim().to_string(),
                }
            }
            None => change.to_string().chars().take(160).collect(),
        },
        other => name(Some(other)),
    }
}

fn history_tab(model: &Rc<Model>) -> gtk::Widget {
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    stack.add_named(&widgets::loading(), Some("loading"));
    let Some(s) = servers::active() else { return stack.upcast() };
    let (id, stack2, md) = (model.id, stack.clone(), model.md.borrow().clone());
    rt::spawn_local(async move {
        let r = rt::run(async move { s.client.history(id).await }).await;
        let (mut list, err): (Vec<HistoryEntry>, Option<String>) = match r {
            Ok(l) => (l, None),
            Err(e) => (vec![], Some(crate::api::humanize(&e))),
        };
        list.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
        if list.is_empty() {
            stack2.add_named(&widgets::empty("document-open-recent-symbolic", t("No history"), Some(err.as_deref().unwrap_or(t("Changes appear here when the audit log is turned on in Paperless.")))), Some("empty"));
            stack2.set_visible_child_name("empty");
            return;
        }
        let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
        col.set_margin_start(20);
        col.set_margin_end(20);
        col.set_margin_top(12);
        col.set_margin_bottom(24);
        for h in list {
            let card = gtk::Box::new(gtk::Orientation::Vertical, 3);
            card.add_css_class("ctrl-card");
            let head = [history_action(h.action.as_deref()), h.actor_name(), h.timestamp.as_deref().map(crate::fmt::date_time)].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
            card.append(&gtk::Label::builder().label(head).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["heading"]).build());
            if let Some(Value::Object(ch)) = &h.changes {
                for (field, change) in ch {
                    card.append(&gtk::Label::builder().label(format!("{}: {}", history_field(field), describe_change(field, change, &md))).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(4).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["caption", "dim-label"]).build());
                }
            }
            col.append(&card);
        }
        stack2.add_named(&gtk::ScrolledWindow::builder().child(&col).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build(), Some("list"));
        stack2.set_visible_child_name("list");
    });
    stack.upcast()
}

// ---------------------------------------------------------------- sheets

fn sheet(win: &Window, title: &str) -> (adw::Dialog, gtk::Box) {
    let d = adw::Dialog::builder().title(title).content_width(460).content_height(620).build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 10);
    body.set_margin_bottom(18);
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&body).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&widgets::sheet_bar(title));
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    crate::ui::says::says(&d);
    d.present(Some(win.widget()));
    (d, body)
}

fn padded(w: &impl IsA<gtk::Widget>) {
    w.set_margin_start(20);
    w.set_margin_end(20);
}

fn days_chips(sel: Rc<Cell<i64>>) -> gtk::ScrolledWindow {
    widgets::chips(vec![(1i64, p("{n} day", "{n} days", 1, &[])), (7, p("{n} day", "{n} days", 7, &[])), (30, p("{n} day", "{n} days", 30, &[])), (0, t("Never").into())], Some(sel.get()), move |d| sel.set(d))
}

/// What to say when a link wasn't revoked: whoever has it can still open the document. Nothing when
/// Paperless doesn't know the link any more.
fn not_revoked(e: &anyhow::Error) -> Option<String> {
    let why = crate::api::humanize(e);
    match crate::api::classify(e).code {
        Some(404) => None,
        Some(_) => Some(format!("{} {why}", t("The link still works."))),
        None => Some(format!("{} {why}", t("The link may still work."))),
    }
}

/// Public links to the document: copy, share or revoke existing ones, create new ones with an expiry.
fn share_links_sheet(win: &Window, model: &Rc<Model>) {
    let (_d, body) = sheet(win, t("Share links"));
    let intro = widgets::text(t("Anyone with a link can open the document without signing in, until it expires or you revoke it."), &["dim-label"]);
    padded(&intro);
    body.append(&intro);
    let links_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&links_box);
    let draw = {
        let (win, model, links_box) = (win.clone(), model.clone(), links_box.clone());
        move || {
            widgets::clear_box(&links_box);
            let Some(s) = servers::active() else { return };
            let links = model.links.borrow().clone();
            if links.is_empty() {
                return;
            }
            let g = Group::new(None);
            for l in links {
                let url = s.client.share_url(&l.slug);
                let r = widgets::row(
                    if l.file_version.as_deref() == Some("original") { t("Original file") } else { t("Searchable PDF") },
                    Some(&match &l.expiration {
                        Some(e) => f("Expires {date}", &[("date", &crate::fmt::date(e))]),
                        None => t("Never expires").into(),
                    }),
                    None,
                );
                let (w, u) = (win.clone(), url.clone());
                r.add_suffix(&widgets::icon_button("edit-copy-symbolic", t("Copy"), move |_| widgets::copy(&w, &u)));
                let (w, m, lid) = (win.clone(), model.clone(), l.id);
                r.add_suffix(&widgets::icon_button("user-trash-symbolic", t("Revoke link"), move |_| {
                    let Some(s) = servers::active() else { return };
                    let (w, m) = (w.clone(), m.clone());
                    rt::spawn_local(async move {
                        if let Err(e) = rt::run(async move { s.client.delete_share_link(lid).await }).await {
                            if let Some(text) = not_revoked(&e) {
                                w.toast(&text);
                            }
                        }
                        m.refresh_links();
                    });
                }));
                g.add(&r);
            }
            links_box.append(&g.root);
        }
    };
    draw();
    {
        let d2 = Rc::new(draw);
        let weak = links_box.downgrade();
        model.on(move |w| {
            if w == "links" && weak.upgrade().is_some() {
                d2();
            }
        });
    }
    let days = Rc::new(Cell::new(7i64));
    let chips = days_chips(days.clone());
    body.append(&chips);
    let original = Rc::new(Cell::new(false));
    let has_archive = model.doc.borrow().as_ref().is_some_and(|d| d.has_archive());
    if has_archive {
        let o2 = original.clone();
        body.append(&widgets::chips(vec![(false, t("Searchable PDF").to_string()), (true, t("Original").to_string())], Some(false), move |v| o2.set(v)));
    }
    let (w, m) = (win.clone(), model.clone());
    let b = widgets::cta(t("Create and share link"), None, move |b| {
        let Some(s) = servers::active() else { return };
        let dd = days.get();
        let expiry = (dd > 0).then(|| {
            let now = gtk::glib::DateTime::now_utc().ok();
            now.and_then(|n| n.add_days(dd as i32).ok()).and_then(|x| x.format("%Y-%m-%dT00:00:00Z").ok()).map(|s| s.to_string()).unwrap_or_default()
        });
        let orig = original.get() || !has_archive;
        let (w2, m2, id) = (w.clone(), m.clone(), m.id);
        let base = s.client.clone();
        b.set_sensitive(false);
        let b2 = b.clone();
        rt::spawn_local(async move {
            let r = rt::run(async move { s.client.create_share_link(id, expiry, orig).await }).await;
            b2.set_sensitive(true);
            // Also after a failure: without an answer the link may be there all the same.
            m2.refresh_links();
            match r {
                Ok(l) => widgets::copy(&w2, &base.share_url(&l.slug)),
                Err(e) => w2.toast(&crate::api::humanize(&e)),
            }
        });
    });
    padded(&b);
    body.append(&b);
}

/// Owner and who else may view or change the document (only for its owner or an administrator).
fn permissions_sheet(win: &Window, model: &Rc<Model>) {
    let Some(d) = model.doc.borrow().clone() else { return };
    let (dialog, body) = sheet(win, t("Permissions"));
    let owner = Rc::new(Cell::new(d.owner));
    let perms = Rc::new(RefCell::new(Permissions::from(d.permissions.as_ref())));
    let users: Rc<RefCell<Vec<crate::api::models::User>>> = Rc::new(RefCell::new(vec![]));
    let groups: Rc<RefCell<Vec<crate::api::models::Group>>> = Rc::new(RefCell::new(vec![]));
    let groups_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&groups_box);
    let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let fill: Rc<dyn Fn()> = {
        let (win, owner, perms, users, groups, groups_box, rebuild) = (win.clone(), owner.clone(), perms.clone(), users.clone(), groups.clone(), groups_box.clone(), rebuild.clone());
        Rc::new(move || {
            widgets::clear_box(&groups_box);
            let Some(again) = rebuild.borrow().clone() else { return };
            let us = users.borrow().clone();
            let gs = groups.borrow().clone();
            let uname = |ids: &[i64]| ids.iter().map(|i| us.iter().find(|u| u.id == *i).map(|u| u.display_name()).unwrap_or_else(|| format!("#{i}"))).collect::<Vec<_>>().join(", ");
            let gname = |ids: &[i64]| ids.iter().map(|i| gs.iter().find(|g| g.id == *i).map(|g| g.name.clone()).unwrap_or_else(|| format!("#{i}"))).collect::<Vec<_>>().join(", ");
            let nobody = t("Nobody else");
            let uopts: Vec<PickOption> = us.iter().map(|u| PickOption { id: u.id, label: u.display_name(), color: None, detail: Some(u.username.clone()) }).collect();
            let gopts: Vec<PickOption> = gs.iter().map(|g| PickOption::new(g.id, &g.name)).collect();
            let g = Group::new(None);
            {
                let (w, owner, again, uo) = (win.clone(), owner.clone(), again.clone(), uopts.clone());
                g.add(&widgets::nav_row(t("Owner"), Some(&owner.get().map(|o| uname(&[o])).unwrap_or_else(|| t("No owner (everyone)").into())), Some("system-users-symbolic"), move || {
                    let (owner, again) = (owner.clone(), again.clone());
                    widgets::picker(&w, t("Owner"), uo.clone(), owner.get().into_iter().collect(), false, Some(t("No owner (everyone)")), move |ids| {
                        owner.set(ids.first().copied());
                        again();
                    });
                }));
            }
            groups_box.append(&g.root);
            let row = |g: &Group, title: &str, icon: &str, value: String, opts: Vec<PickOption>, cur: Vec<i64>, set: Rc<dyn Fn(&mut Permissions, Vec<i64>)>| {
                let (w, perms, again, t2) = (win.clone(), perms.clone(), again.clone(), title.to_string());
                g.add(&widgets::nav_row(title, Some(&if value.is_empty() { nobody.to_string() } else { value }), Some(icon), move || {
                    let (perms, again, set) = (perms.clone(), again.clone(), set.clone());
                    widgets::picker(&w, &t2, opts.clone(), cur.clone(), true, None, move |ids| {
                        set(&mut perms.borrow_mut(), ids);
                        again();
                    });
                }));
            };
            let pm = perms.borrow().clone();
            let gv = Group::new(Some(t("Can view")));
            row(&gv, t("Users"), "view-reveal-symbolic", uname(&pm.view_users), uopts.clone(), pm.view_users.clone(), Rc::new(|p, v| p.view_users = v));
            row(&gv, t("Groups"), "system-users-symbolic", gname(&pm.view_groups), gopts.clone(), pm.view_groups.clone(), Rc::new(|p, v| p.view_groups = v));
            groups_box.append(&gv.root);
            let gc = Group::new(Some(t("Can edit"))).with_footer(t("The owner and administrators can always view and edit."));
            row(&gc, t("Users"), "document-edit-symbolic", uname(&pm.change_users), uopts, pm.change_users.clone(), Rc::new(|p, v| p.change_users = v));
            row(&gc, t("Groups"), "system-users-symbolic", gname(&pm.change_groups), gopts, pm.change_groups.clone(), Rc::new(|p, v| p.change_groups = v));
            groups_box.append(&gc.root);
        })
    };
    rebuild.replace(Some(fill.clone()));
    {
        let rebuild = rebuild.clone();
        crate::ui::release::on_close(&groups_box, move || drop(rebuild.take()));
    }
    fill();
    if let Some(s) = servers::active() {
        let (users, groups, fill) = (users.clone(), groups.clone(), fill.clone());
        rt::spawn_local(async move {
            let c = s.client.clone();
            let (u, g) = rt::run(async move { (c.users().await, c.groups().await) }).await;
            users.replace(u);
            groups.replace(g);
            fill();
        });
    }
    let (w, m) = (win.clone(), model.clone());
    let save = widgets::cta(t("Save"), None, move |_| {
        let Some(s) = servers::active() else { return };
        let (was, now) = ((d.owner, Permissions::from(d.permissions.as_ref())), (owner.get(), perms.borrow().clone()));
        let (m2, d2, id) = (m.clone(), dialog.clone(), m.id);
        widgets::spawn(&w, async move { s.client.save_rights(id, (was.0, &was.1), (now.0, &now.1)).await }, move |_| {
            m2.load();
            d2.close();
        });
    });
    padded(&save);
    body.append(&save);
}

/// Finds a document by its title, for document-link custom fields.
pub fn document_search(win: &Window, exclude: i64, on_pick: impl Fn(Document) + 'static) {
    let (d, body) = sheet(win, t("Link a document"));
    let search = gtk::SearchEntry::builder().placeholder_text(t("Search")).build();
    crate::ui::hint::fits(&search);
    crate::ui::widgets::said_as(&search, t("Search"));
    padded(&search);
    body.append(&search);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["doc-list"]).build();
    body.append(&list);
    let on_pick = Rc::new(on_pick);
    let genr = Rc::new(Cell::new(0u64));
    let run = {
        let (list, d, on_pick, genr) = (list.clone(), d.clone(), on_pick.clone(), genr.clone());
        Rc::new(move |text: String| {
            let Some(s) = servers::active() else { return };
            let g = genr.get() + 1;
            genr.set(g);
            let (list, d, on_pick, genr) = (list.clone(), d.clone(), on_pick.clone(), genr.clone());
            rt::spawn_local(async move {
                let params: Vec<(String, String)> = if text.trim().is_empty() { vec![("ordering".into(), "-added".into())] } else { vec![("title_content".into(), text.trim().to_string())] };
                let c = s.client.clone();
                let docs = rt::run(async move { c.documents(&params, 1, 30).await.map(|p| p.results).unwrap_or_default() }).await;
                if genr.get() != g {
                    return;
                }
                while let Some(c) = list.first_child() {
                    list.remove(&c);
                }
                let md = crate::data::metadata::cached(&s.server.id).map(|m| (*m).clone()).unwrap_or_default();
                for doc in docs.into_iter().filter(|x| x.id != exclude) {
                    let r = crate::ui::doclist::row(&doc, &md, false, false);
                    let (d, on_pick, doc2) = (d.clone(), on_pick.clone(), doc.clone());
                    crate::ui::doclist::gestures(&r, move || {
                        d.close();
                        on_pick(doc2.clone());
                    }, || {});
                    list.append(&gtk::ListBoxRow::builder().child(&r).activatable(false).build());
                }
            });
        })
    };
    run(String::new());
    let r2 = run.clone();
    search.connect_search_changed(move |e| r2(e.text().to_string()));
}

/// The name a version goes by: its label, or its place in the list ("Version 3").
pub fn version_name(versions: &[crate::api::models::DocumentVersion], v: &crate::api::models::DocumentVersion) -> String {
    match v.label.as_deref().filter(|l| !l.trim().is_empty()) {
        Some(l) => l.to_string(),
        None => f("Version {n}", &[("n", &(versions.len() - versions.iter().position(|x| x.id == v.id).unwrap_or(0)))]),
    }
}

/// Every version of the file (Paperless-ngx 3), newest first.
fn versions_sheet(win: &Window, model: &Rc<Model>) {
    let Some(doc) = model.doc.borrow().clone() else { return };
    let (dialog, body) = sheet(win, t("Versions"));
    let intro = widgets::text(t("Paperless keeps every version of this document's file. Tap one to look at it. Page edits and a removed password are saved as new versions."), &["dim-label"]);
    padded(&intro);
    body.append(&intro);
    let versions = doc.versions.clone();
    if !versions.is_empty() {
        let g = Group::new(None);
        for (i, v) in versions.iter().enumerate() {
            let shown = match model.version.get() {
                None => i == 0,
                Some(x) => x == v.id,
            };
            let mut parts = vec![];
            if let Some(a) = &v.added {
                parts.push(crate::fmt::date(a));
            }
            if i == 0 {
                parts.push(t("Current").into());
            }
            if v.is_root && versions.len() > 1 {
                parts.push(t("First file").into());
            }
            if shown && versions.len() > 1 {
                parts.push(t("Shown now").into());
            }
            let (m, d2, vid) = (model.clone(), dialog.clone(), v.id);
            let r = widgets::button_row(&version_name(&versions, v), Some(&parts.join("  ·  ")), None, move || {
                m.show_version(Some(vid));
                d2.close();
            });
            if doc.user_can_change {
                let (w, m, cur) = (win.clone(), model.clone(), v.label.clone().unwrap_or_default());
                r.add_suffix(&widgets::icon_button("document-edit-symbolic", t("Label"), move |_| {
                    let m = m.clone();
                    widgets::prompt(&w, t("Label"), None, &cur, t("For example \"Signed copy\""), t("Save"), gtk::InputPurpose::FreeForm, move |l| m.label_version(vid, l.chars().take(64).collect()));
                }));
                if !v.is_root {
                    let (w, m, name, d3) = (win.clone(), model.clone(), version_name(&versions, v), dialog.clone());
                    let b = widgets::icon_button("user-trash-symbolic", t("Delete"), move |_| {
                        let (m, d3) = (m.clone(), d3.clone());
                        widgets::confirm(&w, t("Delete this version?"), Some(&f("\"{name}\" is deleted for good. It doesn't go to the trash. The other versions stay.", &[("name", &name)])), t("Delete"), true, move || {
                            d3.close();
                            m.delete_version(vid);
                        });
                    });
                    b.add_css_class("error-text");
                    r.add_suffix(&b);
                }
            }
            g.add(&r);
        }
        body.append(&g.root);
    }
    if doc.user_can_change {
        let lg = Group::new(None);
        let label = adw::EntryRow::builder().title(t("Label (optional)")).build();
        crate::ui::hint::fits(&label);
        lg.add(&label);
        body.append(&lg.root);
        let (w, m, d2) = (win.clone(), model.clone(), dialog.clone());
        let b = widgets::cta(t("Choose a file to upload"), Some("paper-upload-symbolic"), move |_| {
            let fd = gtk::FileDialog::builder().title(t("Choose a file to upload")).build();
            crate::ui::lock::expect_return();
            let (w2, m, d2, label) = (w.clone(), m.clone(), d2.clone(), label.clone());
            fd.open(Some(w.widget()), gtk::gio::Cancellable::NONE, move |r| {
                let Ok(file) = r else { return };
                let Some(path) = file.path() else {
                    w2.toast(t("Couldn't read that file."));
                    return;
                };
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "document".into());
                let mime = files::mime_for(&name);
                d2.close();
                m.add_version(path, files::safe_name(&name, &mime), mime, label.text().chars().take(64).collect());
            });
        });
        b.set_sensitive(model.working.borrow().is_none());
        padded(&b);
        body.append(&b);
    }
}

/// Sends the document as an attachment from the Paperless server's own mail account.
fn email_sheet(win: &Window, model: &Rc<Model>) {
    let Some(doc) = model.doc.borrow().clone() else { return };
    let (dialog, body) = sheet(win, t("E-mail this document"));
    let intro = widgets::text(t("Your Paperless server sends the document as an attachment from its own mail account. Nothing goes through a mail app on this phone."), &["dim-label"]);
    padded(&intro);
    body.append(&intro);
    let g = Group::new(None).with_footer(t("One or more addresses, separated by commas"));
    let to = adw::EntryRow::builder().title(t("To")).input_purpose(gtk::InputPurpose::Email).build();
    crate::ui::hint::fits(&to);
    g.add(&to);
    body.append(&g.root);
    let g2 = Group::new(None);
    let subject = adw::EntryRow::builder().title(t("Subject")).text(&doc.title).build();
    crate::ui::hint::fits(&subject);
    g2.add(&subject);
    body.append(&g2.root);
    let ml = widgets::label(t("Message"));
    ml.set_margin_start(22);
    body.append(&ml);
    let (msc, mtv) = widgets::text_view("", 90);
    padded(&msc);
    body.append(&msc);
    let original = Rc::new(Cell::new(false));
    if doc.has_archive() {
        let o2 = original.clone();
        body.append(&widgets::chips(vec![(false, t("Searchable PDF").to_string()), (true, t("Original").to_string())], Some(false), move |v| o2.set(v)));
    }
    let enabled: Rc<Cell<Option<bool>>> = Rc::new(Cell::new(None));
    let send = widgets::cta(t("Send"), None, |_| {});
    padded(&send);
    body.append(&send);
    let valid = {
        let (to, subject, mtv, enabled) = (to.clone(), subject.clone(), mtv.clone(), enabled.clone());
        move || {
            let addrs: Vec<String> = to.text().split([',', ';', ' ', '\n']).map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
            !addrs.is_empty() && addrs.iter().all(|a| a.find('@').is_some_and(|i| i > 0 && i < a.len() - 1)) && !subject.text().trim().is_empty() && !widgets::buffer_text(&mtv).trim().is_empty() && enabled.get() != Some(false)
        }
    };
    let upd = {
        let (s, v) = (send.clone(), valid.clone());
        move || s.set_sensitive(v())
    };
    upd();
    {
        let u = upd.clone();
        to.connect_changed(move |_| u());
        let u = upd.clone();
        subject.connect_changed(move |_| u());
        let u = upd.clone();
        let buf = mtv.buffer();
        let h = std::cell::Cell::new(Some(buf.connect_changed(move |_| u())));
        // The buffer isn't a widget (release.rs leaves its handlers): this one holds the text view.
        crate::ui::release::on_close(&mtv, move || {
            if let Some(h) = h.take() {
                buf.disconnect(h);
            }
        });
    }
    if let Some(s) = servers::active() {
        let (enabled, intro, upd) = (enabled.clone(), intro.clone(), upd.clone());
        rt::spawn_local(async move {
            let on = rt::run(async move { s.client.email_enabled().await.ok().flatten() }).await;
            enabled.set(on);
            if on == Some(false) {
                intro.set_label(t("E-mail isn't set up on your Paperless server, so it can't send documents. The server's administrator sets this up in its configuration."));
                intro.add_css_class("error-text");
            }
            upd();
        });
    }
    let (w, id) = (win.clone(), doc.id);
    send.connect_clicked(move |b| {
        let Some(s) = servers::active() else { return };
        let addrs: Vec<String> = to.text().split([',', ';', ' ', '\n']).map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
        let (subj, msg, arch) = (subject.text().trim().to_string(), widgets::buffer_text(&mtv).trim().to_string(), !original.get());
        b.set_sensitive(false);
        let (w2, d2, b2) = (w.clone(), dialog.clone(), b.clone());
        rt::spawn_local(async move {
            let r = rt::run(async move { s.client.email_documents(&[id], &addrs.join(","), &subj, &msg, arch).await }).await;
            b2.set_sensitive(true);
            match r {
                Ok(()) => {
                    w2.toast(t("Paperless sent the e-mail."));
                    d2.close();
                }
                Err(e) => {
                    // Paperless only says "check the logs" when its mail server refuses.
                    let code = crate::api::classify(&e).code;
                    w2.toast(&if code.is_some_and(|c| c >= 500) { t("Paperless couldn't send the e-mail. Check the mail settings on your server.").to_string() } else { crate::api::humanize(&e) });
                }
            }
        });
    });
}
