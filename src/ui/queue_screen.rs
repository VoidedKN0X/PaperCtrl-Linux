// SPDX-License-Identifier: GPL-3.0-only
//! Everything on its way to Paperless, newest first, with what's happening to each file (QueueScreen.kt).

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;

use crate::data::queue::{self, Item, Status};
use crate::data::servers;
use crate::i18n::{f, t};
use crate::ui::widgets;
use crate::ui::window::Window;

fn relative(ms: i64) -> String {
    let d = crate::fmt::now() - ms / 1000;
    if d < 60 {
        return t("just now").into();
    }
    if d < 3600 {
        return f("{n} min ago", &[("n", &(d / 60))]);
    }
    if d < 86_400 {
        return f("{n} h ago", &[("n", &(d / 3600))]);
    }
    crate::fmt::date_ts(ms / 1000)
}

fn status_text(i: &Item) -> String {
    match i.status {
        Status::Waiting => i.message.clone().unwrap_or_else(|| t("Waiting to upload").into()),
        Status::Uploading => f("Uploading, {n}%", &[("n", &((i.progress * 100.0) as i64))]),
        Status::Consuming => i.message.clone().unwrap_or_else(|| t("Paperless is processing it").into()),
        Status::Done => i.message.clone().unwrap_or_else(|| t("Added to Paperless").into()),
        Status::Failed => i.message.clone().unwrap_or_else(|| t("Failed").into()),
    }
}

pub fn open(win: &Window) {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 10);
    body.set_margin_start(20);
    body.set_margin_end(20);
    body.set_margin_top(4);
    body.set_margin_bottom(24);
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    stack.add_named(&widgets::scroll(&body), Some("list"));
    stack.add_named(&gtk::Box::new(gtk::Orientation::Vertical, 0), Some("loading"));
    stack.add_named(&widgets::empty("paper-upload-symbolic", t("Can't open what's waiting on this phone"), Some(t("The upload queue is stored encrypted on this phone and can't be opened right now. Nothing has been deleted. Go to the Scan tab to try again."))), Some("unreadable"));
    stack.add_named(&widgets::empty("paper-upload-symbolic", t("Nothing in the queue"), Some(t("Documents you scan or share to PaperCtrl wait here until Paperless has them, even without a connection."))), Some("empty"));
    let (page, header) = widgets::page(t("Upload queue"), &stack);
    let clear = gtk::Button::builder().label(t("Clear finished")).css_classes(["flat"]).build();
    clear.connect_clicked(|_| queue::clear_finished());
    header.pack_end(&clear);
    let fill: Rc<dyn Fn()> = {
        let (win, body, stack, clear) = (win.clone(), body.clone(), stack.clone(), clear.clone());
        Rc::new(move || {
            let mut items = queue::items();
            items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            clear.set_visible(items.iter().any(|i| i.status == Status::Done));
            stack.set_visible_child_name(if !queue::loaded() {
                "loading"
            } else if queue::unreadable() {
                "unreadable"
            } else if items.is_empty() {
                "empty"
            } else {
                "list"
            });
            widgets::clear_box(&body);
            let all = servers::all();
            for i in items {
                body.append(&card(&win, &i, all.len() > 1));
            }
        })
    };
    fill();
    {
        let f2 = fill.clone();
        queue::watch(&body, move || f2());
    }
    win.push(&page);
}

/// Your tap: a sign-in the server refused goes out once more too.
fn send_anew(id: &str) {
    crate::refused::start_anew();
    queue::retry(id);
}

