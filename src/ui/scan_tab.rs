// SPDX-License-Identifier: GPL-3.0-only
//! Getting paper and files into Paperless (ScanTab.kt): the camera scanner, files from the phone, and
//! the upload queue; and the notice when the encrypted queue or scan can't be opened.

use adw::prelude::*;

use crate::data::queue::{self, Status};
use crate::i18n::{p, t};
use crate::scan::session;
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

/// "Upload files": picks files and opens the share screen for them.
pub fn pick_files(win: &Window) {
    let fd = gtk::FileDialog::builder().title(t("Upload files")).build();
    crate::ui::lock::expect_return();
    let w = win.clone();
    fd.open_multiple(Some(win.widget()), gtk::gio::Cancellable::NONE, move |r| {
        let Ok(list) = r else { return };
        let files: Vec<gtk::gio::File> = (0..list.n_items()).filter_map(|i| list.item(i).and_downcast::<gtk::gio::File>()).collect();
        if !files.is_empty() {
            crate::ui::share::open(&w, files);
        }
    });
}

pub fn tab(win: &Window, header: &adw::HeaderBar) -> gtk::Widget {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&widgets::tab_title(win, t("Scan")));
    let queue_btn = gtk::Button::builder().css_classes(["flat"]).tooltip_text(t("Upload queue")).build();
    let qo = gtk::Overlay::new();
    qo.set_child(Some(&gtk::Image::from_icon_name("paper-upload-symbolic")));
    let qbadge = gtk::Label::builder().css_classes(["badge"]).halign(gtk::Align::End).valign(gtk::Align::Start).visible(false).build();
    qo.add_overlay(&qbadge);
    queue_btn.set_child(Some(&qo));
    {
        let w = win.clone();
        queue_btn.connect_clicked(move |_| crate::ui::queue_screen::open(&w));
    }
    header.pack_end(&queue_btn);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.set_margin_bottom(widgets::BOTTOM_CLEARANCE);
    root.append(&widgets::scroll(&body));
    let fill = {
        let (win, body, qbadge) = (win.clone(), body.clone(), qbadge.clone());
        move || {
            widgets::clear_box(&body);
            let items = queue::items();
            let active = items.iter().filter(|i| i.is_active()).count();
            let failed = items.iter().filter(|i| i.status == Status::Failed).count();
            qbadge.set_label(&(active + failed).to_string());
            qbadge.set_visible(active + failed > 0);
            let pages = session::pages();
            let (q_bad, s_bad) = (queue::unreadable(), session::unreadable());
            let col = gtk::Box::new(gtk::Orientation::Vertical, 12);
            col.set_margin_start(20);
            col.set_margin_end(20);
            col.set_margin_top(8);
            if q_bad || s_bad {
                unreadable_notice(&win, &col, q_bad, s_bad);
            } else {
                let (hero, number, trailing, _) = widgets::hero(t("Scanner"), Some(&if active > 0 { crate::i18n::f("{n} uploading", &[("n", &active)]) } else { t("Pages ready").into() }));
                hero.set_margin_start(0);
                hero.set_margin_end(0);
                number.set_label(&crate::fmt::two(pages.len() as i64));
                let _ = trailing;
                let click = gtk::GestureClick::new();
                let w = win.clone();
                let empty = pages.is_empty();
                click.connect_released(move |_, _, _, _| if empty { crate::ui::scanner::open(&w, None) } else { crate::ui::review::open(&w) });
                hero.add_controller(click);
                col.append(&hero);
                let l = widgets::text(t("Scan paper with the camera: PaperCtrl finds the page, straightens it and turns it into a PDF. Or upload PDFs and photos already on this phone."), &["dim-label"]);
                l.set_justify(gtk::Justification::Center);
                l.set_xalign(0.5);
                col.append(&l);
                let w = win.clone();
                col.append(&widgets::cta(if empty { t("Scan document") } else { t("Continue scan") }, Some("paper-scan-symbolic"), move |_| if empty { crate::ui::scanner::open(&w, None) } else { crate::ui::review::open(&w) }));
                if !empty {
                    let l = gtk::Label::builder().label(p("{n} scanned page is waiting", "{n} scanned pages are waiting", pages.len() as i64, &[])).css_classes(["mono", "accent-text"]).build();
                    col.append(&l);
                }
                let w = win.clone();
                col.append(&widgets::secondary(t("Upload files"), Some("paper-upload-symbolic"), move |_| pick_files(&w)));
                let l = widgets::text(t("You can also share files to PaperCtrl from any other app."), &["caption", "dim-label"]);
                l.set_justify(gtk::Justification::Center);
                l.set_xalign(0.5);
                col.append(&l);
            }
            body.append(&col);
            let g = Group::new(None);
            let sub = if !queue::loaded() {
                None
            } else if q_bad {
                Some(t("Can't be opened").to_string())
            } else if active > 0 {
                Some(p("{n} document on its way", "{n} documents on their way", active as i64, &[]))
            } else if failed > 0 {
                Some(p("{n} upload failed", "{n} uploads failed", failed as i64, &[]))
            } else {
                Some(t("Nothing waiting").to_string())
            };
            let w = win.clone();
            g.add(&widgets::nav_row(t("Upload queue"), sub.as_deref(), Some("paper-upload-symbolic"), move || crate::ui::queue_screen::open(&w)));
            body.append(&g.root);
        }
    };
    fill();
    {
        let f2 = fill.clone();
        queue::watch(&root, move || f2());
        let f3 = fill.clone();
        session::watch(&root, move || f3());
    }
    root.upcast()
}

