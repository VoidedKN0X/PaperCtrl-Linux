// SPDX-License-Identifier: GPL-3.0-only
pub mod fit;
pub mod calm;
pub mod inview;
pub mod room;
pub mod unreadable;
pub mod bulk;
pub mod details;
pub mod doclist;
pub mod document;
pub mod documents;
pub mod home;
pub mod inbox;
pub mod cover;
pub mod covered;
pub mod lock;
pub mod panel;
pub mod meta;
pub mod menus;
mod month;
pub mod organise;
pub mod pages;
pub mod queue_screen;
pub mod review;
pub mod scan_tab;
pub mod scanner;
pub mod says;
pub mod toast_button;
pub mod touchtext;
pub mod settings;
pub mod setup;
pub mod share;
pub mod util;
pub mod viewer;
pub mod hint;
pub mod widgets;
pub mod window;
pub mod you;

use window::Window;

/// Opens what a notification, a shortcut or PAPERCTRL_PAGE points at: "queue", "scan", "inbox",
/// "search", "document/<id>", or a screen name for testing.
pub fn open_target(win: &Window, target: &str) {
    if crate::data::servers::active_server().is_none() {
        return;
    }
    let parts: Vec<&str> = target.split('/').collect();
    match parts[0] {
        "inbox" | "documents" | "organise" if parts.len() == 1 => win.select_tab(parts[0]),
        "scan" => {
            win.select_tab("scan");
            scanner::open(win, None);
        }
        "scan-tab" => win.select_tab("scan"),
        "search" => documents::focus_search(win),
        "queue" => queue_screen::open(win),
        "document" => {
            if let Some(id) = parts.get(1).and_then(|x| x.parse::<i64>().ok()) {
                document::open_at(win, id, parts.get(2).map(|s| s.to_string()));
            }
        }
        "review" => {
            review::open(win);
            match parts.get(1).copied() {
                Some("edit") => {
                    if let Some(p) = crate::scan::session::pages().first() {
                        review::page_edit(win, &p.id);
                    }
                }
                Some("upload") => review::upload_sheet(win),
                _ => {}
            }
        }
        "you" => you::open(win),
        "servers" => you::servers_screen(win),
        #[cfg(feature = "testhooks")]
        "toast" => win.toast("A message that is long enough to wrap over two lines"),
        #[cfg(feature = "testhooks")]
        "toast-fab" => {
            organise::open_test(win, "tags");
            let w = win.clone();
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(4500), move || w.toast("A message that is long enough to wrap over two lines"));
        }
        "settings" => settings::open(win),
        "add-server" => setup::open(win),
        "app-lock" => lock::pin_request(win, lock::Request::Enable, || {}),
        "app-lock-off" => lock::pin_request(win, lock::Request::Disable, || {}),
        "offline" => organise::open_offline(win),
        "organise-page" => organise::open_test(win, parts.get(1).copied().unwrap_or("")),
        "bundle-sheet" => bulk::bundle_sheet(win, parts.get(1).map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default()),
        "filters" => {
            win.select_tab("documents");
            let md = crate::data::servers::active_server().and_then(|s| crate::data::metadata::cached(&s.id)).map(|m| std::rc::Rc::new((*m).clone())).unwrap_or_default();
            documents::filter_sheet(win, crate::data::query::Query::default(), md, |_| {});
        }
        "inbox-edit" => {
            if let (Some(s), Some(id)) = (crate::data::servers::active(), parts.get(1).and_then(|x| x.parse::<i64>().ok())) {
                let w = win.clone();
                rt_doc(win, s, id, move |d| {
                    let md = crate::data::metadata::cached(&d.1).map(|m| std::rc::Rc::new((*m).clone())).unwrap_or_default();
                    inbox::quick_edit(&w, d.0, md, |_, _| {});
                });
            }
        }
        _ => {}
    }
}

/// Loads document `id` and hands it (with the server id) to `f` (for the test pages above).
fn rt_doc(_win: &Window, s: crate::data::servers::Session, id: i64, f: impl FnOnce((crate::api::models::Document, String)) + 'static) {
    crate::rt::spawn_local(async move {
        let sid = s.server.id.clone();
        let c = s.client.clone();
        let _ = crate::rt::run(async move { crate::data::metadata::load(&c, false).await }).await;
        if let Ok(d) = crate::rt::run(async move { s.client.document(id, false).await }).await {
            f((d, sid));
        }
    });
}
pub mod blurbar;
pub mod release;
#[cfg(feature = "testhooks")]
pub mod frametest;
#[cfg(feature = "testhooks")]
pub mod soak;
