// SPDX-License-Identifier: GPL-3.0-only
//! The camera (ScannerScreen.kt): outlines the page it finds, captures by itself once the page holds
//! still (or with the shutter button), and adds each capture as a page; `retake` replaces that page.
//! Also "Add from gallery" and the ASN label reader (AsnScanDialog.kt).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::data::prefs;
use crate::i18n::t;
use crate::rt;
use crate::scan::camera::{self, Camera};
use crate::scan::engine::{Corner, Rgba, ScanFilter};
use crate::scan::session;
use crate::ui::widgets;
use crate::ui::window::Window;

/// Counts how long the detected page has stayed in place: 0..1, reaching 1 after about a second of the
/// corners moving less than 2% of the frame.
struct Steady {
    last: Option<[Corner; 4]>,
    since: i64,
}

impl Steady {
    fn feed(&mut self, c: Option<[Corner; 4]>) -> f64 {
        let now = crate::fmt::now_ms();
        let prev = self.last;
        self.last = c;
        let (Some(c), Some(p)) = (c, prev) else {
            self.since = now;
            return 0.0;
        };
        let moved = c.iter().zip(p.iter()).map(|(a, b)| (a.x - b.x).abs().max((a.y - b.y).abs())).fold(0.0f32, f32::max);
        if moved > 0.02 {
            self.since = now;
        }
        ((now - self.since) as f64 / 1100.0).clamp(0.0, 1.0)
    }
    fn reset(&mut self) {
        self.last = None;
        self.since = 0;
    }
}

fn scan_filter() -> ScanFilter {
    ScanFilter::from_name(&prefs::load().scan_filter).unwrap_or(ScanFilter::Enhanced)
}

/// Picks images and adds them as pages.
pub fn import_images(win: &Window, then: impl Fn() + 'static) {
    let filter = gtk::FileFilter::new();
    filter.add_mime_type("image/*");
    filter.set_name(Some(t("Add from gallery")));
    let filters = gtk::gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let fd = gtk::FileDialog::builder().title(t("Add from gallery")).filters(&filters).build();
    crate::ui::lock::expect_return();
    let w = win.clone();
    fd.open_multiple(Some(win.widget()), gtk::gio::Cancellable::NONE, move |r| {
        let Ok(list) = r else { return };
        let paths: Vec<std::path::PathBuf> = (0..list.n_items()).filter_map(|i| list.item(i).and_downcast::<gtk::gio::File>().and_then(|f| f.path())).take(30).collect();
        if paths.is_empty() {
            return;
        }
        let f = scan_filter();
        let w2 = w.clone();
        let then = Rc::new(then);
        rt::spawn_local(async move {
            let (ok, large) = rt::run(async move {
                tokio::task::spawn_blocking(move || (paths.iter().filter(|p| session::add_file(p, f).is_ok()).count(), paths.iter().any(|p| crate::pdf::too_large(p)))).await.unwrap_or((0, false))
            })
            .await;
            if large {
                w2.toast(t("A picture is too large and wasn't added"));
            } else if ok == 0 {
                w2.toast(t("Couldn't take the picture. Try again."));
            }
            then();
        });
    });
}

