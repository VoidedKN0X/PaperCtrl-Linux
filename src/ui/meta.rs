// SPDX-License-Identifier: GPL-3.0-only
//! Optional details for a new document (MetadataEditor.kt): everything left on Automatic is decided by
//! Paperless' own matching. Pickers are filled from the server and searchable.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;

use crate::api::models::UploadMeta;
use crate::data::metadata::Metadata;
use crate::data::servers;
use crate::i18n::t;
use crate::rt;
use crate::ui::widgets::{self, Group, PickOption};
use crate::ui::window::Window;

/// The editor for `server`; `meta` changes in place.
pub fn editor(win: &Window, server: &str, meta: Rc<RefCell<UploadMeta>>, show_title: bool) -> gtk::Box {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    if show_title {
        let g = Group::new(None);
        let title = adw::EntryRow::builder().title(t("Title")).text(meta.borrow().title.clone().unwrap_or_default()).build();
        crate::ui::hint::fits(&title);
        title.set_tooltip_text(Some(t("From the file name")));
        let m = meta.clone();
        title.connect_changed(move |e| m.borrow_mut().title = Some(e.text().to_string()).filter(|s| !s.is_empty()));
        g.add(&title);
        root.append(&g.root);
    }
    let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&rows);
    let md: Rc<RefCell<Option<Rc<Metadata>>>> = Rc::new(RefCell::new(crate::data::metadata::cached(server).map(|m| Rc::new((*m).clone()))));
    let error: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let loading = Rc::new(std::cell::Cell::new(false));
    let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let load: Rc<dyn Fn(bool)> = {
        let (server, md, error, loading, rebuild) = (server.to_string(), md.clone(), error.clone(), loading.clone(), rebuild.clone());
        Rc::new(move |force: bool| {
            let Some(c) = servers::client_for(&server) else { return };
            loading.set(true);
            *error.borrow_mut() = None;
            let f_now = rebuild.borrow().clone();
            if let Some(f) = f_now {
                f();
            }
            let (md, error, loading, rebuild) = (md.clone(), error.clone(), loading.clone(), rebuild.clone());
            rt::spawn_local(async move {
                let r = rt::run(async move { crate::data::metadata::load(&c, force).await }).await;
                loading.set(false);
                match r {
                    Ok(m) => *md.borrow_mut() = Some(Rc::new((*m).clone())),
                    Err(e) => *error.borrow_mut() = Some(crate::api::humanize(&e)),
                }
                let f_now = rebuild.borrow().clone();
                if let Some(f) = f_now {
                    f();
                }
            });
        })
    };
    let fill: Rc<dyn Fn()> = {
        let (win, server, meta, rows, md, error, loading, rebuild, load) = (win.clone(), server.to_string(), meta.clone(), rows.clone(), md.clone(), error.clone(), loading.clone(), rebuild.clone(), load.clone());
        Rc::new(move || {
            widgets::clear_box(&rows);
            let Some(again) = rebuild.borrow().clone() else { return };
            let m = md.borrow().clone().unwrap_or_default();
            let cur = meta.borrow().clone();
            let auto = t("Automatic");
            let g = Group::new(None).with_footer(t("Anything left on Automatic is filled in by Paperless' own matching after it reads the document."));
            let e_now = error.borrow().clone();
            if let Some(e) = e_now {
                let r = widgets::row(t("Couldn't load your tags and correspondents"), Some(&e), None);
                let l = load.clone();
                let b = gtk::Button::builder().label(t("Retry")).css_classes(["flat"]).valign(gtk::Align::Center).build();
                b.connect_clicked(move |_| {
                    crate::refused::start_anew();
                    l(true);
                });
                r.add_suffix(&b);
                g.add(&r);
            }
            let clear_btn = |show: bool, f: Box<dyn Fn()>| -> Option<gtk::Button> {
                show.then(|| {
                    let b = widgets::icon_button("window-close-symbolic", t("Clear"), move |_| f());
                    b.set_valign(gtk::Align::Center);
                    b
                })
            };
            let add = |title: &str, value: String, icon: &str, open: Box<dyn Fn()>, clear: Option<gtk::Button>| {
                let r = widgets::button_row(title, Some(&value), Some(icon), open);
                if let Some(c) = clear {
                    r.add_suffix(&c);
                } else if loading.get() {
                    r.add_suffix(&adw::Spinner::new());
                }
                g.add(&r);
            };
            {
                let (w, meta, again) = (win.clone(), meta.clone(), again.clone());
                let (meta2, again2) = (meta.clone(), again.clone());
                add(
                    t("Date"),
                    cur.created.as_deref().map(crate::fmt::date).unwrap_or_else(|| t("Automatic (read from the document)").into()),
                    "x-office-calendar-symbolic",
                    Box::new(move || {
                        let (meta, again) = (meta.clone(), again.clone());
                        let c = meta.borrow().created.clone();
                        widgets::pick_date(&w, t("Date"), c.as_deref(), move |d| {
                            meta.borrow_mut().created = Some(d);
                            again();
                        });
                    }),
                    clear_btn(cur.created.is_some(), Box::new(move || {
                        meta2.borrow_mut().created = None;
                        again2();
                    })),
                );
            }
            let single = |title: &'static str, icon: &str, value: Option<String>, options: Vec<PickOption>, current: Option<i64>, set: Rc<dyn Fn(&mut UploadMeta, Option<i64>)>| {
                let (w, meta, again, s2) = (win.clone(), meta.clone(), again.clone(), set.clone());
                let (meta2, again2) = (meta.clone(), again.clone());
                add(
                    t(title),
                    value.unwrap_or_else(|| auto.into()),
                    icon,
                    Box::new(move || {
                        let (meta, again, set) = (meta.clone(), again.clone(), s2.clone());
                        widgets::picker(&w, t(title), options.clone(), current.into_iter().collect(), false, None, move |ids| {
                            set(&mut meta.borrow_mut(), ids.first().copied());
                            again();
                        });
                    }),
                    clear_btn(current.is_some(), Box::new(move || {
                        set(&mut meta2.borrow_mut(), None);
                        again2();
                    })),
                );
            };
            single("Correspondent", "avatar-default-symbolic", m.correspondent(cur.correspondent).map(|o| o.name.clone()), m.correspondents.iter().map(|o| PickOption::new(o.id, &o.name)).collect(), cur.correspondent, Rc::new(|m, v| m.correspondent = v));
            single("Document type", "paper-category-symbolic", m.document_type(cur.document_type).map(|o| o.name.clone()), m.document_types.iter().map(|o| PickOption::new(o.id, &o.name)).collect(), cur.document_type, Rc::new(|m, v| m.document_type = v));
            {
                let names: Vec<String> = cur.tags.iter().filter_map(|i| m.tag(*i).map(|t| t.name.clone())).collect();
                let (w, meta, again, opts) = (win.clone(), meta.clone(), again.clone(), crate::ui::bulk::tag_options(&m));
                let (meta2, again2) = (meta.clone(), again.clone());
                add(
                    t("Tags"),
                    if names.is_empty() { auto.into() } else { names.join(", ") },
                    "paper-tag-symbolic",
                    Box::new(move || {
                        let (meta, again) = (meta.clone(), again.clone());
                        let c = meta.borrow().tags.clone();
                        widgets::picker(&w, t("Tags"), opts.clone(), c, true, None, move |ids| {
                            meta.borrow_mut().tags = ids;
                            again();
                        });
                    }),
                    clear_btn(!cur.tags.is_empty(), Box::new(move || {
                        meta2.borrow_mut().tags.clear();
                        again2();
                    })),
                );
            }
            single("Storage path", "folder-symbolic", m.storage_path(cur.storage_path).map(|o| o.name.clone()), m.storage_paths.iter().map(|o| PickOption { id: o.id, label: o.name.clone(), color: None, detail: o.path.clone() }).collect(), cur.storage_path, Rc::new(|m, v| m.storage_path = v));
            // ASN: typed, read from a label, or the next free one.
            let asn = adw::EntryRow::builder().title(widgets::asn_title()).text(cur.asn.map(|a| a.to_string()).unwrap_or_default()).input_purpose(gtk::InputPurpose::Digits).build();
            crate::ui::hint::fits(&asn);
            asn.add_prefix(&gtk::Image::builder().icon_name("paper-asn-symbolic").css_classes(["dim-label"]).build());
            {
                let meta = meta.clone();
                asn.connect_changed(move |r| {
                    let d: String = r.text().chars().filter(|c| c.is_ascii_digit()).take(9).collect();
                    if d != r.text().as_str() {
                        r.set_text(&d);
                        return;
                    }
                    meta.borrow_mut().asn = d.parse().ok();
                });
            }
            {
                let (w, meta, again) = (win.clone(), meta.clone(), again.clone());
                let b = widgets::icon_button("paper-qr-symbolic", t("Scan ASN label"), move |_| {
                    let (meta, again) = (meta.clone(), again.clone());
                    crate::ui::scanner::scan_asn(&w, move |a| {
                        meta.borrow_mut().asn = Some(a);
                        again();
                    });
                });
                b.set_valign(gtk::Align::Center);
                asn.add_suffix(&b);
            }
            {
                let (w, meta, again, server) = (win.clone(), meta.clone(), again.clone(), server.clone());
                let next = gtk::Button::builder().label(t("Next free")).css_classes(["flat"]).valign(gtk::Align::Center).build();
                next.connect_clicked(move |b| {
                    let Some(c) = servers::client_for(&server) else { return };
                    b.set_sensitive(false);
                    let (meta, again, b2) = (meta.clone(), again.clone(), b.clone());
                    let _ = &w;
                    rt::spawn_local(async move {
                        let r = rt::run(async move { c.next_asn().await }).await;
                        b2.set_sensitive(true);
                        if let Ok(Some(a)) = r {
                            meta.borrow_mut().asn = Some(a);
                            again();
                        }
                    });
                });
                // (In large text there is no room for it beside the field: the whole sheet got wider than the screen.)
                if widgets::large() {
                    widgets::words_whole(&next);
                    next.set_halign(gtk::Align::End);
                    next.set_margin_end(20);
                    g.add(&asn);
                    rows.append(&g.root);
                    rows.append(&next);
                    return;
                }
                asn.add_suffix(&next);
            }
            g.add(&asn);
            rows.append(&g.root);
        })
    };
    rebuild.replace(Some(fill.clone()));
    // (It holds itself, and with it the whole page: let go when the page closes.)
    crate::ui::release::on_close(&root, move || drop(rebuild.take()));
    fill();
    load(false);
    root
}
