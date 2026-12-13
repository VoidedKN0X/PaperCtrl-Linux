// SPDX-License-Identifier: GPL-3.0-only
//! "Share to PaperCtrl" (ShareActivity.kt, ShareScreen.kt): files opened with PaperCtrl from the file
//! manager or another app, or picked with "Upload files", are copied in, then uploaded, with images
//! optionally combined into one PDF and optional details. With the app lock on, nothing reaches the
//! queue before the PIN.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;

use crate::api::models::UploadMeta;
use crate::data::{files, prefs, queue, servers};
use crate::i18n::{p, t};
use crate::rt;
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

/// Largest file copied in; anything bigger is skipped.
const MAX_FILE: u64 = 1024 * 1024 * 1024;
const MAX_FILES: usize = 100;

#[derive(Clone, Debug)]
struct Staged {
    path: PathBuf,
    name: String,
    mime: String,
    size: u64,
}

impl Staged {
    fn is_image(&self) -> bool {
        self.mime.starts_with("image/")
    }
}

/// Copies the files into a staging folder; what can't be read or is too large is left out.
fn copy_in(list: Vec<Option<PathBuf>>, dir: &std::path::Path) -> Vec<Staged> {
    let mut out = vec![];
    for path in list.into_iter().take(MAX_FILES) {
        let Some(src) = path else { continue };
        let Ok(meta) = std::fs::metadata(&src) else { continue };
        if !meta.is_file() || meta.len() > MAX_FILE {
            continue;
        }
        // Never PaperCtrl's own private files (the queue, kept documents, the settings).
        let own = [crate::data::prefs::data_dir(), crate::data::prefs::dir()];
        if let Ok(c) = src.canonicalize() {
            if own.iter().any(|o| o.canonicalize().is_ok_and(|o| c.starts_with(o))) {
                continue;
            }
        }
        let raw = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "document".into());
        let mime = files::mime_for(&raw);
        let target = dir.join(uuid::Uuid::new_v4().to_string());
        if std::fs::copy(&src, &target).is_ok() {
            out.push(Staged { path: target, name: files::safe_name(&raw, &mime), mime, size: meta.len() });
        }
    }
    out
}

pub fn open(win: &Window, list: Vec<gtk::gio::File>) {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let stack = gtk::Stack::builder().vexpand(true).build();
    stack.add_named(&widgets::loading(), Some("loading"));
    let (page, _) = widgets::page(t("Upload to Paperless"), &stack);
    win.push(&page);
    if servers::all().is_empty() {
        stack.add_named(&widgets::empty("network-server-symbolic", t("No server yet"), Some(t("Open PaperCtrl and connect to your Paperless-ngx server first, then share again."))), Some("none"));
        stack.set_visible_child_name("none");
        return;
    }
    let dir = queue::new_staging_dir();
    let n = list.len();
    let paths: Vec<Option<PathBuf>> = list.iter().map(|f| f.path()).collect();
    let dir2 = dir.clone();
    let (win2, stack2, body2, page2) = (win.clone(), stack.clone(), body.clone(), page.clone());
    rt::spawn_local(async move {
        let staged = rt::run(async move {
            tokio::task::spawn_blocking(move || copy_in(paths, &dir2)).await.unwrap_or_default()
        })
        .await;
        let skipped = n.saturating_sub(staged.len());
        if staged.is_empty() {
            stack2.add_named(&widgets::empty("x-office-document-symbolic", t("Nothing to upload"), Some(t("PaperCtrl couldn't read what was shared, or it's larger than 1 GB. Try sharing the file itself rather than a link to it."))), Some("nothing"));
            stack2.set_visible_child_name("nothing");
            queue::discard_staging(&dir);
            return;
        }
        if skipped > 0 {
            win2.toast(&p("{n} file was left out: it couldn't be read, is larger than 1 GB, or your phone is almost full.", "{n} files were left out: they couldn't be read, are larger than 1 GB, or your phone is almost full.", skipped as i64, &[]));
        }
        build(&win2, &stack2, &body2, &page2, staged, dir);
    });
}

