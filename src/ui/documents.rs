// SPDX-License-Identifier: GPL-3.0-only
//! The whole library (DocumentsTab.kt, FilterSheet.kt): search as you type with Paperless' suggestions
//! and global search, saved views, filters, sort, list or grid, selection for bulk edits.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::api::models::{CustomField, FoundKind, SavedView, User};
use crate::data::metadata::Metadata;
use crate::data::query::{Query, SortField, TextMode};
use crate::data::{prefs, servers};
use crate::i18n::{f, p, t};
use crate::rt;
use crate::ui::doclist::{self, ListModel};
use crate::ui::widgets::{self, Group, PickOption};
use crate::ui::window::Window;

thread_local! {
    static MODEL: RefCell<Option<(Rc<ListModel>, gtk::SearchEntry)>> = const { RefCell::new(None) };
}

/// Opens the Documents tab with `q` (from Organise, "More like this", a search shortcut).
pub fn show_query(win: &Window, q: Query) {
    win.select_tab("documents");
    MODEL.with(|m| {
        if let Some((model, search)) = m.borrow().as_ref() {
            search.set_text(&q.text);
            model.load(q, None, false);
        }
    });
}

/// The search shortcut: Documents with the search field focused.
pub fn focus_search(win: &Window) {
    win.select_tab("documents");
    MODEL.with(|m| {
        if let Some((_, search)) = m.borrow().as_ref() {
            search.grab_focus();
        }
    });
}

/// Saved views marked for the dashboard or sidebar first, then the rest by name.
fn order_views(mut all: Vec<SavedView>, ui: Option<&serde_json::Value>) -> Vec<SavedView> {
    let sv = ui.and_then(|u| u.get("saved_views"));
    let ids = |k: &str| -> Vec<i64> { sv.and_then(|s| s.get(k)).and_then(|a| a.as_array()).map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default() };
    let mut first: Vec<i64> = ids("dashboard_views_visible_ids");
    first.extend(ids("sidebar_views_visible_ids"));
    first.extend(all.iter().filter(|v| v.show_on_dashboard || v.show_in_sidebar).map(|v| v.id));
    let mut seen = vec![];
    first.retain(|x| {
        if seen.contains(x) {
            false
        } else {
            seen.push(*x);
            true
        }
    });
    all.sort_by_key(|v| (first.iter().position(|x| *x == v.id).unwrap_or(usize::MAX), v.name.to_lowercase()));
    all
}

