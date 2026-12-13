// SPDX-License-Identifier: GPL-3.0-only
//! PaperCtrl for Linux phones: scan paper into Paperless-ngx and browse your documents, on
//! GTK4/libadwaita.

mod api;
mod data;
mod fmt;
mod i18n;
mod i18n_keys;
mod notify;
mod pdf;
mod rt;
mod scan;
mod theme;
mod ui;

use std::sync::atomic::{AtomicBool, Ordering};

use adw::prelude::*;
use gtk::gio;

/// Started at login with --background: uploads, the inbox reminder and ntfy without opening the window.
static BACKGROUND: AtomicBool = AtomicBool::new(false);

pub const APP_ID: &str = "com.vknxworks.PaperCtrl";

fn main() -> gtk::glib::ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_env("PAPERCTRL_LOG").unwrap_or_else(|_| "warn,paperctrl=info".into()))
        .init();
    let _ = rt::rt();
    gio::resources_register_include!("paperctrl.gresource").expect("bundled resources");
    let app = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_OPEN | gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    app.connect_startup(|app| {
        let p = data::prefs::load();
        theme::init("/com/vknxworks/PaperCtrl", &p.theme);
        theme::set_options(p.system_accent, p.reduce_transparency);
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::IconTheme::for_display(&d).add_resource_path("/com/vknxworks/PaperCtrl/icons");
        }
        // Viewed documents never outlive the app run that downloaded them.
        data::files::clear_viewed();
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
