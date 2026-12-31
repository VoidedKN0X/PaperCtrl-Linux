// SPDX-License-Identifier: GPL-3.0-only
//! Adds a Paperless-ngx server (ServerSetupScreen.kt): address (plus an optional home-network address),
//! then a username and password (with a 2FA code when the account has one) or a pasted API token.
//! Self-signed certificates are shown with their fingerprint before they're trusted.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;

use crate::api::connect::{self, Connected, Credentials, HttpFallbackNeeded, NeedsTrust};
use crate::api::{Kind, PaperlessError, origin_of, tls};
use crate::data::servers;
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::widgets;
use crate::ui::window::Window;

/// The sign-in as the only screen (no server yet).
pub fn first_page(win: &Window) -> adw::NavigationPage {
    let (content, _) = form(win, false);
    adw::NavigationPage::builder().title("PaperCtrl").tag("home").child(&content).build()
}

/// "Add a server or account", pushed from Servers.
pub fn open(win: &Window) {
    let (content, _) = form(win, true);
    let page = adw::NavigationPage::builder().title(t("Add a server")).child(&content).build();
    win.push(&page);
}

fn notice(icon: &str, text: &str, warn: bool) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    b.add_css_class("ctrl-card");
    let i = gtk::Image::from_icon_name(icon);
    i.add_css_class(if warn { "error-text" } else { "accent-text" });
    b.append(&i);
    b.append(&gtk::Label::builder().label(text).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).hexpand(true).css_classes(["caption", "dim-label"]).build());
    b
}

