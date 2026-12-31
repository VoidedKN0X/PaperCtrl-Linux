// SPDX-License-Identifier: GPL-3.0-only
//! The editable fields of a document (DetailsEditor.kt): title, date, correspondent, type, storage path,
//! tags, ASN (typed or read from a label by the camera) and custom fields of every type.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use serde_json::{Value, json};

use crate::api::changes::{Lists, changed};
use crate::api::models::{CustomField, CustomFieldValue, Document};
use crate::data::metadata::Metadata;
use crate::i18n::{f, t};
use crate::ui::widgets::{self, Group, PickOption};
use crate::ui::window::Window;

#[derive(Clone, Debug, PartialEq)]
pub struct DocEdit {
    pub title: String,
    pub created: Option<String>,
    pub correspondent: Option<i64>,
    pub document_type: Option<i64>,
    pub storage_path: Option<i64>,
    pub tags: Vec<i64>,
    pub asn: Option<i64>,
    pub custom_fields: Vec<CustomFieldValue>,
}

impl DocEdit {
    pub fn of(d: &Document) -> DocEdit {
        DocEdit { title: d.title.clone(), created: d.created_date(), correspondent: d.correspondent, document_type: d.document_type, storage_path: d.storage_path, tags: d.tags.clone(), asn: d.asn, custom_fields: d.custom_fields.clone() }
    }
    /// What to send for the changes since `was`: the single values, and what changed in the lists.
    pub fn changes(&self, was: &DocEdit) -> (Value, Lists) {
        (changed(&was.values(), &self.values()), Lists::between((&was.tags, &was.custom_fields), (&self.tags, &self.custom_fields)))
    }
    fn values(&self) -> Value {
        json!({
            "title": self.title,
            "created": self.created,
            "correspondent": self.correspondent,
            "document_type": self.document_type,
            "storage_path": self.storage_path,
            "archive_serial_number": self.asn,
        })
    }
}

pub fn field_type_label(kind: &str) -> &'static str {
    t(match kind {
        "url" => "Link",
        "date" => "Date",
        "boolean" => "Yes / no",
        "integer" => "Whole number",
        "float" => "Number",
        "monetary" => "Amount of money",
        "documentlink" => "Linked documents",
        "select" => "Choice",
        "longtext" => "Long text",
        _ => "Text",
    })
}

pub struct Editor {
    pub root: gtk::Box,
    pub edit: Rc<RefCell<DocEdit>>,
    /// Shows the current values again (after they were changed from outside).
    pub refresh: Rc<dyn Fn()>,
}

pub type PickDocument = Rc<dyn Fn(Box<dyn Fn(i64)>)>;

