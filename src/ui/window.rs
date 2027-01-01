// SPDX-License-Identifier: GPL-3.0-only
//! The one window (AppRoot.kt): a navigation stack (tabs at the bottom, pushed screens on top), toasts,
//! and the app lock watching when you leave and come back. Without a server it shows the sign-in; a
//! fresh navigation stack per server, so nothing from the previous server stays on screen.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;

use crate::data::{guard, keys, servers};
use crate::i18n::t;

#[derive(Clone)]
pub struct Window(Rc<Inner>);

struct Inner {
    win: adw::ApplicationWindow,
    nav: adw::NavigationView,
    toasts: adw::ToastOverlay,
    tabs: RefCell<Option<adw::ViewStack>>,
    /// What holds the floating tab bar, and how many bars for selected documents are on the screen: they take its place.
    tab_bar: gtk::glib::WeakRef<gtk::Box>,
    selection_bars: Cell<i32>,
    /// The id of the server the tabs were built for.
    built_for: RefCell<String>,
    /// What a notification, shortcut or share asked for, opened once the app is unlocked.
    /// A page asked for while locked. Only the last one: any program can ask, and as often as it likes.
    pending: RefCell<Option<String>>,
    pending_files: RefCell<Vec<gtk::gio::File>>,
    started: Cell<bool>,
    /// The tabs were built while PaperCtrl was locked (without a session): built again after unlocking.
    built_locked: Cell<bool>,
    /// The keyring hasn't given the key of the saved sign-ins yet: a page that says so shows instead of the tabs.
    waiting: Cell<bool>,
    /// It is being asked again. (Not while the window is closed: opening it goes on with that.)
    asking: Cell<bool>,
    /// "Retry" on that page.
    ask_now: Rc<Cell<bool>>,
}

thread_local! {
    static CURRENT: RefCell<Option<Window>> = const { RefCell::new(None) };
}

/// The most files that wait for the unlock.
const SHARED_MOST: usize = 50;

