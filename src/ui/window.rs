// SPDX-License-Identifier: GPL-3.0-only
//! The one window (AppRoot.kt): a navigation stack (tabs at the bottom, pushed screens on top), toasts,
//! and the app lock watching when you leave and come back. Without a server it shows the sign-in; a
//! fresh navigation stack per server, so nothing from the previous server stays on screen.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;

use crate::data::servers;
use crate::i18n::t;

#[derive(Clone)]
pub struct Window(Rc<Inner>);

struct Inner {
    win: adw::ApplicationWindow,
    nav: adw::NavigationView,
    toasts: adw::ToastOverlay,
    tabs: RefCell<Option<adw::ViewStack>>,
    /// The id of the server the tabs were built for.
    built_for: RefCell<String>,
    /// What a notification, shortcut or share asked for, opened once the app is unlocked.
    /// A page asked for while locked. Only the last one: any program can ask, and as often as it likes.
    pending: RefCell<Option<String>>,
    pending_files: RefCell<Vec<gtk::gio::File>>,
    started: Cell<bool>,
    /// The tabs were built while PaperCtrl was locked (without a session): built again after unlocking.
    built_locked: Cell<bool>,
}

thread_local! {
    static CURRENT: RefCell<Option<Window>> = const { RefCell::new(None) };
}

/// The most files that wait for the unlock.
const SHARED_MOST: usize = 50;

/// Adds `more` to `kept`: each only once, and at most the newest [SHARED_MOST].
fn keep_together<T>(kept: &mut Vec<T>, more: Vec<T>, same: impl Fn(&T, &T) -> bool) {
    for m in more {
        kept.retain(|k| !same(k, &m));
        kept.push(m);
    }
    kept.drain(..kept.len().saturating_sub(SHARED_MOST));
}

