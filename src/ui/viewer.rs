// SPDX-License-Identifier: GPL-3.0-only
//! Shows a downloaded document (DocumentViewer.kt): PDFs page by page with poppler (pinch or double-tap
//! to zoom, the page number, a grid of all pages), images with zoom, plain text, anything else through
//! "Open with…".

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::data::files::LocalFile;
use crate::i18n::t;
use crate::pdf::Pdf;
use crate::rt;
use crate::ui::widgets;
use crate::ui::window::Window;

/// "Open with…": the phone's app chooser for the file.
pub fn open_with(win: &Window, file: &LocalFile) {
    match crate::data::files::shareable(file) {
        Ok(p) => {
            crate::ui::lock::expect_return();
            let l = gtk::FileLauncher::new(Some(&gtk::gio::File::for_path(p)));
            l.set_always_ask(true);
            let w = win.clone();
            l.launch(Some(win.widget()), gtk::gio::Cancellable::NONE, move |r| {
                if r.is_err() {
                    w.toast(t("No app found to open this link"));
                }
            });
        }
        Err(e) => win.toast(&crate::api::humanize(&e)),
    }
}

pub fn viewer(win: &Window, file: &LocalFile) -> gtk::Widget {
    if file.mime == "application/pdf" {
        return pdf_viewer(win, file);
    }
    if file.mime.starts_with("image/") {
        return image_viewer(file);
    }
    if file.mime.starts_with("text/") {
        let text = std::fs::read(&file.path).map(|b| String::from_utf8_lossy(&b[..b.len().min(500_000)]).to_string()).unwrap_or_default();
        let tv = gtk::TextView::builder().editable(false).wrap_mode(gtk::WrapMode::WordChar).left_margin(16).right_margin(16).top_margin(16).bottom_margin(16).build();
        tv.buffer().set_text(&text);
        return gtk::ScrolledWindow::builder().child(&tv).vexpand(true).build().upcast();
    }
    let (w, f) = (win.clone(), file.clone());
    let s = widgets::empty_with_button("x-office-document-symbolic", t("PaperCtrl can't show this kind of file."), None, t("Open with…"), move || open_with(&w, &f));
    s.upcast()
}

fn image_viewer(file: &LocalFile) -> gtk::Widget {
    let pic = gtk::Picture::for_filename(&file.path);
    pic.set_content_fit(gtk::ContentFit::Contain);
    pic.set_can_shrink(true);
    let sc = gtk::ScrolledWindow::builder().child(&pic).vexpand(true).hexpand(true).build();
    let zoom = Rc::new(Cell::new(1.0f64));
    let apply = {
        let (pic, sc, zoom) = (pic.clone(), sc.clone(), zoom.clone());
        move |z: f64| {
            let z = z.clamp(1.0, 6.0);
            zoom.set(z);
            let w = (sc.width() as f64 * z) as i32;
            let h = (sc.height() as f64 * z) as i32;
            pic.set_size_request(if z > 1.0 { w } else { -1 }, if z > 1.0 { h } else { -1 });
        }
    };
    let pinch = gtk::GestureZoom::new();
    let start = Rc::new(Cell::new(1.0));
    {
        let (start, zoom) = (start.clone(), zoom.clone());
        pinch.connect_begin(move |_, _| start.set(zoom.get()));
    }
    {
        let (start, apply) = (start.clone(), apply.clone());
        pinch.connect_scale_changed(move |_, s| apply(start.get() * s));
    }
    sc.add_controller(pinch);
    let dbl = gtk::GestureClick::new();
    {
        let (zoom, apply) = (zoom.clone(), apply.clone());
        dbl.connect_pressed(move |_, n, _, _| {
            if n == 2 {
                apply(if zoom.get() > 1.0 { 1.0 } else { 2.5 });
            }
        });
    }
    sc.add_controller(dbl);
    sc.upcast()
}

struct PageSlot {
    frame: gtk::Box,
    pic: gtk::Picture,
    rendered_at: Cell<i32>,
    busy: Cell<bool>,
}