fn form(win: &Window, pushed: bool) -> (gtk::Widget, ()) {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 14);
    col.set_margin_start(24);
    col.set_margin_end(24);
    col.set_margin_top(16);
    col.set_margin_bottom(24);
    if !pushed {
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        top.append(&widgets::wordmark());
        col.append(&top);
    }
    let brand = widgets::label("VKNXWORKS · CTRL");
    brand.set_margin_top(12);
    col.append(&brand);
    col.append(&gtk::Label::builder().label(if pushed { t("Add a server") } else { "PaperCtrl" }).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["title-1"]).build());
    col.append(&widgets::text(t("Connect to your Paperless-ngx server with the address you'd open in a browser."), &["dim-label"]));

    let entry = |label: &str, placeholder: &str, purpose: gtk::InputPurpose| -> adw::EntryRow {
        let e = adw::EntryRow::builder().title(label).input_purpose(purpose).build();
        crate::ui::hint::fits(&e);
        if !placeholder.is_empty() {
            e.set_tooltip_text(Some(placeholder));
        }
        e
    };
    let fields = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let address = entry(t("Server address"), t("paperless.example.com"), gtk::InputPurpose::Url);
    fields.append(&address);
    col.append(&fields);
    let http_notice = notice("channel-insecure-symbolic", t("Not encrypted (HTTP). Your password and documents are sent in the clear. Fine on your home network, risky anywhere else."), true);
    http_notice.set_visible(false);
    col.append(&http_notice);
    {
        let n = http_notice.clone();
        address.connect_changed(move |e| n.set_visible(e.text().trim().to_lowercase().starts_with("http://")));
    }
    let hint = widgets::text(&format!("{}: {}", t("Server address"), t("paperless.example.com")), &["caption", "dim-label"]);
    col.append(&hint);

    // Home-network address
    let lan_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    lan_box.set_visible(false);
    let lan_list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let lan = entry(t("Home-network address (optional)"), t("192.168.0.20:8000"), gtk::InputPurpose::Url);
    lan_list.append(&lan);
    lan_box.append(&lan_list);
    let lan_http = notice("channel-insecure-symbolic", t("Not encrypted (HTTP). While you use this address, your token and documents go to it in the clear."), true);
    lan_http.set_visible(false);
    lan_box.append(&lan_http);
    {
        let n = lan_http.clone();
        lan.connect_changed(move |e| n.set_visible(e.text().trim().to_lowercase().starts_with("http://")));
    }
    lan_box.append(&notice("user-home-symbolic", t("PaperCtrl starts on the main address. To use this one (faster at home), pick it under You → Servers and accounts → Address in use. PaperCtrl never switches by itself: it stays on the address you pick until you change it."), false));
    let add_lan = gtk::Button::builder().label(t("Add a home-network address")).css_classes(["flat"]).halign(gtk::Align::Start).build();
    crate::ui::widgets::wrap_label(&add_lan);
    {
        let (lb, b) = (lan_box.clone(), add_lan.clone());
        add_lan.connect_clicked(move |_| {
            lb.set_visible(true);
            b.set_visible(false);
        });
    }
    col.append(&lan_box);
    col.append(&add_lan);

    // Method
    let method = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    method.add_css_class("linked");
    method.add_css_class("segmented");
    method.set_homogeneous(true);
    let m_pw = gtk::ToggleButton::builder().label(t("Password")).active(true).build();
    let m_tok = gtk::ToggleButton::builder().label(t("API token")).group(&m_pw).build();
    method.append(&m_pw);
    method.append(&m_tok);
    widgets::stack_when_tight(&method, 48);
    col.append(&method);

    let pw_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let pw_list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let username = adw::EntryRow::builder().title(t("Username")).build();
    crate::ui::hint::fits(&username);
    let password = adw::PasswordEntryRow::builder().title(t("Password")).build();
    crate::ui::hint::fits(&password);
    let code = adw::EntryRow::builder().title(t("Authentication code")).input_purpose(gtk::InputPurpose::Digits).visible(false).build();
    crate::ui::hint::fits(&code);
    pw_list.append(&username);
    pw_list.append(&password);
    pw_list.append(&code);
    pw_box.append(&pw_list);
    let add_code = gtk::Button::builder().label(t("I use two-factor authentication")).css_classes(["flat"]).halign(gtk::Align::Start).build();
    crate::ui::widgets::wrap_label(&add_code);
    {
        let (c, b) = (code.clone(), add_code.clone());
        add_code.connect_clicked(move |_| {
            c.set_visible(true);
            b.set_visible(false);
        });
    }
    pw_box.append(&add_code);
    col.append(&pw_box);

    let tok_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    tok_box.set_visible(false);
    let tok_list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let token = adw::PasswordEntryRow::builder().title(t("API token")).build();
    crate::ui::hint::fits(&token);
    tok_list.append(&token);
    tok_box.append(&tok_list);
    tok_box.append(&widgets::text(t("Use a token if you sign in to Paperless with single sign-on (SSO), or if you'd rather not enter your password here. In the Paperless web app, open your profile picture → My Profile, and copy or generate the API Auth Token."), &["caption", "dim-label"]));
    col.append(&tok_box);
    let error = gtk::Label::builder().wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).css_classes(["error-text"]).visible(false).build();
    col.append(&error);
    {
        let (pb, tb, e) = (pw_box.clone(), tok_box.clone(), error.clone());
        m_pw.connect_toggled(move |b| {
            pb.set_visible(b.is_active());
            tb.set_visible(!b.is_active());
            e.set_visible(false);
        });
    }

    let spinner = adw::Spinner::builder().height_request(32).visible(false).build();
    col.append(&spinner);
    let connect_btn = widgets::cta(t("Connect"), None, |_| {});
    col.append(&connect_btn);
    col.append(&widgets::text(t("PaperCtrl only stores an API token, encrypted on this phone, and only sends it to your server. Your password is used once to get the token and is never saved."), &["caption", "dim-label"]));

    let pins: Rc<RefCell<HashMap<String, String>>> = Rc::new(RefCell::new(HashMap::new()));
    let ready = {
        let (address, m_pw, username, password, code, token) = (address.clone(), m_pw.clone(), username.clone(), password.clone(), code.clone(), token.clone());
        move || {
            let creds_ok = if m_pw.is_active() { !username.text().trim().is_empty() && !password.text().is_empty() && (!code.is_visible() || !code.text().trim().is_empty()) } else { !token.text().trim().is_empty() };
            !address.text().trim().is_empty() && creds_ok
        }
    };
    let update_btn = {
        let (b, r) = (connect_btn.clone(), ready.clone());
        move || b.set_sensitive(r())
    };
    update_btn();
    for e in [address.upcast_ref::<gtk::Editable>().clone(), username.clone().upcast(), password.clone().upcast(), code.clone().upcast(), token.clone().upcast()] {
        let u = update_btn.clone();
        e.connect_changed(move |_| u());
    }
    {
        let u = update_btn.clone();
        m_pw.connect_toggled(move |_| u());
    }

    let attempt: Rc<RefCell<Option<Rc<dyn Fn(String)>>>> = Rc::new(RefCell::new(None));
    let run: Rc<dyn Fn(String)> = {
        let (win, attempt, pins, address, lan, lan_box, m_pw, username, password, code, add_code, token, error, spinner, connect_btn, col) =
            (win.clone(), attempt.clone(), pins.clone(), address.clone(), lan.clone(), lan_box.clone(), m_pw.clone(), username.clone(), password.clone(), code.clone(), add_code.clone(), token.clone(), error.clone(), spinner.clone(), connect_btn.clone(), col.clone());
        Rc::new(move |target: String| {
            let Some(again) = attempt.borrow().clone() else { return };
            let creds = if m_pw.is_active() {
                Credentials::Password { username: username.text().to_string(), password: password.text().to_string(), code: code.is_visible().then(|| code.text().to_string()).filter(|c| !c.trim().is_empty()) }
            } else {
                Credentials::Token(token.text().to_string())
            };
            let lan_typed = Some(lan.text().trim().to_string()).filter(|l| lan_box.is_visible() && !l.is_empty());
            error.set_visible(false);
            spinner.set_visible(true);
            connect_btn.set_visible(false);
            col.set_sensitive(false);
            let p = pins.borrow().clone();
            let (win, pins, address, error, spinner, connect_btn, col, code, add_code) = (win.clone(), pins.clone(), address.clone(), error.clone(), spinner.clone(), connect_btn.clone(), col.clone(), code.clone(), add_code.clone());
            rt::spawn_local(async move {
                let tgt = target.clone();
                let r: anyhow::Result<(Connected, Option<anyhow::Result<String>>)> = rt::run(async move {
                    let c = connect::connect(&tgt, &creds, &p).await?;
                    let lan = match lan_typed {
                        None => None,
                        Some(l) => match connect::verify_alternate(&l, &c.token, &p, &c).await {
                            Err(e) if e.downcast_ref::<NeedsTrust>().is_some() => return Err(e),
                            other => Some(other),
                        },
                    };
                    Ok((c, lan))
                })
                .await;
                spinner.set_visible(false);
                connect_btn.set_visible(true);
                col.set_sensitive(true);
                let show_error = |msg: &str| {
                    error.set_label(msg);
                    error.set_visible(true);
                };
                match r {
                    Ok((c, lan)) => match lan {
                        Some(Err(e)) => {
                            // The home address didn't work (often: not at home right now). Ask before dropping it.
                            let msg = crate::api::humanize(&e);
                            let (pins, w2, err) = (pins.clone(), win.clone(), error.clone());
                            let m2 = msg.clone();
                            let d = adw::AlertDialog::new(Some(t("Home-network address didn't work")), Some(&f("Signing in worked, but the home-network address couldn't be checked:\n\n{reason}\n\nYou can save the server without it now and add it again later.", &[("reason", &msg)])));
                            d.connect_map(|d| crate::ui::widgets::whole_buttons(d.upcast_ref()));
                            d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Save without it"))]);
                            d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
                            d.connect_response(None, move |_, r| {
                                if r == "ok" {
                                    finish(&w2, &c, None, &pins.borrow());
                                } else {
                                    err.set_label(&m2);
                                    err.set_visible(true);
                                }
                            });
                            d.present(Some(win.widget()));
                        }
                        Some(Ok(l)) => finish(&win, &c, Some(l), &pins.borrow()),
                        None => finish(&win, &c, None, &pins.borrow()),
                    },
                    Err(e) => {
                        if let Some(nt) = e.downcast_ref::<NeedsTrust>() {
                            let (nt, pins, again, address, err) = (nt.clone(), pins.clone(), again.clone(), address.clone(), error.clone());
                            let shown = nt.clone();
                            trust_dialog(&win, &shown, move |ok| {
                                if ok {
                                    pins.borrow_mut().insert(origin_of(&nt.address), nt.cert.sha256.clone());
                                    again(address.text().to_string());
                                } else {
                                    err.set_label(&PaperlessError::new(Kind::Tls).message());
                                    err.set_visible(true);
                                }
                            });
                        } else if let Some(h) = e.downcast_ref::<HttpFallbackNeeded>() {
                            let (url, again, address, err) = (h.http_url.clone(), again.clone(), address.clone(), error.clone());
                            let d = adw::AlertDialog::new(Some(t("Use an unencrypted connection?")), Some(t("PaperCtrl couldn't connect to this server over HTTPS. It can try plain HTTP instead, but then your password and documents are sent unencrypted and anyone on the network can read them. Only do this on a network you trust.")));
                            d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Use HTTP"))]);
                            d.set_response_appearance("ok", adw::ResponseAppearance::Destructive);
                            d.connect_response(None, move |_, r| {
                                if r == "ok" {
                                    address.set_text(&url);
                                    again(url.clone());
                                } else {
                                    err.set_label(t("Couldn't connect securely (HTTPS)."));
                                    err.set_visible(true);
                                }
                            });
                            d.present(Some(win.widget()));
                        } else {
                            if let Some(p) = e.downcast_ref::<PaperlessError>() {
                                if matches!(p.kind, Kind::MfaRequired | Kind::MfaInvalid) {
                                    code.set_visible(true);
                                    add_code.set_visible(false);
                                }
                            }
                            show_error(&crate::api::humanize(&e));
                        }
                    }
                }
            });
        })
    };
    attempt.replace(Some(run.clone()));
    // (It holds itself, and with it the whole page: let go when the page closes.)
    crate::ui::release::on_close(&col, move || drop(attempt.take()));
    {
        let (run, address, ready) = (run.clone(), address.clone(), ready.clone());
        connect_btn.connect_clicked(move |_| {
            if ready() {
                run(address.text().to_string());
            }
        });
    }
    // For checking flows on a device: PAPERCTRL_TEST_SETUP="<address>|<username>|<password>" fills the form and connects.
    if let Some(v) = crate::hook!("PAPERCTRL_TEST_SETUP").ok().filter(|_| !pushed) {
        let p: Vec<&str> = v.splitn(3, '|').collect();
        if p.len() == 3 {
            address.set_text(p[0]);
            username.set_text(p[1]);
            password.set_text(p[2]);
            let b = connect_btn.clone();
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || b.emit_clicked());
        }
    }
    for e in [password.clone().upcast::<adw::EntryRow>(), code.clone(), token.clone().upcast()] {
        let (b, r) = (connect_btn.clone(), ready.clone());
        e.connect_entry_activated(move |_| {
            if r() {
                b.emit_clicked();
            }
        });
    }
    let content: gtk::Widget = if pushed {
        let (page, _) = widgets::page(t("Add a server"), &widgets::scroll(&col));
        page.child().expect("child")
    } else {
        widgets::scroll(&col).upcast()
    };
    (content, ())
}

