// SPDX-License-Identifier: GPL-3.0-only
//! The action bar shown while documents are selected (BulkActions.kt) and the share-link bundle sheet
//! (BundleSheet.kt). `inbox_tags` adds "Mark done"; `extended` adds download, rotate, bundles and merge.

use std::rc::Rc;

use adw::prelude::*;
use serde_json::{Value, json};

use crate::api::Client;
use crate::data::metadata::Metadata;
use crate::data::servers;
use crate::i18n::{p, t};
use crate::rt;
use crate::ui::widgets::{self, PickOption};
use crate::ui::window::Window;

type Run = Rc<dyn Fn(bool, Box<dyn FnOnce(Client) -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<()>> + Send>>>)>;

fn job<F, Fut>(run: &Run, removed: bool, ids: Vec<i64>, f: F)
where
    F: FnOnce(Client, Vec<i64>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
{
    run(removed, Box::new(move |c| Box::pin(f(c, ids))));
}

pub fn tag_change(adding: &[i64], removing: &[i64]) -> Value {
    json!({"add_tags": adding, "remove_tags": removing})
}

fn pick_options(list: &[crate::api::models::NamedObject], paths: bool) -> Vec<PickOption> {
    list.iter().map(|o| PickOption { id: o.id, label: o.name.clone(), color: None, detail: if paths { o.path.clone() } else { None } }).collect()
}

pub fn tag_options(md: &Metadata) -> Vec<PickOption> {
    md.tags.iter().map(|t| PickOption { id: t.id, label: t.name.clone(), color: t.color.clone(), detail: None }).collect()
}

/// The bar; `on_clear` empties the selection, `on_changed(removed)` runs after the server accepted a change.
pub fn bar(win: &Window, selected: Vec<i64>, md: Rc<Metadata>, inbox_tags: Vec<i64>, extended: bool, on_clear: Rc<dyn Fn()>, on_changed: Rc<dyn Fn(bool)>) -> gtk::Box {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.add_css_class("selection-bar");
    {
        let (a, b) = (win.clone(), win.clone());
        root.connect_map(move |_| a.selection_bar(true));
        root.connect_unmap(move |_| b.selection_bar(false));
    }
    // Esc ends the selection, like the cross. (Not while a question or a page lies over it: then it is theirs.)
    {
        let (w, oc) = (win.clone(), on_clear.clone());
        let esc = gtk::ShortcutController::new();
        esc.set_scope(gtk::ShortcutScope::Managed);
        esc.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("Escape"),
            Some(gtk::CallbackAction::new(move |_, _| {
                if w.widget().visible_dialog().is_some() {
                    return gtk::glib::Propagation::Proceed;
                }
                // (After this: it takes away the bar with this very shortcut on it.)
                let oc = oc.clone();
                gtk::glib::idle_add_local_once(move || oc());
                gtk::glib::Propagation::Stop
            })),
        ));
        root.add_controller(esc);
    }
    let progress = gtk::ProgressBar::builder().css_classes(["ctrl-progress", "accent"]).visible(false).build();
    root.append(&progress);
    // (No gaps and a text that may end in "…": in large text six buttons and "12 selected" just don't fit otherwise.)
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    root.append(&row);
    let oc = on_clear.clone();
    row.append(&widgets::icon_button("window-close-symbolic", t("Clear selection"), move |_| oc()));
    row.append(&gtk::Label::builder().label(p("{n} selected", "{n} selected", selected.len() as i64, &[])).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build());

    let sel = Rc::new(selected);
    let run: Run = {
        let (win, progress, on_changed) = (win.clone(), progress.clone(), on_changed.clone());
        Rc::new(move |removed, block| {
            let Some(s) = servers::active() else { return };
            progress.set_visible(true);
            progress.pulse();
            let (win, progress, on_changed) = (win.clone(), progress.clone(), on_changed.clone());
            rt::spawn_local(async move {
                let r = rt::run(block(s.client.clone())).await;
                progress.set_visible(false);
                match r {
                    Ok(()) => on_changed(removed),
                    Err(e) => win.toast(&crate::api::humanize(&e)),
                }
            });
        })
    };
    if !inbox_tags.is_empty() {
        let (run, sel, inbox) = (run.clone(), sel.clone(), inbox_tags.clone());
        row.append(&widgets::icon_button("paper-done-all-symbolic", t("Done"), move |_| {
            let ids = (*sel).clone();
            let inbox = inbox.clone();
            run(true, Box::new(move |c: Client| Box::pin(async move { c.bulk_edit(&ids, "modify_tags", tag_change(&[], &inbox)).await })));
        }));
    }
    let set_one: Rc<dyn Fn(&str, &str, &str, Vec<PickOption>)> = {
        let (win, run, sel) = (win.clone(), run.clone(), sel.clone());
        Rc::new(move |title: &str, method: &str, field: &str, options: Vec<PickOption>| {
            let (run, sel, method, field) = (run.clone(), sel.clone(), method.to_string(), field.to_string());
            widgets::picker(&win, title, options, vec![], false, Some(t("None (remove it)")), move |ids| {
                let one = ids.first().copied();
                let (ids2, method, field) = ((*sel).clone(), method.clone(), field.clone());
                run(false, Box::new(move |c: Client| Box::pin(async move { c.bulk_edit(&ids2, &method, json!({ field: one })).await })));
            });
        })
    };
    {
        let (s1, md) = (set_one.clone(), md.clone());
        row.append(&widgets::icon_button("avatar-default-symbolic", t("Correspondent"), move |_| s1(t("Correspondent"), "set_correspondent", "correspondent", pick_options(&md.correspondents, false))));
    }
    {
        let (s1, md) = (set_one.clone(), md.clone());
        row.append(&widgets::icon_button("paper-category-symbolic", t("Document type"), move |_| s1(t("Document type"), "set_document_type", "document_type", pick_options(&md.document_types, false))));
    }
    let tags: Rc<dyn Fn(bool)> = {
        let (win, run, sel, md) = (win.clone(), run.clone(), sel.clone(), md.clone());
        Rc::new(move |add: bool| {
            let (run, sel) = (run.clone(), sel.clone());
            widgets::picker(&win, if add { t("Add tags") } else { t("Remove tags") }, tag_options(&md), vec![], true, None, move |ids| {
                if ids.is_empty() {
                    return;
                }
                let docs = (*sel).clone();
                run(false, Box::new(move |c: Client| Box::pin(async move { c.bulk_edit(&docs, "modify_tags", if add { tag_change(&ids, &[]) } else { tag_change(&[], &ids) }).await })));
            });
        })
    };
    {
        let tags = tags.clone();
        row.append(&widgets::icon_button("paper-tag-symbolic", t("Add tags"), move |_| tags(true)));
    }

    // More
    let menu_btn = gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text(t("More")).css_classes(["flat"]).build();
    let pop = gtk::Popover::new();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    crate::ui::menus::fill(&pop, &col);
    menu_btn.set_popover(Some(&pop));
    let item = |label: &str, icon: &str, destructive: bool, f: Box<dyn Fn()>| {
        let b = gtk::Button::builder().css_classes(["flat", "menu-item"]).build();
        let c = adw::ButtonContent::builder().can_shrink(true).label(label).icon_name(icon).halign(gtk::Align::Start).build();
        b.set_child(Some(&c));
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
    {
        let tags = tags.clone();
        item(t("Remove tags"), "paper-tag-symbolic", false, Box::new(move || tags(false)));
    }
    {
        let (s1, md) = (set_one.clone(), md.clone());
        item(t("Storage path"), "folder-symbolic", false, Box::new(move || s1(t("Storage path"), "set_storage_path", "storage_path", pick_options(&md.storage_paths, true))));
    }
    if extended {
        {
            let (run, sel, win) = (run.clone(), sel.clone(), win.clone());
            item(t("Download as ZIP"), "folder-download-symbolic", false, Box::new(move || {
                let ids = (*sel).clone();
                let Some(s) = servers::active() else { return };
                let w = win.clone();
                widgets::spawn(&win, async move {
                    let target = crate::data::prefs::cache_dir().join("docs").join(format!("bulk-{}.zip", crate::fmt::now_ms()));
                    s.client.bulk_download(&ids, &target).await?;
                    let name = crate::data::files::save_to_downloads(&target, "Paperless documents.zip");
                    let _ = std::fs::remove_file(&target);
                    Ok(name?)
                }, move |name| w.toast(&crate::i18n::f("Saved to Downloads/PaperCtrl as {name}", &[("name", &name)])));
                let _ = &run;
            }));
        }
        {
            let (run, sel, win) = (run.clone(), sel.clone(), win.clone());
            item(t("Rotate 90°"), "object-rotate-right-symbolic", false, Box::new(move || {
                job(&run, false, (*sel).clone(), |c, ids| async move { c.document_operation("rotate", &ids, json!({"degrees": 90})).await });
                win.toast(t("Paperless is rotating the documents; it takes a moment."));
            }));
        }
        let can_bundle = servers::active_server().is_some_and(|s| crate::api::models::server_features(s.api_version, s.server_version.as_deref()).bundles);
        if can_bundle {
            let (win, sel) = (win.clone(), sel.clone());
            item(t("Share as one link"), "insert-link-symbolic", false, Box::new(move || bundle_sheet(&win, (*sel).clone())));
        }
        if sel.len() > 1 {
            let (run, sel, win) = (run.clone(), sel.clone(), win.clone());
            item(t("Merge into one"), "paper-merge-symbolic", false, Box::new(move || {
                let (run, sel, w) = (run.clone(), sel.clone(), win.clone());
                widgets::confirm(&win, t("Merge the selected documents?"), Some(t("Paperless creates one new document from them, in the order you selected them. The originals are kept.")), t("Merge into one"), false, move || {
                    job(&run, false, (*sel).clone(), |c, ids| async move { c.document_operation("merge", &ids, json!({})).await });
                    w.toast(t("Paperless is merging the documents; the new one appears shortly."));
                });
            }));
        }
    }
    {
        let (run, sel, win) = (run.clone(), sel.clone(), win.clone());
        item(t("Delete"), "user-trash-symbolic", true, Box::new(move || {
            let (run, sel) = (run.clone(), sel.clone());
            widgets::confirm(&win, &p("Delete {n} document?", "Delete {n} documents?", sel.len() as i64, &[]), Some(t("Deleted documents go to Paperless' trash, where you can restore them until it's emptied.")), t("Delete"), true, move || {
                job(&run, true, (*sel).clone(), |c, ids| async move { c.document_operation("delete", &ids, json!({})).await });
            });
        }));
    }
    row.append(&menu_btn);
    root
}

