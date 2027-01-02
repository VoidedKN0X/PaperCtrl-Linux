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
    let open_elsewhere = || {
        let (w, f) = (win.clone(), file.clone());
        move || open_with(&w, &f)
    };
    if file.mime.starts_with("image/") {
        if crate::picsize::file_jpeg_xl(&file.path) {
            return widgets::empty_with_button("image-x-generic-symbolic", t("JPEG XL pictures can't be shown"), Some(t("Another app may be able to open it.")), t("Open with…"), open_elsewhere()).upcast();
        }
        if crate::pdf::too_large(&file.path) {
            return widgets::empty_with_button("image-x-generic-symbolic", t("This picture is too large to show"), Some(t("Another app may be able to open it.")), t("Open with…"), open_elsewhere()).upcast();
        }
        if crate::picsize::file_opens(&file.path, crate::picsize::OWN) {
            return image_viewer(win, file);
        }
    }
    if file.mime.starts_with("text/") {
        let text = std::fs::read(&file.path).map(|b| String::from_utf8_lossy(&b[..b.len().min(500_000)]).to_string()).unwrap_or_default();
        let tv = gtk::TextView::builder().editable(false).wrap_mode(gtk::WrapMode::WordChar).left_margin(16).right_margin(16).top_margin(16).bottom_margin(16).build();
        tv.buffer().set_text(&text);
        return gtk::ScrolledWindow::builder().child(&tv).vexpand(true).build().upcast();
    }
    cant_show(win, file)
}

fn cant_show(win: &Window, file: &LocalFile) -> gtk::Widget {
    let (w, f) = (win.clone(), file.clone());
    widgets::empty_with_button("x-office-document-symbolic", t("PaperCtrl can't show this kind of file."), None, t("Open with…"), move || open_with(&w, &f)).upcast()
}

/// A picture; one that is damaged, or of a kind that can't be read here, gets the sentence instead.
fn image_viewer(win: &Window, file: &LocalFile) -> gtk::Widget {
    // Read beside the window: a large one takes seconds.
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    stack.add_named(&widgets::loading(), Some("loading"));
    // PNG and TIFF by GTK itself, for all their colours; the others like the pictures to upload, because GTK doesn't
    // turn a photo the way it was taken.
    let gtk_first = matches!(file.mime.as_str(), "image/png" | "image/tiff");
    let (win, file, stack2) = (win.clone(), file.clone(), stack.clone());
    rt::spawn_local(async move {
        let path = file.path.clone();
        let read = move || {
            let by_gtk = || gtk::gdk::Texture::from_filename(&path).ok();
            let own = || crate::pdf::decode(&path, Some(6000)).ok().map(|i| crate::pdf::texture(&i));
            if gtk_first { by_gtk().or_else(own) } else { own().or_else(by_gtk) }
        };
        let page = match rt::run(async move { tokio::task::spawn_blocking(read).await.ok().flatten() }).await {
            Some(tex) => zoomable(&gtk::Picture::for_paintable(&tex)),
            None => cant_show(&win, &file),
        };
        stack2.add_named(&page, Some("page"));
        stack2.set_visible_child_name("page");
    });
    stack.upcast()
}