pub fn open(win: &Window, retake: Option<String>) {
    let root = gtk::Overlay::new();
    root.add_css_class("scanner");
    let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).can_shrink(true).hexpand(true).vexpand(true).build();
    root.set_child(Some(&pic));
    let quad: Rc<RefCell<(Option<[Corner; 4]>, f64, f64, f64)>> = Rc::new(RefCell::new((None, 3.0, 4.0, 0.0)));
    let draw = gtk::DrawingArea::builder().hexpand(true).vexpand(true).can_target(false).build();
    {
        let quad = quad.clone();
        draw.set_draw_func(move |_, cr, w, h| {
            let (c, fw, fh, steady) = *quad.borrow();
            let Some(c) = c else { return };
            // The preview is fitted (not cropped), with the same aspect ratio as the analysed frame.
            let fa = fw / fh;
            let (w, h) = (w as f64, h as f64);
            let (cw, ch) = if w / h > fa { (h * fa, h) } else { (w, w / fa) };
            let (ox, oy) = ((w - cw) / 2.0, (h - ch) / 2.0);
            cr.move_to(ox + c[0].x as f64 * cw, oy + c[0].y as f64 * ch);
            for p in &c[1..] {
                cr.line_to(ox + p.x as f64 * cw, oy + p.y as f64 * ch);
            }
            cr.close_path();
            cr.set_source_rgba(0.655, 0.545, 0.98, 0.18 + 0.22 * steady);
            let _ = cr.fill_preserve();
            cr.set_source_rgb(0.655, 0.545, 0.98);
            cr.set_line_width(3.0);
            let _ = cr.stroke();
            for p in &c {
                cr.arc(ox + p.x as f64 * cw, oy + p.y as f64 * ch, 6.0, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
            }
        });
    }
    root.add_overlay(&draw);
    let flash = gtk::Box::builder().css_classes(["capture-flash"]).hexpand(true).vexpand(true).can_target(false).opacity(0.0).build();
    root.add_overlay(&flash);

    // Top: close, torch, auto-capture.
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    top.set_valign(gtk::Align::Start);
    top.set_margin_start(8);
    top.set_margin_end(8);
    top.set_margin_top(8);
    let close = round_button("window-close-symbolic", t("Close"), false);
    top.append(&close);
    top.append(&gtk::Box::builder().hexpand(true).build());
    let torch = round_button("paper-torch-symbolic", t("Flashlight"), false);
    torch.set_visible(camera::has_torch());
    top.append(&torch);
    let auto = Rc::new(Cell::new(prefs::load().auto_capture));
    let auto_btn = round_button(if auto.get() { "media-playlist-repeat-symbolic" } else { "input-touchpad-symbolic" }, if auto.get() { t("Auto-capture on") } else { t("Auto-capture off") }, auto.get());
    top.append(&auto_btn);
    root.add_overlay(&top);

    // Bottom: hint, gallery, shutter, pages.
    let bottom = gtk::Box::new(gtk::Orientation::Vertical, 16);
    bottom.set_valign(gtk::Align::End);
    bottom.set_margin_bottom(20);
    let hint = gtk::Label::builder().label(t("Looking for a document…")).css_classes(["scanner-hint"]).halign(gtk::Align::Center).build();
    bottom.append(&hint);
    let row = gtk::CenterBox::new();
    row.set_margin_start(28);
    row.set_margin_end(28);
    let gallery = round_button("folder-pictures-symbolic", t("Add from gallery"), false);
    gallery.add_css_class("big");
    gallery.set_valign(gtk::Align::Center);
    gallery.set_halign(gtk::Align::Start);
    row.set_start_widget(Some(&gallery));
    let shutter = gtk::Button::builder().css_classes(["shutter"]).tooltip_text(t("Take picture")).build();
    let shutter_icon = gtk::Image::builder().icon_name("camera-photo-symbolic").pixel_size(26).build();
    let shutter_spin = adw::Spinner::builder().visible(false).build();
    let sb = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    sb.append(&shutter_icon);
    sb.append(&shutter_spin);
    sb.set_halign(gtk::Align::Center);
    shutter.set_child(Some(&sb));
    let ring = gtk::ProgressBar::builder().css_classes(["shutter-ring"]).fraction(0.0).build();
    let sh_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    sh_box.set_valign(gtk::Align::Center);
    shutter.set_halign(gtk::Align::Center);
    sh_box.append(&shutter);
    sh_box.append(&ring);
    row.set_center_widget(Some(&sh_box));
    let pages_btn = gtk::Button::builder().css_classes(["scanner-pages"]).visible(false).valign(gtk::Align::Center).halign(gtk::Align::End).build();
    let pages_pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).width_request(60).height_request(60).build();
    pages_pic.set_overflow(gtk::Overflow::Hidden);
    let pages_count = gtk::Label::builder().css_classes(["chip", "chip-accent"]).halign(gtk::Align::End).valign(gtk::Align::Start).build();
    let po = gtk::Overlay::new();
    po.set_child(Some(&pages_pic));
    po.add_overlay(&pages_count);
    pages_btn.set_child(Some(&po));
    row.set_end_widget(Some(&pages_btn));
    bottom.append(&row);
    root.add_overlay(&bottom);

    let page = adw::NavigationPage::builder().title(t("Scan")).child(&root).build();
    page.add_css_class("scanner-page");

    let refresh_pages = {
        let (pages_btn, pages_pic, pages_count, retake) = (pages_btn.clone(), pages_pic.clone(), pages_count.clone(), retake.clone());
        move || {
            let list = session::pages();
            pages_btn.set_visible(retake.is_none() && !list.is_empty());
            pages_count.set_label(&list.len().to_string());
            if let Some(last) = list.last().cloned() {
                let pic = pages_pic.clone();
                rt::spawn_local(async move {
                    if let Some(j) = rt::run(async move { tokio::task::spawn_blocking(move || session::preview(&last, 300)).await.ok().flatten() }).await {
                        if let Ok(img) = crate::pdf::decode_bytes(&j) {
                            pic.set_paintable(Some(&crate::pdf::texture(&img)));
                        }
                    }
                });
            }
        }
    };
    refresh_pages();
    {
        let r = refresh_pages.clone();
        session::watch(&root, move || r());
    }
    {
        let w = win.clone();
        pages_btn.connect_clicked(move |_| {
            w.pop();
            crate::ui::review::open(&w);
        });
    }

    // The camera.
    let cam: Rc<RefCell<Option<Camera>>> = Rc::new(RefCell::new(None));
    let busy = Rc::new(Cell::new(false));
    let steady = Rc::new(RefCell::new(Steady { last: None, since: 0 }));
    let capture: Rc<dyn Fn()> = {
        let (win, cam, busy, flash, shutter, shutter_icon, shutter_spin, hint, retake, steady) = (win.clone(), cam.clone(), busy.clone(), flash.clone(), shutter.clone(), shutter_icon.clone(), shutter_spin.clone(), hint.clone(), retake.clone(), steady.clone());
        Rc::new(move || {
            if busy.get() {
                return;
            }
            let Some(frame) = cam.borrow().as_ref().and_then(|c| c.latest.lock().ok().and_then(|l| l.clone())) else { return };
            busy.set(true);
            steady.borrow_mut().reset();
            shutter.set_sensitive(false);
            shutter_icon.set_visible(false);
            shutter_spin.set_visible(true);
            hint.set_label(t("Saving page…"));
            flash.set_opacity(0.8);
            let f2 = flash.clone();
            glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
                let o = f2.opacity() - 0.06;
                f2.set_opacity(o.max(0.0));
                if o <= 0.0 { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
            });
            let filter = scan_filter();
            let (w, busy, shutter, shutter_icon, shutter_spin, retake) = (win.clone(), busy.clone(), shutter.clone(), shutter_icon.clone(), shutter_spin.clone(), retake.clone());
            rt::spawn_local(async move {
                let rk = retake.clone();
                let img: Rgba = (*frame).clone();
                let r = rt::run(async move { tokio::task::spawn_blocking(move || session::add_photo(img, filter, rk.as_deref())).await.map_err(|e| anyhow::anyhow!("{e}")).and_then(|x| x) }).await;
                busy.set(false);
                shutter.set_sensitive(true);
                shutter_icon.set_visible(true);
                shutter_spin.set_visible(false);
                if r.is_err() {
                    w.toast(t("Couldn't take the picture. Try again."));
                }
                if retake.is_some() {
                    w.pop();
                }
            });
        })
    };
    {
        let c = capture.clone();
        shutter.connect_clicked(move |_| c());
    }
    let (tx, rx) = async_channel::bounded::<camera::Frame>(1);
    {
        let (pic, quad, draw, hint, auto, busy, steady, capture, ring) = (pic.clone(), quad.clone(), draw.clone(), hint.clone(), auto.clone(), busy.clone(), steady.clone(), capture.clone(), ring.clone());
        glib::spawn_future_local(async move {
            while let Ok(fr) = rx.recv().await {
                pic.set_paintable(Some(&crate::pdf::texture(&fr.img)));
                let s = steady.borrow_mut().feed(fr.corners);
                *quad.borrow_mut() = (fr.corners, fr.img.width as f64, fr.img.height as f64, s);
                draw.queue_draw();
                ring.set_fraction(if auto.get() { s } else { 0.0 });
                if !busy.get() {
                    hint.set_label(match (fr.corners.is_some(), auto.get()) {
                        (false, _) => t("Looking for a document…"),
                        (true, true) => t("Hold still to capture"),
                        (true, false) => t("Document found: tap the button"),
                    });
                }
                if auto.get() && !busy.get() && s >= 1.0 {
                    capture();
                }
            }
        });
    }
    let film = move || {
        let tx = tx.clone();
        camera::start(1600, 1200, true, false, move |f| {
            let _ = tx.try_send(f);
        }, |_| {})
    };
    let started = film();
    // Gone with the page, and with it the task that shows the pictures.
    let film = Rc::new(RefCell::new(Some(film)));
    match started {
        Some(c) => {
            cam.replace(Some(c));
        }
        None => {
            hint.set_label(t("Camera access needed"));
            let body = widgets::empty_with_button("camera-disabled-symbolic", t("Camera access needed"), Some(t("PaperCtrl needs the camera to scan documents. Photos stay on the phone until you upload them to your server.")), t("Add from gallery"), {
                let w = win.clone();
                move || {
                    let w2 = w.clone();
                    import_images(&w, move || {
                        w2.pop();
                        crate::ui::review::open(&w2);
                    });
                }
            });
            root.add_overlay(&body);
        }
    }
    {
        let (auto, b) = (auto.clone(), auto_btn.clone());
        let w = win.clone();
        auto_btn.connect_clicked(move |_| {
            let on = !auto.get();
            auto.set(on);
            prefs::update(|p| p.auto_capture = on);
            set_round(&b, if on { "media-playlist-repeat-symbolic" } else { "input-touchpad-symbolic" }, on);
            w.toast(if on { t("Auto-capture on") } else { t("Auto-capture off") });
        });
    }
    {
        let on = Rc::new(Cell::new(false));
        let b = torch.clone();
        torch.connect_clicked(move |_| {
            on.set(!on.get());
            camera::set_torch(on.get());
            set_round(&b, "paper-torch-symbolic", on.get());
        });
    }
    {
        let w = win.clone();
        close.connect_clicked(move |_| w.pop());
    }
    {
        let (w, retake) = (win.clone(), retake.clone());
        gallery.connect_clicked(move |_| {
            let (w2, retake) = (w.clone(), retake.clone());
            import_images(&w, move || {
                if retake.is_none() {
                    w2.pop();
                    crate::ui::review::open(&w2);
                }
            });
        });
    }
    // The lock over it: camera and torch stop, and the camera films again after unlocking.
    {
        let (c, c2, held) = (cam.clone(), cam.clone(), Rc::new(Cell::new(false)));
        let held2 = held.clone();
        let f2 = film.clone();
        crate::ui::covered::watch(
            &page,
            move || {
                held.set(c.borrow_mut().take().is_some());
                camera::set_torch(false);
            },
            move || {
                if held2.take() {
                    c2.replace(f2.borrow().as_ref().and_then(|f| f()));
                }
            },
        );
    }
    // The camera and the torch stop when the scanner goes.
    page.connect_hidden(move |_| {
        cam.borrow_mut().take();
        film.borrow_mut().take();
        camera::set_torch(false);
    });
    win.push(&page);
}

