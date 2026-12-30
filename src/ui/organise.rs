// SPDX-License-Identifier: GPL-3.0-only
//! Organise (OrganiseScreens.kt, ServerScreens.kt, StatsCard.kt): library statistics, tags,
//! correspondents, document types, storage paths, custom fields and saved views (to browse, create,
//! edit and delete), documents kept on this phone, failed imports, share-link bundles and the trash.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use serde_json::{Value, json};

use crate::api::changes::{Choice, changed, choice_fine, choices_changed, tidy};
use crate::api::models::{CustomField, SavedView, Statistics};
use crate::data::query::Query;
use crate::data::{files, servers};
use crate::i18n::{f, p, t};
use crate::rt;
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Tags,
    Correspondents,
    Types,
    Paths,
    Fields,
    Views,
}

impl Kind {
    fn path(self) -> &'static str {
        match self {
            Kind::Tags => "tags",
            Kind::Correspondents => "correspondents",
            Kind::Types => "document_types",
            Kind::Paths => "storage_paths",
            Kind::Fields => "custom_fields",
            Kind::Views => "saved_views",
        }
    }
    fn title(self) -> &'static str {
        t(match self {
            Kind::Tags => "Tags",
            Kind::Correspondents => "Correspondents",
            Kind::Types => "Document types",
            Kind::Paths => "Storage paths",
            Kind::Fields => "Custom fields",
            Kind::Views => "Saved views",
        })
    }
    fn icon(self) -> &'static str {
        match self {
            Kind::Tags => "paper-tag-symbolic",
            Kind::Correspondents => "avatar-default-symbolic",
            Kind::Types => "paper-category-symbolic",
            Kind::Paths => "folder-symbolic",
            Kind::Fields => "document-edit-symbolic",
            Kind::Views => "user-bookmarks-symbolic",
        }
    }
}

/// "application/pdf" → "PDF", "image/jpeg" → "JPEG"; anything odd stays as Paperless sent it.
fn file_type_name(mime: &str) -> String {
    let sub = mime.split_once('/').map(|x| x.1).unwrap_or(mime);
    let sub = sub.rsplit('.').next().unwrap_or(sub);
    let sub = sub.rsplit('+').next().unwrap_or(sub);
    match mime {
        "application/pdf" => "PDF".into(),
        "text/plain" => "TXT".into(),
        m if m.contains("presentationml") => "PPTX".into(),
        m if m.contains("opendocument.text") => "ODT".into(),
        m if m.contains("wordprocessingml") || m.ends_with("/msword") => "DOCX".into(),
        m if m.contains("spreadsheetml") || m.ends_with("ms-excel") => "XLSX".into(),
        _ if (1..=12).contains(&sub.len()) => sub.to_uppercase(),
        _ => mime.into(),
    }
}

/// 1234 → "1.2K", 3400000 → "3.4M".
fn compact(n: i64) -> String {
    let s = if n >= 1_000_000_000 {
        format!("{:.1}G", n as f64 / 1e9)
    } else if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1e3)
    } else {
        n.to_string()
    };
    crate::fmt::decimal(&s)
}

fn stats_view(s: &Statistics) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let (hero, number, trailing, below) = widgets::hero(t("Library"), s.current_asn.map(|a| f("ASN {n}", &[("n", &a)])).as_deref());
    let _ = trailing;
    number.set_label(&crate::fmt::grouped(s.documents_total));
    let mut parts = vec![t("documents").to_string()];
    if let Some(i) = s.documents_inbox {
        parts.push(f("{n} in the inbox", &[("n", &crate::fmt::grouped(i))]));
    }
    parts.push(f("{n} characters", &[("n", &compact(s.character_count))]));
    below.append(&gtk::Label::builder().label(parts.join(" · ")).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["hero-mono"]).build());
    hero.set_margin_bottom(8);
    b.append(&hero);
    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.add_css_class("ctrl-card");
    card.add_css_class("stats-card");
    card.set_margin_start(20);
    card.set_margin_end(20);
    card.set_margin_top(4);
    card.set_margin_bottom(8);
    let cells = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    cells.set_homogeneous(true);
    for (v, l) in [(s.tag_count, t("Tags")), (s.correspondent_count, t("People")), (s.document_type_count, t("Types")), (s.storage_path_count, t("Paths"))] {
        let c = gtk::Box::new(gtk::Orientation::Vertical, 2);
        c.append(&gtk::Label::builder().label(crate::fmt::grouped(v)).css_classes(["stat-value"]).build());
        let name = gtk::Label::builder().label(l.to_uppercase()).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["ctrl-label", "tiny"]).build();
        // (Four of them beside each other: smaller letters when a word is too long for that.)
        crate::ui::fit::when_sized(&name, |l, width| {
            l.set_ellipsize(gtk::pango::EllipsizeMode::None);
            widgets::word_fits(l, (width.min(720) - 2 * 20 - 2 * 16) / 4 - 4);
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        });
        c.append(&name);
        cells.append(&c);
    }
    card.append(&cells);
    if !s.file_types.is_empty() && s.documents_total > 0 {
        card.append(&gtk::Separator::builder().margin_top(12).build());
        let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
        col.set_margin_top(12);
        col.append(&widgets::label(t("File types")));
        let shown: Vec<_> = s.file_types.iter().take(4).collect();
        let rest: i64 = s.file_types.iter().skip(4).map(|x| x.count).sum();
        let mut rows: Vec<(String, i64, bool)> = shown.iter().enumerate().map(|(i, x)| (file_type_name(&x.mime_type), x.count, i == 0)).collect();
        if rest > 0 {
            rows.push((t("Other").into(), rest, false));
        }
        for (name, count, accent) in rows {
            let r = gtk::Box::new(gtk::Orientation::Vertical, 4);
            let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            top.append(&gtk::Label::builder().label(name).xalign(0.0).hexpand(true).css_classes(["mono"]).build());
            top.append(&gtk::Label::builder().label(crate::fmt::grouped(count)).css_classes(["mono", "dim-label"]).build());
            r.append(&top);
            r.append(&widgets::progress((count as f64 / s.documents_total as f64).clamp(0.02, 1.0), if accent { "accent" } else { "" }));
            col.append(&r);
        }
        card.append(&col);
    }
    b.append(&card);
    b
}