/// Shown instead of the scan and upload buttons while the encrypted queue or scanned pages can't be
/// opened. Nothing is deleted: "Try again" asks for the key once more, "Start empty" sets them aside.
fn unreadable_notice(win: &Window, col: &gtk::Box, q: bool, s: bool) {
    // The keyring only doesn't answer: nothing is known about them, so there is no "Start empty".
    let silent = queue::silent() || session::silent();
    col.append(&gtk::Label::builder().label(if silent { t("Waiting for the keyring") } else { t("Can't open what's waiting on this phone") }).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).css_classes(["title-3"]).build());
    col.append(&widgets::text(
        if silent {
            t("This phone's keyring isn't answering, and it keeps the key to your scanned pages and your upload queue. Nothing is lost: PaperCtrl goes on by itself when the keyring answers.")
        } else if q && s {
            t("Your scanned pages and your upload queue are stored encrypted on this phone, and the key that opens them isn't available right now. Nothing has been deleted, and nothing new can be scanned or queued until this is sorted out. Everything on your Paperless server is untouched.")
        } else if q {
            t("Your upload queue is stored encrypted on this phone, and it can't be opened right now. Nothing has been deleted, and nothing new can be queued until this is sorted out. Everything on your Paperless server is untouched.")
        } else {
            t("Your scanned pages are stored encrypted on this phone, and the key that opens them isn't available right now. Nothing has been deleted, and nothing new can be scanned until this is sorted out. Everything on your Paperless server is untouched.")
        },
        &["dim-label"],
    ));
    col.append(&widgets::cta(t("Try again"), None, |_| {
        crate::data::guard::ask_again();
        queue::reload();
        session::reload();
    }));
    if silent {
        return;
    }
    let w = win.clone();
    col.append(&widgets::secondary(t("Start empty"), None, move |_| {
        widgets::confirm(&w, t("Start empty?"), Some(t("What can't be opened is set aside in PaperCtrl's private storage (it isn't deleted, but PaperCtrl can't show or upload it any more) and you start with nothing waiting. Scan or share those documents again afterwards. If Try again might still work, for example after restarting the phone, do that first.")), t("Start empty"), true, || {
            queue::set_aside();
            session::set_aside();
        });
    }));
}