impl Window {
    pub fn new(app: &adw::Application) -> Self {
        let nav = adw::NavigationView::new();
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&nav));
        let win = adw::ApplicationWindow::builder()
            .application(app)
            .title("PaperCtrl")
            .default_width(400)
            .default_height(800)
            .width_request(360)
            .height_request(294)
            .build();
        crate::ui::cover::install(&win, &toasts);
        // With background work on (uploads, the inbox reminder, ntfy), closing the window keeps it running.
        win.connect_close_request(|w| {
            if crate::notify::keeps_running() {
                w.set_visible(false);
                crate::ui::lock::on_background();
                gtk::glib::Propagation::Stop
            } else {
                // The app holds itself for background work; nothing to do, so stop.
                if let Some(app) = w.application() {
                    app.quit();
                }
                gtk::glib::Propagation::Proceed
            }
        });
        win.connect_is_active_notify(|w| {
            if w.is_active() {
                crate::ui::lock::on_foreground();
            } else {
                crate::ui::lock::on_background();
            }
        });
        // Closed screens are freed (release.rs).
        crate::ui::release::watch(&win, &nav);
        // Test builds: PAPERCTRL_TEST_CLOSE=<secs> closes the window after that long (idle measurements).
        #[cfg(feature = "testhooks")]
        if let Some(secs) = std::env::var("PAPERCTRL_TEST_CLOSE").ok().and_then(|v| v.parse::<u32>().ok()) {
            let w = win.downgrade();
            gtk::glib::timeout_add_seconds_local_once(secs, move || {
                if let Some(w) = w.upgrade() {
                    gtk::prelude::GtkWindowExt::close(&w);
                }
            });
        }
        let this = Self(Rc::new(Inner {
            win,
            nav,
            toasts,
            tabs: RefCell::new(None),
            built_for: RefCell::new(String::new()),
            pending: RefCell::new(None),
            pending_files: RefCell::new(vec![]),
            started: Cell::new(false),
            built_locked: Cell::new(false),
        }));
        CURRENT.with(|c| c.replace(Some(this.clone())));
        let w = this.clone();
        servers::watch(&this.0.nav, move || w.session_changed());
        this
    }

    pub fn current() -> Option<Window> {
        CURRENT.with(|c| c.borrow().clone())
    }
    pub fn present(&self) {
        // Locked before it's on the screen again, not once it is.
        crate::ui::lock::before_showing();
        self.0.win.present();
    }
    pub fn widget(&self) -> &adw::ApplicationWindow {
        &self.0.win
    }
    pub fn nav(&self) -> &adw::NavigationView {
        &self.0.nav
    }
    pub fn push(&self, p: &adw::NavigationPage) {
        self.0.nav.push(p);
    }
    pub fn pop(&self) {
        self.0.nav.pop();
    }
    /// Shows a toast, above the floating tab bar when the tabs show (Android's snackbar sits over
    /// the bottom bar).
    fn show_toast(&self, toast: adw::Toast) {
        let tabs = self.0.nav.visible_page().and_then(|p| p.tag()).is_some_and(|t| t == "home");
        // On a page with a floating Add button the message goes above that button, not over it.
        let fab = !tabs && FAB_SHOWN.with(|f| f.get());
        for (class, on) in [("above-bar", tabs), ("above-fab", fab)] {
            if on {
                self.0.toasts.add_css_class(class);
            } else {
                self.0.toasts.remove_css_class(class);
            }
        }
        self.0.toasts.add_toast(toast);
    }
    pub fn toast(&self, t: &str) {
        // A long text wraps instead of being cut off at the edge of the message.
        let toast = adw::Toast::new("");
        // Fewer characters a line when the text is large, or the message is measured wider than the screen,
        // too low for its lines, and the first and last line are cut off.
        let chars = (30.0 * 98304.0 / gtk::Settings::default().map_or(98304, |s| s.gtk_xft_dpi()).max(98304) as f64) as i32;
        let label = gtk::Label::builder().label(t).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).max_width_chars(chars).justify(gtk::Justification::Center).build();
        toast.set_custom_title(Some(&label));
        toast.set_timeout(4);
        self.show_toast(toast);
    }
    /// A toast with an action button ("Undo").
    pub fn toast_action(&self, text: &str, button: &str, on: impl Fn() + 'static) {
        let toast = adw::Toast::new(&gtk::glib::markup_escape_text(text));
        toast.set_timeout(5);
        toast.set_button_label(Some(button));
        toast.connect_button_clicked(move |_| on());
        self.show_toast(toast);
    }
    pub fn set_tabs(&self, s: Option<adw::ViewStack>) {
        self.0.tabs.replace(s);
    }
    /// Shows a main tab ("inbox", "documents", "scan", "organise"), closing pushed screens.
    pub fn select_tab(&self, name: &str) {
        self.0.nav.pop_to_tag("home");
        let s_now = self.0.tabs.borrow().clone();
        if let Some(s) = s_now.as_ref() {
            s.set_visible_child_name(name);
        }
    }

    /// True while the lock screen covers the app.
    fn locked(&self) -> bool {
        crate::data::lock::enabled() && !crate::data::lock::is_open()
    }

    /// Builds the main screen, or the sign-in when there's no server (and the lock screen over it when
    /// the app lock is on).
    pub fn start(&self) {
        let me = self.clone();
        crate::saved::on_failure(move || {
            let now = me.0.win.is_visible() && !crate::ui::cover::shown(&me.0.win) && (!crate::data::lock::enabled() || crate::data::lock::is_open());
            if now {
                me.toast(crate::i18n::t("This couldn't be saved. Is this phone's storage full?"));
            }
            now
        });
        self.0.started.set(true);
        self.rebuild();
        if self.locked() {
            crate::ui::lock::lock_screen(self);
        }
        // The queue and the scanned pages are read in the background; then it is known what couldn't be read.
        let w = self.clone();
        crate::rt::spawn_local(async move {
            while !crate::data::queue::loaded() {
                gtk::glib::timeout_future(std::time::Duration::from_millis(500)).await;
            }
            let _ = gtk::gio::spawn_blocking(crate::scan::session::pages).await;
            tell_unreadable(w.widget());
            crate::saved::later();
        });
    }

    fn rebuild(&self) {
        let id = servers::active_server().map(|s| s.id).unwrap_or_default();
        self.0.built_for.replace(id.clone());
        self.0.built_locked.set(self.locked());
        if self.locked() {
            // Nothing behind the lock: the pages are made after unlocking (and would ask a keyring that
            // may not answer for the keys of what they show, holding up the lock page).
            self.set_tabs(None);
            self.0.nav.replace(&[adw::NavigationPage::builder().title("PaperCtrl").tag("blank").child(&gtk::Box::new(gtk::Orientation::Vertical, 0)).build()]);
        } else if id.is_empty() {
            self.set_tabs(None);
            self.0.nav.replace(&[crate::ui::setup::first_page(self)]);
        } else {
            self.0.nav.replace(&[crate::ui::home::page(self)]);
        }
    }

    /// The server list or the server in use changed: a fresh stack when it's another server.
    fn session_changed(&self) {
        if !self.0.started.get() || self.locked() {
            return;
        }
        let id = servers::active_server().map(|s| s.id).unwrap_or_default();
        if *self.0.built_for.borrow() != id {
            self.rebuild();
        }
    }

    /// The app was unlocked: open what was asked for while it was locked.
    pub fn after_unlock(&self) {
        let id = servers::active_server().map(|s| s.id).unwrap_or_default();
        if *self.0.built_for.borrow() != id || self.0.built_locked.get() {
            self.rebuild();
        }
        let files: Vec<_> = self.0.pending_files.borrow_mut().drain(..).collect();
        if !files.is_empty() {
            crate::ui::share::open(self, files);
        }
        let target = self.0.pending.take();
        if let Some(t) = target {
            crate::ui::open_target(self, &t);
        }
    }

    /// Opens a target now, or after unlocking.
    pub fn open_target(&self, target: &str) {
        if self.locked() {
            self.0.pending.replace(Some(target.to_string()));
        } else {
            crate::ui::open_target(self, target);
        }
    }

    /// Files shared to PaperCtrl: the share screen, after the PIN when the app lock is on. Everything shared
    /// meanwhile waits together: that screen lists it by name, and nothing is uploaded before a tap there.
    pub fn open_files(&self, files: Vec<gtk::gio::File>) {
        if self.locked() {
            keep_together(&mut self.0.pending_files.borrow_mut(), files, |a, b| a.equal(b));
        } else {
            crate::ui::share::open(self, files);
        }
    }
}