pub fn tab(win: &Window, _header: &adw::HeaderBar) -> gtk::Widget {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&widgets::tab_title(win, t("Organise")));
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_bottom(widgets::BOTTOM_CLEARANCE);
    root.append(&widgets::scroll(&body));
    let stats = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&stats);
    let labels = Group::new(None);
    body.append(&labels.root);
    let feats = servers::active_server().map(|s| crate::api::models::server_features(s.api_version, s.server_version.as_deref())).unwrap_or(crate::api::models::server_features(9, None));
    let g2 = Group::new(None);
    for k in [Kind::Fields, Kind::Views] {
        let w = win.clone();
        g2.add(&widgets::nav_row(k.title(), None, Some(k.icon()), move || object_list(&w, k)));
    }
    body.append(&g2.root);
    let g3 = Group::new(None);
    {
        let w = win.clone();
        g3.add(&widgets::nav_row(t("Kept on this phone"), Some(t("Documents you can read without a connection")), Some("folder-download-symbolic"), move || open_offline(&w)));
    }
    body.append(&g3.root);
    let g4 = Group::new(None);
    {
        let w = win.clone();
        g4.add(&widgets::nav_row(t("Failed imports"), Some(t("Files Paperless couldn't add, and why")), Some("dialog-error-symbolic"), move || failed_imports(&w)));
    }
    if feats.bundles {
        let w = win.clone();
        g4.add(&widgets::nav_row(t("Share-link bundles"), Some(t("One public link to several documents")), Some("insert-link-symbolic"), move || bundles(&w)));
    }
    {
        let w = win.clone();
        g4.add(&widgets::nav_row(t("Trash"), Some(t("Deleted documents, until the trash is emptied")), Some("user-trash-symbolic"), move || trash(&w)));
    }
    body.append(&g4.root);
    let fill_labels = {
        let (win, labels) = (win.clone(), labels.clone());
        move |m: Rc<crate::data::metadata::Metadata>| {
            labels.clear();
            for (k, n) in [(Kind::Tags, m.tags.len()), (Kind::Correspondents, m.correspondents.len()), (Kind::Types, m.document_types.len()), (Kind::Paths, m.storage_paths.len())] {
                let w = win.clone();
                labels.add(&widgets::nav_row(k.title(), Some(&p("{n}", "{n}", n as i64, &[])), Some(k.icon()), move || object_list(&w, k)));
            }
        }
    };
    fill_labels(Rc::new(Default::default()));
    let load = {
        let stats = stats.clone();
        move || {
            let fl = fill_labels.clone();
            crate::ui::doclist::metadata(true, move |m| fl(m));
            // Read again each time the tab opens; hidden when the server can't be reached.
            let Some(s) = servers::active() else { return };
            let stats = stats.clone();
            rt::spawn_local(async move {
                if let Ok(st) = rt::run(async move { s.client.statistics().await }).await {
                    widgets::clear_box(&stats);
                    stats.append(&stats_view(&st));
                }
            });
        }
    };
    load();
    root.connect_map(move |_| load());
    root.upcast()
}

#[derive(Clone)]
struct Item {
    id: i64,
    name: String,
    count: Option<i64>,
    color: Option<String>,
    detail: Option<String>,
    inbox: bool,
    raw: Option<Value>,
    field: Option<CustomField>,
    view: Option<SavedView>,
}

fn object_list(win: &Window, kind: Kind) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let search = gtk::SearchEntry::builder().placeholder_text(t("Search")).margin_start(20).margin_end(20).margin_top(6).margin_bottom(6).build();
    crate::ui::hint::fits(&search);
    crate::ui::widgets::said_as(&search, t("Search"));
    root.append(&search);
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    stack.add_named(&widgets::loading(), Some("loading"));
    root.append(&stack);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["doc-list"]).build();
    let lb = gtk::Box::new(gtk::Orientation::Vertical, 0);
    lb.append(&list);
    lb.set_margin_bottom(96);
    stack.add_named(&widgets::scroll(&lb), Some("list"));
    stack.add_named(&widgets::empty(kind.icon(), t("Nothing here yet"), None), Some("empty"));
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&root));
    let (page, header) = widgets::page(kind.title(), &overlay);
    let items: Rc<RefCell<Vec<Item>>> = Rc::new(RefCell::new(vec![]));
    let reload: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let draw: Rc<dyn Fn()> = {
        let (win, items, list, stack, search, reload) = (win.clone(), items.clone(), list.clone(), stack.clone(), search.clone(), reload.clone());
        Rc::new(move || {
            while let Some(c) = list.first_child() {
                list.remove(&c);
            }
            let q = search.text().trim().to_lowercase();
            let shown: Vec<Item> = items.borrow().iter().filter(|i| q.is_empty() || i.name.to_lowercase().contains(&q)).cloned().collect();
            stack.set_visible_child_name(if shown.is_empty() { "empty" } else { "list" });
            for it in shown {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                row.add_css_class("object-row");
                row.append(&gtk::Label::builder().label(it.id.to_string()).width_chars(4).xalign(0.0).css_classes(["mono", "dim-label"]).build());
                row.append(&widgets::color_dot(it.color.as_deref().or(Some("#7A7E87")), 10));
                let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
                col.set_hexpand(true);
                col.append(&gtk::Label::builder().label(&it.name).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["heading"]).build());
                let mut sub = vec![];
                if let Some(c) = it.count {
                    sub.push(p("{n} document", "{n} documents", c, &[]));
                }
                if it.inbox {
                    sub.push(t("Inbox tag").into());
                }
                if let Some(d) = &it.detail {
                    sub.push(d.clone());
                }
                if !sub.is_empty() {
                    col.append(&gtk::Label::builder().label(sub.join("  ·  ")).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["caption", "dim-label"]).build());
                }
                row.append(&col);
                if kind == Kind::Views {
                    let (w, it2, again) = (win.clone(), it.clone(), reload.clone());
                    row.append(&widgets::icon_button("user-trash-symbolic", t("Delete"), move |_| {
                        let Some(again) = again.borrow().clone() else { return };
                        remove(&w, kind, &it2, again)
                    }));
                } else {
                    let (w, it2, again) = (win.clone(), it.clone(), reload.clone());
                    row.append(&widgets::icon_button("document-edit-symbolic", t("Edit"), move |_| {
                        let Some(again) = again.borrow().clone() else { return };
                        edit_sheet(&w, kind, Some(it2.clone()), again)
                    }));
                }
                let (w, it3) = (win.clone(), it.clone());
                crate::ui::doclist::gestures(&row, move || {
                    let q = match kind {
                        Kind::Tags => Query { tags: vec![it3.id], ..Default::default() },
                        Kind::Correspondents => Query { correspondents: vec![it3.id], ..Default::default() },
                        Kind::Types => Query { document_types: vec![it3.id], ..Default::default() },
                        Kind::Paths => Query { storage_paths: vec![it3.id], ..Default::default() },
                        Kind::Fields => Query { custom_fields: vec![it3.id], ..Default::default() },
                        Kind::Views => it3.view.as_ref().map(Query::from_saved_view).unwrap_or_default(),
                    };
                    crate::ui::documents::show_query(&w, q);
                }, || {});
                list.append(&gtk::ListBoxRow::builder().child(&row).activatable(false).build());
            }
        })
    };
    let load: Rc<dyn Fn()> = {
        let (items, draw) = (items.clone(), draw.clone());
        Rc::new(move || {
            let Some(s) = servers::active() else { return };
            let (items, draw) = (items.clone(), draw.clone());
            crate::data::metadata::invalidate(&s.server.id);
            rt::spawn_local(async move {
                let c = s.client.clone();
                let r: anyhow::Result<Vec<Item>> = rt::run(async move {
                    Ok(match kind {
                        Kind::Fields => c.custom_fields().await?.into_iter().map(|f| Item { id: f.id, name: f.name.clone(), count: Some(f.document_count), color: None, detail: Some(crate::ui::details::field_type_label(&f.data_type).into()), inbox: false, raw: None, field: Some(f), view: None }).collect(),
                        Kind::Views => c.saved_views().await?.into_iter().map(|v| Item { id: v.id, name: v.name.clone(), count: None, color: None, detail: None, inbox: false, raw: None, field: None, view: Some(v) }).collect(),
                        _ => {
                            let mut v: Vec<Item> = c
                                .objects(&format!("{}/", kind.path()))
                                .await?
                                .into_iter()
                                .map(|o| Item {
                                    id: o.get("id").and_then(|x| x.as_i64()).unwrap_or(0),
                                    name: o.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                                    count: o.get("document_count").and_then(|x| x.as_i64()),
                                    color: o.get("color").and_then(|x| x.as_str()).map(str::to_string),
                                    detail: if kind == Kind::Paths { o.get("path").and_then(|x| x.as_str()).map(str::to_string) } else { None },
                                    inbox: o.get("is_inbox_tag").and_then(|x| x.as_bool()).unwrap_or(false),
                                    raw: Some(o),
                                    field: None,
                                    view: None,
                                })
                                .collect();
                            v.sort_by_key(|i| i.name.to_lowercase());
                            v
                        }
                    })
                })
                .await;
                if let Ok(v) = r {
                    items.replace(v);
                }
                draw();
            });
        })
    };
    reload.replace(Some(load.clone()));
    // (It holds itself, and with it the whole page: let go when the page closes.)
    crate::ui::release::on_close(&list, move || drop(reload.take()));
    load();
    {
        let d = draw.clone();
        search.connect_search_changed(move |_| d());
    }
    let rl = widgets::icon_button("view-refresh-symbolic", t("Retry"), {
        let l = load.clone();
        move |_| l()
    });
    header.pack_end(&rl);
    if kind != Kind::Views {
        let add = gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text(t("Add")).css_classes(["fab", "suggested-action"]).halign(gtk::Align::End).valign(gtk::Align::End).margin_end(18).margin_bottom(18).build();
        let (w, l) = (win.clone(), load.clone());
        add.connect_clicked(move |_| edit_sheet(&w, kind, None, l.clone()));
        add.connect_map(|_| crate::ui::window::fab_shown(true));
        add.connect_unmap(|_| crate::ui::window::fab_shown(false));
        overlay.add_overlay(&add);
    }
    win.push(&page);
}