/// The editor. `on_change` runs after every change.
pub fn editor(win: &Window, start: DocEdit, md: Rc<Metadata>, fields: Vec<CustomField>, can_edit: bool, link_titles: HashMap<i64, String>, pick_document: Option<PickDocument>, on_change: Rc<dyn Fn()>) -> Editor {
    let edit = Rc::new(RefCell::new(start));
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let title = gtk::Entry::builder().text(&edit.borrow().title).placeholder_text(t("Title")).sensitive(can_edit).margin_start(20).margin_end(20).margin_top(8).margin_bottom(4).build();
    crate::ui::hint::fits(&title);
    crate::ui::widgets::said_as(&title, t("Title"));
    {
        let (edit, oc) = (edit.clone(), on_change.clone());
        title.connect_changed(move |e| {
            edit.borrow_mut().title = e.text().to_string();
            oc();
        });
    }
    root.append(&widgets::label(t("Title")).tap(|l| {
        l.set_margin_start(22);
        l.set_margin_top(10);
    }));
    root.append(&title);
    let groups = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&groups);
    let fields = Rc::new(fields);
    let links = Rc::new(link_titles);
    let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let fill: Rc<dyn Fn()> = {
        let (win, edit, md, groups, rebuild, oc, fields, links, pick_document) = (win.clone(), edit.clone(), md.clone(), groups.clone(), rebuild.clone(), on_change.clone(), fields.clone(), links.clone(), pick_document.clone());
        Rc::new(move || {
            widgets::clear_box(&groups);
            let Some(again) = rebuild.borrow().clone() else { return };
            let changed: Rc<dyn Fn()> = {
                let (again, oc) = (again.clone(), oc.clone());
                Rc::new(move || {
                    oc();
                    again();
                })
            };
            let e = edit.borrow().clone();
            let none = t("None");
            let g = Group::new(None);
            let row = |title: &str, value: &str, icon: &str, on: Box<dyn Fn()>| {
                let r = if can_edit { widgets::nav_row(title, Some(value), Some(icon), on) } else { widgets::row(title, Some(value), Some(icon)) };
                g.add(&r);
            };
            {
                let (w, edit, ch) = (win.clone(), edit.clone(), changed.clone());
                row(t("Date"), &e.created.as_deref().map(crate::fmt::date).unwrap_or_else(|| none.into()), "x-office-calendar-symbolic", Box::new(move || {
                    let (edit, ch) = (edit.clone(), ch.clone());
                    let cur = edit.borrow().created.clone();
                    widgets::pick_date(&w, t("Date"), cur.as_deref(), move |d| {
                        edit.borrow_mut().created = Some(d);
                        ch();
                    });
                }));
            }
            let single = |title: &'static str, icon: &str, value: Option<String>, options: Vec<PickOption>, current: Option<i64>, set: Rc<dyn Fn(&mut DocEdit, Option<i64>)>| {
                let (w, edit, ch) = (win.clone(), edit.clone(), changed.clone());
                row(t(title), &value.unwrap_or_else(|| none.into()), icon, Box::new(move || {
                    let (edit, ch, set) = (edit.clone(), ch.clone(), set.clone());
                    widgets::picker(&w, t(title), options.clone(), current.into_iter().collect(), false, Some(t("None")), move |ids| {
                        set(&mut edit.borrow_mut(), ids.first().copied());
                        ch();
                    });
                }));
            };
            single("Correspondent", "avatar-default-symbolic", md.correspondent(e.correspondent).map(|o| o.name.clone()), md.correspondents.iter().map(|o| PickOption::new(o.id, &o.name)).collect(), e.correspondent, Rc::new(|d, v| d.correspondent = v));
            single("Document type", "paper-category-symbolic", md.document_type(e.document_type).map(|o| o.name.clone()), md.document_types.iter().map(|o| PickOption::new(o.id, &o.name)).collect(), e.document_type, Rc::new(|d, v| d.document_type = v));
            single("Storage path", "folder-symbolic", md.storage_path(e.storage_path).map(|o| o.name.clone()), md.storage_paths.iter().map(|o| PickOption { id: o.id, label: o.name.clone(), color: None, detail: o.path.clone() }).collect(), e.storage_path, Rc::new(|d, v| d.storage_path = v));
            {
                let (w, edit, ch, md2) = (win.clone(), edit.clone(), changed.clone(), md.clone());
                let r = if can_edit {
                    widgets::nav_row(t("Tags"), if e.tags.is_empty() { Some(none) } else { None }, Some("paper-tag-symbolic"), move || {
                        let (edit, ch) = (edit.clone(), ch.clone());
                        let cur = edit.borrow().tags.clone();
                        widgets::picker(&w, t("Tags"), crate::ui::bulk::tag_options(&md2), cur, true, None, move |ids| {
                            edit.borrow_mut().tags = ids;
                            ch();
                        });
                    })
                } else {
                    widgets::row(t("Tags"), if e.tags.is_empty() { Some(none) } else { None }, Some("paper-tag-symbolic"))
                };
                g.add(&r);
                if !e.tags.is_empty() {
                    let fl = widgets::flow();
                    fl.set_margin_start(52);
                    fl.set_margin_end(20);
                    fl.set_margin_bottom(10);
                    for t in e.tags.iter().filter_map(|i| md.tag(*i)) {
                        fl.insert(&widgets::tag_chip(&t.name, t.color.as_deref(), false), -1);
                    }
                    let lr = gtk::ListBoxRow::builder().activatable(false).selectable(false).child(&fl).build();
                    g.add(&lr);
                }
            }
            // ASN
            {
                let r = adw::EntryRow::builder().title(widgets::asn_title()).text(e.asn.map(|a| a.to_string()).unwrap_or_default()).sensitive(can_edit).input_purpose(gtk::InputPurpose::Digits).build();
                crate::ui::hint::fits(&r);
                r.add_prefix(&gtk::Image::builder().icon_name("paper-asn-symbolic").css_classes(["dim-label"]).build());
                let (edit2, oc2) = (edit.clone(), oc.clone());
                r.connect_changed(move |r| {
                    let d: String = r.text().chars().filter(|c| c.is_ascii_digit()).take(9).collect();
                    if d != r.text().as_str() {
                        r.set_text(&d);
                        return;
                    }
                    edit2.borrow_mut().asn = d.parse().ok();
                    oc2();
                });
                if can_edit {
                    let (w, edit, ch) = (win.clone(), edit.clone(), changed.clone());
                    let b = widgets::icon_button("paper-qr-symbolic", t("Scan ASN label"), move |_| {
                        let (edit, ch) = (edit.clone(), ch.clone());
                        crate::ui::scanner::scan_asn(&w, move |asn| {
                            edit.borrow_mut().asn = Some(asn);
                            ch();
                        });
                    });
                    b.set_valign(gtk::Align::Center);
                    r.add_suffix(&b);
                }
                g.add(&r);
            }
            groups.append(&g.root);

            if !fields.is_empty() || !e.custom_fields.is_empty() {
                let g = Group::new(Some(t("Custom fields")));
                for (i, cf) in e.custom_fields.iter().enumerate() {
                    let def = fields.iter().find(|f| f.id == cf.field).cloned();
                    g.add(&field_input(&win, def, cf.value.clone(), can_edit, &links, pick_document.clone(), edit.clone(), i, oc.clone(), again.clone()));
                }
                if can_edit && fields.iter().any(|f| !e.custom_fields.iter().any(|c| c.field == f.id)) {
                    let (w, edit, ch, fields) = (win.clone(), edit.clone(), changed.clone(), fields.clone());
                    g.add(&widgets::button_row(t("Add a field"), None, Some("list-add-symbolic"), move || {
                        let used: Vec<i64> = edit.borrow().custom_fields.iter().map(|c| c.field).collect();
                        let opts: Vec<PickOption> = fields.iter().filter(|f| !used.contains(&f.id)).map(|f| PickOption { id: f.id, label: f.name.clone(), color: None, detail: Some(field_type_label(&f.data_type).into()) }).collect();
                        let (edit, ch) = (edit.clone(), ch.clone());
                        widgets::picker(&w, t("Add a field"), opts, vec![], false, Some(t("None")), move |ids| {
                            if let Some(id) = ids.first() {
                                edit.borrow_mut().custom_fields.push(CustomFieldValue { field: *id, value: None });
                                ch();
                            }
                        });
                    }));
                }
                groups.append(&g.root);
            }
        })
    };
    rebuild.replace(Some(fill.clone()));
    // (It holds itself, and with it the whole page: let go when the page closes.)
    crate::ui::release::on_close(&root, move || drop(rebuild.take()));
    fill();
    Editor { root, edit, refresh: fill }
}