thread_local! {
    /// A floating Add button is on screen.
    static FAB_SHOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A floating Add button came on screen or left it (messages keep clear of it).
pub fn fab_shown(on: bool) {
    FAB_SHOWN.with(|f| f.set(on));
}

/// Says once what of the app's own files couldn't be read.
pub fn tell_unreadable(win: &impl IsA<gtk::Widget>) {
    // Behind the app lock the note stays where it is: unlocking calls this again.
    if win.as_ref().downcast_ref::<adw::ApplicationWindow>().is_some_and(crate::ui::cover::shown) {
        return;
    }
    crate::ui::unreadable::tell(win, &[
        (crate::data::servers::path(), t("Servers: some may be missing. Add them again.")),
        (crate::data::queue::index(), t("Documents waiting to be uploaded: none was deleted, but some lost their details. Look in the upload queue.")),
        (crate::scan::session::index(), t("The document you were scanning: all photos are still there. Check the order and the edges.")),
        (crate::data::prefs::path(), t("Settings: some are back to what they were at the start. Check them.")),
        (crate::data::lock::lost_file(), t("App lock: what it saved was damaged, so the lock is off now. Set a PIN again, and sign in again where the app asks for it.")),
    ]);
}

#[cfg(test)]
mod tests {
    #[test]
    fn shared_files_wait_together() {
        let mut kept = vec![];
        let mut add = |more: &[i32]| {
            super::keep_together(&mut kept, more.to_vec(), |a, b| a == b);
            kept.clone()
        };
        assert_eq!(add(&[1]), [1]);
        assert_eq!(add(&[2, 3]), [1, 2, 3]);
        assert_eq!(add(&[1, 1]), [2, 3, 1]);
        assert_eq!(add(&(10..100).collect::<Vec<_>>()), (50..100).collect::<Vec<_>>());
    }
}
