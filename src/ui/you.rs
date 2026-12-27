// SPDX-License-Identifier: GPL-3.0-only
//! The You page, opened from the profile picture (YouScreen.kt): your account and server, the address in
//! use, servers and accounts, settings and about; and Servers and accounts (ServersScreen.kt).

use adw::prelude::*;

use crate::data::servers::{self, Server};
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

const REPO_URL: &str = "https://github.com/VoidedKN0X/PaperCtrl-Linux";
const ISSUES_URL: &str = "https://github.com/VoidedKN0X/PaperCtrl-Linux/issues";
const SPONSOR_URL: &str = "https://github.com/sponsors/VoidedKN0X";
const LICENCE_URL: &str = "https://www.gnu.org/licenses/gpl-3.0.html";

fn address_kind(lan: bool) -> &'static str {
    if lan { t("Home-network address") } else { t("Main address") }
}

/// Which of a server's two addresses PaperCtrl uses; kept until changed here again.
pub fn address_picker(win: &Window, s: &Server) {
    let Some(lan) = s.lan_url.clone() else { return };
    let id = s.id.clone();
    let opts = vec![
        (false, f("{kind} · {address}", &[("kind", &address_kind(false)), ("address", &s.url.trim_end_matches('/'))])),
        (true, f("{kind} · {address}", &[("kind", &address_kind(true)), ("address", &lan.trim_end_matches('/'))])),
    ];
    let w = win.clone();
    widgets::choose(win, &f("Address for {host}", &[("host", &s.host())]), None, opts, Some(s.uses_lan()), move |lan| {
        if let Err(e) = servers::use_address(&id, lan) {
            w.toast(&e.to_string());
        }
    });
}

pub fn open(win: &Window) {
    let body = widgets::column();
    let (page, _) = widgets::page(t("Profile"), &widgets::scroll(&body));
    let fill = {
        let (win, body) = (win.clone(), body.clone());
        move || {
            widgets::clear_box(&body);
            let Some(server) = servers::active_server() else { return };
            let address = server.active_url().trim_end_matches('/').to_string();
            let head = gtk::Box::builder().spacing(16).margin_start(18).margin_end(18).margin_top(14).margin_bottom(14).build();
            let badge = gtk::Label::builder().label(server.initials()).css_classes(["profile-big"]).build();
            badge.set_size_request(68, 68);
            badge.set_valign(gtk::Align::Center);
            head.append(&badge);
            let names = gtk::Box::new(gtk::Orientation::Vertical, 4);
            names.set_valign(gtk::Align::Center);
            names.append(&gtk::Label::builder().label(&server.display_name).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["title-2"]).build());
            names.append(&gtk::Label::builder().label(&address).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["mono", "dim-label"]).build());
            let mut extra = vec![];
            if server.username != server.display_name {
                extra.push(server.username.clone());
            }
            if let Some(v) = &server.server_version {
                extra.push(f("Paperless-ngx {v}", &[("v", v)]));
            }
            if server.is_superuser {
                extra.push(t("Administrator").into());
            }
            if !extra.is_empty() {
                names.append(&gtk::Label::builder().label(extra.join(" · ").to_uppercase()).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["status-text", "dim-label"]).build());
            }
            head.append(&names);
            body.append(&head);
            let g = Group::new(Some(t("Server")));
            let mut sub = vec![];
            if server.lan_url.is_some() {
                sub.push(if server.uses_lan() { t("Using the home-network address · tap to change") } else { t("Using the main address · tap to change") }.to_string());
            }
            if !Server::is_encrypted(server.active_url()) {
                sub.push(t("Not encrypted (HTTP)").into());
            }
            let icon = if server.uses_lan() { "user-home-symbolic" } else { "network-server-symbolic" };
            if server.lan_url.is_some() {
                let (w, s2) = (win.clone(), server.clone());
                g.add(&widgets::nav_row(&address, Some(&sub.join("  ·  ")), Some(icon), move || address_picker(&w, &s2)));
            } else {
                g.add(&widgets::row(&address, Some(&sub.join("  ·  ")), Some(icon)));
            }
            let w = win.clone();
            g.add(&widgets::nav_row(t("Servers and accounts"), None, Some("system-switch-user-symbolic"), move || servers_screen(&w)));
            body.append(&g.root);
            let g = Group::new(Some(t("App")));
            let w = win.clone();
            g.add(&widgets::nav_row(t("Settings"), None, Some("emblem-system-symbolic"), move || crate::ui::settings::open(&w)));
            body.append(&g.root);
            let g = Group::new(Some(t("About")));
            for (title, sub, icon, url) in [
                (t("Report a bug"), t("Found a problem or have an idea? Open an issue on GitHub"), "dialog-warning-symbolic", ISSUES_URL),
                (t("Source code"), "github.com/VoidedKN0X/PaperCtrl-Linux", "text-x-generic-symbolic", REPO_URL),
                (t("Licence"), t("GNU General Public License v3.0"), "x-office-document-symbolic", LICENCE_URL),
            ] {
                let w = win.clone();
                g.add(&widgets::nav_row(title, Some(sub), Some(icon), move || widgets::open_url(&w, url)));
            }
            body.append(&g.root);
            let w = win.clone();
            let support = widgets::cta(t("Support PaperCtrl"), Some("emote-love-symbolic"), move |_| widgets::open_url(&w, SPONSOR_URL));
            support.set_margin_start(20);
            support.set_margin_end(20);
            support.set_margin_top(16);
            body.append(&support);
            let sub = widgets::text(t("PaperCtrl is free and open source. Sponsor development on GitHub"), &["dim-label", "caption"]);
            sub.set_justify(gtk::Justification::Center);
            sub.set_xalign(0.5);
            sub.set_margin_top(8);
            sub.set_margin_start(20);
            sub.set_margin_end(20);
            body.append(&sub);
            for s in [t("Google-free · Telemetry-free · arm64").to_uppercase(), f("PaperCtrl {v} · VKNXWorks", &[("v", &env!("CARGO_PKG_VERSION"))]).to_uppercase()] {
                body.append(&gtk::Label::builder().label(s).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).justify(gtk::Justification::Center).css_classes(["ctrl-label"]).margin_top(10).margin_start(20).margin_end(20).build());
            }
        }
    };
    fill();
    {
        let f2 = fill.clone();
        servers::watch(&body, move || f2());
    }
    // Keep the saved name, admin rights and server version current.
    if let Some(s) = servers::active() {
        rt::spawn_local(async move {
            let id = s.server.id.clone();
            if let Ok(ui) = rt::run(async move { s.client.ui_settings().await }).await {
                servers::refresh_details(&id, &ui.user.display_name(), ui.user.is_superuser, None);
            }
        });
    }
    win.push(&page);
}

