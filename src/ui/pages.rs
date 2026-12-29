// SPDX-License-Identifier: GPL-3.0-only
//! Page manager (PageManager.kt): thumbnails of every page, drawn on the phone from the original file.
//! Tap pages to select them, then rotate, delete or mark where a new document starts; long-press and
//! drag to move a page. Only what the server supports is offered.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::api::docs::PageOp;
use crate::api::models::{PageEditSupport, page_edit_support};
use crate::data::{files, servers};
use crate::i18n::{p, t};
use crate::pdf::Pdf;
use crate::rt;
use crate::ui::document::Model;
use crate::ui::widgets;
use crate::ui::window::Window;

/// What the page manager asks Paperless to do.
#[derive(Clone, Debug)]
pub enum Plan {
    /// edit_pdf: the new page list (order, rotation, output document).
    Edit { ops: Vec<PageOp>, outputs: usize, delete_original: bool },
    /// delete_pages (servers without edit_pdf).
    DeletePages(Vec<i64>),
    /// split (servers without edit_pdf): groups like "1-2,3,4-5".
    Split { groups: String, count: usize, delete_original: bool },
}

impl Plan {
    pub fn outputs(&self) -> usize {
        match self {
            Plan::Edit { outputs, .. } => *outputs,
            Plan::DeletePages(_) => 1,
            Plan::Split { count, .. } => *count,
        }
    }
    pub fn delete_original(&self) -> bool {
        match self {
            Plan::Edit { delete_original, .. } | Plan::Split { delete_original, .. } => *delete_original,
            Plan::DeletePages(_) => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct EditPage {
    page: i64,
    rotation: i64,
}

struct State {
    initial: Vec<EditPage>,
    pages: Vec<EditPage>,
    splits: Vec<i64>,
    selected: Vec<i64>,
}

impl State {
    /// Splits only count between pages that are still there, never after the last one.
    fn active_splits(&self) -> Vec<i64> {
        let n = self.pages.len();
        self.pages.iter().take(n.saturating_sub(1)).map(|p| p.page).filter(|p| self.splits.contains(p)).collect()
    }
    fn changed(&self) -> bool {
        self.pages != self.initial || !self.active_splits().is_empty()
    }
}

const THUMB: i32 = 320;

pub fn open(win: &Window, model: &Rc<Model>) {
    let Some(doc) = model.doc.borrow().clone() else { return };
    let server = servers::active_server();
    let support = page_edit_support(server.as_ref().map(|s| s.api_version).unwrap_or(9), server.as_ref().and_then(|s| s.server_version.as_deref()));
    let outer = gtk::Stack::builder().vhomogeneous(false).build();
    outer.add_named(&widgets::loading(), Some("loading"));
    let (page, header) = widgets::page(t("Pages"), &outer);
    let reset = widgets::icon_button("edit-undo-symbolic", t("Undo all changes"), |_| {});
    reset.set_visible(false);
    header.pack_end(&reset);
    win.push(&page);
    // Page numbers refer to the original file, which is what Paperless edits.
    let Some(s) = servers::active() else { return };
    let (win2, model2) = (win.clone(), model.clone());
    rt::spawn_local(async move {
        let c = s.client.clone();
        let d = doc.clone();
        let file = match rt::run(async move { files::fetch(&c, &d, true, None, |_| {}).await }).await {
            Ok(f) => f,
            Err(e) => {
                outer.add_named(&widgets::empty("x-office-document-symbolic", t("Couldn't load this"), Some(&crate::api::humanize(&e))), Some("err"));
                outer.set_visible_child_name("err");
                return;
            }
        };
        let Some(pdf) = Pdf::open(file.path.clone()).await else {
            outer.add_named(&widgets::empty("x-office-document-symbolic", t("Couldn't open the PDF."), None), Some("err"));
            outer.set_visible_child_name("err");
            return;
        };
        let initial: Vec<EditPage> = (1..=pdf.pages as i64).map(|p| EditPage { page: p, rotation: 0 }).collect();
        let st = Rc::new(RefCell::new(State { initial: initial.clone(), pages: initial, splits: vec![], selected: vec![] }));
        build(&win2, &model2, &outer, &reset, pdf, st, support);
    });
}

fn build(win: &Window, model: &Rc<Model>, outer: &gtk::Stack, reset: &gtk::Button, pdf: Pdf, st: Rc<RefCell<State>>, support: PageEditSupport) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    outer.add_named(&root, Some("pages"));
    outer.set_visible_child_name("pages");
    let hint = widgets::text(if support.edit_pdf { t("Tap pages to select them. Long-press and drag a page to move it.") } else { t("Tap pages to select them. This Paperless version can delete pages and split documents; update to 2.18 or later to move and rotate single pages.") }, &["caption", "dim-label"]);
    hint.set_margin_start(20);
    hint.set_margin_end(20);
    hint.set_margin_top(6);
    root.append(&hint);
    let grid = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).homogeneous(true).min_children_per_line(2).max_children_per_line(8).column_spacing(12).row_spacing(14).margin_start(20).margin_end(20).margin_top(12).margin_bottom(12).valign(gtk::Align::Start).build();
    let sc = gtk::ScrolledWindow::builder().child(&grid).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
    root.append(&sc);
    let tools = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    tools.set_margin_start(8);
    tools.set_margin_end(8);
    tools.set_margin_top(4);
    root.append(&tools);
    let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    bottom.set_margin_start(20);
    bottom.set_margin_end(20);
    bottom.set_margin_top(12);
    bottom.set_margin_bottom(12);
    let count = gtk::Label::builder().xalign(0.0).hexpand(true).css_classes(["mono", "dim-label"]).build();
    bottom.append(&count);
    let save = widgets::cta(t("Save"), None, |_| {});
    bottom.append(&save);
    root.append(&bottom);

    // Rendered thumbnails, by page number.
    let thumbs: Rc<RefCell<std::collections::HashMap<i64, gtk::gdk::Texture>>> = Rc::new(RefCell::new(Default::default()));
    let dragging: Rc<Cell<Option<i64>>> = Rc::new(Cell::new(None));
    let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let fill: Rc<dyn Fn()> = {
        let (win, st, grid, tools, count, save, reset, thumbs, pdf, rebuild, dragging) = (win.clone(), st.clone(), grid.clone(), tools.clone(), count.clone(), save.clone(), reset.clone(), thumbs.clone(), pdf.clone(), rebuild.clone(), dragging.clone());
        Rc::new(move || {
            let again = rebuild.borrow().clone().expect("again");
            let s = st.borrow();
            let splits = s.active_splits();
            let outputs = splits.len() + 1;
            while let Some(c) = grid.first_child() {
                grid.remove(&c);
            }
            let mut doc = 0;
            for (i, pg) in s.pages.iter().enumerate() {
                let cell = gtk::Box::new(gtk::Orientation::Vertical, 4);
                let card = gtk::Overlay::new();
                card.add_css_class("page-thumb");
                let selected = s.selected.contains(&pg.page);
                if selected {
                    card.add_css_class("selected");
                }
                if dragging.get() == Some(pg.page) {
                    card.add_css_class("lifted");
                }
                let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).can_shrink(true).build();
                pic.set_size_request(96, 133);
                card.set_child(Some(&pic));
                let tex = thumbs.borrow().get(&pg.page).cloned();
                match tex {
                    Some(t) => pic.set_paintable(Some(&rotate_texture(&t, pg.rotation))),
                    None => {
                        let (pdf, thumbs, pic, n, rot) = (pdf.clone(), thumbs.clone(), pic.clone(), pg.page, pg.rotation);
                        glib::spawn_future_local(async move {
                            if let Some(r) = pdf.render((n - 1) as usize, THUMB, 0).await {
                                let t = r.texture();
                                thumbs.borrow_mut().insert(n, t.clone());
                                pic.set_paintable(Some(&rotate_texture(&t, rot)));
                            }
                        });
                    }
                }
                let num = gtk::Label::builder().label(format!("{:02}", i + 1)).css_classes(["chip", "chip-accent"]).halign(gtk::Align::Start).valign(gtk::Align::End).margin_start(6).margin_bottom(6).build();
                card.add_overlay(&num);
                if selected {
                    card.add_overlay(&gtk::Image::builder().icon_name("object-select-symbolic").css_classes(["accent-text"]).halign(gtk::Align::End).valign(gtk::Align::Start).margin_end(6).margin_top(6).build());
                }
                cell.append(&card);
                let foot = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                let lbl = gtk::Label::builder().label(if outputs > 1 { crate::i18n::f("Doc {n}", &[("n", &(doc + 1))]).to_uppercase() } else { String::new() }).xalign(0.0).hexpand(true).css_classes(["ctrl-label"]).build();
                foot.append(&lbl);
                if splits.contains(&pg.page) {
                    foot.append(&gtk::Image::builder().icon_name("paper-crop-symbolic").tooltip_text(t("A new document starts after this page")).css_classes(["accent-text"]).build());
                    doc += 1;
                }
                foot.set_size_request(-1, 22);
                cell.append(&foot);
                let child = gtk::FlowBoxChild::new();
                child.set_child(Some(&cell));
                // Tap selects; long-press and drag moves (edit_pdf only).
                let tap = gtk::GestureClick::new();
                let (st2, again2, n) = (st.clone(), again.clone(), pg.page);
                tap.connect_released(move |_, _, _, _| {
                    {
                        let mut s = st2.borrow_mut();
                        if s.selected.contains(&n) {
                            s.selected.retain(|x| *x != n);
                        } else {
                            s.selected.push(n);
                        }
                    }
                    again2();
                });
                child.add_controller(tap);
                grid.insert(&child, -1);
            }
            // Tools for the selection.
            widgets::clear_box(&tools);
            tools.set_visible(!s.selected.is_empty());
            let tool = |icon: &str, label: &str, danger: bool, f: Box<dyn Fn()>| {
                let b = gtk::Button::builder().css_classes(["flat", "page-tool", "tight"]).tooltip_text(label).build();
                // The name under the icon, on two lines when needed: beside it there's no room for five.
                let c = gtk::Box::new(gtk::Orientation::Vertical, 2);
                c.append(&gtk::Image::from_icon_name(icon));
                c.append(&gtk::Label::builder().label(label).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).justify(gtk::Justification::Center).css_classes(["page-tool-name"]).build());
                b.set_child(Some(&c));
                b.set_hexpand(true);
                if danger {
                    b.add_css_class("error-text");
                }
                b.connect_clicked(move |_| f());
                tools.append(&b);
            };
            let mutate = |f: Rc<dyn Fn(&mut State)>| -> Box<dyn Fn()> {
                let (st, again) = (st.clone(), again.clone());
                Box::new(move || {
                    f(&mut st.borrow_mut());
                    again();
                })
            };
            if support.edit_pdf {
                tool("object-rotate-left-symbolic", t("Left"), false, mutate(Rc::new(|s: &mut State| {
                    let sel = s.selected.clone();
                    for p in s.pages.iter_mut().filter(|p| sel.contains(&p.page)) {
                        p.rotation = (p.rotation + 270) % 360;
                    }
                })));
                tool("object-rotate-right-symbolic", t("Right"), false, mutate(Rc::new(|s: &mut State| {
                    let sel = s.selected.clone();
                    for p in s.pages.iter_mut().filter(|p| sel.contains(&p.page)) {
                        p.rotation = (p.rotation + 90) % 360;
                    }
                })));
            }
            tool("paper-crop-symbolic", t("Split after"), false, mutate(Rc::new(|s: &mut State| {
                let sel = s.selected.clone();
                let all = sel.iter().all(|x| s.splits.contains(x));
                if all {
                    s.splits.retain(|x| !sel.contains(x));
                } else {
                    for x in sel {
                        if !s.splits.contains(&x) {
                            s.splits.push(x);
                        }
                    }
                }
                s.selected.clear();
            })));
            {
                let (st, again, w) = (st.clone(), again.clone(), win.clone());
                tool("user-trash-symbolic", t("Delete"), true, Box::new(move || {
                    {
                        let mut s = st.borrow_mut();
                        let sel = s.selected.clone();
                        if s.pages.iter().all(|p| sel.contains(&p.page)) {
                            drop(s);
                            w.toast(t("A document needs at least one page."));
                            return;
                        }
                        s.pages.retain(|p| !sel.contains(&p.page));
                        s.splits.retain(|x| !sel.contains(x));
                        s.selected.clear();
                    }
                    again();
                }));
            }
            tool("object-select-symbolic", t("Done"), false, mutate(Rc::new(|s: &mut State| s.selected.clear())));
            let mut c = p("{n} page", "{n} pages", s.pages.len() as i64, &[]);
            if outputs > 1 {
                c = format!("{c} · {}", p("{n} document", "{n} documents", outputs as i64, &[]));
            }
            count.set_label(&c);
            save.set_sensitive(s.changed());
            reset.set_visible(s.changed());
        })
    };
    rebuild.replace(Some(fill.clone()));
    fill();
    {
        let (st, fill) = (st.clone(), fill.clone());
        reset.connect_clicked(move |_| {
            {
                let mut s = st.borrow_mut();
                s.pages = s.initial.clone();
                s.splits.clear();
                s.selected.clear();
            }
            fill();
        });
    }
    // Long-press and drag a page to move it (servers with edit_pdf).
    if support.edit_pdf {
        let lifted = Rc::new(Cell::new(false));
        let lp = gtk::GestureLongPress::new();
        lp.set_touch_only(false);
        {
            let (grid, st, dragging, lifted, fill) = (grid.clone(), st.clone(), dragging.clone(), lifted.clone(), fill.clone());
            lp.connect_pressed(move |g, x, y| {
                if let Some(child) = grid.child_at_pos(x as i32, y as i32) {
                    let idx = child.index();
                    let page = st.borrow().pages.get(idx as usize).map(|p| p.page);
                    dragging.set(page);
                    lifted.set(true);
                    g.set_state(gtk::EventSequenceState::Claimed);
                    fill();
                }
            });
        }
        grid.add_controller(lp);
        let drag = gtk::GestureDrag::new();
        {
            let (grid, st, dragging, lifted, fill) = (grid.clone(), st.clone(), dragging.clone(), lifted.clone(), fill.clone());
            drag.connect_drag_update(move |g, dx, dy| {
                if !lifted.get() {
                    return;
                }
                g.set_state(gtk::EventSequenceState::Claimed);
                let Some((sx, sy)) = g.start_point() else { return };
                let Some(key) = dragging.get() else { return };
                let Some(target) = grid.child_at_pos((sx + dx) as i32, (sy + dy) as i32) else { return };
                let to = target.index() as usize;
                let moved = {
                    let mut s = st.borrow_mut();
                    let from = s.pages.iter().position(|p| p.page == key);
                    match from {
                        Some(f) if f != to && to < s.pages.len() => {
                            let item = s.pages.remove(f);
                            s.pages.insert(to, item);
                            true
                        }
                        _ => false,
                    }
                };
                if moved {
                    fill();
                }
            });
        }
        {
            let (dragging, lifted, fill) = (dragging.clone(), lifted.clone(), fill.clone());
            drag.connect_drag_end(move |_, _, _| {
                if lifted.replace(false) {
                    dragging.set(None);
                    fill();
                }
            });
        }
        grid.add_controller(drag);
    }
    {
        let (win, model, st) = (win.clone(), model.clone(), st.clone());
        save.connect_clicked(move |_| {
            let s = st.borrow();
            let splits = s.active_splits();
            let deleted: Vec<i64> = s.initial.iter().map(|p| p.page).filter(|p| !s.pages.iter().any(|x| x.page == *p)).collect();
            if !support.edit_pdf && !deleted.is_empty() && !splits.is_empty() {
                win.toast(t("This Paperless version can't delete pages and split in one go. Save one change first, then the other."));
                return;
            }
            let outputs = splits.len() + 1;
            let d = adw::AlertDialog::new(
                Some(if outputs > 1 { t("Split this document?") } else { t("Save the page changes?") }),
                Some(&if outputs > 1 {
                    p("Paperless makes {n} new document from these pages, with this document's title, tags and other details.", "Paperless makes {n} new documents from these pages, each with this document's title, tags and other details.", outputs as i64, &[])
                } else if support.consumes_edits {
                    t("Paperless saves the changed file as a new version of this document and reads its text again. The earlier version stays in its version history.").to_string()
                } else {
                    t("Paperless changes the document's file and reads its text again.").to_string()
                }),
            );
            let del = gtk::CheckButton::builder().label(t("Delete the original afterwards")).build();
            crate::ui::widgets::wrap_check(&del);
            if outputs > 1 {
                d.set_extra_child(Some(&del));
            }
            d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Save"))]);
            d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
            let pages = s.pages.clone();
            drop(s);
            let (w2, model) = (win.clone(), model.clone());
            d.connect_response(None, move |_, r| {
                if r != "ok" {
                    return;
                }
                let delete_original = del.is_active();
                let plan = if support.edit_pdf {
                    let mut doc = 0;
                    let ops = pages
                        .iter()
                        .map(|p| {
                            let op = PageOp { page: p.page, rotate: p.rotation, doc };
                            if splits.contains(&p.page) {
                                doc += 1;
                            }
                            op
                        })
                        .collect();
                    Plan::Edit { ops, outputs, delete_original }
                } else if !splits.is_empty() {
                    let mut groups: Vec<Vec<i64>> = vec![];
                    let mut cur = vec![];
                    for p in &pages {
                        cur.push(p.page);
                        if splits.contains(&p.page) {
                            groups.push(std::mem::take(&mut cur));
                        }
                    }
                    if !cur.is_empty() {
                        groups.push(cur);
                    }
                    let g = groups.iter().map(|g| if g.len() == 1 { g[0].to_string() } else { format!("{}-{}", g[0], g[g.len() - 1]) }).collect::<Vec<_>>().join(",");
                    Plan::Split { groups: g, count: groups.len(), delete_original }
                } else {
                    Plan::DeletePages(deleted.clone())
                };
                model.apply_page_edit(plan, support);
                w2.pop();
            });
            d.present(Some(win.widget()));
        });
    }
}

/// A texture turned by 0/90/180/270 degrees.
fn rotate_texture(t: &gtk::gdk::Texture, deg: i64) -> gtk::gdk::Texture {
    if deg % 360 == 0 {
        return t.clone();
    }
    let (w, h) = (t.width() as usize, t.height() as usize);
    let mut px = vec![0u8; w * h * 4];
    let mut dl = gtk::gdk::TextureDownloader::new(t);
    dl.set_format(gtk::gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = dl.download_bytes();
    for y in 0..h {
        px[y * w * 4..(y + 1) * w * 4].copy_from_slice(&bytes[y * stride..y * stride + w * 4]);
    }
    let img = crate::scan::engine::Rgba { width: w, height: h, px };
    crate::pdf::texture(&crate::scan::engine::rotate_rgba(&img, deg as i32))
}