pub fn tab(win: &Window, header: &adw::HeaderBar) -> gtk::Widget {
    let model = ListModel::new("documents");
    let md: Rc<RefCell<Rc<Metadata>>> = Rc::new(RefCell::new(Rc::new(Metadata::default())));
    let selected: Rc<RefCell<Vec<i64>>> = Rc::new(RefCell::new(vec![]));
    let views: Rc<RefCell<Vec<SavedView>>> = Rc::new(RefCell::new(vec![]));

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let search = gtk::SearchEntry::builder().hexpand(true).margin_start(20).margin_end(20).margin_top(2).build();
    crate::ui::widgets::said_as(&search, t("Search"));
    root.append(&search);
    MODEL.with(|m| m.replace(Some((model.clone(), search.clone()))));
    let suggest_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    suggest_box.add_css_class("filter-chips");
    let suggest_sc = gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&suggest_box).visible(false).build();
    root.append(&suggest_sc);
    let found_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    found_box.add_css_class("filter-chips");
    let found_sc = gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&found_box).visible(false).build();
    root.append(&found_sc);
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    toolbar.add_css_class("filter-chips");
    toolbar.set_margin_start(12);
    toolbar.set_margin_end(12);
    toolbar.set_margin_top(6);
    toolbar.set_margin_bottom(6);
    let toolbar_sc = gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&toolbar).build();
    root.append(&toolbar_sc);
    crate::ui::room::only_with(win.widget(), &toolbar_sc);
    let more_like = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    more_like.set_margin_start(20);
    more_like.set_margin_end(8);
    root.append(&more_like);
    let bars = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&bars);
    crate::ui::room::only_with(win.widget(), &bars);
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    root.append(&stack);
    let bottom = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&bottom);
    stack.add_named(&widgets::loading(), Some("loading"));
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.set_margin_bottom(widgets::BOTTOM_CLEARANCE);
    let sc = widgets::scroll(&content);
    stack.add_named(&sc, Some("list"));

    let render: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let redraw: Rc<dyn Fn()> = {
        let r = render.clone();
        Rc::new(move || {
            let f_now = r.borrow().clone();
            if let Some(f) = f_now {
                f();
            }
        })
    };
    let toggle = {
        let (selected, redraw) = (selected.clone(), redraw.clone());
        Rc::new(move |id: i64| {
            {
                let mut s = selected.borrow_mut();
                if s.contains(&id) {
                    s.retain(|x| *x != id);
                } else {
                    s.push(id);
                }
            }
            redraw();
        })
    };

    let fill: Rc<dyn Fn()> = {
        let (win, model, md, selected, views, toolbar, more_like, bars, stack, content, bottom, search, redraw, toggle) =
            (win.clone(), model.clone(), md.clone(), selected.clone(), views.clone(), toolbar.clone(), more_like.clone(), bars.clone(), stack.clone(), content.clone(), bottom.clone(), search.clone(), redraw.clone(), toggle.clone());
        Rc::new(move || {
            let st = model.state.borrow();
            let q = st.query.clone();
            let m = md.borrow().clone();
            let grid = prefs::load().documents_grid;
            // (In the middle of the sentence, so without its capital; German has it first.)
            let mode = q.text_mode.label();
            let mode = if crate::i18n::language() == "de" || q.text_mode == TextMode::Asn { mode.to_string() } else { mode.to_lowercase() };
            // (In large text there is no room for the whole sentence: the magnifying glass says "search".)
            let hint = if widgets::large() { q.text_mode.label().to_string() } else { f("Search {mode}", &[("mode", &mode)]) };
            search.set_placeholder_text(Some(&hint));
            // Toolbar: filters, sort, list/grid, saved views.
            widgets::clear_box(&toolbar);
            let fb = gtk::ToggleButton::builder().active(q.filter_count() > 0).build();
            let label = if q.filter_count() > 0 { format!("{} · {}", t("Filters"), q.filter_count()) } else { t("Filters").to_string() };
            fb.set_child(Some(&adw::ButtonContent::builder().icon_name("paper-filter-symbolic").label(label).build()));
            {
                let (win, model, md) = (win.clone(), model.clone(), md.clone());
                let (search, q2) = (search.clone(), q.clone());
                fb.connect_clicked(move |b| {
                    b.set_active(q2.filter_count() > 0);
                    let (model, search) = (model.clone(), search.clone());
                    filter_sheet(&win, q2.clone(), md.borrow().clone(), move |updated| {
                        model.load(Query { text: search.text().to_string(), saved_view: None, ..updated }, None, false);
                    });
                });
            }
            toolbar.append(&fb);
            let sort = gtk::MenuButton::builder().build();
            sort.set_child(Some(&adw::ButtonContent::builder().icon_name("view-sort-descending-symbolic").label(format!("{}{}", q.sort.label(), if q.reverse { " ↓" } else { " ↑" })).build()));
            let pop = gtk::Popover::new();
            let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
            for fld in SortField::ALL.into_iter().filter(|x| *x != SortField::Score || q.is_full_text()) {
                let b = gtk::Button::builder().label(format!("{}{}", fld.label(), if fld == q.sort { if q.reverse { "  ↓" } else { "  ↑" } } else { "" })).css_classes(["flat", "menu-item"]).build();
                let (model, pop, q2) = (model.clone(), pop.clone(), q.clone());
                b.connect_clicked(move |_| {
                    pop.popdown();
                    let reverse = if fld == q2.sort { !q2.reverse } else { fld != SortField::Title && fld != SortField::Correspondent };
                    model.load(Query { sort: fld, reverse, saved_view: None, ..q2.clone() }, None, false);
                });
                col.append(&b);
            }
            crate::ui::menus::fill(&pop, &col);
            sort.set_popover(Some(&pop));
            toolbar.append(&sort);
            let view_btn = widgets::icon_button(if grid { "view-list-symbolic" } else { "view-grid-symbolic" }, t("Switch between list and grid"), {
                let r = redraw.clone();
                move |_| {
                    prefs::update(|p| p.documents_grid = !p.documents_grid);
                    r();
                }
            });
            toolbar.append(&view_btn);
            for v in views.borrow().iter() {
                let b = gtk::ToggleButton::builder().label(&v.name).active(q.saved_view == Some(v.id)).build();
                let (model, v2, search, cur) = (model.clone(), v.clone(), search.clone(), q.saved_view);
                b.connect_clicked(move |_| {
                    search.set_text("");
                    model.load(if cur == Some(v2.id) { Query::default() } else { Query::from_saved_view(&v2) }, None, false);
                });
                toolbar.append(&b);
            }
            // "Similar to …"
            widgets::clear_box(&more_like);
            if let Some(ml) = q.more_like {
                more_like.append(&gtk::Label::builder().label(f("Similar to “{title}”", &[("title", &q.more_like_title.clone().unwrap_or_else(|| format!("#{ml}")))])).xalign(0.0).hexpand(true).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["accent-text"]).build());
                let model = model.clone();
                more_like.append(&widgets::icon_button("window-close-symbolic", t("Clear"), move |_| model.load(Query::default(), None, false)));
            }
            // Offline and switch-address bars.
            widgets::clear_box(&bars);
            let mr = model.clone();
            bars.append(&doclist::offline_bars(&st, Rc::new(move || mr.refresh())));
            let server = servers::active_server().map(|s| s.id).unwrap_or_default();
            if (st.offline || (st.loaded && st.items.is_empty() && st.error.is_some())) && !crate::data::files::offline_ids(&server).is_empty() {
                let w = win.clone();
                let b = gtk::Button::builder().label(t("Open documents kept on this phone")).css_classes(["flat"]).halign(gtk::Align::Start).margin_start(8).build();
                b.connect_clicked(move |_| crate::ui::organise::open_offline(&w));
                bars.append(&b);
            }
            // The list.
            if let Some(c) = stack.child_by_name("empty") {
                stack.remove(&c);
            }
            if !st.loaded && st.loading {
                stack.set_visible_child_name("loading");
            } else if st.items.is_empty() && st.error.is_some() {
                let mr = model.clone();
                stack.add_named(&widgets::load_failed(st.error.as_deref().unwrap_or_default(), move || mr.refresh()), Some("empty"));
                stack.set_visible_child_name("empty");
            } else if st.items.is_empty() && st.loaded {
                let filtered = q.filter_count() > 0 || !search.text().trim().is_empty();
                stack.add_named(&widgets::empty("x-office-document-symbolic", t("No documents"), Some(if filtered { t("Nothing matches your search and filters.") } else { t("Scan or share a document to add it to Paperless.") })), Some("empty"));
                stack.set_visible_child_name("empty");
            } else {
                stack.set_visible_child_name("list");
            }
            widgets::clear_box(&content);
            let head = widgets::label(&p("{n} document", "{n} documents", st.total, &[]));
            head.set_margin_start(18);
            head.set_margin_top(8);
            head.set_margin_bottom(8);
            content.append(&head);
            let sel = selected.borrow().clone();
            let selecting = !sel.is_empty();
            if grid {
                let fl = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).homogeneous(true).min_children_per_line(2).max_children_per_line(6).column_spacing(10).row_spacing(10).margin_start(14).margin_end(14).build();
                for d in &st.items {
                    let c = doclist::card(d, &m, sel.contains(&d.id), selecting);
                    attach(&c, &win, d.id, &selected, &toggle);
                    fl.insert(&c, -1);
                }
                content.append(&fl);
            } else {
                let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["doc-list"]).build();
                for d in &st.items {
                    let r = doclist::row(d, &m, sel.contains(&d.id), selecting);
                    attach(&r, &win, d.id, &selected, &toggle);
                    list.append(&gtk::ListBoxRow::builder().child(&r).activatable(false).build());
                }
                content.append(&list);
            }
            if st.loading && st.loaded {
                content.append(&adw::Spinner::builder().height_request(24).margin_top(16).margin_bottom(16).build());
            }
            widgets::clear_box(&bottom);
            if selecting {
                let (s2, rd) = (selected.clone(), redraw.clone());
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
                bottom.append(&crate::ui::bulk::bar(&win, sel, m.clone(), vec![], true, clear, changed));
            }
        })
    };
    render.replace(Some(fill.clone()));
    {
        let f2 = fill.clone();
        model.connect(move || f2());
    }
    // Load, then the saved views.
    {
        let (model, md, views, fill) = (model.clone(), md.clone(), views.clone(), fill.clone());
        let f1 = fill.clone();
        doclist::metadata(false, move |m| {
            md.replace(m);
            f1();
        });
        if !model.state.borrow().loaded {
            model.load(Query::default(), None, false);
        }
        if let Some(s) = servers::active() {
            let f2 = fill.clone();
            rt::spawn_local(async move {
                let c = s.client.clone();
                let r = rt::run(async move {
                    let v = c.saved_views().await.unwrap_or_default();
                    let ui = c.ui_settings().await.ok().map(|u| u.settings);
                    order_views(v, ui.as_ref())
                })
                .await;
                views.replace(r);
                f2();
            });
        }
    }
    // Search as you type, after a short pause; Paperless' autocomplete and global search below.
    let genr = Rc::new(Cell::new(0u64));
    {
        let (model, genr, suggest_box, suggest_sc, found_box, found_sc, views, win) = (model.clone(), genr.clone(), suggest_box.clone(), suggest_sc.clone(), found_box.clone(), found_sc.clone(), views.clone(), win.clone());
        search.connect_search_changed(move |e| {
            let text = e.text().to_string();
            if text == model.state.borrow().query.text {
                return;
            }
            let g = genr.get() + 1;
            genr.set(g);
            let (model, genr, suggest_box, suggest_sc, found_box, found_sc, views, win, e) = (model.clone(), genr.clone(), suggest_box.clone(), suggest_sc.clone(), found_box.clone(), found_sc.clone(), views.clone(), win.clone(), e.clone());
            glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                if genr.get() != g {
                    return;
                }
                let q = model.state.borrow().query.clone();
                let mode = q.text_mode;
                model.load(Query { text: text.clone(), saved_view: None, ..q }, None, false);
                let Some(s) = servers::active() else { return };
                let t2 = text.trim().to_string();
                rt::spawn_local(async move {
                    let c = s.client.clone();
                    let tt = t2.clone();
                    let (sugg, found) = rt::run(async move {
                        let sugg = if tt.chars().count() >= 2 && mode != TextMode::Asn {
                            let last = tt.rsplit(' ').next().unwrap_or("").to_string();
                            c.autocomplete(&last).await.into_iter().filter(|x| !x.eq_ignore_ascii_case(&tt)).take(5).collect()
                        } else {
                            vec![]
                        };
                        let found = if tt.chars().count() >= 3 { c.global_search(&tt).await.unwrap_or_default() } else { vec![] };
                        (sugg, found)
                    })
                    .await;
                    if genr.get() != g {
                        return;
                    }
                    widgets::clear_box(&suggest_box);
                    for sg in &sugg {
                        let b = gtk::Button::builder().label(sg).css_classes(["chip-button"]).build();
                        let (e, sg, ss) = (e.clone(), sg.clone(), suggest_sc.clone());
                        b.connect_clicked(move |_| {
                            let mut words: Vec<String> = e.text().trim().split(' ').map(str::to_string).collect();
                            words.pop();
                            words.push(sg.clone());
                            e.set_text(&words.join(" "));
                            ss.set_visible(false);
                        });
                        suggest_box.append(&b);
                    }
                    suggest_sc.set_visible(!sugg.is_empty());
                    widgets::clear_box(&found_box);
                    for fd in &found {
                        let icon = match fd.kind {
                            FoundKind::Document => "x-office-document-symbolic",
                            FoundKind::Tag => "paper-tag-symbolic",
                            FoundKind::Correspondent => "avatar-default-symbolic",
                            FoundKind::Type => "paper-category-symbolic",
                            FoundKind::Path => "folder-symbolic",
                            FoundKind::Field => "document-edit-symbolic",
                            FoundKind::View => "user-bookmarks-symbolic",
                        };
                        let kind_label = t(match fd.kind {
                            FoundKind::Document => "Document",
                            FoundKind::Tag => "Tag",
                            FoundKind::Correspondent => "Correspondent",
                            FoundKind::Type => "Document type",
                            FoundKind::Path => "Storage path",
                            FoundKind::Field => "Custom field",
                            FoundKind::View => "Saved view",
                        });
                        let b = gtk::Button::builder().css_classes(["chip-button", "found"]).tooltip_text(kind_label).build();
                        b.set_child(Some(&adw::ButtonContent::builder().can_shrink(true).icon_name(icon).label(&fd.name).build()));
                        let (fd, model, views, win, e, ss, fs) = (fd.clone(), model.clone(), views.clone(), win.clone(), e.clone(), suggest_sc.clone(), found_sc.clone());
                        b.connect_clicked(move |_| {
                            let target = match fd.kind {
                                FoundKind::Document => None,
                                FoundKind::Tag => Some(Query { tags: vec![fd.id], ..Default::default() }),
                                FoundKind::Correspondent => Some(Query { correspondents: vec![fd.id], ..Default::default() }),
                                FoundKind::Type => Some(Query { document_types: vec![fd.id], ..Default::default() }),
                                FoundKind::Path => Some(Query { storage_paths: vec![fd.id], ..Default::default() }),
                                FoundKind::Field => Some(Query { custom_fields: vec![fd.id], ..Default::default() }),
                                FoundKind::View => Some(views.borrow().iter().find(|v| v.id == fd.id).map(Query::from_saved_view).unwrap_or_default()),
                            };
                            match target {
                                None => crate::ui::document::open(&win, fd.id),
                                Some(q) => {
                                    ss.set_visible(false);
                                    fs.set_visible(false);
                                    e.set_text("");
                                    model.load(q, None, false);
                                }
                            }
                        });
                        found_box.append(&b);
                    }
                    found_sc.set_visible(!found.is_empty());
                });
            });
        });
    }
    {
        let (ss, fs) = (suggest_sc.clone(), found_sc.clone());
        search.connect_activate(move |_| {
            ss.set_visible(false);
            let _ = &fs;
        });
        let (ss, fs) = (suggest_sc.clone(), found_sc.clone());
        search.connect_stop_search(move |e| {
            e.set_text("");
            ss.set_visible(false);
            fs.set_visible(false);
        });
    }
    let m2 = model.clone();
    widgets::on_near_end(&sc, move || m2.load_more());
    let (m3, s3) = (model.clone(), selected.clone());
    widgets::live(&root, move || {
        if s3.borrow().is_empty() {
            m3.quiet_refresh();
        }
    });
    let refresh = widgets::icon_button("view-refresh-symbolic", t("Retry"), {
        let m = model.clone();
        move |_| m.refresh()
    });
    header.pack_end(&refresh);
    root.upcast()
}