fn remove(win: &Window, kind: Kind, it: &Item, after: Rc<dyn Fn()>) {
    let (w, id) = (win.clone(), it.id);
    widgets::confirm(win, &f("Delete “{name}”?", &[("name", &it.name)]), Some(if kind == Kind::Views { t("The saved view is deleted. No documents change.") } else { t("It's removed from every document that has it. The documents themselves are kept.") }), t("Delete"), true, move || {
        let Some(s) = servers::active() else { return };
        let after = after.clone();
        widgets::spawn(&w, async move { s.client.delete_object(kind.path(), id).await }, move |_| after());
    });
}

const TAG_COLORS: [&str; 13] = ["#a6cee3", "#1f78b4", "#b2df8a", "#33a02c", "#fb9a99", "#e31a1c", "#fdbf6f", "#ff7f00", "#cab2d6", "#6a3d9a", "#b15928", "#000000", "#cccccc"];
const MATCHING: [(i64, &str); 7] = [(6, "Automatic (learn from documents)"), (0, "None"), (1, "Any of the words"), (2, "All of the words"), (3, "Exact text"), (4, "Regular expression"), (5, "Fuzzy match")];
const FIELD_TYPES: [&str; 10] = ["string", "longtext", "url", "date", "boolean", "integer", "float", "monetary", "select", "documentlink"];

