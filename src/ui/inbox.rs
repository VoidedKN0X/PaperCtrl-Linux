// SPDX-License-Identifier: GPL-3.0-only
//! New documents to sort (InboxTab.kt): swipe right when a document is done (its inbox tags are
//! removed), swipe left to fix its details with Paperless' suggestions, long-press to select several.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;

use crate::api::models::{Document, Suggestions};
use crate::data::metadata::Metadata;
use crate::data::query::{Query, SortField};
use crate::data::servers;
use crate::i18n::{f, p, t};
use crate::rt;
use crate::ui::details;
use crate::ui::doclist::{self, ListModel};
use crate::ui::widgets;
use crate::ui::window::Window;

pub fn tab(win: &Window, header: &adw::HeaderBar) -> gtk::Widget {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&widgets::tab_title(win, t("Inbox")));
    let bars = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&bars);
    crate::ui::room::only_with(win.widget(), &bars);
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    root.append(&stack);
    let bottom = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&bottom);

    let model = ListModel::new("inbox");
    let md: Rc<RefCell<Rc<Metadata>>> = Rc::new(RefCell::new(Rc::new(Metadata::default())));
    let md_loaded = Rc::new(std::cell::Cell::new(false));
    let selected: Rc<RefCell<Vec<i64>>> = Rc::new(RefCell::new(vec![]));

    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["doc-list"]).build();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let (hero, number, trailing, below) = widgets::hero(t("To sort"), Some(""));
    let hero_text = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["hero-mono"]).build();
    below.append(&hero_text);
    col.append(&hero);
    col.append(&list);
    col.set_margin_bottom(widgets::BOTTOM_CLEARANCE);
    let sc = widgets::scroll(&col);
    stack.add_named(&sc, Some("list"));
    stack.add_named(&widgets::loading(), Some("loading"));

    let render: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let redraw = {
        let r = render.clone();
        move || {
            let f_now = r.borrow().clone();
            if let Some(f) = f_now {
                f();
            }
        }
    };

    // Removes the inbox tags, with an undo that puts them back.
    let mark_done: Rc<dyn Fn(Document)> = {
        let (win, model, md) = (win.clone(), model.clone(), md.clone());
        Rc::new(move |doc: Document| {
            let inbox = md.borrow().inbox_tags();
            let tags: Vec<i64> = doc.tags.iter().copied().filter(|t| inbox.contains(t)).collect();
            let at = model.state.borrow().items.iter().position(|d| d.id == doc.id).unwrap_or(0);
            model.remove(&[doc.id]);
            let Some(s) = servers::active() else { return };
            let (win, model) = (win.clone(), model.clone());
            rt::spawn_local(async move {
                let (c, id, tg) = (s.client.clone(), doc.id, tags.clone());
                let r = rt::run(async move { c.bulk_edit(&[id], "modify_tags", crate::ui::bulk::tag_change(&[], &tg)).await }).await;
                if let Err(e) = r {
                    model.restore(vec![doc], at);
                    win.toast(&crate::api::humanize(&e));
                    return;
                }
                let (model2, s2, win2) = (model.clone(), s.clone(), win.clone());
                win.toast_action(&f("“{title}” left the inbox", &[("title", &doc.title)]), t("Undo"), move || {
                    let (c, id, tg, model, doc, win) = (s2.client.clone(), doc.id, tags.clone(), model2.clone(), doc.clone(), win2.clone());
                    rt::spawn_local(async move {
                        match rt::run(async move { c.bulk_edit(&[id], "modify_tags", crate::ui::bulk::tag_change(&tg, &[])).await }).await {
                            Ok(_) => model.restore(vec![doc], at),
                            // It's still out of the inbox at the server, so it stays out here too.
                            Err(e) => win.toast(&crate::api::humanize(&e)),
                        }
                    });
                });
            });
        })
    };
    let edit: Rc<dyn Fn(Document)> = {
        let (win, model, md) = (win.clone(), model.clone(), md.clone());
        Rc::new(move |doc: Document| {
            let model = model.clone();
            quick_edit(&win, doc, md.borrow().clone(), move |updated, done| {
                if done {
                    model.remove(&[updated.id]);
                } else {
                    model.replace(updated);
                }
            });
        })
    };

    let fill: Rc<dyn Fn()> = {
        let (win, model, md, md_loaded, selected, list, stack, bars, bottom, number, trailing, hero_text, redraw2, mark_done, edit) =
            (win.clone(), model.clone(), md.clone(), md_loaded.clone(), selected.clone(), list.clone(), stack.clone(), bars.clone(), bottom.clone(), number.clone(), trailing.clone(), hero_text.clone(), redraw.clone(), mark_done.clone(), edit.clone());
        let redraw2 = Rc::new(redraw2);
        Rc::new(move || {
            let st = model.state.borrow();
            let m = md.borrow().clone();
            let inbox = m.inbox_tags();
            widgets::clear_box(&bars);
            let mr = model.clone();
            bars.append(&doclist::offline_bars(&st, Rc::new(move || mr.refresh())));
            for name in ["empty"] {
                if let Some(c) = stack.child_by_name(name) {
                    stack.remove(&c);
                }
            }
            if md_loaded.get() && !m.tags.is_empty() && inbox.is_empty() {
                stack.add_named(&widgets::empty("paper-inbox-symbolic", t("No inbox tag"), Some(t("Mark a tag as inbox tag (Organise → Tags) and Paperless adds it to every new document."))), Some("empty"));
                stack.set_visible_child_name("empty");
            } else if !st.loaded {
                stack.set_visible_child_name("loading");
            } else if st.items.is_empty() && st.error.is_some() {
                let mr = model.clone();
                stack.add_named(&widgets::load_failed(st.error.as_deref().unwrap_or_default(), move || mr.refresh()), Some("empty"));
                stack.set_visible_child_name("empty");
            } else if st.items.is_empty() {
                stack.add_named(&widgets::empty("paper-done-all-symbolic", t("Inbox zero"), Some(t("Every document is sorted. New ones show up here."))), Some("empty"));
                stack.set_visible_child_name("empty");
            } else {
                stack.set_visible_child_name("list");
            }
            number.set_label(&crate::fmt::two(st.total));
            trailing.set_label(&f("Inbox tags · {n}", &[("n", &inbox.len())]).to_uppercase());
            hero_text.set_label(&format!("{} · {}", p("{n} to sort", "{n} to sort", st.total, &[]), t("Swipe right when done, left to edit")));
            while let Some(c) = list.first_child() {
                list.remove(&c);
            }
            let sel = selected.borrow().clone();
            let selecting = !sel.is_empty();
            for d in &st.items {
                let r = doclist::row(d, &m, sel.contains(&d.id), selecting);
                let sel_rc = selected.clone();
                let enabled: Rc<dyn Fn() -> bool> = Rc::new(move || sel_rc.borrow().is_empty());
                let (md1, ed1) = (mark_done.clone(), edit.clone());
                let (d1, d2) = (d.clone(), d.clone());
                let w = doclist::swipeable(r.upcast_ref(), enabled, t("Done"), t("Edit"), move || md1(d1.clone()), move || ed1(d2.clone()));
                let (win2, selected2, id, rd) = (win.clone(), selected.clone(), d.id, redraw2.clone());
                let (selected3, rd3) = (selected.clone(), redraw2.clone());
                doclist::gestures(
                    &w,
                    move || {
                        let selecting = !selected2.borrow().is_empty();
                        if selecting {
                            {
                                let mut s = selected2.borrow_mut();
                                if s.contains(&id) {
                                    s.retain(|x| *x != id);
                                } else {
                                    s.push(id);
                                }
                            }
                            rd();
                        } else {
                            crate::ui::document::open(&win2, id);
                        }
                    },
                    move || {
                        {
                            let mut s = selected3.borrow_mut();
                            if s.contains(&id) {
                                s.retain(|x| *x != id);
                            } else {
                                s.push(id);
                            }
                        }
                        rd3();
                    },
                );
                list.append(&gtk::ListBoxRow::builder().child(&w).activatable(false).build());
            }
            widgets::clear_box(&bottom);
            if selecting {
                let (s2, rd) = (selected.clone(), redraw2.clone());
                let clear: Rc<dyn Fn()> = Rc::new(move || {
                    s2.borrow_mut().clear();
                    rd();
                });
                let (s3, model2) = (selected.clone(), model.clone());
                let changed: Rc<dyn Fn(bool)> = Rc::new(move |removed| {
                    let ids = s3.borrow().clone();
                    s3.borrow_mut().clear();
                    if removed {
                        model2.remove(&ids);
                    }
                    model2.refresh();
                });
                bottom.append(&crate::ui::bulk::bar(&win, sel.clone(), m.clone(), inbox.clone(), false, clear, changed));
            }
        })
    };
    render.replace(Some(fill.clone()));
    let f2 = fill.clone();
    model.connect(move || f2());

    // Load once the inbox tags are known.
    let start_cell: Rc<std::cell::RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(std::cell::RefCell::new(None));
    let start: Rc<dyn Fn()> = {
        let (model, md, md_loaded, fill, stack, start_cell) = (model.clone(), md.clone(), md_loaded.clone(), fill.clone(), stack.clone(), start_cell.clone());
        Rc::new(move || {
            let (model, md, md_loaded, fill) = (model.clone(), md.clone(), md_loaded.clone(), fill.clone());
            // The server can't be reached and its tags aren't known yet: say so, with Retry, instead
            // of an empty page that waits for ever.
            let failed = {
                let (stack, start_cell) = (stack.clone(), start_cell.clone());
                move |why: String| {
                    if let Some(c) = stack.child_by_name("empty") {
                        stack.remove(&c);
                    }
                    let again = start_cell.clone();
                    let retry = move || {
                        let f = again.borrow().clone();
                        if let Some(f) = f {
                            f();
                        }
                    };
                    stack.add_named(&widgets::load_failed(&why, retry), Some("empty"));
                    stack.set_visible_child_name("empty");
                }
            };
            doclist::metadata_or(move |m| {
                let inbox = m.inbox_tags();
                md.replace(m);
                md_loaded.set(true);
                let st_tags = {
                    let s = model.state.borrow();
                    let mut t = s.query.tags.clone();
                    t.sort();
                    (s.loaded, t)
                };
                let mut want = inbox.clone();
                want.sort();
                if !inbox.is_empty() && (!st_tags.0 || st_tags.1 != want) {
                    model.load(Query { tags: inbox, sort: SortField::Added, reverse: true, ..Default::default() }, None, false);
                } else {
                    fill();
                }
            }, failed);
        })
    };
    start_cell.replace(Some(start.clone()));
    start();
    let m2 = model.clone();
    widgets::on_near_end(&sc, move || m2.load_more());
    let (m3, s3) = (model.clone(), selected.clone());
    widgets::live(&root, move || {
        if s3.borrow().is_empty() {
            m3.quiet_refresh();
        }
    });
    // Pull to refresh doesn't exist on GTK: a refresh button in the header does it.
    let refresh = widgets::icon_button("view-refresh-symbolic", t("Retry"), {
        let (m, start) = (model.clone(), Rc::new(start));
        move |_| {
            start();
            m.refresh();
        }
    });
    header.pack_end(&refresh);
    root.upcast()
}