fn subtitle(s: &Server) -> String {
    let mut parts = vec![s.url.trim_end_matches('/').to_string()];
    if let Some(l) = &s.lan_url {
        parts.push(f("home: {address}", &[("address", &l.trim_end_matches('/'))]));
        parts.push(if s.uses_lan() { t("using the home address") } else { t("using the main address") }.into());
    }
    if let Some(v) = &s.server_version {
        parts.push(f("Paperless-ngx {v}", &[("v", v)]));
    }
    if !Server::is_encrypted(&s.url) {
        parts.push(t("Not encrypted (HTTP)").into());
    }
    if s.lan_url.as_deref().is_some_and(|l| !Server::is_encrypted(l)) {
        parts.push(t("home address not encrypted (HTTP)").into());
    }
    parts.join("  ·  ")
}

/// Saved servers: switch between them, pick the address each one uses, add one, or remove one.
pub fn servers_screen(win: &Window) {
    let body = widgets::column();
    let (page, _) = widgets::page(t("Servers and accounts"), &widgets::scroll(&body));
    let fill = {
        let (win, body) = (win.clone(), body.clone());
        move || {
            widgets::clear_box(&body);
            let list = servers::all();
            let active = servers::active_server().map(|s| s.id).unwrap_or_default();
            let g = Group::new(None).with_footer(t("Tap a server to switch to it."));
            for s in &list {
                let title = f("{name} on {host}", &[("name", &s.display_name), ("host", &s.host())]);
                let is_active = s.id == active;
                let r = if is_active {
                    widgets::row(&title, Some(&subtitle(s)), None)
                } else {
                    let id = s.id.clone();
                    widgets::button_row(&title, Some(&subtitle(s)), None, move || servers::switch_to(&id))
                };
                if is_active {
                    let i = gtk::Image::builder().icon_name("object-select-symbolic").tooltip_text(t("Active")).css_classes(["accent-text"]).build();
                    r.add_suffix(&i);
                }
                let (w, s2) = (win.clone(), s.clone());
                r.add_suffix(&widgets::icon_button("system-log-out-symbolic", t("Remove"), move |_| {
                    let id = s2.id.clone();
                    let w2 = w.clone();
                    widgets::confirm(&w, &f("Remove {host} from this phone?", &[("host", &s2.host())]), Some(t("PaperCtrl forgets the server and its token, and deletes anything still waiting in the upload queue for it. The token stays valid on the server; you can delete it there from your profile.")), t("Remove"), true, move || {
                        // Off the phone first, then what belongs to it.
                        match servers::remove(&id) {
                            Ok(()) => crate::data::forget_server(&id),
                            Err(e) => w2.toast(&e.to_string()),
                        }
                    });
                }));
                g.add(&r);
            }
            body.append(&g.root);
            let home: Vec<&Server> = list.iter().filter(|s| s.lan_url.is_some()).collect();
            if !home.is_empty() {
                let g = Group::new(Some(t("Address in use"))).with_footer(t("PaperCtrl uses the address you pick here and stays on it until you change it. It never switches by itself, so pick the home-network address when you're at home and the main address when you're out."));
                for s in &home {
                    let (title, sub) = if home.len() > 1 {
                        (f("{name} on {host}", &[("name", &s.display_name), ("host", &s.host())]), f("{kind} · {address}", &[("kind", &address_kind(s.uses_lan())), ("address", &s.active_url().trim_end_matches('/'))]))
                    } else {
                        (address_kind(s.uses_lan()).to_string(), s.active_url().trim_end_matches('/').to_string())
                    };
                    let (w, s2) = (win.clone(), (*s).clone());
                    g.add(&widgets::nav_row(&title, Some(&sub), Some(if s.uses_lan() { "user-home-symbolic" } else { "network-server-symbolic" }), move || address_picker(&w, &s2)));
                }
                body.append(&g.root);
            }
            let g = Group::new(None);
            let w = win.clone();
            g.add(&widgets::nav_row(t("Add a server or account"), None, Some("list-add-symbolic"), move || crate::ui::setup::open(&w)));
            body.append(&g.root);
        }
    };
    fill();
    {
        let f2 = fill.clone();
        servers::watch(&body, move || f2());
    }
    win.push(&page);
}