fn edit_sheet(win: &Window, kind: Kind, item: Option<Item>, after: Rc<dyn Fn()>) {
    let raw = item.as_ref().and_then(|i| i.raw.clone()).unwrap_or(Value::Null);
    let s = |k: &str| raw.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let d = adw::Dialog::builder().title(if item.is_some() { t("Edit") } else { t("New") }).content_width(460).content_height(640).build();
    let header = adw::HeaderBar::new();
    let save = gtk::Button::builder().label(t("Save")).css_classes(["suggested-action"]).build();
    header.pack_end(&save);
    if item.is_some() {
        let del = widgets::icon_button("user-trash-symbolic", t("Delete"), |_| {});
        del.add_css_class("error-text");
        let (w, it, a, d2) = (win.clone(), item.clone().expect("item"), after.clone(), d.clone());
        del.connect_clicked(move |_| {
            d2.close();
            remove(&w, kind, &it, a.clone());
        });
        header.pack_start(&del);
    }
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_bottom(18);
    let g = Group::new(None);
    let name = adw::EntryRow::builder().title(t("Name")).text(item.as_ref().map(|i| i.name.clone()).unwrap_or_default()).build();
    crate::ui::hint::fits(&name);
    g.add(&name);
    body.append(&g.root);
    let color = Rc::new(RefCell::new(s("color").unwrap_or_else(|| TAG_COLORS[0].into())));
    let inbox = Rc::new(Cell::new(raw.get("is_inbox_tag").and_then(|v| v.as_bool()).unwrap_or(false)));
    let algorithm = Rc::new(Cell::new(raw.get("matching_algorithm").and_then(|v| v.as_i64()).unwrap_or(6)));
    let insensitive = Rc::new(Cell::new(raw.get("is_insensitive").and_then(|v| v.as_bool()).unwrap_or(true)));
    let field = item.as_ref().and_then(|i| i.field.clone());
    let data_type = Rc::new(RefCell::new(field.as_ref().map(|f| f.data_type.clone()).unwrap_or_else(|| "string".into())));
    if kind == Kind::Tags {
        let fl = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).max_children_per_line(7).min_children_per_line(5).column_spacing(8).row_spacing(8).margin_start(20).margin_end(20).margin_top(8).build();
        let buttons: Rc<RefCell<Vec<(gtk::Button, String)>>> = Rc::new(RefCell::new(vec![]));
        for hex in TAG_COLORS {
            let b = gtk::Button::builder().css_classes(["color-swatch"]).build();
            b.set_child(Some(&widgets::color_dot(Some(hex), 28)));
            if hex.eq_ignore_ascii_case(&color.borrow()) {
                b.add_css_class("selected");
            }
            let (c, bs, h) = (color.clone(), buttons.clone(), hex.to_string());
            b.connect_clicked(move |_| {
                *c.borrow_mut() = h.clone();
                for (x, xh) in bs.borrow().iter() {
                    if *xh == h {
                        x.add_css_class("selected");
                    } else {
                        x.remove_css_class("selected");
                    }
                }
            });
            buttons.borrow_mut().push((b.clone(), hex.to_string()));
            fl.insert(&b, -1);
        }
        body.append(&fl);
        let g = Group::new(None);
        let ib = inbox.clone();
        g.add(&widgets::switch_row(t("Inbox tag"), Some(t("Added to every new document, so it shows in the Inbox")), Some("paper-inbox-symbolic"), inbox.get(), move |on| ib.set(on)));
        body.append(&g.root);
    }
    let path = adw::EntryRow::builder().title(t("Path template")).text(s("path").or(item.as_ref().and_then(|i| i.detail.clone())).unwrap_or_default()).build();
    crate::ui::hint::fits(&path);
    if kind == Kind::Paths {
        path.set_tooltip_text(Some("{{ created_year }}/{{ correspondent }}/{{ title }}"));
        let g = Group::new(None).with_footer("{{ created_year }}/{{ correspondent }}/{{ title }}");
        g.add(&path);
        body.append(&g.root);
    }
    // A choice's row: its id on the server, its text, and what's wrong with that. The text may have commas in it, and
    // renamed it stays the choice the documents have.
    let options: ChoiceRows = Rc::new(RefCell::new(vec![]));
    let existing = field.as_ref().map(|f| f.select_options()).unwrap_or_default();
    let currency = adw::EntryRow::builder().title(t("Default currency (e.g. EUR)")).text(field.as_ref().and_then(|f| f.default_currency()).unwrap_or_default()).build();
    crate::ui::hint::fits(&currency);
    // Save only goes with a name, choices that each have a text of their own, and a whole currency or none.
    let check: Rc<dyn Fn()> = {
        // Weak: the entries hold this.
        let (save, name, currency) = (save.downgrade(), name.downgrade(), currency.downgrade());
        let (options, existing, dt, had) = (options.clone(), existing.clone(), data_type.clone(), currency.upgrade().map(|c| c.text()).unwrap_or_default());
        Rc::new(move || {
            let (Some(save), Some(name), Some(currency)) = (save.upgrade(), name.upgrade(), currency.upgrade()) else { return };
            let mut fine = !name.text().trim().is_empty();
            if *dt.borrow() == "select" {
                let all = choices_of(&options);
                for (i, (_, _, why)) in options.borrow().iter().enumerate() {
                    let ok = choice_fine(i, &all, &existing);
                    why.set_visible(!ok);
                    fine &= ok;
                }
            }
            if *dt.borrow() == "monetary" {
                fine &= currency.text() == had || matches!(currency.text().trim().chars().count(), 0 | 3);
            }
            save.set_sensitive(fine);
        })
    };
    for r in [name.upcast_ref::<gtk::Editable>(), currency.upcast_ref()] {
        let c = check.clone();
        r.connect_changed(move |_| c());
    }
    check();
    if kind == Kind::Fields {
        let choice_group = Group::new(Some(t("Choices")));
        let g = Group::new(None);
        let label = |k: &str| crate::ui::details::field_type_label(k).to_string();
        if item.is_none() {
            let dt = data_type.clone();
            let (o2, c2, check) = (choice_group.root.clone(), currency.clone(), check.clone());
            let row = widgets::choice_row(win, t("Type"), None, FIELD_TYPES.iter().map(|k| (k.to_string(), label(k))).collect(), data_type.borrow().clone(), move |v| {
                o2.set_visible(v == "select");
                c2.set_visible(v == "monetary");
                *dt.borrow_mut() = v;
                check();
            });
            g.add(&row);
        } else {
            g.add(&widgets::value_row(t("Type"), &label(&data_type.borrow())));
        }
        body.append(&g.root);
        let add_row: Rc<dyn Fn(Option<String>, &str) -> adw::EntryRow> = {
            let (options, list, win, existing) = (options.clone(), choice_group.list.downgrade(), win.clone(), existing.clone());
            // Weak: `check` holds the rows, and the rows hold this. The list has the row that adds one.
            let check = Rc::downgrade(&check);
            Rc::new(move |id, text| {
                let r = adw::EntryRow::builder().title(t("Choice")).text(text).build();
                crate::ui::hint::fits(&r);
                let why = widgets::text(t("Each choice needs a text of its own"), &["error", "caption"]);
                let why = gtk::ListBoxRow::builder().child(&why).activatable(false).selectable(false).focusable(false).visible(false).build();
                why.child().inspect(|l| l.set_margin_start(14));
                let c = check.clone();
                r.connect_changed(move |_| c.upgrade().iter().for_each(|c| c()));
                let take = {
                    let (options, list, r, why, check) = (Rc::downgrade(&options), list.clone(), r.downgrade(), why.downgrade(), check.clone());
                    Rc::new(move || {
                        let (Some(o), Some(list), Some(r), Some(why)) = (options.upgrade(), list.upgrade(), r.upgrade(), why.upgrade()) else { return };
                        o.borrow_mut().retain(|(_, x, _)| *x != r);
                        list.remove(&r);
                        list.remove(&why);
                        check.upgrade().iter().for_each(|c| c());
                    })
                };
                let old = existing.iter().find(|(i, _)| Some(i) == id.as_ref()).map(|(_, l)| l.clone());
                let win = win.clone();
                r.add_suffix(&widgets::icon_button("user-trash-symbolic", t("Remove this choice"), move |_| {
                    let take = take.clone();
                    match &old {
                        Some(l) => widgets::confirm(&win, &f("Delete “{name}”?", &[("name", l)]), Some(t("Documents that have this choice lose it when you save.")), t("Delete"), true, move || take()),
                        // A new one isn't in any document yet.
                        None => take(),
                    }
                }));
                // Above "Add a choice", the last row.
                let at = options.borrow().len() as i32 * 2;
                if let Some(list) = list.upgrade() {
                    list.insert(&r, at);
                    list.insert(&why, at + 1);
                }
                options.borrow_mut().push((id, r.clone(), why));
                r
            })
        };
        for (id, l) in &existing {
            add_row(Some(id.clone()), l);
        }
        choice_group.add(&widgets::button_row(t("Add a choice"), None, Some("list-add-symbolic"), {
            let check = check.clone();
            move || {
                // Only once it has its place: before that the list scrolls to its first choice instead.
                add_row(None, "").add_tick_callback(|r, _| {
                    if r.height() == 0 {
                        return glib::ControlFlow::Continue;
                    }
                    r.grab_focus();
                    glib::ControlFlow::Break
                });
                check();
            }
        }));
        choice_group.root.set_visible(*data_type.borrow() == "select");
        body.append(&choice_group.root);
        let g = Group::new(None);
        g.add(&currency);
        currency.set_visible(*data_type.borrow() == "monetary");
        body.append(&g.root);
    }
    let matchrow = adw::EntryRow::builder().title(t("Words or pattern")).text(s("match").unwrap_or_default()).build();
    crate::ui::hint::fits(&matchrow);
    if kind != Kind::Fields {
        let g = Group::new(Some(t("Automatic matching"))).with_footer(t("How Paperless decides to assign this to new documents."));
        let ins = widgets::switch_row(t("Ignore upper and lower case"), None, None, insensitive.get(), {
            let i = insensitive.clone();
            move |on| i.set(on)
        });
        let show = |a: i64| (1..=5).contains(&a);
        matchrow.set_visible(show(algorithm.get()));
        ins.set_visible(show(algorithm.get()));
        let (a2, m2, i2) = (algorithm.clone(), matchrow.clone(), ins.clone());
        g.add(&widgets::choice_row(win, t("Matching"), None, MATCHING.iter().map(|(k, l)| (*k, t(l).to_string())).collect(), algorithm.get(), move |v| {
            a2.set(v);
            m2.set_visible(show(v));
            i2.set_visible(show(v));
        }));
        g.add(&matchrow);
        g.add(&ins);
        body.append(&g.root);
    }
    {
        let (w, d2, name) = (win.clone(), d.clone(), name.clone());
        let id = item.as_ref().map(|i| i.id);
        let had_currency = field.as_ref().and_then(|f| f.default_currency()).map(|c| c.trim().to_uppercase()).unwrap_or_default();
        // What the page holds, to compare with how it opened.
        let values = move |n: &str| {
            let mut b = json!({"name": n});
            if kind != Kind::Fields {
                b["matching_algorithm"] = json!(algorithm.get());
                b["match"] = json!(matchrow.text().to_string());
                b["is_insensitive"] = json!(insensitive.get());
            }
            if kind == Kind::Tags {
                b["color"] = json!(color.borrow().clone());
                b["is_inbox_tag"] = json!(inbox.get());
            }
            if kind == Kind::Paths {
                b["path"] = json!(path.text().to_string());
            }
            b
        };
        let was = values(&item.as_ref().map(|i| i.name.clone()).unwrap_or_default());
        save.connect_clicked(move |_| {
            let n = name.text().trim().to_string();
            if n.is_empty() {
                return;
            }
            let now = values(&n);
            let dt = data_type.borrow().clone();
            let choices = (dt == "select").then(|| tidy(choices_of(&options), &existing));
            let cur = currency.text().trim().to_uppercase();
            let cur = (dt == "monetary" && cur != had_currency && matches!(cur.chars().count(), 0 | 3)).then_some(cur);
            let Some(s) = servers::active() else { return };
            let (d3, after) = (d2.clone(), after.clone());
            let (was, existing) = (was.clone(), existing.clone());
            let save = async move {
                match id {
                    // Only what was changed is sent, so what was changed elsewhere meanwhile stays.
                    Some(i) => {
                        let patch = changed(&was, &now);
                        if kind == Kind::Fields {
                            return s.client.save_field(i, patch, &existing, choices.filter(|c| choices_changed(&existing, c)).as_deref(), cur.as_deref().map(|c| Some(c).filter(|c| !c.is_empty()))).await;
                        }
                        if patch.as_object().is_some_and(|p| p.is_empty()) {
                            return Ok(());
                        }
                        s.client.save_object(kind.path(), Some(i), &patch).await.map(|_| ())
                    }
                    None => {
                        let mut b = now;
                        if kind == Kind::Fields {
                            b["data_type"] = json!(dt);
                            if let Some(c) = choices {
                                b["extra_data"] = json!({"select_options": c.iter().map(|(_, l)| json!({"label": l})).collect::<Vec<_>>()});
                            } else if dt == "monetary" {
                                b["extra_data"] = cur.filter(|c| !c.is_empty()).map(|c| json!({"default_currency": c})).unwrap_or_else(|| json!({}));
                            }
                        }
                        s.client.save_object(kind.path(), None, &b).await.map(|_| ())
                    }
                }
            };
            widgets::spawn(&w, save, move |_| {
                d3.close();
                after();
            });
        });
    }
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&body).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    crate::ui::says::says(&d);
    d.present(Some(win.widget()));
}