fn zoomable(pic: &gtk::Picture) -> gtk::Widget {
    pic.set_content_fit(gtk::ContentFit::Contain);
    pic.set_can_shrink(true);
    let zoom = Rc::new(Cell::new(1.0f64));
    let scroller = gtk::ScrolledWindow::builder().child(pic).hexpand(true).vexpand(true).build();
    // (Weak: the scroller holds the gestures.)
    let size = {
        let (pic, sc) = (pic.downgrade(), scroller.downgrade());
        // `at`: what comes to the middle, as a part of the width and of the height; else what is there now stays there.
        move |z: f64, at: Option<(f64, f64)>| {
            if let (Some(pic), Some(sc)) = (pic.upgrade(), sc.upgrade()) {
                // (Before the page is laid out again: a place that is set during or after that isn't shown.)
                for (adj, at) in [(sc.hadjustment(), at.map(|a| a.0)), (sc.vadjustment(), at.map(|a| a.1))] {
                    let page = adj.page_size();
                    let part = at.unwrap_or((adj.value() + page / 2.0) / adj.upper().max(1.0));
                    adj.set_upper(page * z);
                    adj.set_value(part * page * z - page / 2.0);
                }
                pic.set_size_request((sc.width() as f64 * z) as i32, (sc.height() as f64 * z) as i32);
            }
        }
    };
    let pinch = gtk::GestureZoom::new();
    let base = Rc::new(Cell::new(1.0));
    {
        let (base, zoom) = (base.clone(), zoom.clone());
        pinch.connect_begin(move |_, _| base.set(zoom.get()));
    }
    {
        let (zoom, size) = (zoom.clone(), size.clone());
        pinch.connect_scale_changed(move |_, s| {
            let z = (base.get() * s).clamp(1.0, 6.0);
            zoom.set(z);
            size(z, None);
        });
    }
    scroller.add_controller(pinch);
    let dbl = gtk::GestureClick::new();
    {
        let (pic, zoom, sc) = (pic.downgrade(), zoom.clone(), scroller.downgrade());
        dbl.connect_pressed(move |_, n, x, y| {
            if n != 2 {
                return;
            }
            if zoom.get() > 1.05 {
                zoom.set(1.0);
                if let Some(pic) = pic.upgrade() {
                    pic.set_size_request(-1, -1);
                }
            } else {
                zoom.set(2.5);
                size(2.5, sc.upgrade().map(|sc| (x / sc.width().max(1) as f64, y / sc.height().max(1) as f64)));
            }
        });
    }
    scroller.add_controller(dbl);
    scroller.upcast()
}

struct PageSlot {
    frame: gtk::Box,
    pic: gtk::Picture,
    rendered_at: Cell<i32>,
    busy: Cell<bool>,
}

/// Above, between and below the pages; it doesn't grow with the zoom.
const GAP: f64 = 8.0;

fn page_width(window: i32, zoom: f64) -> i32 {
    ((window - 16).max(100) as f64 * zoom) as i32
}

fn page_height(width: i32, (pw, ph): (f64, f64)) -> i32 {
    (width as f64 * ph / pw.max(1.0)) as i32
}

/// Where the point `y` of pages `old` wide is when they are `new` wide, and the height of all of them.
fn place(sizes: &[(f64, f64)], old: i32, new: i32, y: f64) -> (f64, f64) {
    let (mut was, mut now, mut at) = (GAP, GAP, None);
    for s in sizes {
        let (h0, h1) = (page_height(old, *s) as f64, page_height(new, *s) as f64);
        // (In the gap below a page: its end.)
        if at.is_none() && y < was + h0 + GAP {
            at = Some(now + ((y - was) / h0.max(1.0)).clamp(0.0, 1.0) * h1);
        }
        was += h0 + GAP;
        now += h1 + GAP;
    }
    (at.unwrap_or(now), now)
}