/// PDF pages drawn with poppler, a few at a time: at the screen's width while you read, and sharper
/// while you're zoomed in.
fn pdf_viewer(win: &Window, file: &LocalFile) -> gtk::Widget {
    let root = gtk::Overlay::new();
    root.set_vexpand(true);
    root.add_css_class("pdf-viewer");
    let stack = gtk::Stack::new();
    root.set_child(Some(&stack));
    stack.add_named(&widgets::loading(), Some("loading"));
    let path = file.path.clone();
    let (win2, root2, stack2) = (win.clone(), root.clone(), stack.clone());
    rt::spawn_local(async move {
        let Some(pdf) = Pdf::open(path).await else {
            stack2.add_named(&widgets::empty("x-office-document-symbolic", t("Couldn't open the PDF."), None), Some("failed"));
            stack2.set_visible_child_name("failed");
            return;
        };
        let pages = gtk::Box::new(gtk::Orientation::Vertical, 8);
        pages.set_margin_top(8);
        pages.set_margin_bottom(8);
        let sc = gtk::ScrolledWindow::builder().child(&pages).vexpand(true).hexpand(true).build();
        stack2.add_named(&sc, Some("pages"));
        stack2.set_visible_child_name("pages");
        let zoom = Rc::new(Cell::new(1.0f64));
        let slots: Rc<Vec<PageSlot>> = Rc::new(
            (0..pdf.pages)
                .map(|_| {
                    let frame = gtk::Box::builder().css_classes(["pdf-page"]).halign(gtk::Align::Center).build();
                    let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Fill).can_shrink(true).build();
                    frame.append(&pic);
                    pages.append(&frame);
                    PageSlot { frame, pic, rendered_at: Cell::new(0), busy: Cell::new(false) }
                })
                .collect(),
        );
        let counter = gtk::Label::builder().css_classes(["page-counter"]).halign(gtk::Align::End).valign(gtk::Align::Start).margin_top(10).margin_end(10).build();
        root2.add_overlay(&counter);
        // Sizes every page to the width (times the zoom), then draws the ones near the screen.
        let layout = {
            let (pdf, slots, sc, zoom, counter) = (pdf.clone(), slots.clone(), sc.clone(), zoom.clone(), counter.clone());
            Rc::new(move || {
                let width = ((sc.width() - 16).max(100) as f64 * zoom.get()) as i32;
                for (i, s) in slots.iter().enumerate() {
                    let (pw, ph) = pdf.sizes[i];
                    let h = (width as f64 * ph / pw.max(1.0)) as i32;
                    s.frame.set_size_request(width, h);
                    s.pic.set_size_request(width, h);
                }
                let adj = sc.vadjustment();
                let (top, bottom) = (adj.value(), adj.value() + adj.page_size());
                let mut first_visible = None;
                for (i, s) in slots.iter().enumerate() {
                    let Some(b) = s.frame.compute_bounds(&sc.child().expect("child")) else { continue };
                    let (y0, y1) = (b.y() as f64, (b.y() + b.height()) as f64);
                    if y1 >= top && y0 <= bottom && first_visible.is_none() {
                        first_visible = Some(i);
                    }
                    let near = y1 >= top - adj.page_size() && y0 <= bottom + adj.page_size();
                    // Drawn at the screen's width, or twice that (at most 2400 px) while zoomed in.
                    let want = if zoom.get() > 1.0 { ((sc.width() as f64) * 2.0).min(2400.0) as i32 } else { sc.width().clamp(100, 2400) };
                    if near && s.rendered_at.get() != want && !s.busy.get() {
                        s.busy.set(true);
                        let (pdf, pic, slot_at) = (pdf.clone(), s.pic.clone(), want);
                        let slots2 = slots.clone();
                        glib::spawn_future_local(async move {
                            if let Some(r) = pdf.render(i, slot_at, 0).await {
                                pic.set_paintable(Some(&r.texture()));
                            }
                            slots2[i].rendered_at.set(slot_at);
                            slots2[i].busy.set(false);
                        });
                    } else if !near && s.rendered_at.get() != 0 && !s.busy.get() {
                        // Far away: the picture goes, to keep memory low.
                        s.pic.set_paintable(gtk::gdk::Paintable::NONE);
                        s.rendered_at.set(0);
                    }
                }
                counter.set_label(&format!("{} / {}", first_visible.unwrap_or(0) + 1, pdf.pages));
            })
        };
        {
            let l = layout.clone();
            sc.vadjustment().connect_value_changed(move |_| l());
        }
        {
            let l = layout.clone();
            sc.connect_realize(move |_| {
                let l = l.clone();
                glib::idle_add_local_once(move || l());
            });
        }
        {
            let l = layout.clone();
            let last_w = Rc::new(Cell::new(0));
            let sc2 = sc.clone();
            glib::timeout_add_local(std::time::Duration::from_millis(300), move || {
                if !sc2.is_mapped() && sc2.root().is_none() {
                    return glib::ControlFlow::Break;
                }
                if sc2.width() != last_w.get() {
                    last_w.set(sc2.width());
                    l();
                }
                glib::ControlFlow::Continue
            });
        }
        // Pinch to zoom; double-tap toggles 2×.
        let pinch = gtk::GestureZoom::new();
        let start = Rc::new(Cell::new(1.0));
        {
            let (start, zoom) = (start.clone(), zoom.clone());
            pinch.connect_begin(move |_, _| start.set(zoom.get()));
        }
        {
            let (start, zoom, l) = (start.clone(), zoom.clone(), layout.clone());
            pinch.connect_scale_changed(move |_, s| {
                zoom.set((start.get() * s).clamp(1.0, 5.0));
                l();
            });
        }
        sc.add_controller(pinch);
        let dbl = gtk::GestureClick::new();
        {
            let (zoom, l) = (zoom.clone(), layout.clone());
            dbl.connect_pressed(move |_, n, _, _| {
                if n == 2 {
                    zoom.set(if zoom.get() > 1.0 { 1.0 } else { 2.0 });
                    l();
                }
            });
        }
        sc.add_controller(dbl);
        if pdf.pages > 1 {
            let grid_btn = gtk::Button::builder().icon_name("view-grid-symbolic").tooltip_text(t("All pages")).css_classes(["circular", "osd", "fab"]).halign(gtk::Align::End).valign(gtk::Align::End).margin_end(20).margin_bottom(16).build();
            let (w, pdf2, sc2, slots2) = (win2.clone(), pdf.clone(), sc.clone(), slots.clone());
            grid_btn.connect_clicked(move |_| {
                let (sc3, slots3) = (sc2.clone(), slots2.clone());
                page_grid(&w, &pdf2, move |i| {
                    if let Some(b) = slots3[i].frame.compute_bounds(&sc3.child().expect("child")) {
                        sc3.vadjustment().set_value(b.y() as f64);
                    }
                });
            });
            root2.add_overlay(&grid_btn);
        }
        let _ = RefCell::new(());
    });
    root.upcast()
}