/// The rows of a field's choices: the id on the server (None: new), the text, and the line under it that says what's wrong.
type ChoiceRows = Rc<RefCell<Vec<(Option<String>, adw::EntryRow, gtk::ListBoxRow)>>>;

fn choices_of(rows: &ChoiceRows) -> Vec<Choice> {
    rows.borrow().iter().map(|(i, r, _)| (i.clone(), r.text().to_string())).collect()
}

/// Deleted documents, until the trash is emptied: select to restore.
fn trash(win: &Window) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    stack.add_named(&widgets::loading(), Some("loading"));
    stack.add_named(&widgets::empty("user-trash-symbolic", t("The trash is empty"), Some(t("Deleted documents, until the trash is emptied"))), Some("empty"));
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let hint = widgets::text(t("Select documents to restore them."), &["caption", "dim-label"]);
    hint.set_margin_start(20);
    hint.set_margin_top(6);
    hint.set_margin_bottom(6);
    col.append(&hint);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["doc-list"]).build();
    col.append(&list);
    stack.add_named(&widgets::scroll(&col), Some("list"));
    root.append(&stack);
    let (page, header) = widgets::page(t("Trash"), &root);
    let restore = widgets::icon_button("edit-undo-symbolic", t("Restore"), |_| {});
    let empty = gtk::Button::builder().label(t("Empty trash")).css_classes(["flat", "error-text"]).build();
    header.pack_end(&restore);
    widgets::words_in_bar(&header, &root, &empty);
    let docs: Rc<RefCell<Vec<crate::api::models::Document>>> = Rc::new(RefCell::new(vec![]));
    let selected: Rc<RefCell<Vec<i64>>> = Rc::new(RefCell::new(vec![]));
    let draw: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let fill: Rc<dyn Fn()> = {
        let (docs, selected, list, stack, restore, empty, draw) = (docs.clone(), selected.clone(), list.clone(), stack.clone(), restore.clone(), empty.clone(), draw.clone());
        Rc::new(move || {
            while let Some(c) = list.first_child() {
                list.remove(&c);
            }
            let sel = selected.borrow().clone();
            let d = docs.borrow().clone();
            restore.set_visible(!sel.is_empty());
            empty.set_visible(sel.is_empty() && !d.is_empty());
            if stack.visible_child_name().as_deref() != Some("loading") || !d.is_empty() {
                stack.set_visible_child_name(if d.is_empty() { "empty" } else { "list" });
            }
            let md = servers::active_server().and_then(|s| crate::data::metadata::cached(&s.id)).map(|m| (*m).clone()).unwrap_or_default();
            for doc in d {
                let r = crate::ui::doclist::row(&doc, &md, sel.contains(&doc.id), true);
                let (s2, again, id) = (selected.clone(), draw.clone(), doc.id);
                let toggle = move || {
                    {
                        let mut s = s2.borrow_mut();
                        if s.contains(&id) {
                            s.retain(|x| *x != id);
                        } else {
                            s.push(id);
                        }
                    }
                    let f_now = again.borrow().clone();
                    if let Some(f) = f_now {
                        f();
                    }
                };
                let t2 = toggle.clone();
                crate::ui::doclist::gestures(&r, toggle, t2);
                list.append(&gtk::ListBoxRow::builder().child(&r).activatable(false).build());
            }
        })
    };
    draw.replace(Some(fill.clone()));
    // (It holds itself, and with it the whole page: let go when the page closes.)
    crate::ui::release::on_close(&list, move || drop(draw.take()));
    let load: Rc<dyn Fn()> = {
        let (win, docs, selected, fill, stack) = (win.clone(), docs.clone(), selected.clone(), fill.clone(), stack.clone());
        Rc::new(move || {
            let Some(s) = servers::active() else { return };
            let (win, docs, selected, fill, stack) = (win.clone(), docs.clone(), selected.clone(), fill.clone(), stack.clone());
            rt::spawn_local(async move {
                let r = rt::run(async move {
                    let mut all = vec![];
                    let mut page = 1;
                    while page < 40 {
                        let p = s.client.trash(page).await?;
                        let n = p.count;
                        all.extend(p.results);
                        if p.next.is_none() || all.len() as i64 >= n {
                            break;
                        }
                        page += 1;
                    }
                    Ok::<_, anyhow::Error>(all)
                })
                .await;
                match r {
                    Ok(v) => docs.replace(v),
                    Err(e) => {
                        win.toast(&crate::api::humanize(&e));
                        docs.replace(vec![])
                    }
                };
                selected.borrow_mut().clear();
                stack.set_visible_child_name("list");
                fill();
            });
        })
    };
    load();
    {
        let (w, sel, l) = (win.clone(), selected.clone(), load.clone());
        restore.connect_clicked(move |_| {
            let ids = sel.borrow().clone();
            let Some(s) = servers::active() else { return };
            let l = l.clone();
            widgets::spawn(&w, async move { s.client.trash_action("restore", Some(&ids)).await }, move |_| l());
        });
    }
    {
        let (w, l) = (win.clone(), load.clone());
        empty.connect_clicked(move |_| {
            let (w2, l) = (w.clone(), l.clone());
            widgets::confirm(&w, t("Empty the trash?"), Some(t("Every document in the trash is deleted for good. This can't be undone.")), t("Empty trash"), true, move || {
                let Some(s) = servers::active() else { return };
                let l = l.clone();
                widgets::spawn(&w2, async move { s.client.trash_action("empty", None).await }, move |_| l());
            });
        });
    }
    win.push(&page);
}