/// Fix a document's details right from the inbox, with Paperless' suggestions one tap away.
pub fn quick_edit(win: &Window, doc: Document, md: Rc<Metadata>, on_saved: impl Fn(Document, bool) + 'static) {
    let d = adw::Dialog::builder().title(t("Edit")).content_width(460).content_height(680).build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let sugg_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    body.append(&sugg_box);
    let changed: Rc<dyn Fn()> = Rc::new(|| {});
    // Custom fields are edited on the document itself; the quick edit leaves them alone.
    let mut start = details::DocEdit::of(&doc);
    start.custom_fields.clear();
    let was = start.clone();
    let ed = details::editor(win, start, md.clone(), vec![], doc.user_can_change, Default::default(), None, changed);
    body.append(&ed.root);
    let edit = ed.edit.clone();
    let refresh = ed.refresh.clone();
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    buttons.set_margin_start(20);
    buttons.set_margin_end(20);
    buttons.set_margin_top(12);
    buttons.set_margin_bottom(16);
    buttons.set_homogeneous(true);
    widgets::stack_when_tight(&buttons, 40);
    let on_saved = Rc::new(on_saved);
    let save: Rc<dyn Fn(bool)> = {
        let (win, d, edit, doc, on_saved, buttons, md) = (win.clone(), d.clone(), edit.clone(), doc.clone(), on_saved.clone(), buttons.clone(), md.clone());
        Rc::new(move |done: bool| {
            let Some(s) = servers::active() else { return };
            let (patch, mut lists) = edit.borrow().changes(&was);
            if done {
                let inbox = md.inbox_tags();
                lists.tags_on.retain(|t| !inbox.contains(t));
                lists.tags_off.extend(inbox);
            }
            buttons.set_sensitive(false);
            let (win, d, on_saved, buttons, id) = (win.clone(), d.clone(), on_saved.clone(), buttons.clone(), doc.id);
            rt::spawn_local(async move {
                let r = rt::run(async move { s.client.save_document(id, patch, &lists).await }).await;
                buttons.set_sensitive(true);
                match r {
                    Ok(updated) => {
                        d.close();
                        on_saved(updated, done);
                    }
                    Err(err) => win.toast(&crate::api::humanize(&err)),
                }
            });
        })
    };
    let s1 = save.clone();
    buttons.append(&widgets::secondary(t("Save"), None, move |_| s1(false)));
    let s2 = save.clone();
    let done = widgets::cta(t("Save and mark done"), None, move |_| s2(true));
    if widgets::large() {
        widgets::words_whole(&done);
    }
    buttons.append(&done);
    body.append(&buttons);
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&widgets::scroll_clamp(&body)).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    crate::ui::says::says(&d);
    d.present(Some(win.widget()));
    // Paperless' suggestions, one tap each.
    let Some(s) = servers::active() else { return };
    let (edit2, md2, id) = (edit.clone(), md.clone(), doc.id);
    rt::spawn_local(async move {
        let Ok(sg) = rt::run(async move { s.client.suggestions(id).await }).await else { return };
        let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let draw: Rc<dyn Fn()> = {
            let (edit2, md2, sugg_box, rebuild, refresh) = (edit2.clone(), md2.clone(), sugg_box.clone(), rebuild.clone(), refresh.clone());
            Rc::new(move || {
                widgets::clear_box(&sugg_box);
                let Some(again) = rebuild.borrow().clone() else { return };
                let chips = suggestion_chips(&sg, &md2, &edit2.borrow(), {
                    let (edit2, again, refresh) = (edit2.clone(), again.clone(), refresh.clone());
                    move |apply: Box<dyn Fn(&mut details::DocEdit)>| {
                        apply(&mut edit2.borrow_mut());
                        refresh();
                        again();
                    }
                });
                if let Some(c) = chips {
                    sugg_box.append(&widgets::label(t("Suggestions from Paperless")).tap_margin());
                    sugg_box.append(&c);
                }
            })
        };
        rebuild.replace(Some(draw.clone()));
        // (It holds itself, and with it the whole page: let go when the page closes.)
        crate::ui::release::on_close(&sugg_box, move || drop(rebuild.take()));
        draw();
    });
}

