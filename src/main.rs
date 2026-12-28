// SPDX-License-Identifier: GPL-3.0-only
//! PaperCtrl for Linux phones: scan paper into Paperless-ngx and browse your documents, on
//! GTK4/libadwaita.

/// A test or debug hook from the environment (`<APP>_TAB`, …): only in builds with the
/// `testhooks` feature; release builds don't read (or contain) them.
#[macro_export]
macro_rules! hook {
    ($name:literal) => {{
        #[cfg(feature = "testhooks")]
        let v = std::env::var($name);
        #[cfg(not(feature = "testhooks"))]
        let v: ::std::result::Result<String, ::std::env::VarError> = Err(std::env::VarError::NotPresent);
        v
    }};
}

/// Forgets a test hook once it has been used (testhooks builds only).
#[macro_export]
macro_rules! unhook {
    ($name:literal) => {{
        #[cfg(feature = "testhooks")]
        unsafe {
            std::env::remove_var($name)
        };
    }};
}

mod api;
mod nethost;
mod data;
mod fmt;
mod haptic;
mod i18n;
#[allow(dead_code)]
mod intact;
mod i18n_keys;
mod notify;
mod ntfyctrl;
mod pdf;
mod picsize;
mod refused;
mod rt;
mod saved;
mod scan;
mod theme;
mod ui;

use std::sync::atomic::{AtomicBool, Ordering};

use adw::prelude::*;
use gtk::gio;

/// Started at login with --background: uploads, the inbox reminder and ntfy without opening the window.
static BACKGROUND: AtomicBool = AtomicBool::new(false);

pub const APP_ID: &str = "com.vknxworks.PaperCtrl";

/// The id this run uses: PAPERCTRL_TEST=1 gives a test instance its own app id, D-Bus name and keyring
/// items, so it never talks to your own running PaperCtrl or its keys.
pub fn app_id() -> &'static str {
    static ID: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    ID.get_or_init(|| if crate::hook!("PAPERCTRL_TEST").ok().is_some_and(|v| v == "1") { "com.vknxworks.PaperCtrl.Test" } else { APP_ID })
}

/// A short tick through feedbackd, as Android's haptic feedback ("button-pressed", "button-released").
pub fn haptic(event: &'static str) {
    crate::haptic::haptic(crate::app_id(), event);
}

fn main() -> gtk::glib::ExitCode {
    // The main thread owns the main context from here on: a thread that is ready before run() starts would take it otherwise, and the app wouldn't open.
    let context = gtk::glib::MainContext::default();
    let _main = context.acquire();
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()))
        .init();
    data::guard::harden_process();
    let _ = rt::rt();
    // How the lock's file is, before anything is written.
    data::lock::init();
    refused::keep_in(data::prefs::data_dir().join("refused"));
    // "Forgot PIN?": what it started is finished before anything shows.
    data::reset::finish();
    // The app lock's state in the keyring and in the app's files are brought in line, off the start
    // path (it asks the keyring). A lock that was taken off by deleting a file comes back on.
    std::thread::spawn(|| {
        let turned_on = data::lock::reconcile();
        gtk::glib::MainContext::default().invoke(move || ui::lock::settled(turned_on));
    });
    gio::resources_register_include!("paperctrl.gresource").expect("bundled resources");
    let app = adw::Application::builder().application_id(app_id()).flags(gio::ApplicationFlags::HANDLES_OPEN | gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    app.connect_startup(|app| {
        // The phone locks its screen or goes to sleep: PaperCtrl locks with it.
        data::guard::on_screen_lock(|| {
            if data::lock::enabled() && data::lock::is_open() {
                ui::lock::lock_now();
            }
        });
        #[cfg(feature = "testhooks")]
        ui::soak::font("PAPERCTRL_TEST_FONT");
        let p = data::prefs::load();
        theme::init("/com/vknxworks/PaperCtrl", &p.theme, p.wallpaper_colour, p.reduce_transparency);
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::IconTheme::for_display(&d).add_resource_path("/com/vknxworks/PaperCtrl/icons");
        }
        // Viewed documents never outlive the app run that downloaded them.
        data::files::clear_viewed();
        // "Open with PaperCtrl" (when chosen) points at the installed binary.
        data::openwith::refresh();
        let quit = gio::SimpleAction::new("quit", None);
        let a = app.clone();
        quit.connect_activate(move |_, _| a.quit());
        app.add_action(&quit);
        // A tapped notification: "queue", "inbox", "document/<id>".
        let open = gio::SimpleAction::new("open", Some(gtk::glib::VariantTy::STRING));
        let a = app.clone();
        open.connect_activate(move |_, v| {
            if let Some(target) = v.and_then(|v| v.str().map(str::to_owned)) {
                activate(&a, true);
                if let Some(w) = ui::window::Window::current() {
                    w.open_target(&target);
                }
            }
        });
        app.add_action(&open);
        data::queue::start();
        // NtfyCtrl wakes PaperCtrl for a push or the inbox reminder (see ntfyctrl.rs).
        ntfyctrl::install_action(app, notify::on_wake);
        notify::start(app);
    });
    app.connect_command_line(|app, cl| {
        let args: Vec<String> = cl.arguments().iter().map(|a| a.to_string_lossy().to_string()).collect();
        let background = args.iter().any(|a| a == "--background");
        activate(app, !background && !BACKGROUND.swap(false, Ordering::SeqCst));
        let mut files = vec![];
        let mut i = 1;
        while i < args.len() {
            let a = &args[i];
            if a == "--open" {
                if let (Some(t), Some(w)) = (args.get(i + 1), ui::window::Window::current()) {
                    w.open_target(t);
                }
                i += 2;
                continue;
            }
            if !a.starts_with("--") {
                files.push(cl.create_file_for_arg(a));
            }
            i += 1;
        }
        if !files.is_empty() {
            app.open(&files, "");
        }
        0.into()
    });
    app.connect_activate(|app| activate(app, !BACKGROUND.swap(false, Ordering::SeqCst)));
    // "Open with PaperCtrl" from the file manager or another app: the Linux side of "Share to PaperCtrl".
    app.connect_open(|app, files, _| {
        activate(app, true);
        if let Some(w) = ui::window::Window::current() {
            w.open_files(files.to_vec());
        }
    });
    let mut args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--background") {
        args.remove(i);
        BACKGROUND.store(true, Ordering::SeqCst);
    }
    app.run_with_args(&args)
}

fn activate(app: &adw::Application, show: bool) {
    // Started at login while NtfyCtrl does the background work: start-up already handed over
    // (registration up to date, own autostart entry gone). Only waiting uploads need PaperCtrl.
    if !show && ui::window::Window::current().is_none() && ntfyctrl::in_use() && !notify::keeps_running() {
        return;
    }
    // Started at login from an entry left behind while "Run in the background" is off (or with nothing
    // to do in the background): tidy the entry up and end.
    if !show && ui::window::Window::current().is_none() && !notify::keeps_running() {
        notify::refresh_background();
        return;
    }
    if show {
        // Somebody is here: a sign-in that was refused goes out once more.
        refused::start_anew();
        notify::withdraw_refused();
    }
    if let Some(w) = ui::window::Window::current() {
        if show {
            w.present();
        }
        return;
    }
    let win = ui::window::Window::new(app);
    // Keep running (uploads, inbox reminder, ntfy) with the window closed.
    std::mem::forget(app.hold());
    win.start();
    if show {
        win.present();
    }
}