/// PDF pages drawn with poppler, a few at a time: at the screen's width while you read, and sharper
/// while you're zoomed in.
fn pdf_viewer(win: &Window, file: &LocalFile) -> gtk::Widget {
    let root = gtk::Overlay::new();
    root.set_vexpand(true);
    root.add_css_class("pdf-viewer");
    let stack = gtk::Stack::builder().vhomogeneous(false).build();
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
        let pages = gtk::Box::new(gtk::Orientation::Vertical, GAP as i32);
        pages.set_margin_top(GAP as i32);
        pages.set_margin_bottom(GAP as i32);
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
            // (Weak: the scroller's own handlers hold this.)
            let (pdf, slots, sc, zoom, counter) = (pdf.clone(), slots.clone(), sc.downgrade(), zoom.clone(), counter.clone());
            Rc::new(move || {
                let Some(sc) = sc.upgrade() else { return };
                let width = page_width(sc.width(), zoom.get());
                for (i, s) in slots.iter().enumerate() {
                    let h = page_height(width, pdf.sizes[i]);
                    s.frame.set_size_request(width, h);
                    s.pic.set_size_request(width, h);
                }
                let adj = sc.vadjustment();
                let (top, bottom) = (adj.value(), adj.value() + adj.page_size());
                // (The page in the middle: counted from the top, the end would say 119 of 120. At the very top it is the first
                // one and at the very end the last one, also when several fit on the screen.)
                let (middle, mut shown) = ((top + bottom) / 2.0, 0);
                // (Worked out: a page's own place is counted from what is in view, and is the old one right after a zoom.)
                let mut next = GAP;
                for (i, s) in slots.iter().enumerate() {
                    let (y0, y1) = (next, next + page_height(width, pdf.sizes[i]) as f64);
                    next = y1 + GAP;
                    if y0 <= middle {
                        shown = i;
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
                if top < adj.lower() + 1.0 {
                    shown = 0;
                } else if bottom > adj.upper() - 1.0 {
                    shown = slots.len().saturating_sub(1);
                }
                counter.set_label(&format!("{} / {}", shown + 1, pdf.pages));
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
        // Pages that were `old` wide become `new` wide. `at`: the tapped point, which comes to the middle; else
        // what is there stays there.
        let resize = {
            let (pdf, sc) = (pdf.clone(), sc.downgrade());
            move |old: i32, new: i32, at: Option<(f64, f64)>| {
                let Some(sc) = sc.upgrade() else { return };
                let (across, down) = (sc.hadjustment(), sc.vadjustment());
                let (vw, vh) = (across.page_size(), down.page_size());
                let (x, y) = at.unwrap_or((vw / 2.0, vh / 2.0));
                // (Before the pages are laid out again: a place that is set during or after that isn't shown.)
                // A page is in the middle while it is narrower than the window.
                let left = |w: i32| ((vw - w as f64) / 2.0).max(0.0);
                let part = (across.value() + x - left(old)) / old as f64;
                across.set_upper(vw.max(new as f64));
                across.set_value(left(new) + part * new as f64 - vw / 2.0);
                let (y, all) = place(&pdf.sizes, old, new, down.value() + y);
                down.set_upper(vh.max(all));
                down.set_value(y - vh / 2.0);
            }
        };
        {
            let (l, zoom, resize) = (layout.clone(), zoom.clone(), resize.clone());
            let last_w = Rc::new(Cell::new(0));
            let sc2 = sc.downgrade();
            // (A page's width of the scroller is the window's; what follows waits until this layout is done.)
            sc.hadjustment().connect_page_size_notify(move |_| {
                let (l, zoom, resize, last_w, sc2) = (l.clone(), zoom.clone(), resize.clone(), last_w.clone(), sc2.clone());
                glib::idle_add_local_once(move || {
                    let Some(sc) = sc2.upgrade() else { return };
                    let (old, new) = (last_w.replace(sc.width()), sc.width());
                    if old != new {
                        // (Turned, or a wider window: the same page stays in view.)
                        if old > 0 {
                            resize(page_width(old, zoom.get()), page_width(new, zoom.get()), None);
                        }
                        l();
                    }
                });
            });
        }
        // Pinch to zoom; double-tap toggles 2×.
        let to = {
            let (zoom, l, sc) = (zoom.clone(), layout.clone(), sc.downgrade());
            move |z: f64, at: Option<(f64, f64)>| {
                let Some(window) = sc.upgrade().map(|sc| sc.width()) else { return };
                resize(page_width(window, zoom.replace(z)), page_width(window, z), at);
                l();
            }
        };
        let pinch = gtk::GestureZoom::new();
        let start = Rc::new(Cell::new(1.0));
        {
            let (start, zoom) = (start.clone(), zoom.clone());
            pinch.connect_begin(move |_, _| start.set(zoom.get()));
        }
        {
            let (start, to) = (start.clone(), to.clone());
            pinch.connect_scale_changed(move |_, s| to((start.get() * s).clamp(1.0, 5.0), None));
        }
        sc.add_controller(pinch);
        let dbl = gtk::GestureClick::new();
        {
            let zoom = zoom.clone();
            dbl.connect_pressed(move |_, n, x, y| {
                if n == 2 {
                    to(if zoom.get() > 1.0 { 1.0 } else { 2.0 }, Some((x, y)));
                }
            });
        }
        sc.add_controller(dbl);
        if pdf.pages > 1 {
            let grid_btn = gtk::Button::builder().icon_name("view-grid-symbolic").tooltip_text(t("All pages")).css_classes(["circular", "osd", "fab"]).halign(gtk::Align::End).valign(gtk::Align::End).margin_end(20).margin_bottom(16).build();
            let (w, pdf2, sc2, zoom) = (win2.clone(), pdf.clone(), sc.clone(), zoom.clone());
            grid_btn.connect_clicked(move |_| {
                let (pdf, sc, zoom) = (pdf2.clone(), sc2.clone(), zoom.clone());
                page_grid(&w, &pdf2, move |i| {
                    let width = page_width(sc.width(), zoom.get());
                    sc.vadjustment().set_value(place(&pdf.sizes[..i], width, width, f64::MAX).1);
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
    // One page at a time is drawn, and not those that are scrolled past before their turn.
    static ONE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let d = adw::Dialog::builder().title(t("All pages")).content_width(460).content_height(640).build();
    let names: Vec<String> = (1..=pdf.pages).map(|n| n.to_string()).collect();
    let model = gtk::StringList::new(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let factory = gtk::SignalListItemFactory::new();
    let (d2, on) = (d.downgrade(), Rc::new(on));
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        item.set_activatable(false);
        item.set_focusable(false);
        // (The sheet gives the size, the picture lies on it: a row stays as high when its pictures come.)
        let sheet = gtk::Overlay::builder().child(&gtk::Box::builder().css_classes(["pdf-page"]).build()).halign(gtk::Align::Center).valign(gtk::Align::Center).vexpand(true).build();
        sheet.add_overlay(&gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).build());
        let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        col.append(&sheet);
        col.append(&gtk::Label::builder().css_classes(["caption"]).build());
        let b = gtk::Button::builder().child(&col).css_classes(["flat"]).build();
        let (d, on, of) = (d2.clone(), on.clone(), item.downgrade());
        b.connect_clicked(move |_| {
            let Some(i) = of.upgrade().map(|item| item.position()) else { return };
            if let Some(d) = d.upgrade() {
                d.close();
            }
            on(i as usize);
        });
        item.set_child(Some(&b));
    });
    let parts = |item: &glib::Object| {
        let item = item.downcast_ref::<gtk::ListItem>()?;
        let col = item.child().and_downcast::<gtk::Button>()?.child()?;
        let sheet = col.first_child().and_downcast::<gtk::Overlay>()?;
        Some((item.position() as usize, sheet.child()?, sheet.last_child().and_downcast::<gtk::Picture>()?, col.last_child().and_downcast::<gtk::Label>()?))
    };
    let pdf2 = pdf.clone();
    factory.connect_bind(move |_, item| {
        let Some((i, sheet, pic, label)) = parts(item) else { return };
        sheet.set_size_request(100, page_height(100, pdf2.sizes[i]));
        let name = (i + 1).to_string();
        label.set_label(&name);
        // The name says which page the picture waits for.
        pic.set_widget_name(&name);
        let (pdf, pic) = (pdf2.clone(), pic.downgrade());
        glib::spawn_future_local(async move {
            let still = || pic.upgrade().filter(|p| p.widget_name() == name);
            let Ok(_turn) = ONE.acquire().await else { return };
            if still().is_none() {
                return;
            }
            if let (Some(r), Some(pic)) = (pdf.render(i, 300, 0).await, still()) {
                pic.set_paintable(Some(&r.texture()));
            }
        });
    });
    factory.connect_unbind(move |_, item| {
        if let Some((_, _, pic, _)) = parts(item) {
            pic.set_widget_name("");
            pic.set_paintable(gtk::gdk::Paintable::NONE);
        }
    });
    let grid = gtk::GridView::builder().model(&gtk::NoSelection::new(Some(model))).factory(&factory).min_columns(3).max_columns(5).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&gtk::ScrolledWindow::builder().child(&grid).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build()));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zoom_keeps_the_place_on_a_late_page() {
        let sizes = vec![(100.0, 150.0); 120];
        // Page 115, a quarter down: 114 pages with their gaps are above it, the gaps as large as before.
        let at = |w: f64| 8.0 + 114.0 * (w * 1.5 + 8.0) + 0.25 * w * 1.5;
        assert_eq!(place(&sizes, 400, 800, at(400.0)), (at(800.0), 8.0 + 120.0 * 1208.0));
        assert_eq!(place(&sizes, 800, 400, at(800.0)).0, at(400.0));
        // In the gap under page 1: its end. Above the first page: its top.
        assert_eq!(place(&sizes, 400, 800, 8.0 + 600.0 + 4.0).0, 8.0 + 1200.0);
        assert_eq!(place(&sizes, 400, 800, 2.0).0, 8.0);
        // The top of page 116, for the jump to it.
        assert_eq!(place(&sizes[..115], 400, 400, f64::MAX).1, 8.0 + 115.0 * 608.0);
        // Below everything, and no pages at all.
        assert_eq!(place(&sizes, 400, 800, 1e9).0, 8.0 + 120.0 * 1208.0);
        assert_eq!(place(&[], 400, 800, 50.0), (8.0, 8.0));
    }
}