/// The right input for each custom field type.
#[allow(clippy::too_many_arguments)]
fn field_input(win: &Window, def: Option<CustomField>, value: Option<Value>, enabled: bool, links: &HashMap<i64, String>, pick_document: Option<PickDocument>, edit: Rc<RefCell<DocEdit>>, i: usize, on_change: Rc<dyn Fn()>, again: Rc<dyn Fn()>) -> gtk::Widget {
    let name = def.as_ref().map(|d| d.name.clone()).unwrap_or_else(|| "#".into());
    let kind = def.as_ref().map(|d| d.data_type.clone()).unwrap_or_else(|| "string".into());
    let s = match &value {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::Bool(b)) => Some(b.to_string()),
        _ => None,
    };
    let set: Rc<dyn Fn(Option<Value>, bool)> = {
        let (edit, oc, again) = (edit.clone(), on_change.clone(), again.clone());
        Rc::new(move |v, redraw| {
            if let Some(c) = edit.borrow_mut().custom_fields.get_mut(i) {
                c.value = v;
            }
            oc();
            if redraw {
                again();
            }
        })
    };
    let remove = || {
        let (edit, oc, again) = (edit.clone(), on_change.clone(), again.clone());
        let b = widgets::icon_button("window-close-symbolic", t("Remove field"), move |_| {
            edit.borrow_mut().custom_fields.remove(i);
            oc();
            again();
        });
        b.set_valign(gtk::Align::Center);
        b.set_visible(enabled);
        b
    };
    let none = t("None");
    match kind.as_str() {
        "boolean" => {
            let on = value.as_ref().and_then(|v| v.as_bool()).unwrap_or(false);
            let r = adw::SwitchRow::builder().title(glib::markup_escape_text(&name)).active(on).sensitive(enabled).build();
            let set = set.clone();
            r.connect_active_notify(move |r| set(Some(Value::Bool(r.is_active())), false));
            r.add_suffix(&remove());
            r.upcast()
        }
        "date" => {
            let (w, set2, cur) = (win.clone(), set.clone(), s.clone());
            let r = widgets::nav_row(&name, Some(&s.as_deref().map(crate::fmt::date).unwrap_or_else(|| none.into())), Some("x-office-calendar-symbolic"), move || {
                if !enabled {
                    return;
                }
                let set = set2.clone();
                widgets::pick_date(&w, t("Date"), cur.as_deref(), move |d| set(Some(Value::String(d)), true));
            });
            r.add_suffix(&remove());
            r.upcast()
        }
        "select" => {
            let options = def.as_ref().map(|d| d.select_options()).unwrap_or_default();
            let current = options.iter().find(|(id, _)| Some(id) == s.as_ref()).map(|(_, l)| l.clone()).unwrap_or_else(|| none.into());
            let (w, set2, n2, sel) = (win.clone(), set.clone(), name.clone(), options.iter().position(|(id, _)| Some(id) == s.as_ref()));
            let r = widgets::nav_row(&name, Some(&current), None, move || {
                if !enabled {
                    return;
                }
                // Picker ids are numbers; select option ids are strings, so map by position.
                let opts: Vec<PickOption> = options.iter().enumerate().map(|(i, (_, l))| PickOption::new(i as i64, l)).collect();
                let (set, options) = (set2.clone(), options.clone());
                widgets::picker(&w, &n2, opts, sel.map(|x| x as i64).into_iter().collect(), false, Some(t("None")), move |ids| {
                    set(ids.first().and_then(|i| options.get(*i as usize)).map(|(id, _)| Value::String(id.clone())), true);
                });
            });
            r.add_suffix(&remove());
            r.upcast()
        }
        "documentlink" => {
            let ids: Vec<i64> = value.as_ref().and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default();
            let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
            b.set_margin_start(12);
            b.set_margin_end(8);
            b.set_margin_top(8);
            b.set_margin_bottom(8);
            let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            top.append(&gtk::Image::builder().icon_name("insert-link-symbolic").css_classes(["accent-text"]).build());
            top.append(&gtk::Label::builder().label(&name).xalign(0.0).hexpand(true).build());
            top.append(&remove());
            b.append(&top);
            let fl = widgets::flow();
            for id in &ids {
                let chip = gtk::Button::builder().css_classes(["chip-button"]).sensitive(enabled).build();
                let c = adw::ButtonContent::builder().can_shrink(true).label(links.get(id).cloned().unwrap_or_else(|| format!("#{id}"))).icon_name("window-close-symbolic").build();
                chip.set_child(Some(&c));
                let (set, ids2, id) = (set.clone(), ids.clone(), *id);
                chip.connect_clicked(move |_| set(Some(json!(ids2.iter().filter(|x| **x != id).collect::<Vec<_>>())), true));
                fl.insert(&chip, -1);
            }
            if enabled {
                if let Some(pd) = pick_document {
                    let add = gtk::Button::builder().label(t("Link a document")).css_classes(["flat"]).build();
                    let (set, ids2) = (set.clone(), ids.clone());
                    add.connect_clicked(move |_| {
                        let (set, ids2) = (set.clone(), ids2.clone());
                        pd(Box::new(move |picked| {
                            let mut v = ids2.clone();
                            if !v.contains(&picked) {
                                v.push(picked);
                            }
                            set(Some(json!(v)), true);
                        }));
                    });
                    fl.insert(&add, -1);
                }
            }
            b.append(&fl);
            gtk::ListBoxRow::builder().activatable(false).selectable(false).child(&b).build().upcast()
        }
        _ => {
            let r = adw::EntryRow::builder().title(glib::markup_escape_text(&name)).text(s.clone().unwrap_or_default()).sensitive(enabled).build();
            crate::ui::hint::fits(&r);
            if wrong(&kind, value.as_ref()) {
                r.add_css_class("error");
            }
            match kind.as_str() {
                "integer" => r.set_input_purpose(gtk::InputPurpose::Digits),
                "float" | "monetary" => r.set_input_purpose(gtk::InputPurpose::Number),
                "url" => r.set_input_purpose(gtk::InputPurpose::Url),
                _ => {}
            }
            if kind == "monetary" && s.is_none() {
                r.set_title(&format!("{} · {}", glib::markup_escape_text(&name), f("{c}12.50", &[("c", &def.as_ref().and_then(|d| d.default_currency()).unwrap_or_else(|| "EUR".into()))])));
            }
            let set = set.clone();
            let kind2 = kind.clone();
            r.connect_changed(move |r| {
                let val = typed(&kind2, &r.text());
                if wrong(&kind2, val.as_ref()) { r.add_css_class("error") } else { r.remove_css_class("error") }
                set(val, false);
            });
            r.add_suffix(&remove());
            r.upcast()
        }
    }
}