fn build(win: &Window, stack: &gtk::Stack, body: &gtk::Box, page: &adw::NavigationPage, staged: Vec<Staged>, dir: PathBuf) {
    stack.add_named(&widgets::scroll(body), Some("form"));
    stack.set_visible_child_name("form");
    let g = Group::new(Some(&p("{n} file", "{n} files", staged.len() as i64, &[])));
    for s in &staged {
        let icon = if s.mime == "application/pdf" { "x-office-document-symbolic" } else if s.is_image() { "image-x-generic-symbolic" } else { "text-x-generic-symbolic" };
        g.add(&widgets::row(&s.name, Some(&crate::fmt::bytes(s.size as i64)), Some(icon)));
    }
    body.append(&g.root);
    let images = staged.iter().filter(|s| s.is_image()).count();
    let merge = Rc::new(Cell::new(true));
    if images >= 2 {
        let m = merge.clone();
        let g = Group::new(None).with_footer(t("Handy for the pages of one letter. Turn it off to upload each image as its own document."));
        g.add(&widgets::switch_row(t("Combine images into one PDF"), Some(&p("{n} image becomes one PDF", "{n} images become one PDF, in this order", images as i64, &[])), None, true, move |on| m.set(on)));
        body.append(&g.root);
    }
    let all = servers::all();
    let target = Rc::new(RefCell::new(servers::active_server().map(|s| s.id).or_else(|| all.first().map(|s| s.id.clone())).unwrap_or_default()));
    if all.len() > 1 {
        let g = Group::new(None);
        let t2 = target.clone();
        let opts: Vec<(String, String)> = all.iter().map(|s| (s.id.clone(), format!("{} · {}", s.display_name, s.host()))).collect();
        g.add(&widgets::choice_row(win, t("Server"), Some("network-server-symbolic"), opts, target.borrow().clone(), move |v| *t2.borrow_mut() = v));
        body.append(&g.root);
    }
    let meta = Rc::new(RefCell::new(UploadMeta::default()));
    let details_on = Rc::new(Cell::new(false));
    let g = Group::new(None);
    let row = widgets::button_row(t("Details"), Some(t("Optional: title, date, correspondent, tags…")), Some("preferences-system-symbolic"), || {});
    let arrow = gtk::Image::from_icon_name("pan-down-symbolic");
    row.add_suffix(&arrow);
    g.add(&row);
    body.append(&g.root);
    let docs = if images >= 2 { staged.len() - images + 1 } else { staged.len() };
    let ed = crate::ui::meta::editor(win, &target.borrow(), meta.clone(), docs == 1);
    let rev = gtk::Revealer::builder().child(&ed).build();
    body.append(&rev);
    let btn = widgets::cta(t("Quick upload"), None, |_| {});
    btn.set_margin_start(20);
    btn.set_margin_end(20);
    btn.set_margin_top(16);
    btn.set_margin_bottom(20);
    body.append(&btn);
    {
        let (rev, details_on, btn) = (rev.clone(), details_on.clone(), btn.clone());
        row.connect_activated(move |r| {
            let on = !details_on.get();
            details_on.set(on);
            rev.set_reveal_child(on);
            arrow.set_icon_name(Some(if on { "pan-up-symbolic" } else { "pan-down-symbolic" }));
            r.set_subtitle(if on { t("Leave anything you don't know on Automatic") } else { t("Optional: title, date, correspondent, tags…") });
            if let Some(c) = btn.child().and_downcast::<adw::ButtonContent>() {
                c.set_label(if on { t("Upload with details") } else { t("Quick upload") });
            }
        });
    }
    // Whatever wasn't queued (cancelled, or the merged images' originals) is removed.
    let done = Rc::new(Cell::new(false));
    {
        let (dir, done) = (dir.clone(), done.clone());
        page.connect_hidden(move |p| {
            if p.parent().is_none() || done.get() {
                queue::discard_staging(&dir);
            }
        });
    }
    let (w, staged) = (win.clone(), Rc::new(staged));
    btn.connect_clicked(move |b| {
        let sid = target.borrow().clone();
        if sid.is_empty() {
            return;
        }
        b.set_sensitive(false);
        let m = if details_on.get() { meta.borrow().clone() } else { UploadMeta::default() };
        let (all, dir, merge) = ((*staged).clone(), dir.clone(), merge.get());
        let (w2, b2, done) = (w.clone(), b.clone(), done.clone());
        let q = prefs::quality(&prefs::load().pdf_quality);
        rt::spawn_local(async move {
            let r = rt::run(async move {
                tokio::task::spawn_blocking(move || -> anyhow::Result<usize> {
                    let images: Vec<&Staged> = all.iter().filter(|s| s.is_image()).collect();
                    let mut docs: Vec<Staged> = vec![];
                    if merge && images.len() >= 2 {
                        let target = dir.join(uuid::Uuid::new_v4().to_string());
                        crate::pdf::write_pdf(&target, images.len(), q.dpi, |i| crate::pdf::page_from_image(&images[i].path, q.max_side, q.jpeg_quality))?;
                        docs.push(Staged { size: 0, path: target, name: format!("{} {}.pdf", t("Images"), crate::ui::review::timestamp()), mime: "application/pdf".into() });
                        docs.extend(all.iter().filter(|s| !s.is_image()).cloned());
                    } else {
                        docs = all.clone();
                    }
                    // A title only makes sense for a single document.
                    let per = if docs.len() == 1 { m } else { UploadMeta { title: None, ..m } };
                    for d in &docs {
                        queue::enqueue(&sid, &d.path, &d.name, &d.mime, per.clone())?;
                    }
                    Ok(docs.len())
                })
                .await
                .map_err(|e| anyhow::anyhow!("{e}"))
                .and_then(|x| x)
            })
            .await;
            b2.set_sensitive(true);
            match r {
                Ok(n) => {
                    done.set(true);
                    w2.toast(&p("Added to the upload queue", "{n} documents added to the upload queue", n as i64, &[]));
                    w2.pop();
                }
                Err(_) => w2.toast(t("Couldn't prepare the files for upload.")),
            }
        });
    });
}