/// Imports Paperless couldn't finish, with its own explanation. Dismissing takes them off the server's list.
fn failed_imports(win: &Window) {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
    col.set_margin_start(20);
    col.set_margin_end(20);
    col.set_margin_top(6);
    col.set_margin_bottom(32);
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    stack.add_named(&widgets::loading(), Some("loading"));
    stack.add_named(&widgets::scroll(&col), Some("list"));
    stack.add_named(&widgets::empty("dialog-error-symbolic", t("No failed imports"), Some(t("Every file Paperless was given has been added, or the failures were already dismissed."))), Some("empty"));
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&stack);
    let (page, header) = widgets::page(t("Failed imports"), &root);
    let all = gtk::Button::builder().label(t("Dismiss all")).css_classes(["flat"]).visible(false).build();
    widgets::words_in_bar(&header, &root, &all);
    let items: Rc<RefCell<Vec<crate::api::models::FailedImport>>> = Rc::new(RefCell::new(vec![]));
    let draw: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let dismiss: Rc<dyn Fn(Vec<i64>)> = {
        let (win, items, draw) = (win.clone(), items.clone(), draw.clone());
        Rc::new(move |ids: Vec<i64>| {
            let Some(s) = servers::active() else { return };
            let (items, draw, ids2) = (items.clone(), draw.clone(), ids.clone());
            widgets::spawn(&win, async move { s.client.acknowledge_tasks(&ids).await }, move |_| {
                items.borrow_mut().retain(|i| !ids2.contains(&i.id));
                let f_now = draw.borrow().clone();
                if let Some(f) = f_now {
                    f();
                }
            });
        })
    };
    let fill: Rc<dyn Fn()> = {
        let (win, items, col, stack, all, dismiss) = (win.clone(), items.clone(), col.clone(), stack.clone(), all.clone(), dismiss.clone());
        Rc::new(move || {
            widgets::clear_box(&col);
            let list = items.borrow().clone();
            all.set_visible(!list.is_empty());
            stack.set_visible_child_name(if list.is_empty() { "empty" } else { "list" });
            col.append(&widgets::text(t("Files Paperless tried to add and couldn't. Dismissing one takes it off this list on the server too; the file itself isn't touched."), &["caption", "dim-label"]));
            for it in list {
                let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
                card.add_css_class("ctrl-card");
                let top = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                top.append(&gtk::Label::builder().label(it.file_name.clone().unwrap_or_else(|| t("File without a name").into())).xalign(0.0).hexpand(true).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["heading"]).build());
                let (d, id) = (dismiss.clone(), it.id);
                top.append(&widgets::icon_button("window-close-symbolic", t("Dismiss"), move |_| d(vec![id])));
                card.append(&top);
                if let Some(c) = &it.created {
                    card.append(&gtk::Label::builder().label(crate::fmt::date_time(c)).xalign(0.0).css_classes(["mono", "caption", "dim-label"]).build());
                }
                let why = it.message.clone().or_else(|| it.duplicate_of.as_ref().map(|d| f("It is a duplicate of document #{n}.", &[("n", d)]))).unwrap_or_else(|| t("Paperless didn't say why.").into());
                card.append(&gtk::Label::builder().label(why).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).selectable(true).css_classes(["caption"]).build());
                if let Some(dup) = it.duplicate_of.as_ref().and_then(|d| d.parse::<i64>().ok()) {
                    let b = gtk::Button::builder().label(t("Open that document")).css_classes(["flat"]).halign(gtk::Align::Start).build();
                    let w = win.clone();
                    b.connect_clicked(move |_| crate::ui::document::open(&w, dup));
                    card.append(&b);
                }
                col.append(&card);
            }
        })
    };
    draw.replace(Some(fill.clone()));
    // (It holds itself, and with it the whole page: let go when the page closes.)
    crate::ui::release::on_close(&col, move || drop(draw.take()));
    let load: Rc<dyn Fn()> = {
        let (items, fill, stack) = (items.clone(), fill.clone(), stack.clone());
        Rc::new(move || {
            let Some(s) = servers::active() else { return };
            let (items, fill, stack) = (items.clone(), fill.clone(), stack.clone());
            rt::spawn_local(async move {
                match rt::run(async move { s.client.failed_imports().await }).await {
                    Ok(v) => {
                        items.replace(v);
                        fill();
                    }
                    Err(e) => {
                        if let Some(c) = stack.child_by_name("error") {
                            stack.remove(&c);
                        }
                        stack.add_named(&widgets::empty("network-offline-symbolic", t("Couldn't load this"), Some(&crate::api::humanize(&e))), Some("error"));
                        stack.set_visible_child_name("error");
                    }
                }
            });
        })
    };
    load();
    {
        let (w, items, d) = (win.clone(), items.clone(), dismiss.clone());
        all.connect_clicked(move |_| {
            let ids: Vec<i64> = items.borrow().iter().map(|i| i.id).collect();
            let d = d.clone();
            widgets::confirm(&w, t("Dismiss every failed import?"), Some(t("They disappear from this list, in the Paperless web app too. No file or document is deleted.")), t("Dismiss all"), false, move || d(ids.clone()));
        });
    }
    let r = widgets::icon_button("view-refresh-symbolic", t("Retry"), move |_| load());
    header.pack_end(&r);
    win.push(&page);
}

