// SPDX-License-Identifier: GPL-3.0-only
//! The pages scanned so far (ScanReviewScreen.kt): tap a page to edit it, long-press and drag to
//! reorder, save them as a PDF on the phone, or upload them as one PDF with optional details; and one
//! page's editor (PageEditScreen.kt): drag its corners, rotate, filter, detect again, retake or delete.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::api::models::UploadMeta;
use crate::data::{prefs, queue, servers};
use crate::i18n::{f, p, t};
use crate::rt;
use crate::scan::engine::{self, Corner, ScanFilter};
use crate::scan::session::{self, ScanPage};
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

pub fn timestamp() -> String {
    glib::DateTime::now_local().ok().and_then(|d| d.format("%Y-%m-%d %H.%M").ok()).map(|s| s.to_string()).unwrap_or_default()
}

fn preview_into(pic: &gtk::Picture, page: ScanPage, side: usize, blank: Option<gtk::Label>) {
    let pic = pic.clone();
    rt::spawn_local(async move {
        let r = rt::run(async move {
            tokio::task::spawn_blocking(move || {
                let j = session::preview(&page, side)?;
                let blank = session::looks_blank(&j);
                crate::pdf::decode_bytes(&j).ok().map(|img| (img, blank))
            })
            .await
            .ok()
            .flatten()
        })
        .await;
        if let Some((img, is_blank)) = r {
            pic.set_paintable(Some(&crate::pdf::texture(&img)));
            if let Some(b) = blank {
                b.set_visible(is_blank);
            }
        }
    });
}