fn round_button(icon: &str, tooltip: &str, active: bool) -> gtk::Button {
    let b = gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).css_classes(["round-tool"]).build();
    if active {
        b.add_css_class("active");
    }
    b
}

fn set_round(b: &gtk::Button, icon: &str, active: bool) {
    b.set_icon_name(icon);
    if active {
        b.add_css_class("active");
    } else {
        b.remove_css_class("active");
    }
}

/// Reads an archive serial number from a barcode or QR label (Paperless' default labels say "ASN00042").
pub fn scan_asn(win: &Window, on: impl Fn(i64) + 'static) {
    let d = adw::Dialog::builder().title(t("Scan ASN label")).content_width(440).content_height(640).build();
    let o = gtk::Overlay::new();
    o.add_css_class("scanner");
    let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).hexpand(true).vexpand(true).build();
    o.set_child(Some(&pic));
    let frame = gtk::Box::builder().css_classes(["asn-frame"]).halign(gtk::Align::Center).valign(gtk::Align::Center).width_request(300).height_request(160).can_target(false).build();
    o.add_overlay(&frame);
    let hint = gtk::Label::builder().label(t("Point the camera at the archive serial number label (barcode or QR code).")).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).justify(gtk::Justification::Center).css_classes(["scanner-hint"]).halign(gtk::Align::Center).valign(gtk::Align::End).margin_bottom(32).margin_start(24).margin_end(24).build();
    o.add_overlay(&hint);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&o));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
    let (ftx, frx) = async_channel::bounded::<camera::Frame>(1);
    let (btx, brx) = async_channel::unbounded::<String>();
    let film = move || {
        let (ftx, btx) = (ftx.clone(), btx.clone());
        camera::start(1280, 960, false, true, move |f| {
            let _ = ftx.try_send(f);
        }, move |code| {
            let _ = btx.try_send(code);
        })
    };
    let cam = film();
    if cam.is_none() {
        hint.set_label(t("Camera access needed"));
    }
    let cam = Rc::new(RefCell::new(cam));
    // Gone with the dialog, and with it the tasks that show the pictures and wait for a code.
    let film = Rc::new(RefCell::new(Some(film)));
    {
        let pic = pic.clone();
        glib::spawn_future_local(async move {
            while let Ok(f) = frx.recv().await {
                pic.set_paintable(Some(&crate::pdf::texture(&f.img)));
            }
        });
    }
    {
        let (d, cam) = (d.clone(), cam.clone());
        glib::spawn_future_local(async move {
            while let Ok(code) = brx.recv().await {
                if let Some(asn) = camera::parse_asn(&code) {
                    cam.borrow_mut().take();
                    d.close();
                    on(asn);
                    break;
                }
            }
        });
    }
    // Behind the lock or another app the camera stops, as in the page scanner, and films again afterwards.
    {
        let (c, c2, held, film) = (cam.clone(), cam.clone(), Rc::new(Cell::new(false)), film.clone());
        let held2 = held.clone();
        crate::ui::covered::watch(
            &o,
            move || held.set(c.borrow_mut().take().is_some()),
            move || {
                if held2.take() {
                    c2.replace(film.borrow().as_ref().and_then(|f| f()));
                }
            },
        );
    }
    d.connect_closed(move |_| {
        cam.borrow_mut().take();
        film.borrow_mut().take();
    });
}