/// Share-link bundles (Paperless-ngx 3); the list checks again by itself while one is being built.
fn bundles(win: &Window) {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
    col.set_margin_start(20);
    col.set_margin_end(20);
    col.set_margin_top(6);
    col.set_margin_bottom(32);
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    stack.add_named(&widgets::loading(), Some("loading"));
    stack.add_named(&widgets::scroll(&col), Some("list"));
    stack.add_named(&widgets::empty("insert-link-symbolic", t("No bundles yet"), Some(t("Select documents in the Documents tab and choose \"Share as one link\" to make one."))), Some("empty"));
    let (page, header) = widgets::page(t("Share-link bundles"), &stack);
    let items: Rc<RefCell<Vec<crate::api::models::ShareBundle>>> = Rc::new(RefCell::new(vec![]));
    let reload: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let polling = Rc::new(Cell::new(false));
    let fill: Rc<dyn Fn()> = {
        let (win, items, col, stack, reload) = (win.clone(), items.clone(), col.clone(), stack.clone(), reload.clone());
        Rc::new(move || {
            widgets::clear_box(&col);
            let list = items.borrow().clone();
            stack.set_visible_child_name(if list.is_empty() { "empty" } else { "list" });
            col.append(&widgets::text(t("Each bundle is one public link to a zip file of several documents. Anyone with the link can download it until it expires or you revoke it."), &["caption", "dim-label"]));
            let Some(s) = servers::active() else { return };
            for b in list {
                let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
                card.add_css_class("ctrl-card");
                let count = if b.document_count > 0 { b.document_count } else { b.documents.len() as i64 };
                card.append(&gtk::Label::builder().label(p("{n} document", "{n} documents", count, &[])).xalign(0.0).css_classes(["heading"]).build());
                let mut parts = vec![if b.is_ready() { t("Ready") } else if b.is_failed() { t("Couldn't be built") } else { t("Being prepared…") }.to_string()];
                if b.is_ready() {
                    if let Some(sz) = b.size_bytes {
                        parts.push(crate::fmt::bytes(sz));
                    }
                }
                parts.push(if b.file_version.as_deref() == Some("original") { t("Original file") } else { t("Searchable PDF") }.into());
                parts.push(match &b.expiration {
                    Some(e) => f("Expires {date}", &[("date", &crate::fmt::date(e))]),
                    None => t("Never expires").into(),
                });
                let l = gtk::Label::builder().label(parts.join("  ·  ")).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["caption"]).build();
                l.add_css_class(if b.is_failed() { "error-text" } else { "dim-label" });
                card.append(&l);
                if b.is_failed() {
                    let why = match &b.last_error {
                        None | Some(Value::Null) => None,
                        Some(Value::String(s)) => Some(s.clone()),
                        Some(o) => Some(o.to_string()),
                    };
                    if let Some(w) = why {
                        card.append(&gtk::Label::builder().label(w.chars().take(300).collect::<String>()).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).selectable(true).css_classes(["caption"]).build());
                    }
                }
                let actions = gtk::Box::new(gtk::Orientation::Horizontal, 2);
                actions.set_halign(gtk::Align::End);
                let url = s.client.share_url(&b.slug);
                if !b.is_failed() {
                    let (w, u) = (win.clone(), url.clone());
                    actions.append(&widgets::icon_button("edit-copy-symbolic", t("Copy"), move |_| widgets::copy(&w, &u)));
                }
                if !b.is_building() {
                    let (w, id, again) = (win.clone(), b.id, reload.clone());
                    actions.append(&widgets::icon_button("view-refresh-symbolic", t("Build again"), move |_| {
                        let Some(s) = servers::active() else { return };
                        let again = again.clone();
                        widgets::spawn(&w, async move { s.client.rebuild_share_bundle(id).await }, move |_| {
                            let f_now = again.borrow().clone();
                            if let Some(f) = f_now {
                                f();
                            }
                        });
                    }));
                }
                {
                    let (w, id, again) = (win.clone(), b.id, reload.clone());
                    let del = widgets::icon_button("user-trash-symbolic", t("Revoke link"), move |_| {
                        let (w2, again) = (w.clone(), again.clone());
                        widgets::confirm(&w, t("Revoke this link?"), Some(t("The link stops working right away and the zip file is removed from the server. The documents themselves stay.")), t("Delete"), true, move || {
                            let Some(s) = servers::active() else { return };
                            let again = again.clone();
                            widgets::spawn(&w2, async move { s.client.delete_share_bundle(id).await }, move |_| {
                                let f_now = again.borrow().clone();
                                if let Some(f) = f_now {
                                    f();
                                }
                            });
                        });
                    });
                    del.add_css_class("error-text");
                    actions.append(&del);
                }
                card.append(&actions);
                col.append(&card);
            }
        })
    };
    // Looks again while one is being built: 4 s, doubling up to a minute, for at most 10 minutes.
    let load: Rc<dyn Fn()> = {
        let (items, fill, stack, polling, page) = (items.clone(), fill.clone(), stack.clone(), polling.clone(), page.clone());
        let me: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let f: Rc<dyn Fn()> = {
            let me = me.clone();
            Rc::new(move || {
                let Some(s) = servers::active() else { return };
                let (items, fill, stack, polling, page, me) = (items.clone(), fill.clone(), stack.clone(), polling.clone(), page.clone(), me.clone());
                rt::spawn_local(async move {
                    match rt::run(async move { s.client.share_bundles().await }).await {
                        Ok(mut v) => {
                            v.sort_by(|a, b| b.created.cmp(&a.created));
                            let building = v.iter().any(|b| b.is_building());
                            items.replace(v);
                            fill();
                            if building && !polling.replace(true) {
                                let started = crate::fmt::now_ms();
                                let mut round = 0u32;
                                loop {
                                    let wait = if round >= 5 { 60_000 } else { (4_000u64 << round).min(60_000) };
                                    round += 1;
                                    glib::timeout_future(std::time::Duration::from_millis(wait)).await;
                                    if crate::fmt::now_ms() - started >= 10 * 60_000 || page.parent().is_none() {
                                        break;
                                    }
                                    let Some(s) = servers::active() else { break };
                                    let Ok(mut v) = rt::run(async move { s.client.share_bundles().await }).await else { break };
                                    v.sort_by(|a, b| b.created.cmp(&a.created));
                                    let still = v.iter().any(|b| b.is_building());
                                    items.replace(v);
                                    fill();
                                    if !still {
                                        break;
                                    }
                                }
                                polling.set(false);
                            }
                            let _ = me;
                        }
                        Err(e) => {
                            if let Some(c) = stack.child_by_name("error") {
                                stack.remove(&c);
                            }
                            stack.add_named(&widgets::empty("network-offline-symbolic", t("Couldn't load this"), Some(&crate::api::humanize(&e))), Some("error"));
                            stack.set_visible_child_name("error");
                        }
                    }
                });
            })
        };
        me.replace(Some(f.clone()));
        // (It holds itself, and with it the whole page: let go when the page closes.)
        crate::ui::release::on_close(&col, move || drop(me.take()));
        f
    };
    reload.replace(Some(load.clone()));
    // (It holds itself, and with it the whole page: let go when the page closes.)
    crate::ui::release::on_close(&col, move || drop(reload.take()));
    load();
    let r = widgets::icon_button("view-refresh-symbolic", t("Retry"), move |_| load());
    header.pack_end(&r);
    win.push(&page);
}