pub fn open(win: &Window) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let (page, header) = widgets::page(&p("{n} page", "{n} pages", session::pages().len() as i64, &[]), &root);
    let save_pdf = widgets::icon_button("document-save-symbolic", t("Save as PDF on this phone"), |_| {});
    let discard = widgets::icon_button("edit-clear-all-symbolic", t("Discard scan"), |_| {});
    header.pack_end(&discard);
    header.pack_end(&save_pdf);
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    root.append(&stack);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&widgets::text(t("Tap a page to crop, rotate or change its filter. Long-press and drag to reorder."), &["caption", "dim-label"]).tap_margins());
    let grid = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).homogeneous(true).min_children_per_line(2).max_children_per_line(6).column_spacing(12).row_spacing(12).margin_start(20).margin_end(20).margin_top(12).margin_bottom(16).valign(gtk::Align::Start).build();
    col.append(&grid);
    stack.add_named(&gtk::ScrolledWindow::builder().child(&col).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build(), Some("pages"));
    {
        let w = win.clone();
        stack.add_named(&widgets::empty_with_button("paper-scan-symbolic", t("No pages yet"), Some(t("Scan a page with the camera to start a document.")), t("Scan document"), move || crate::ui::scanner::open(&w, None)), Some("empty"));
    }
    let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    bottom.set_margin_start(20);
    bottom.set_margin_end(20);
    bottom.set_margin_top(12);
    bottom.set_margin_bottom(12);
    {
        let w = win.clone();
        bottom.append(&widgets::secondary(t("Add pages"), Some("camera-photo-symbolic"), move |_| crate::ui::scanner::open(&w, None)));
    }
    let up = widgets::cta(t("Upload"), None, {
        let w = win.clone();
        move |_| upload_sheet(&w)
    });
    up.set_hexpand(true);
    bottom.append(&up);
    root.append(&bottom);

    let order: Rc<RefCell<Option<Vec<String>>>> = Rc::new(RefCell::new(None));
    let dragging: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let fill: Rc<dyn Fn()> = {
        let (win, grid, stack, page, bottom, save_pdf, discard, order, dragging) = (win.clone(), grid.clone(), stack.clone(), page.clone(), bottom.clone(), save_pdf.clone(), discard.clone(), order.clone(), dragging.clone());
        Rc::new(move || {
            let pages = session::pages();
            let shown: Vec<ScanPage> = match order.borrow().as_ref() {
                Some(ids) => ids.iter().filter_map(|id| pages.iter().find(|p| &p.id == id).cloned()).collect(),
                None => pages.clone(),
            };
            page.set_title(&p("{n} page", "{n} pages", pages.len() as i64, &[]));
            stack.set_visible_child_name(if pages.is_empty() { "empty" } else { "pages" });
            bottom.set_visible(!pages.is_empty());
            save_pdf.set_visible(!pages.is_empty());
            discard.set_visible(!pages.is_empty());
            while let Some(c) = grid.first_child() {
                grid.remove(&c);
            }
            for (i, pg) in shown.iter().enumerate() {
                let card = gtk::Overlay::new();
                card.add_css_class("page-card");
                if dragging.borrow().as_deref() == Some(pg.id.as_str()) {
                    card.add_css_class("lifted");
                }
                let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).can_shrink(true).build();
                pic.set_size_request(140, 194);
                card.set_child(Some(&pic));
                let blank = gtk::Label::builder().label(t("A very minimalist document? 🤔")).css_classes(["chip", "egg-chip"]).halign(gtk::Align::Center).valign(gtk::Align::Start).margin_top(8).visible(false).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).justify(gtk::Justification::Center).build();
                card.add_overlay(&blank);
                card.add_overlay(&gtk::Label::builder().label(format!("{:02}", i + 1)).css_classes(["chip", "chip-accent"]).halign(gtk::Align::Start).valign(gtk::Align::End).margin_start(8).margin_bottom(8).build());
                preview_into(&pic, pg.clone(), 600, Some(blank));
                let child = gtk::FlowBoxChild::new();
                child.set_child(Some(&card));
                let tap = gtk::GestureClick::new();
                let (w, id) = (win.clone(), pg.id.clone());
                tap.connect_released(move |_, _, _, _| page_edit(&w, &id));
                child.add_controller(tap);
                grid.insert(&child, -1);
            }
        })
    };
    fill();
    {
        let f2 = fill.clone();
        session::watch(&root, move || f2());
    }
    // Long-press and drag to reorder.
    let lifted = Rc::new(Cell::new(false));
    let lp = gtk::GestureLongPress::new();
    {
        let (grid, dragging, order, lifted, fill) = (grid.clone(), dragging.clone(), order.clone(), lifted.clone(), fill.clone());
        lp.connect_pressed(move |g, x, y| {
            if let Some(child) = grid.child_at_pos(x as i32, y as i32) {
                let ids: Vec<String> = session::pages().into_iter().map(|p| p.id).collect();
                *dragging.borrow_mut() = ids.get(child.index() as usize).cloned();
                *order.borrow_mut() = Some(ids);
                lifted.set(true);
                g.set_state(gtk::EventSequenceState::Claimed);
                fill();
            }
        });
    }
    grid.add_controller(lp);
    let drag = gtk::GestureDrag::new();
    {
        let (grid, dragging, order, lifted, fill) = (grid.clone(), dragging.clone(), order.clone(), lifted.clone(), fill.clone());
        drag.connect_drag_update(move |g, dx, dy| {
            if !lifted.get() {
                return;
            }
            g.set_state(gtk::EventSequenceState::Claimed);
            let Some((sx, sy)) = g.start_point() else { return };
            let Some(target) = grid.child_at_pos((sx + dx) as i32, (sy + dy) as i32) else { return };
            let to = target.index() as usize;
            let Some(id) = dragging.borrow().clone() else { return };
            let moved = {
                let mut o = order.borrow_mut();
                let Some(list) = o.as_mut() else { return };
                match list.iter().position(|x| *x == id) {
                    Some(from) if from != to && to < list.len() => {
                        let it = list.remove(from);
                        list.insert(to, it);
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
        let (dragging, order, lifted, fill) = (dragging.clone(), order.clone(), lifted.clone(), fill.clone());
        drag.connect_drag_end(move |_, _, _| {
            if !lifted.replace(false) {
                return;
            }
            dragging.borrow_mut().take();
            if let Some(o) = { let v = order.borrow_mut().take(); v } {
                session::reorder(&o);
            }
            fill();
        });
    }
    grid.add_controller(drag);
    {
        let w = win.clone();
        discard.connect_clicked(move |_| {
            let w2 = w.clone();
            widgets::confirm(&w, t("Discard this scan?"), Some(t("All pages of this scan are deleted from the phone.")), t("Discard scan"), true, move || {
                session::clear();
                w2.pop();
            });
        });
    }
    {
        let w = win.clone();
        save_pdf.connect_clicked(move |b| {
            // A PDF of the pages in Downloads/PaperCtrl, without uploading. The pages stay here.
            b.set_sensitive(false);
            let (w2, b2) = (w.clone(), b.clone());
            let q = prefs::quality(&prefs::load().pdf_quality);
            rt::spawn_local(async move {
                let r = rt::run(async move {
                    tokio::task::spawn_blocking(move || {
                        let dir = queue::new_staging_dir();
                        let pdf = dir.join("scan.pdf");
                        let r = session::write_pdf(&pdf, q).and_then(|_| crate::data::files::save_to_downloads(&pdf, &format!("Scan {}.pdf", timestamp())));
                        queue::discard_staging(&dir);
                        r
                    })
                    .await
                    .map_err(|e| anyhow::anyhow!("{e}"))
                    .and_then(|x| x)
                })
                .await;
                b2.set_sensitive(true);
                w2.toast(&match r {
                    Ok(name) => f("Saved in Downloads/PaperCtrl as {name}. Nothing was uploaded; the pages are still here.", &[("name", &name)]),
                    Err(_) => t("Couldn't save the PDF.").into(),
                });
            });
        });
    }
    win.push(&page);
}

/// Turns the pages into one PDF and queues it, with optional details.
pub fn upload_sheet(win: &Window) {
    let Some(server) = servers::active_server() else { return };
    let d = adw::Dialog::builder().title(t("Upload this document")).content_width(460).content_height(640).build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let pr = prefs::load();
    let details_on = Rc::new(Cell::new(false));
    let g = Group::new(None).with_footer(&f("The pages become one PDF ({quality} quality; change it in Settings). Paperless reads the text itself.", &[("quality", &prefs::quality_label(&pr.pdf_quality))]));
    let row = widgets::button_row(t("Details"), Some(t("Optional: title, date, correspondent, tags…")), Some("preferences-system-symbolic"), || {});
    let arrow = gtk::Image::from_icon_name("pan-down-symbolic");
    row.add_suffix(&arrow);
    g.add(&row);
    body.append(&g.root);
    let meta = Rc::new(RefCell::new(UploadMeta::default()));
    let ed = crate::ui::meta::editor(win, &server.id, meta.clone(), true);
    let rev = gtk::Revealer::builder().child(&ed).reveal_child(false).build();
    body.append(&rev);
    let btn = widgets::cta(t("Quick upload"), None, |_| {});
    btn.set_margin_start(20);
    btn.set_margin_end(20);
    btn.set_margin_top(12);
    btn.set_margin_bottom(16);
    body.append(&btn);
    {
        let (rev, details_on, arrow, btn, meta_l) = (rev.clone(), details_on.clone(), arrow.clone(), btn.clone(), meta.clone());
        row.connect_activated(move |r| {
            let on = !details_on.get();
            details_on.set(on);
            rev.set_reveal_child(on);
            arrow.set_icon_name(Some(if on { "pan-up-symbolic" } else { "pan-down-symbolic" }));
            r.set_subtitle(if on { t("Leave anything you don't know on Automatic") } else { t("Optional: title, date, correspondent, tags…") });
            widgets::set_label(&btn, if on && !meta_l.borrow().is_empty() { t("Upload with details") } else { t("Quick upload") });
        });
    }
    {
        let (w, d2, meta, details_on, sid) = (win.clone(), d.clone(), meta.clone(), details_on.clone(), server.id.clone());
        btn.connect_clicked(move |b| {
            b.set_sensitive(false);
            let m = if details_on.get() { meta.borrow().clone() } else { UploadMeta::default() };
            let q = prefs::quality(&prefs::load().pdf_quality);
            let (w2, d3, b2, sid) = (w.clone(), d2.clone(), b.clone(), sid.clone());
            rt::spawn_local(async move {
                let r = rt::run(async move {
                    tokio::task::spawn_blocking(move || {
                        let dir = queue::new_staging_dir();
                        let pdf = dir.join("scan.pdf");
                        let r = session::write_pdf(&pdf, q).and_then(|_| queue::enqueue(&sid, &pdf, &format!("Scan {}.pdf", timestamp()), "application/pdf", m).map(|_| ()));
                        queue::discard_staging(&dir);
                        r
                    })
                    .await
                    .map_err(|e| anyhow::anyhow!("{e}"))
                    .and_then(|x| x)
                })
                .await;
                b2.set_sensitive(true);
                match r {
                    Ok(()) => {
                        session::clear();
                        w2.toast(t("Added to the upload queue"));
                        d3.close();
                        w2.select_tab("scan");
                    }
                    Err(_) => w2.toast(t("Couldn't prepare the files for upload.")),
                }
            });
        });
    }
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&body).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    crate::ui::says::says(&d);
    d.present(Some(win.widget()));
}

/// Edits one page: drag its corners, rotate it, pick a filter, retake or delete it. Changes save as you go.
pub fn page_edit(win: &Window, id: &str) {
    let Some(start) = session::pages().into_iter().find(|p| p.id == id) else { return };
    let id = id.to_string();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let id_n = id.clone();
    let number = move || {
        let id = &id_n;
        let list = session::pages();
        let i = list.iter().position(|p| &p.id == id).map(|i| i + 1).unwrap_or(0);
        f("Page {n} of {total}", &[("n", &i), ("total", &list.len())])
    };
    let (page, header) = widgets::page(&number(), &root);
    let show_result = Rc::new(Cell::new(false));
    let toggle = widgets::icon_button("view-reveal-symbolic", t("Show result"), |_| {});
    header.pack_end(&toggle);
    let stage = gtk::Stack::builder().vhomogeneous(false).vexpand(true).margin_start(20).margin_end(20).margin_top(16).margin_bottom(16).build();
    root.append(&stage);
    stage.add_named(&widgets::loading(), Some("loading"));
    let photo_pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).can_shrink(true).build();
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&photo_pic));
    let area = gtk::DrawingArea::builder().hexpand(true).vexpand(true).build();
    overlay.add_overlay(&area);
    stage.add_named(&overlay, Some("crop"));
    let result_pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).can_shrink(true).build();
    stage.add_named(&result_pic, Some("result"));

    let photo: Rc<RefCell<Option<engine::Rgba>>> = Rc::new(RefCell::new(None));
    let corners: Rc<RefCell<[Corner; 4]>> = Rc::new(RefCell::new(start.corners()));
    let active: Rc<Cell<i32>> = Rc::new(Cell::new(-1));
    // Where the photo is drawn inside the area.
    let geom = {
        let (area, photo) = (area.clone(), photo.clone());
        move || -> Option<(f64, f64, f64, f64)> {
            let p = photo.borrow();
            let img = p.as_ref()?;
            let (bw, bh) = (area.width() as f64, area.height() as f64);
            let a = img.width as f64 / img.height as f64;
            let (w, h) = if bw / bh > a { (bh * a, bh) } else { (bw, bw / a) };
            Some(((bw - w) / 2.0, (bh - h) / 2.0, w, h))
        }
    };
    {
        let (corners, active, geom) = (corners.clone(), active.clone(), geom.clone());
        area.set_draw_func(move |_, cr, _, _| {
            let Some((ox, oy, w, h)) = geom() else { return };
            let c = *corners.borrow();
            cr.move_to(ox + c[0].x as f64 * w, oy + c[0].y as f64 * h);
            for p in &c[1..] {
                cr.line_to(ox + p.x as f64 * w, oy + p.y as f64 * h);
            }
            cr.close_path();
            cr.set_source_rgba(0.655, 0.545, 0.98, 0.15);
            let _ = cr.fill_preserve();
            cr.set_source_rgb(0.655, 0.545, 0.98);
            cr.set_line_width(2.5);
            let _ = cr.stroke();
            for (i, p) in c.iter().enumerate() {
                let (x, y) = (ox + p.x as f64 * w, oy + p.y as f64 * h);
                cr.set_source_rgb(1.0, 1.0, 1.0);
                cr.arc(x, y, 16.0, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
                cr.set_source_rgba(0.655, 0.545, 0.98, if i as i32 == active.get() { 1.0 } else { 0.85 });
                cr.arc(x, y, 14.0, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
            }
        });
    }
    let current = {
        let id = id.clone();
        move || session::pages().into_iter().find(|p| p.id == id)
    };
    let save = |pg: ScanPage| session::update(&pg);
    // Drag the corners.
    let drag = gtk::GestureDrag::new();
    let start_pt = Rc::new(Cell::new((0.0f32, 0.0f32)));
    {
        let (corners, active, geom, start_pt) = (corners.clone(), active.clone(), geom.clone(), start_pt.clone());
        drag.connect_drag_begin(move |_, x, y| {
            let Some((ox, oy, w, h)) = geom() else { return };
            let c = *corners.borrow();
            let best = c.iter().enumerate().map(|(i, p)| (i, ((ox + p.x as f64 * w - x).powi(2) + (oy + p.y as f64 * h - y).powi(2)).sqrt())).min_by(|a, b| a.1.total_cmp(&b.1));
            active.set(best.filter(|(_, d)| *d < 48.0).map(|(i, _)| i as i32).unwrap_or(-1));
            if active.get() >= 0 {
                let p = c[active.get() as usize];
                start_pt.set((p.x, p.y));
            }
        });
    }
    {
        let (corners, active, geom, start_pt, area) = (corners.clone(), active.clone(), geom.clone(), start_pt.clone(), area.clone());
        drag.connect_drag_update(move |g, dx, dy| {
            let i = active.get();
            if i < 0 {
                return;
            }
            g.set_state(gtk::EventSequenceState::Claimed);
            let Some((_, _, w, h)) = geom() else { return };
            let (sx, sy) = start_pt.get();
            corners.borrow_mut()[i as usize] = Corner { x: (sx + (dx / w) as f32).clamp(0.0, 1.0), y: (sy + (dy / h) as f32).clamp(0.0, 1.0) };
            area.queue_draw();
        });
    }
    {
        let (corners, active, current) = (corners.clone(), active.clone(), current.clone());
        drag.connect_drag_end(move |_, _, _| {
            if active.replace(-1) >= 0 {
                if let Some(mut pg) = current() {
                    pg.set_corners(&corners.borrow());
                    save(pg);
                }
            }
        });
    }
    area.add_controller(drag);

    let load_photo = {
        let (photo, photo_pic, stage, area, id) = (photo.clone(), photo_pic.clone(), stage.clone(), area.clone(), id.clone());
        move || {
            let (photo, photo_pic, stage, area, id) = (photo.clone(), photo_pic.clone(), stage.clone(), area.clone(), id.clone());
            rt::spawn_local(async move {
                let r = rt::run(async move { tokio::task::spawn_blocking(move || session::decode_photo(&id, 1600).ok()).await.ok().flatten() }).await;
                if let Some(img) = r {
                    photo_pic.set_paintable(Some(&crate::pdf::texture(&img)));
                    photo.replace(Some(img));
                    if stage.visible_child_name().as_deref() == Some("loading") {
                        stage.set_visible_child_name("crop");
                    }
                    area.queue_draw();
                }
            });
        }
    };
    load_photo();
    let show = {
        let (stage, show_result, result_pic, current, toggle) = (stage.clone(), show_result.clone(), result_pic.clone(), current.clone(), toggle.clone());
        move || {
            toggle.set_icon_name(if show_result.get() { "view-conceal-symbolic" } else { "view-reveal-symbolic" });
            toggle.set_tooltip_text(Some(if show_result.get() { t("Show corners") } else { t("Show result") }));
            if show_result.get() {
                stage.set_visible_child_name("result");
                if let Some(pg) = current() {
                    preview_into(&result_pic, pg, 1400, None);
                }
            } else if stage.child_by_name("crop").is_some() {
                stage.set_visible_child_name("crop");
            }
        }
    };
    {
        let (s, show) = (show_result.clone(), show.clone());
        toggle.connect_clicked(move |_| {
            s.set(!s.get());
            show();
        });
    }
    // Filters.
    let filters = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    filters.add_css_class("filter-chips");
    filters.set_margin_start(12);
    filters.set_margin_end(12);
    root.append(&gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&filters).build());
    let draw_filters: Rc<dyn Fn()> = {
        let (filters, current) = (filters.clone(), current.clone());
        let me: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let f: Rc<dyn Fn()> = {
            let me = me.clone();
            Rc::new(move || {
                widgets::clear_box(&filters);
                let Some(pg) = current() else { return };
                for fl in ScanFilter::ALL {
                    let b = gtk::ToggleButton::builder().label(filter_label(fl)).active(pg.filter() == fl).build();
                    let (pg2, again) = (pg.clone(), me.clone());
                    b.connect_clicked(move |_| {
                        let mut p = pg2.clone();
                        p.filter = fl.name().into();
                        save(p);
                        // Remember the last filter for new pages.
                        prefs::update(|x| x.scan_filter = fl.name().into());
                        let a_now = again.borrow().clone();
                        if let Some(a) = a_now {
                            a();
                        }
                    });
                    filters.append(&b);
                }
                let all = gtk::Button::builder().label(t("Use for all pages")).css_classes(["flat"]).build();
                let f2 = pg.filter();
                all.connect_clicked(move |_| session::apply_filter_to_all(f2));
                filters.append(&all);
            })
        };
        me.replace(Some(f.clone()));
        f
    };
    draw_filters();
    // Tools.
    let tools = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    tools.set_margin_start(8);
    tools.set_margin_end(8);
    tools.set_margin_top(8);
    tools.set_margin_bottom(8);
    root.append(&gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&tools).build());
    let tool = |icon: &str, label: &str, danger: bool, f: Box<dyn Fn()>| {
        let b = gtk::Button::builder().css_classes(["flat", "page-tool"]).build();
        let c = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let i = gtk::Image::from_icon_name(icon);
        i.add_css_class(if danger { "error-text" } else { "accent-text" });
        c.append(&i);
        c.append(&gtk::Label::builder().label(label).css_classes(["caption"]).build());
        if danger {
            b.add_css_class("error-text");
        }
        b.set_child(Some(&c));
        b.connect_clicked(move |_| f());
        tools.append(&b);
    };
    {
        let c = current.clone();
        tool("object-rotate-left-symbolic", t("Left"), false, Box::new(move || {
            if let Some(mut p) = c() {
                p.rotation = (p.rotation + 270) % 360;
                save(p);
            }
        }));
    }
    {
        let c = current.clone();
        tool("object-rotate-right-symbolic", t("Right"), false, Box::new(move || {
            if let Some(mut p) = c() {
                p.rotation = (p.rotation + 90) % 360;
                save(p);
            }
        }));
    }
    {
        let (c, photo, corners, area) = (current.clone(), photo.clone(), corners.clone(), area.clone());
        tool("edit-find-symbolic", t("Detect"), false, Box::new(move || {
            let Some(img) = photo.borrow().clone() else { return };
            let found = engine::detect_rgba(&img).unwrap_or(engine::FULL_PAGE);
            *corners.borrow_mut() = found;
            area.queue_draw();
            if let Some(mut p) = c() {
                p.set_corners(&found);
                save(p);
            }
        }));
    }
    {
        let (c, corners, area) = (current.clone(), corners.clone(), area.clone());
        tool("zoom-fit-best-symbolic", t("Full photo"), false, Box::new(move || {
            *corners.borrow_mut() = engine::FULL_PAGE;
            area.queue_draw();
            if let Some(mut p) = c() {
                p.set_corners(&engine::FULL_PAGE);
                save(p);
            }
        }));
    }
    {
        let (w, id) = (win.clone(), id.clone());
        tool("camera-photo-symbolic", t("Retake"), false, Box::new(move || crate::ui::scanner::open(&w, Some(id.clone()))));
    }
    {
        let (w, id) = (win.clone(), id.clone());
        tool("user-trash-symbolic", t("Delete"), true, Box::new(move || {
            let (w2, id) = (w.clone(), id.clone());
            widgets::confirm(&w, t("Delete this page?"), Some(t("The page is removed from this scan.")), t("Delete"), true, move || {
                session::remove(&id);
                w2.pop();
            });
        }));
    }
    // Follow changes (a retake, a filter for all pages).
    {
        let (page2, number, draw_filters, show, load_photo, corners, area, current, last_version) = (page.clone(), number.clone(), draw_filters.clone(), show.clone(), load_photo.clone(), corners.clone(), area.clone(), current.clone(), Rc::new(Cell::new(start.version)));
        let w = win.clone();
        session::watch(&root, move || {
            let Some(pg) = current() else {
                if page2.parent().is_some() && w.nav().visible_page().as_ref() == Some(&page2) {
                    w.pop();
                }
                return;
            };
            page2.set_title(&number());
            if pg.version != last_version.get() {
                last_version.set(pg.version);
                *corners.borrow_mut() = pg.corners();
                area.queue_draw();
                draw_filters();
                show();
                load_photo();
            }
        });
    }
    win.push(&page);
}

pub fn filter_label(f: ScanFilter) -> &'static str {
    t(match f {
        ScanFilter::Original => "Original",
        ScanFilter::Enhanced => "Enhanced",
        ScanFilter::Grey => "Greyscale",
        ScanFilter::BlackWhite => "Black & white",
    })
}

trait Margins {
    fn tap_margins(self) -> Self;
}
impl Margins for gtk::Label {
    fn tap_margins(self) -> Self {
        self.set_margin_start(20);
        self.set_margin_end(20);
        self.set_margin_top(4);
        self
    }
}