/// What is typed in a custom field of this kind, as Paperless takes it. A text that is no number stays the text it is
/// (see `wrong`), never empty or another number.
fn typed(kind: &str, text: &str) -> Option<Value> {
    let v = text.trim();
    match kind {
        "integer" | "float" if v.is_empty() => None,
        "integer" => Some(v.parse::<i64>().map(Value::from).unwrap_or_else(|_| text.into())),
        "float" => Some(v.replace(',', ".").parse::<f64>().ok().filter(|n| n.is_finite()).map(Value::from).unwrap_or_else(|| text.into())),
        // (A comma is the decimal point, unless there is a point as well or more than one comma.)
        "monetary" if v.matches(',').count() == 1 && !v.contains('.') => Some(v.replace(',', ".").into()),
        _ => (!text.is_empty()).then(|| text.into()),
    }
}

/// Whether this value can't be saved in a field of this kind.
fn wrong(kind: &str, value: Option<&Value>) -> bool {
    matches!(kind, "integer" | "float") && value.is_some_and(|v| v.is_string())
}

/// Whether every number field of the document holds a number or nothing.
pub fn right(e: &DocEdit, fields: &[CustomField]) -> bool {
    !e.custom_fields.iter().any(|c| fields.iter().any(|f| f.id == c.field && wrong(&f.data_type, c.value.as_ref())))
}

trait Tap: Sized {
    fn tap(self, f: impl FnOnce(&Self)) -> Self {
        f(&self);
        self
    }
}
impl<T> Tap for T {}

#[cfg(test)]
mod number_tests {
    use super::*;

    #[test]
    fn a_number_field_never_becomes_empty_or_another_number() {
        assert_eq!(typed("integer", " 12 "), Some(json!(12)));
        assert_eq!(typed("float", "1,5"), Some(json!(1.5)));
        assert_eq!(typed("integer", ""), None);
        for (kind, text) in [("integer", "1.5"), ("integer", "12x"), ("float", "1,2,3"), ("float", "inf"), ("float", "x")] {
            let v = typed(kind, text);
            assert_eq!(v, Some(json!(text)));
            assert!(wrong(kind, v.as_ref()), "{text}");
        }
        assert_eq!(typed("monetary", "EUR12,50"), Some(json!("EUR12.50")));
        assert_eq!(typed("monetary", "1,234.50"), Some(json!("1,234.50")));
        assert_eq!(typed("string", "a, b"), Some(json!("a, b")));
        assert!(!wrong("integer", Some(&json!(3))) && !wrong("string", Some(&json!("x"))) && !wrong("float", None));
    }
}