/// One public link for the selected documents (Paperless-ngx 3).
pub fn bundle_sheet(win: &Window, selected: Vec<i64>) {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 10);
    body.set_margin_start(20);
    body.set_margin_end(20);
    body.set_margin_bottom(16);
    body.append(&widgets::text(&p("One public link to a zip file with the selected document. Anyone with the link can download it.", "One public link to a zip file with the {n} selected documents. Anyone with the link can download it.", selected.len() as i64, &[]), &["dim-label"]));
    let days = Rc::new(std::cell::Cell::new(7i64));
    let original = Rc::new(std::cell::Cell::new(false));
    let d2 = days.clone();
    body.append(&widgets::chips(vec![(1i64, p("{n} day", "{n} days", 1, &[])), (7, p("{n} day", "{n} days", 7, &[])), (30, p("{n} day", "{n} days", 30, &[])), (0, t("Never").into())], Some(7), move |d| d2.set(d)));
    let o2 = original.clone();
    body.append(&widgets::chips(vec![(false, t("Searchable PDF").to_string()), (true, t("Original").to_string())], Some(false), move |v| o2.set(v)));
    let w = win.clone();
    widgets::form_dialog(win, t("Share as one link"), body.upcast_ref(), t("Create link"), move |d| {
        let Some(s) = servers::active() else { return };
        let (ids, dd, orig) = (selected.clone(), days.get(), original.get());
        let (w2, d) = (w.clone(), d.clone());
        let base = s.client.clone();
        widgets::spawn(&w, async move { s.client.create_share_bundle(&ids, (dd > 0).then_some(dd), orig).await }, move |b| {
            w2.widget().clipboard().set_text(&base.share_url(&b.slug));
            w2.toast(t("Link copied. Paperless is preparing the zip file; the link works as soon as it's ready. You'll find it under Organise, Share-link bundles."));
            d.close();
        });
    });
}