fn finish(win: &Window, c: &Connected, lan: Option<String>, pins: &HashMap<String, String>) {
    match servers::save(c, lan, pins) {
        Ok(_) => {
            // A new server: a fresh stack, starting at its Inbox.
            win.nav().pop_to_tag("home");
        }
        Err(e) => win.toast(&crate::api::humanize(&e)),
    }
}

/// Shows a certificate the system doesn't trust, so the user can compare its fingerprint with the server's.
fn trust_dialog(win: &Window, nt: &NeedsTrust, on: impl Fn(bool) + 'static) {
    let c = &nt.cert;
    let host = url::Url::parse(&nt.address).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_else(|| nt.address.clone());
    let d = adw::AlertDialog::new(
        Some(if nt.changed { t("The certificate has changed") } else { t("Trust this certificate?") }),
        Some(&if nt.changed {
            f("{host} presented a different certificate from the one you trusted before. If you didn't renew or replace it yourself, someone may be intercepting the connection. Only continue if the fingerprint below matches your server's new certificate.", &[("host", &host)])
        } else {
            f("{host} presented a certificate that this phone doesn't trust. That's normal for a self-signed certificate on your own server. Check that the fingerprint below matches your server's before you trust it.", &[("host", &host)])
        }),
    );
    d.connect_map(|d| crate::ui::widgets::whole_buttons(d.upcast_ref()));
    let b = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let line = |label: &str, value: &str, mono: bool| {
        let v = gtk::Box::new(gtk::Orientation::Vertical, 2);
        v.append(&gtk::Label::builder().label(label).xalign(0.0).css_classes(["caption", "dim-label"]).build());
        let l = gtk::Label::builder().label(value).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).selectable(true).build();
        if mono {
            l.add_css_class("mono");
            l.add_css_class("caption");
        }
        v.append(&l);
        b.append(&v);
    };
    line(t("Issued to"), &c.subject, false);
    line(t("Issued by"), if c.self_signed() { t("Itself (self-signed)") } else { &c.issuer }, false);
    line(t("Valid"), &format!("{} – {}", crate::fmt::date(&c.not_before), crate::fmt::date(&c.not_after)), false);
    line(t("SHA-256 fingerprint"), &tls::pretty(&c.sha256), true);
    b.append(&widgets::text(t("On the server, this command prints it: openssl x509 -noout -fingerprint -sha256 -in your-cert.pem"), &["caption", "dim-label"]));
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Trust this certificate"))]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Destructive);
    d.set_close_response("cancel");
    d.connect_response(None, move |_, r| on(r == "ok"));
    d.present(Some(win.widget()));
}