fn suggestion_chips(s: &Suggestions, md: &Metadata, e: &details::DocEdit, pick: impl Fn(Box<dyn Fn(&mut details::DocEdit)>) + Clone + 'static) -> Option<gtk::FlowBox> {
    let fl = widgets::flow();
    fl.set_margin_start(20);
    fl.set_margin_end(20);
    let mut any = false;
    let mut chip = |label: String, f: Box<dyn Fn(&mut details::DocEdit)>| {
        any = true;
        let b = gtk::Button::builder().label(label).css_classes(["chip-button"]).build();
        // (A long name: the sheet got wider than the screen, with "Save" out of sight.)
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        }
        let f = Rc::new(f);
        let pick = pick.clone();
        b.connect_clicked(move |_| {
            let f = f.clone();
            pick(Box::new(move |e| f(e)));
        });
        fl.insert(&b, -1);
    };
    for o in s.correspondents.iter().filter_map(|i| md.correspondent(Some(*i))).filter(|o| Some(o.id) != e.correspondent) {
        let id = o.id;
        chip(o.name.clone(), Box::new(move |e| e.correspondent = Some(id)));
    }
    for o in s.document_types.iter().filter_map(|i| md.document_type(Some(*i))).filter(|o| Some(o.id) != e.document_type) {
        let id = o.id;
        chip(o.name.clone(), Box::new(move |e| e.document_type = Some(id)));
    }
    for o in s.storage_paths.iter().filter_map(|i| md.storage_path(Some(*i))).filter(|o| Some(o.id) != e.storage_path) {
        let id = o.id;
        chip(o.name.clone(), Box::new(move |e| e.storage_path = Some(id)));
    }
    for tg in s.tags.iter().filter_map(|i| md.tag(*i)).filter(|tg| !e.tags.contains(&tg.id)) {
        let id = tg.id;
        chip(format!("+ {}", tg.name), Box::new(move |e| e.tags.push(id)));
    }
    for d in s.dates.iter().filter(|d| Some(*d) != e.created.as_ref()).take(3) {
        let d2 = d.clone();
        chip(crate::fmt::date(d), Box::new(move |e| e.created = Some(d2.clone())));
    }
    any.then_some(fl)
}

trait TapMargin {
    fn tap_margin(self) -> Self;
}
impl TapMargin for gtk::Label {
    fn tap_margin(self) -> Self {
        self.set_margin_start(22);
        self.set_margin_top(8);
        self
    }
}