/// Every page small, to jump to one.
fn page_grid(win: &Window, pdf: &Pdf, on: impl Fn(usize) + 'static) {
    let d = adw::Dialog::builder().title(t("All pages")).content_width(460).content_height(640).build();
    let fl = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).homogeneous(true).min_children_per_line(3).max_children_per_line(5).column_spacing(10).row_spacing(10).margin_start(20).margin_end(20).margin_bottom(16).build();
    let on = Rc::new(on);
    for i in 0..pdf.pages {
        let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let (pw, ph) = pdf.sizes[i];
        let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).css_classes(["pdf-page"]).build();
        pic.set_size_request(100, (100.0 * ph / pw.max(1.0)) as i32);
        col.append(&pic);
        col.append(&gtk::Label::builder().label((i + 1).to_string()).css_classes(["caption"]).build());
        let b = gtk::Button::builder().child(&col).css_classes(["flat"]).build();
        let (d2, on) = (d.clone(), on.clone());
        b.connect_clicked(move |_| {
            d2.close();
            on(i);
        });
        fl.insert(&b, -1);
        let (pdf, pic) = (pdf.clone(), pic.clone());
        glib::spawn_future_local(async move {
            if let Some(r) = pdf.render(i, 300, 0).await {
                pic.set_paintable(Some(&r.texture()));
            }
        });
    }
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&gtk::ScrolledWindow::builder().child(&fl).vexpand(true).build()));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
}