/// Documents kept on this phone for reading without a connection (encrypted at rest).
pub fn open_offline(win: &Window) {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
    col.set_margin_start(20);
    col.set_margin_end(20);
    col.set_margin_top(6);
    col.set_margin_bottom(32);
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    stack.add_named(&widgets::scroll(&col), Some("list"));
    stack.add_named(&widgets::empty("folder-download-symbolic", t("Nothing kept yet"), Some(t("Open a document and choose \"Keep on this phone\" from its menu to read it without a connection."))), Some("empty"));
    let (page, _) = widgets::page(t("Kept on this phone"), &stack);
    let fill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let draw: Rc<dyn Fn()> = {
        let (win, col, stack, fill) = (win.clone(), col.clone(), stack.clone(), fill.clone());
        Rc::new(move || {
            widgets::clear_box(&col);
            let Some(server) = servers::active_server() else { return };
            let list = files::offline_list(&server.id);
            stack.set_visible_child_name(if list.is_empty() { "empty" } else { "list" });
            col.append(&widgets::text(t("These documents are saved on this phone, encrypted, so you can read them when your server can't be reached. A kept copy is saved again when you open a document that changed on the server."), &["caption", "dim-label"]));
            for (id, e) in list {
                let card = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                card.add_css_class("ctrl-card");
                let c2 = gtk::Box::new(gtk::Orientation::Vertical, 2);
                c2.set_hexpand(true);
                let title = e.as_ref().map(|e| e.doc.title.clone()).filter(|x| !x.trim().is_empty()).unwrap_or_else(|| f("Document #{n}", &[("n", &id)]));
                c2.append(&gtk::Label::builder().label(title).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["heading"]).build());
                let sub = match &e {
                    None => t("This kept copy can't be opened any more.").to_string(),
                    Some(e) => format!("{}  ·  {}", f("Saved {date}", &[("date", &crate::fmt::date_ts(e.saved_at / 1000))]), crate::fmt::bytes(e.size)),
                };
                let l = gtk::Label::builder().label(sub).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["caption"]).build();
                l.add_css_class(if e.is_none() { "error-text" } else { "dim-label" });
                c2.append(&l);
                card.append(&c2);
                let (w, sid, again) = (win.clone(), server.id.clone(), fill.clone());
                card.append(&widgets::icon_button("user-trash-symbolic", t("Remove from this phone"), move |_| {
                    let (sid, again) = (sid.clone(), again.clone());
                    widgets::confirm(&w, t("Remove from this phone?"), Some(t("The copy on this phone is deleted. The document on your server isn't touched.")), t("Remove"), false, move || {
                        files::offline_remove(&sid, id);
                        let f_now = again.borrow().clone();
                        if let Some(f) = f_now {
                            f();
                        }
                    });
                }));
                if e.is_some() {
                    let w = win.clone();
                    crate::ui::doclist::gestures(&c2, move || crate::ui::document::open(&w, id), || {});
                }
                col.append(&card);
            }
        })
    };
    fill.replace(Some(draw.clone()));
    draw();
    win.push(&page);
}

/// Opens an Organise screen by name (for checking screens on a device).
pub fn open_test(win: &Window, name: &str) {
    match name {
        "tags" => object_list(win, Kind::Tags),
        "correspondents" => object_list(win, Kind::Correspondents),
        "types" => object_list(win, Kind::Types),
        "paths" => object_list(win, Kind::Paths),
        "fields" => object_list(win, Kind::Fields),
        "views" => object_list(win, Kind::Views),
        "trash" => trash(win),
        "imports" => failed_imports(win),
        "bundles" => bundles(win),
        "edit-tag" => edit_sheet(win, Kind::Tags, None, Rc::new(|| {})),
        _ => {}
    }
}