/// Adds `more` to `kept`: each only once, and at most the newest [SHARED_MOST].
fn keep_together<T>(kept: &mut Vec<T>, more: Vec<T>, same: impl Fn(&T, &T) -> bool) {
    for m in more {
        if !kept.iter().any(|k| same(k, &m)) {
            kept.push(m);
        }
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
            .height_request(120)
            .build();
        crate::ui::cover::install(&win, &toasts);
        crate::ui::calm::dialogs(&win);
        crate::ui::inview::pages(&win);
        crate::ui::touchtext::install(&win);
        crate::rt::watch_touch(&win);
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
            tab_bar: Default::default(),
            selection_bars: Cell::new(0),
            built_for: RefCell::new(String::new()),
            pending: RefCell::new(None),
            pending_files: RefCell::new(vec![]),
            started: Cell::new(false),
            built_locked: Cell::new(false),
            waiting: Cell::new(false),
            asking: Cell::new(false),
            ask_now: Rc::new(Cell::new(false)),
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
        if self.0.waiting.get() && !self.0.asking.get() {
            self.rebuild();
        }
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
    /// Does `then` once `page` is left for good: gone from the pages one can go back to, not only covered by
    /// another one or by the lock. (When a page says it is hidden it still has its parent, so that can't tell
    /// the two apart.) Call it when the page is on the stack or about to be pushed.
    pub fn on_left(&self, page: &adw::NavigationPage, then: impl FnOnce() + 'static) {
        let nav = &self.0.nav;
        let then = Rc::new(Cell::new(Some(then)));
        let ids: Rc<RefCell<Vec<gtk::glib::SignalHandlerId>>> = Rc::default();
        let (n, i) = (nav.downgrade(), ids.clone());
        let check = Rc::new(move |p: &adw::NavigationPage| {
            let nav = n.upgrade();
            if nav.as_ref().is_some_and(|n| n.navigation_stack().iter::<adw::NavigationPage>().flatten().any(|q| q == *p)) {
                return;
            }
            if let Some(f) = then.take() {
                for id in i.take() {
                    if let Some(n) = &nav {
                        n.disconnect(id);
                    }
                }
                f();
            }
        });
        let c = check.clone();
        page.connect_hidden(move |p| c(p));
        // One that was covered when it went was hidden long before. (One on screen says so after its animation.)
        let (c, me) = (check.clone(), page.downgrade());
        let popped = nav.connect_popped(move |_, q| {
            if me.upgrade().is_some_and(|p| p == *q && !p.is_mapped()) {
                c(q);
            }
        });
        let me = page.downgrade();
        let replaced = nav.connect_replaced(move |_| {
            if let Some(p) = me.upgrade().filter(|p| !p.is_mapped()) {
                check(&p);
            }
        });
        ids.borrow_mut().extend([popped, replaced]);
    }
    /// Shows a toast, above the floating tab bar when the tabs show (Android's snackbar sits over
    /// the bottom bar).
    fn lift_toasts(&self) {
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
    }
    fn show_toast(&self, toast: adw::Toast) {
        self.lift_toasts();
        self.0.toasts.add_toast(toast);
    }
    pub fn toast(&self, t: &str) {
        self.lift_toasts();
        let (win, t) = (self.0.win.clone(), t.to_string());
        crate::ui::says::say(&self.0.win, &self.0.toasts, move || message(&win, &t));
    }
    /// A toast with an action button ("Undo").
    pub fn toast_action(&self, text: &str, button: &str, on: impl Fn() + 'static) {
        let toast = adw::Toast::new("");
        toast.set_timeout(5);
        crate::ui::toast_button::set(&toast, text, button, on);
        self.show_toast(toast);
    }
    pub fn set_tab_bar(&self, b: &gtk::Box) {
        self.0.tab_bar.set(Some(b));
        b.set_visible(self.0.selection_bars.get() == 0);
    }
    /// The bar for selected documents came on the screen, or left it: the tabs make place for it.
    pub fn selection_bar(&self, shown: bool) {
        let n = &self.0.selection_bars;
        n.set((n.get() + if shown { 1 } else { -1 }).max(0));
        if let Some(b) = self.0.tab_bar.upgrade() {
            b.set_visible(n.get() == 0);
        }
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

    /// The main screen is there: not locked, and the keyring has answered.
    fn ready(&self) -> bool {
        !self.locked() && !self.0.waiting.get()
    }

    /// Asks for the key of the saved sign-ins, off the main thread. What comes back: whether the keyring answered. (An
    /// item that is damaged is an answer too: waiting doesn't mend it.)
    fn ask_keyring() -> std::sync::mpsc::Receiver<bool> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(keys::find(keys::CREDENTIALS, false) != Err(keys::NoAnswer::Silent));
        });
        rx
    }

    /// The window comes first and says what it waits for; the tabs come when the keyring has answered.
    fn wait_for_keyring(&self, first: std::sync::mpsc::Receiver<bool>) {
        let again = self.0.ask_now.clone();
        let a = again.clone();
        let page = crate::ui::widgets::empty_with_button(
            "system-lock-screen-symbolic",
            t("Waiting for this phone's keyring"),
            Some(t("It keeps your logins safe and hasn't answered yet. Nothing is lost: PaperCtrl goes on by itself when it answers. If this stays, check that the phone's keyring is running.")),
            t("Retry"),
            move || {
                guard::ask_again();
                a.set(true);
            },
        );
        self.set_tabs(None);
        self.0.nav.replace(&[adw::NavigationPage::builder().title("PaperCtrl").tag("blank").child(&page).build()]);
        self.0.waiting.set(true);
        if self.0.asking.replace(true) {
            return;
        }
        let (w, mut answer) = (self.clone(), first);
        gtk::glib::spawn_future_local(async move {
            let mut wait = 5;
            loop {
                let ok = loop {
                    match answer.try_recv() {
                        Ok(ok) => break ok,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => break false,
                        Err(std::sync::mpsc::TryRecvError::Empty) => gtk::glib::timeout_future(std::time::Duration::from_millis(200)).await,
                    }
                };
                if ok && w.0.win.is_visible() {
                    break;
                }
                // Asked again after 5, 10, ... 60 seconds, and at once with the button.
                for _ in 0..wait * 5 {
                    if !w.0.win.is_visible() {
                        w.0.asking.set(false);
                        return;
                    }
                    if again.replace(false) {
                        break;
                    }
                    gtk::glib::timeout_future(std::time::Duration::from_millis(200)).await;
                }
                wait = (wait * 2).min(60);
                answer = Self::ask_keyring();
            }
            w.0.asking.set(false);
            w.0.waiting.set(false);
            // (Read at the start, when it didn't answer.)
            crate::data::queue::reload();
            crate::scan::session::reload();
            w.rebuild();
            // (Locked meanwhile: the unlock does the rest. Silent again: that page is back.)
            if w.ready() {
                w.open_pending();
            }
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
            let answer = Self::ask_keyring();
            if self.0.waiting.get() || answer.recv_timeout(std::time::Duration::from_millis(400)) != Ok(true) {
                return self.wait_for_keyring(answer);
            }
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
        if self.ready() {
            self.open_pending();
        }
    }

    /// Opens what was asked for while there was no main screen to open it on.
    fn open_pending(&self) {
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
        if !self.ready() {
            self.0.pending.replace(Some(target.to_string()));
        } else {
            crate::ui::open_target(self, target);
        }
    }

    /// Files shared to PaperCtrl: the share screen, after the PIN when the app lock is on. Everything shared
    /// meanwhile waits together: that screen lists it by name, and nothing is uploaded before a tap there.
    pub fn open_files(&self, files: Vec<gtk::gio::File>) {
        if !self.ready() {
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
        assert_eq!(add(&[1, 1]), [1, 2, 3]);
        assert_eq!(add(&(10..100).collect::<Vec<_>>()), (50..100).collect::<Vec<_>>());
    }
}

/// A message: long text on several lines, never wider than the screen.
fn message(win: &adw::ApplicationWindow, t: &str) -> adw::Toast {
    // A long text wraps instead of being cut off at the edge of the message. A short one stays whole (the message would break its only word).
    let toast = adw::Toast::new("");
    // No more characters a line than there is room for beside the close button, in a narrow window or with
    // large text, or the message is measured too low for its lines and the first and last line are cut off.
    let label = gtk::Label::builder().label(t).wrap_mode(gtk::pango::WrapMode::WordChar).justify(gtk::Justification::Center).build();
    let m = label.pango_context().metrics(None, None);
    let letter = m.approximate_char_width().max(m.approximate_digit_width()).max(1) as f64 / gtk::pango::SCALE as f64;
    let width = match win.width() {
        0 => 360,
        w => w,
    };
    let fit = |room: i32| (room as f64 / letter) as i32;
    let chars = fit(width - 136).clamp(8, 30);
    // (But as many as its longest word has, up to 19: a word stays whole where there is room.)
    let chars = t.split_whitespace().map(|w| w.chars().count() as i32).max().unwrap_or(0).min(19).min(fit(width - 96)).max(chars);
    label.set_wrap(t.chars().count() as i32 > chars);
    label.set_max_width_chars(chars);
    toast.set_custom_title(Some(&label));
    toast.set_timeout(if t.chars().count() > 90 { 8 } else { 4 });
    toast
}