fn card(win: &Window, i: &Item, many_servers: bool) -> gtk::Box {
    let c = gtk::Box::new(gtk::Orientation::Vertical, 6);
    c.add_css_class("ctrl-card");
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let badge = gtk::Box::builder().css_classes(["queue-badge"]).valign(gtk::Align::Start).build();
    badge.set_size_request(40, 40);
    let w: gtk::Widget = match i.status {
        Status::Waiting => gtk::Image::from_icon_name("preferences-system-time-symbolic").upcast(),
        Status::Uploading | Status::Consuming => adw::Spinner::new().upcast(),
        Status::Done => gtk::Image::builder().icon_name("object-select-symbolic").css_classes(["accent-text"]).build().upcast(),
        Status::Failed => gtk::Image::builder().icon_name("dialog-error-symbolic").css_classes(["error-text"]).build().upcast(),
    };
    w.set_halign(gtk::Align::Center);
    w.set_valign(gtk::Align::Center);
    w.set_hexpand(true);
    badge.append(&w);
    // (Its picture asks for the room; the tile keeps its size.)
    badge.set_hexpand(false);
    top.append(&badge);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    col.set_hexpand(true);
    let title = i.document_title.clone().or_else(|| i.meta.title.clone().filter(|t| !t.trim().is_empty())).unwrap_or_else(|| i.file_name.clone());
    col.append(&gtk::Label::builder().label(title).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build());
    let st = gtk::Label::builder().label(status_text(i)).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["caption"]).build();
    st.add_css_class(if i.status == Status::Failed { "error-text" } else { "dim-label" });
    col.append(&st);
    // Brought back from a damaged list: where it was meant to go isn't known.
    if i.status == Status::Failed && i.maybe_there && i.meta == Default::default() {
        if let Some(s) = servers::by_id(&i.server_id) {
            col.append(&gtk::Label::builder().label(f("Retry sends it to {server}", &[("server", &s.host())])).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["caption", "dim-label"]).build());
        }
    }
    let mut meta = vec![crate::fmt::bytes(i.size_bytes)];
    if many_servers {
        if let Some(s) = servers::by_id(&i.server_id) {
            meta.push(s.host());
        }
    }
    meta.push(relative(i.created_at));
    col.append(&gtk::Label::builder().label(meta.join(" · ")).xalign(0.0).css_classes(["mono", "caption", "dim-label"]).build());
    top.append(&col);
    c.append(&top);
    if i.status == Status::Uploading {
        c.append(&widgets::progress(i.progress as f64, "accent"));
    }
    // (Long names in large text go on a second line.)
    let actions = adw::WrapBox::builder().child_spacing(4).line_spacing(2).align(1.0).build();
    let button = |label: &str, f: Box<dyn Fn()>| {
        let b = gtk::Button::builder().label(label).css_classes(["flat"]).build();
        b.connect_clicked(move |_| f());
        actions.append(&b);
    };
    if i.status == Status::Done {
        if let (Some(doc), Some(s)) = (i.document_id, servers::by_id(&i.server_id)) {
            let (w, url) = (win.clone(), format!("{}documents/{doc}/details", s.url));
            let active = servers::active_server().is_some_and(|a| a.id == s.id);
            button(t("Open"), Box::new(move || if active { crate::ui::document::open(&w, doc) } else { widgets::open_url(&w, &url) }));
        }
    }
    if i.is_editable() {
        let (w, it) = (win.clone(), i.clone());
        button(t("Edit details"), Box::new(move || edit_sheet(&w, &it)));
    }
    match i.status {
        Status::Failed => {
            let id = i.id.clone();
            button(if i.unsure { t("Send again") } else { t("Retry") }, Box::new(move || send_anew(&id)));
        }
        Status::Waiting => {
            let id = i.id.clone();
            button(t("Try now"), Box::new(move || send_anew(&id)));
        }
        _ => {}
    }
    {
        let (w, it) = (win.clone(), i.clone());
        button(if i.status == Status::Done { t("Dismiss") } else { t("Remove") }, Box::new(move || {
            if it.status == Status::Done {
                queue::remove(&it.id);
                return;
            }
            let id = it.id.clone();
            widgets::confirm(&w, t("Remove from the queue?"), Some(if it.task_id.is_some() { t("Paperless already has the file and may still add it. PaperCtrl stops following it and deletes its copy on this phone.") } else if it.sent_at.is_some() { t("It may have arrived in Paperless already. PaperCtrl deletes its copy on this phone and doesn't look any further.") } else { t("The file is deleted from this phone and won't be uploaded.") }), t("Remove"), true, move || queue::remove(&id));
        }));
    }
    c.append(&actions);
    c
}

/// Changes the details of a file that hasn't been sent yet.
fn edit_sheet(win: &Window, item: &Item) {
    let meta = Rc::new(RefCell::new(item.meta.clone()));
    let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let name = widgets::text(&item.file_name, &["heading"]);
    name.set_margin_start(22);
    name.set_margin_end(22);
    body.append(&name);
    body.append(&crate::ui::meta::editor(win, &item.server_id, meta.clone(), true));
    let id = item.id.clone();
    widgets::form_dialog(win, t("Edit details"), body.upcast_ref(), t("Save"), move |d| {
        queue::update_meta(&id, meta.borrow().clone());
        d.close();
    });
}