/// Tap opens (or toggles while selecting); long-press selects.
fn attach(w: &impl IsA<gtk::Widget>, win: &Window, id: i64, selected: &Rc<RefCell<Vec<i64>>>, toggle: &Rc<impl Fn(i64) + 'static>) {
    let (win, sel, t1, t2) = (win.clone(), selected.clone(), toggle.clone(), toggle.clone());
    doclist::gestures(
        w,
        move || {
            if sel.borrow().is_empty() {
                crate::ui::document::open(&win, id);
            } else {
                t1(id);
            }
        },
        move || t2(id),
    );
}

/// Every filter of the Documents tab in one sheet. Changes apply when you tap Show results.
pub fn filter_sheet(win: &Window, initial: Query, md: Rc<Metadata>, on_apply: impl Fn(Query) + 'static) {
    let d = adw::Dialog::builder().title(t("Filters")).content_width(460).content_height(720).build();
    let q = Rc::new(RefCell::new(initial));
    let users: Rc<RefCell<Vec<User>>> = Rc::new(RefCell::new(vec![]));
    let fields: Rc<RefCell<Vec<CustomField>>> = Rc::new(RefCell::new(vec![]));
    let feats = servers::active_server().map(|s| crate::api::models::server_features(s.api_version, s.server_version.as_deref())).unwrap_or(crate::api::models::server_features(9, None));
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let header = adw::HeaderBar::new();
    let reset = gtk::Button::builder().label(t("Reset")).css_classes(["flat"]).build();
    header.pack_start(&reset);
    let apply = widgets::cta(t("Show results"), None, |_| {});
    widgets::words_whole(&apply);
    apply.set_hexpand(true);
    let on_apply = Rc::new(on_apply);
    {
        let (d, q, on_apply) = (d.clone(), q.clone(), on_apply.clone());
        apply.connect_clicked(move |_| {
            d.close();
            on_apply(q.borrow().clone());
        });
    }
    let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let fill: Rc<dyn Fn()> = {
        let (win, q, md, users, fields, body, rebuild) = (win.clone(), q.clone(), md.clone(), users.clone(), fields.clone(), body.clone(), rebuild.clone());
        Rc::new(move || {
            widgets::clear_box(&body);
            let Some(again) = rebuild.borrow().clone() else { return };
            let cur = q.borrow().clone();
            let any = t("Any");
            let l = widgets::label(t("Search in"));
            l.set_margin_start(22);
            l.set_margin_top(8);
            l.set_margin_bottom(6);
            body.append(&l);
            let modes = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            modes.add_css_class("linked");
            modes.add_css_class("segmented");
            modes.set_margin_start(20);
            modes.set_margin_end(20);
            let mut first: Option<gtk::ToggleButton> = None;
            for m in TextMode::ALL {
                // The label may take two lines, so the four choices always fit across a phone screen.
                let lbl = gtk::Label::builder().label(m.label()).wrap(true).justify(gtk::Justification::Center).build();
                let b = gtk::ToggleButton::builder().child(&lbl).tooltip_text(m.label()).hexpand(true).active(cur.text_mode == m).build();
                if let Some(f0) = &first {
                    b.set_group(Some(f0));
                } else {
                    first = Some(b.clone());
                }
                let q = q.clone();
                b.connect_toggled(move |b| {
                    if b.is_active() {
                        q.borrow_mut().text_mode = m;
                    }
                });
                modes.append(&b);
            }
            widgets::stack_when_tight(&modes, 40);
            body.append(&modes);
            let names = |ids: &[i64], f: &dyn Fn(i64) -> Option<String>| -> String {
                let v: Vec<String> = ids.iter().filter_map(|i| f(*i)).collect();
                if v.is_empty() { any.to_string() } else { v.join(", ") }
            };
            let g = Group::new(Some(t("Labels")));
            let pick = |title: &str, icon: &str, value: String, options: Vec<PickOption>, current: Vec<i64>, set: Rc<dyn Fn(&mut Query, Vec<i64>)>| {
                let (w, q, again, title2) = (win.clone(), q.clone(), again.clone(), title.to_string());
                widgets::nav_row(title, Some(&value), Some(icon), move || {
                    let (q, again, set) = (q.clone(), again.clone(), set.clone());
                    widgets::picker(&w, &title2, options.clone(), current.clone(), true, None, move |ids| {
                        set(&mut q.borrow_mut(), ids);
                        again();
                    });
                })
            };
            let tag_opts = crate::ui::bulk::tag_options(&md);
            let mut tv = names(&cur.tags, &|i| md.tag(i).map(|x| x.name.clone()));
            if cur.tags.len() > 1 {
                tv = format!("{tv}  ·  {}", if cur.tags_match_all { t("all of these") } else { t("any of these") });
            }
            g.add(&pick(t("Tags"), "paper-tag-symbolic", tv, tag_opts.clone(), cur.tags.clone(), Rc::new(|q, v| q.tags = v)));
            if cur.tags.len() > 1 {
                let q2 = q.clone();
                g.add(&widgets::switch_row(t("Must have all selected tags"), None, None, cur.tags_match_all, move |on| q2.borrow_mut().tags_match_all = on));
            }
            let ex = if cur.tags_excluded.is_empty() { t("None").to_string() } else { names(&cur.tags_excluded, &|i| md.tag(i).map(|x| x.name.clone())) };
            g.add(&pick(t("Without tags"), "window-close-symbolic", ex, tag_opts, cur.tags_excluded.clone(), Rc::new(|q, v| q.tags_excluded = v)));
            g.add(&pick(t("Correspondent"), "avatar-default-symbolic", names(&cur.correspondents, &|i| md.correspondent(Some(i)).map(|x| x.name.clone())), md.correspondents.iter().map(|o| PickOption::new(o.id, &o.name)).collect(), cur.correspondents.clone(), Rc::new(|q, v| q.correspondents = v)));
            g.add(&pick(t("Document type"), "paper-category-symbolic", names(&cur.document_types, &|i| md.document_type(Some(i)).map(|x| x.name.clone())), md.document_types.iter().map(|o| PickOption::new(o.id, &o.name)).collect(), cur.document_types.clone(), Rc::new(|q, v| q.document_types = v)));
            g.add(&pick(t("Storage path"), "folder-symbolic", names(&cur.storage_paths, &|i| md.storage_path(Some(i)).map(|x| x.name.clone())), md.storage_paths.iter().map(|o| PickOption { id: o.id, label: o.name.clone(), color: None, detail: o.path.clone() }).collect(), cur.storage_paths.clone(), Rc::new(|q, v| q.storage_paths = v)));
            let fl = fields.borrow().clone();
            if !fl.is_empty() {
                g.add(&pick(t("Custom fields"), "document-edit-symbolic", names(&cur.custom_fields, &|i| fl.iter().find(|x| x.id == i).map(|x| x.name.clone())), fl.iter().map(|o| PickOption::new(o.id, &o.name)).collect(), cur.custom_fields.clone(), Rc::new(|q, v| q.custom_fields = v)));
            }
            let us = users.borrow().clone();
            if us.len() > 1 {
                g.add(&pick(t("Owner"), "system-users-symbolic", names(&cur.owners, &|i| us.iter().find(|x| x.id == i).map(|x| x.display_name())), us.iter().map(|o| PickOption { id: o.id, label: o.display_name(), color: None, detail: Some(o.username.clone()) }).collect(), cur.owners.clone(), Rc::new(|q, v| q.owners = v)));
            }
            body.append(&g.root);
            let g = Group::new(Some(t("Dates")));
            let date_row = |title: &'static str, value: Option<String>, set: Rc<dyn Fn(&mut Query, Option<String>)>| {
                let (w, q1, again1, s2) = (win.clone(), q.clone(), again.clone(), set.clone());
                let r = widgets::nav_row(t(title), Some(&value.as_deref().map(crate::fmt::date).unwrap_or_else(|| any.into())), Some("x-office-calendar-symbolic"), move || {
                    let (q, again, set) = (q1.clone(), again1.clone(), s2.clone());
                    let cur = None::<String>;
                    widgets::pick_date(&w, t(title), cur.as_deref(), move |d| {
                        set(&mut q.borrow_mut(), Some(d));
                        again();
                    });
                });
                if value.is_some() {
                    let (q, again) = (q.clone(), again.clone());
                    r.add_suffix(&widgets::icon_button("window-close-symbolic", t("Clear"), move |_| {
                        set(&mut q.borrow_mut(), None);
                        again();
                    }));
                }
                g.add(&r);
            };
            date_row("Created from", cur.created_from.clone(), Rc::new(|q, v| q.created_from = v));
            date_row("Created until", cur.created_to.clone(), Rc::new(|q, v| q.created_to = v));
            date_row("Added from", cur.added_from.clone(), Rc::new(|q, v| q.added_from = v));
            date_row("Added until", cur.added_to.clone(), Rc::new(|q, v| q.added_to = v));
            body.append(&g.root);
            let g = Group::new(None);
            let q2 = q.clone();
            g.add(&widgets::switch_row(t("Only documents in the inbox"), None, Some("paper-inbox-symbolic"), cur.inbox_only, move |on| q2.borrow_mut().inbox_only = on));
            if feats.duplicates_filter || cur.has_duplicates {
                let q2 = q.clone();
                g.add(&widgets::switch_row(t("Only documents with duplicates"), Some(t("The same file is stored as another document too")), Some("edit-copy-symbolic"), cur.has_duplicates, move |on| q2.borrow_mut().has_duplicates = on));
            }
            body.append(&g.root);
            if feats.barcode_search || !cur.barcode.trim().is_empty() {
                let g = Group::new(None).with_footer(t("Finds documents by the contents of their barcodes or QR codes, when your server stores those"));
                let e = adw::EntryRow::builder().title(t("Barcode contains")).text(&cur.barcode).build();
                crate::ui::hint::fits(&e);
                e.add_prefix(&gtk::Image::from_icon_name("paper-qr-symbolic"));
                let q2 = q.clone();
                e.connect_changed(move |e| q2.borrow_mut().barcode = e.text().chars().take(200).collect());
                g.add(&e);
                body.append(&g.root);
            }
            if !cur.extra.is_empty() {
                let g = Group::new(None).with_footer(t("Rules from the saved view you picked that this sheet can't show. Clear them to search the whole library."));
                let r = widgets::row(t("Saved view rules"), Some(&cur.extra.keys().cloned().collect::<Vec<_>>().join(", ")), Some("format-text-plaintext-symbolic"));
                let (q2, again2) = (q.clone(), again.clone());
                r.add_suffix(&widgets::icon_button("window-close-symbolic", t("Clear"), move |_| {
                    q2.borrow_mut().extra.clear();
                    again2();
                }));
                g.add(&r);
                body.append(&g.root);
            }
        })
    };
    rebuild.replace(Some(fill.clone()));
    // (It holds itself, and with it the whole page: let go when the page closes.)
    crate::ui::release::on_close(&body, move || drop(rebuild.take()));
    {
        let (q, fill) = (q.clone(), fill.clone());
        reset.connect_clicked(move |_| {
            let c = q.borrow().clone();
            *q.borrow_mut() = Query { text: c.text, text_mode: c.text_mode, sort: c.sort, reverse: c.reverse, ..Default::default() };
            fill();
        });
    }
    fill();
    if let Some(s) = servers::active() {
        let (users, fields, fill) = (users.clone(), fields.clone(), fill.clone());
        rt::spawn_local(async move {
            let c = s.client.clone();
            let (u, f) = rt::run(async move { (c.users().await, c.custom_fields().await.unwrap_or_default()) }).await;
            users.replace(u);
            fields.replace(f);
            fill();
        });
    }
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&body).build();
    // (On its side with the keyboard open the buttons lay below the window's edge.)
    crate::ui::room::gives(win.widget(), &sc);
    body.set_margin_bottom(18);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    buttons.set_margin_start(20);
    buttons.set_margin_end(20);
    buttons.set_margin_top(8);
    buttons.set_margin_bottom(12);
    let d2 = d.clone();
    buttons.append(&widgets::secondary(t("Cancel"), None, move |_| {
        d2.close();
    }));
    buttons.append(&apply);
    widgets::stack_when_tight(&buttons, 40);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.add_bottom_bar(&buttons);
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
}
