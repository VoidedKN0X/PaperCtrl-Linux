// SPDX-License-Identifier: GPL-3.0-only
//! Settings (SettingsScreen.kt, SettingsBackup.kt, NtfyScreen.kt): notifications and push from Paperless
//! through ntfy, appearance, privacy and the app lock, documents, scanning, and backing up PaperCtrl's
//! own settings to a file.

use std::rc::Rc;

use adw::prelude::*;
use serde::{Deserialize, Serialize};

use crate::data::{lock, prefs};
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::lock::Request;
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

thread_local! {
    /// The fingerprint row that shows now: this page is built anew every time it shows.
    static FP_ROW: std::cell::RefCell<gtk::glib::WeakRef<adw::SwitchRow>> = std::cell::RefCell::new(gtk::glib::WeakRef::new());
}

fn sync_fp_row() {
    if let Some(r) = FP_ROW.with(|r| r.borrow().upgrade()) {
        r.set_active(lock::biometric_enabled());
    }
}

pub fn open(win: &Window) {
    let body = widgets::column();
    let (page, _) = widgets::page(t("Settings"), &widgets::scroll(&body));
    fill(win, &body);
    let (w, b) = (win.clone(), body.clone());
    // Coming back from the PIN or ntfy screens: show the current state.
    page.connect_showing(move |_| fill(&w, &b));
    win.push(&page);
}

fn fill(win: &Window, body: &gtk::Box) {
    widgets::clear_box(body);
    let p = prefs::load();
    let g = Group::new(Some(t("Notifications")));
    g.add(&widgets::switch_row(t("Document added"), Some(t("When Paperless has finished adding your upload")), None, p.notify_added, |on| {
        prefs::update(|p| p.notify_added = on);
    }));
    g.add(&widgets::switch_row(t("Upload failed"), Some(t("When Paperless couldn't add a document, with the reason")), None, p.notify_failed, |on| {
        prefs::update(|p| p.notify_failed = on);
    }));
    g.add(&widgets::switch_row(t("Daily inbox reminder"), Some(t("Around 9:00, if documents are waiting in the inbox")), None, p.inbox_digest, |on| {
        prefs::update(|p| p.inbox_digest = on);
        crate::notify::apply();
    }));
    g.add(&widgets::switch_row(t("Run in the background"), Some(t("Keeps PaperCtrl running after you close it, and starts it when you log in. Off: no reminders or push while it's closed, and waiting uploads go out when you open it again.")), None, p.run_in_background, |on| {
        prefs::update(|p| p.run_in_background = on);
        crate::notify::apply();
    }));
    let w = win.clone();
    g.add(&widgets::nav_row(t("Push from Paperless (ntfy)"), Some(if p.push_enabled { t("On") } else { t("Off: get notified about documents added by email or the consume folder") }), Some("preferences-system-notifications-symbolic"), move || ntfy(&w)));
    body.append(&g.root);

    let g = Group::new(Some(t("Appearance")));
    let themes = vec![("system".to_string(), t("Follow system").to_string()), ("dark".into(), t("Dark").into()), ("light".into(), t("Light").into()), ("black".into(), t("Pure black").into())];
    g.add(&widgets::choice_row(win, t("Appearance"), Some("preferences-desktop-appearance-symbolic"), themes, p.theme.clone(), |v| {
        prefs::update(|p| p.theme = v.clone());
        crate::theme::apply(&v);
    }));
    g.add(&widgets::switch_row(t("Colour from wallpaper"), Some(t("Use your wallpaper's colour as the accent instead of this app's own")), Some("preferences-color-symbolic"), p.wallpaper_colour, |on| {
        let p = prefs::update(|p| p.wallpaper_colour = on);
        crate::theme::set_options(p.wallpaper_colour, p.reduce_transparency);
    }));
    g.add(&widgets::switch_row(t("Reduce transparency"), Some(t("Solid panels instead of glass, nothing blurred")), Some("view-reveal-symbolic"), p.reduce_transparency, |on| {
        let p = prefs::update(|p| p.reduce_transparency = on);
        crate::theme::set_options(p.wallpaper_colour, p.reduce_transparency);
    }));
    body.append(&g.root);

    let lock_on = lock::enabled();
    // Phosh can't keep windows out of screenshots or the overview; only the parts that apply are said.
    let footer = if lock_on { t("With the app lock on, an upload that's already sending still finishes when PaperCtrl locks. Uploads that haven't started yet and the daily inbox reminder wait until you unlock PaperCtrl, because the login stays encrypted while it's locked. Push from Paperless through ntfy keeps working.").to_string() } else { String::new() };
    let g = Group::new(Some(t("Privacy and security")));
    if !footer.is_empty() {
        g.set_footer(Some(&footer));
    }
    let w = win.clone();
    g.add(&widgets::switch_row(t("App lock"), Some(t("Ask for an app PIN (and optionally your fingerprint) when opening PaperCtrl. While locked, your server logins stay encrypted with the PIN.")), Some("system-lock-screen-symbolic"), lock_on, move |on| {
        let w2 = w.clone();
        crate::ui::lock::pin_request(&w, if on { Request::Enable } else { Request::Disable }, move || {
            w2.toast(t("Saved"));
            crate::notify::apply();
        });
    }));
    if lock_on {
        let w = win.clone();
        g.add(&widgets::nav_row(t("Change app PIN"), Some(&f("At least {n} digits, separate from your phone's PIN", &[("n", &lock::PIN_MIN)])), Some("dialog-password-symbolic"), move || {
            let w2 = w.clone();
            crate::ui::lock::pin_request(&w, Request::Change, move || w2.toast(t("Saved")));
        }));
        let fp = widgets::switch_row(t("Unlock with fingerprint"), Some(t("Your fingerprint, checked by fprintd. The PIN is still needed after a restart and every 72 hours.")), Some("auth-fingerprint-symbolic"), lock::biometric_enabled(), |_| {});
        let w = win.clone();
        fp.connect_active_notify(move |r| {
            if r.is_active() == lock::biometric_enabled() {
                return;
            }
            if !r.is_active() {
                lock::disable_biometric();
                return;
            }
            let w = w.clone();
            rt::spawn_local(async move {
                if !crate::data::fprint::available().await {
                    w.toast(t("Set up a fingerprint on this phone first"));
                    sync_fp_row();
                    return;
                }
                // (Left without the PIN: the row is right again when this page shows, below.)
                let w2 = w.clone();
                crate::ui::lock::pin_request(&w, crate::ui::lock::Request::Fingerprint, move || {
                    let (w, at) = (w2.clone(), lock::locks());
                    w.toast(t("Confirm your fingerprint"));
                    rt::spawn_local(async move {
                        if crate::ui::lock::turn_on_finger(&w, at).await {
                            w.toast(t("Saved"));
                        } else if lock::locks() == at {
                            w.toast(t("Couldn't set up fingerprint unlock"));
                        }
                        sync_fp_row();
                    });
                });
            });
        });
        fp.connect_map(|r| r.set_active(lock::biometric_enabled()));
        FP_ROW.with(|r| r.replace(fp.downgrade()));
        g.add(&fp);
        let opts = vec![
            ("IMMEDIATELY".to_string(), t("As soon as you leave the app").to_string()),
            ("MINUTE_1".into(), t("After 1 minute away").into()),
            ("MINUTES_5".into(), t("After 5 minutes away").into()),
            ("MINUTES_15".into(), t("After 15 minutes away").into()),
            ("HOUR_1".into(), t("After 1 hour away").into()),
            ("RESTART".into(), t("Only when the app restarts").into()),
        ];
        g.add(&widgets::choice_row(win, t("Lock again"), Some("preferences-system-time-symbolic"), opts, p.lock_timeout.clone(), |v| {
            prefs::update(|p| p.lock_timeout = v.clone());
        }));
    }
    body.append(&g.root);

    let g = Group::new(Some(t("Documents")));
    g.add(&widgets::switch_row(t("Live updates"), Some(t("While the Inbox, the Documents list or a document is open, PaperCtrl checks your server every 30 seconds and shows what changed by itself. Nothing is checked while the app is in the background.")), Some("view-refresh-symbolic"), p.live_updates, |on| {
        prefs::update(|p| p.live_updates = on);
    }));
    let w = win.clone();
    g.add(&widgets::switch_row(t("Offer for PDFs and pictures"), Some(t("PaperCtrl shows up under \"Open with\" for PDF files and pictures, to upload them to Paperless. It never opens them by default.")), Some("document-send-symbolic"), crate::data::openwith::enabled(), move |on| {
        if !crate::data::openwith::set(on) {
            w.toast(t("Couldn't save the settings."));
        }
    }));
    body.append(&g.root);

    let g = Group::new(Some(t("Scanning"))).with_footer(t("Standard suits most letters and bills. High keeps fine print sharper but makes larger files."));
    g.add(&widgets::choice_row(win, t("PDF quality"), Some("document-page-setup-symbolic"), prefs::QUALITIES.iter().map(|(k, l)| (k.to_string(), t(l).to_string())).collect(), p.pdf_quality.clone(), |v| {
        prefs::update(|p| p.pdf_quality = v.clone());
    }));
    g.add(&widgets::switch_row(t("Capture automatically"), Some(t("Takes the picture once the page holds still")), Some("camera-photo-symbolic"), p.auto_capture, |on| {
        prefs::update(|p| p.auto_capture = on);
    }));
    body.append(&g.root);
    body.append(&backup_group(win, body));
}

// ---------------------------------------------------------------- back up and restore

/// PaperCtrl's own settings as a file (SettingsBackup.kt). Never servers, logins, tokens, certificates,
/// the app lock, the ntfy set-up, uploads, scans or kept documents. The two privacy switches are only
/// ever turned on by an import.
#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Backup {
    app: String,
    format: i64,
    scan_filter: Option<String>,
    auto_capture: Option<bool>,
    pdf_quality: Option<String>,
    documents_grid: Option<bool>,
    notify_added: Option<bool>,
    notify_failed: Option<bool>,
    inbox_digest: Option<bool>,
    live_updates: Option<bool>,
    hide_screenshots: Option<bool>,
    hide_recents: Option<bool>,
}

const MAX_BYTES: u64 = 64 * 1024;

fn encode(p: &prefs::Prefs) -> String {
    serde_json::to_string(&Backup {
        app: "PaperCtrl".into(),
        format: 1,
        scan_filter: Some(p.scan_filter.clone()),
        auto_capture: Some(p.auto_capture),
        pdf_quality: Some(p.pdf_quality.clone()),
        documents_grid: Some(p.documents_grid),
        notify_added: Some(p.notify_added),
        notify_failed: Some(p.notify_failed),
        inbox_digest: Some(p.inbox_digest),
        live_updates: Some(p.live_updates),
        hide_screenshots: Some(p.hide_screenshots),
        hide_recents: Some(p.hide_recents),
    })
    .unwrap_or_default()
}

fn apply_to(b: &Backup, cur: &prefs::Prefs) -> prefs::Prefs {
    let mut n = cur.clone();
    if let Some(f) = b.scan_filter.as_deref().and_then(crate::scan::engine::ScanFilter::from_name) {
        n.scan_filter = f.name().into();
    }
    if let Some(v) = b.auto_capture {
        n.auto_capture = v;
    }
    if let Some(q) = b.pdf_quality.as_deref().filter(|q| prefs::QUALITIES.iter().any(|(k, _)| k == q)) {
        n.pdf_quality = q.into();
    }
    if let Some(v) = b.documents_grid {
        n.documents_grid = v;
    }
    if let Some(v) = b.notify_added {
        n.notify_added = v;
    }
    if let Some(v) = b.notify_failed {
        n.notify_failed = v;
    }
    if let Some(v) = b.inbox_digest {
        n.inbox_digest = v;
    }
    if let Some(v) = b.live_updates {
        n.live_updates = v;
    }
    n.hide_screenshots = cur.hide_screenshots || b.hide_screenshots == Some(true);
    n.hide_recents = cur.hide_recents || b.hide_recents == Some(true);
    n
}

/// What importing would replace, one line per setting.
fn changes(a: &prefs::Prefs, b: &prefs::Prefs) -> Vec<String> {
    let on_off = |v: bool| if v { t("On") } else { t("Off") };
    let line = |title: &str, from: &str, to: &str| f("{title}: {from} → {to}", &[("title", &title), ("from", &from), ("to", &to)]);
    let mut out = vec![];
    for (title, x, y) in [
        (t("Document added"), a.notify_added, b.notify_added),
        (t("Upload failed"), a.notify_failed, b.notify_failed),
        (t("Daily inbox reminder"), a.inbox_digest, b.inbox_digest),
        (t("Live updates"), a.live_updates, b.live_updates),
    ] {
        if x != y {
            out.push(line(title, on_off(x), on_off(y)));
        }
    }
    if a.pdf_quality != b.pdf_quality {
        out.push(line(t("PDF quality"), prefs::quality_label(&a.pdf_quality), prefs::quality_label(&b.pdf_quality)));
    }
    if a.auto_capture != b.auto_capture {
        out.push(line(t("Capture automatically"), on_off(a.auto_capture), on_off(b.auto_capture)));
    }
    if a.scan_filter != b.scan_filter {
        let l = |s: &str| crate::ui::review::filter_label(crate::scan::engine::ScanFilter::from_name(s).unwrap_or(crate::scan::engine::ScanFilter::Enhanced));
        out.push(line(t("Scan filter"), l(&a.scan_filter), l(&b.scan_filter)));
    }
    if a.documents_grid != b.documents_grid {
        let l = |g: bool| if g { t("Grid") } else { t("List") };
        out.push(line(t("Documents view"), l(a.documents_grid), l(b.documents_grid)));
    }
    out
}

fn backup_group(win: &Window, body: &gtk::Box) -> gtk::Box {
    let g = Group::new(Some(t("Back up and restore"))).with_footer(t("The file holds PaperCtrl's own settings only. Servers, logins, tokens, confirmed certificates, the app lock and its PIN, the ntfy set-up, uploads, scans and kept documents are never in it. An import never turns \"Hide in screenshots\" or \"Hide in recent apps\" off."));
    let w = win.clone();
    g.add(&widgets::button_row(t("Export settings"), Some(t("Save your settings to a file you choose")), Some("document-save-symbolic"), move || {
        let fd = gtk::FileDialog::builder().title(t("Export settings")).initial_name(format!("paperctrl-settings-{}.json", crate::fmt::today())).build();
        crate::ui::lock::expect_return();
        let w2 = w.clone();
        fd.save(Some(w.widget()), gtk::gio::Cancellable::NONE, move |r| {
            let Ok(file) = r else { return };
            let ok = file.path().is_some_and(|p| crate::data::save_as::write(&p, encode(&prefs::load()).as_bytes()).is_ok());
            w2.toast(if ok { t("Settings exported.") } else { t("Couldn't write the file.") });
        });
    }));
    let (w, b) = (win.clone(), body.clone());
    g.add(&widgets::button_row(t("Import settings"), Some(t("Read settings from a file; you see what changes first")), Some("document-open-symbolic"), move || {
        let fd = gtk::FileDialog::builder().title(t("Import settings")).build();
        crate::ui::lock::expect_return();
        let (w2, b2) = (w.clone(), b.clone());
        fd.open(Some(w.widget()), gtk::gio::Cancellable::NONE, move |r| {
            let Ok(file) = r else { return };
            // A settings file is tiny; anything bigger isn't one and isn't read further.
            let backup: Option<Backup> = file.path().and_then(|p| {
                let m = std::fs::metadata(&p).ok()?;
                if m.len() > MAX_BYTES {
                    return None;
                }
                serde_json::from_slice(&std::fs::read(p).ok()?).ok()
            });
            let Some(backup) = backup.filter(|b| b.app == "PaperCtrl" && (1..=1).contains(&b.format)) else {
                w2.toast(t("This isn't a PaperCtrl settings file, or it's from a newer version."));
                return;
            };
            let cur = prefs::load();
            let after = apply_to(&backup, &cur);
            let lines = changes(&cur, &after);
            if lines.is_empty() {
                w2.toast(t("Your settings already match this file."));
                return;
            }
            let (w3, b3) = (w2.clone(), b2.clone());
            widgets::confirm(&w2, t("Import these settings?"), Some(&format!("{}\n\n{}", t("These settings will be replaced:"), lines.join("\n"))), t("Import"), false, move || {
                // Applied on top of what is stored now.
                let (_, saved) = prefs::change(|p| *p = apply_to(&backup, p));
                crate::notify::apply();
                if saved {
                    w3.toast(t("Settings imported."));
                }
                fill(&w3, &b3);
            });
        });
    }));
    g.root
}

// ---------------------------------------------------------------- push from Paperless (ntfy)

/// Notifications from Paperless itself (documents added by email or the consume folder) through your own
/// ntfy server, with the workflow setup spelled out. On Linux PaperCtrl listens to its ntfy topic itself.
fn ntfy(win: &Window) {
    let body = widgets::column();
    let (page, _) = widgets::page(t("Push from Paperless (ntfy)"), &widgets::scroll(&body));
    let draw: Rc<std::cell::RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(std::cell::RefCell::new(None));
    let fill: Rc<dyn Fn()> = {
        let (win, body, draw) = (win.clone(), body.clone(), draw.clone());
        Rc::new(move || {
            widgets::clear_box(&body);
            let Some(again) = draw.borrow().clone() else { return };
            let p = prefs::load();
            let intro = widgets::text(t("Paperless can tell your phone when documents arrive by email or through the consume folder, through your own ntfy server. PaperCtrl listens on a private topic there; a Paperless workflow sends to it."), &["dim-label"]);
            intro.set_margin_start(22);
            intro.set_margin_end(22);
            intro.set_margin_top(8);
            body.append(&intro);
            let g = Group::new(None).with_footer(t("Your ntfy server, for example https://ntfy.example.com. PaperCtrl's own notifications about uploads and the inbox reminder keep working without it."));
            let server = adw::EntryRow::builder().title(t("ntfy server")).text(&p.push_server).input_purpose(gtk::InputPurpose::Url).show_apply_button(true).build();
            crate::ui::hint::fits(&server);
            {
                let again = again.clone();
                server.connect_apply(move |e| {
                    let mut v = e.text().trim().trim_end_matches('/').to_string();
                    if !v.is_empty() && !v.contains("://") {
                        v = format!("https://{v}");
                    }
                    prefs::update(|p| p.push_server = v.clone());
                    crate::notify::apply();
                    again();
                });
            }
            g.add(&server);
            let enabled = p.push_enabled && !p.push_server.is_empty();
            let sw = widgets::switch_row(t("Notifications from Paperless"), Some(t("Through your ntfy server")), Some("preferences-system-notifications-symbolic"), enabled, {
                let (again, w) = (again.clone(), win.clone());
                move |on| {
                    if on && prefs::load().push_server.is_empty() {
                        w.toast(t("ntfy server"));
                        again();
                        return;
                    }
                    prefs::update(|p| {
                        p.push_enabled = on;
                        if on && p.push_topic.is_empty() {
                            p.push_topic = crate::notify::new_topic();
                        }
                    });
                    crate::notify::apply();
                    again();
                }
            });
            g.add(&sw);
            body.append(&g.root);
            if !enabled {
                return;
            }
            let Some(endpoint) = crate::notify::endpoint() else { return };
            let state = crate::notify::push_state();
            let g = Group::new(Some(t("PaperCtrl's push address")));
            match state {
                crate::notify::PushState::Connecting | crate::notify::PushState::Off => {
                    g.add(&widgets::row(t("Waiting for ntfy…"), None, None));
                }
                crate::notify::PushState::Unavailable => {
                    g.add(&widgets::row(t("ntfy temporarily unavailable"), Some(t("ntfy can't reach your ntfy server right now. The address stays the same, and notifications arrive again once it's back.")), Some("network-offline-symbolic")));
                }
                crate::notify::PushState::Connected => {}
            }
            let r = widgets::row(&endpoint, None, None);
            let (w, e2) = (win.clone(), endpoint.clone());
            r.add_suffix(&widgets::icon_button("edit-copy-symbolic", t("Copy"), move |_| widgets::copy(&w, &e2)));
            g.add(&r);
            let (w, e3) = (win.clone(), endpoint.clone());
            g.add(&widgets::button_row(t("Send a test"), Some(t("Sends a test message to the address above")), Some("mail-send-symbolic"), move || {
                let (w2, e4) = (w.clone(), e3.clone());
                rt::spawn_local(async move {
                    if !rt::run(crate::notify::send_test(e4)).await {
                        w2.toast(t("The test didn't go through. Check that the address is reachable from this phone."));
                    }
                });
            }));
            body.append(&g.root);
            let g = Group::new(Some(t("Set up Paperless")));
            let steps = widgets::text(t("1. In Paperless, open Workflows and add one.\n2. Trigger: Document Added (and, if you like, Document Updated).\n3. Action: Webhook. URL: PaperCtrl's push address above. Turn on “Send as JSON” and leave “Use parameters” off.\n4. Body: paste the text below.\n5. Save. The next document Paperless adds shows up as a notification."), &[]);
            steps.set_margin_start(20);
            steps.set_margin_end(20);
            steps.set_margin_top(10);
            steps.set_margin_bottom(10);
            g.add(&gtk::ListBoxRow::builder().child(&steps).activatable(false).build());
            let r = widgets::row(t("Webhook body"), None, None);
            let w = win.clone();
            r.add_suffix(&widgets::icon_button("edit-copy-symbolic", t("Copy"), move |_| widgets::copy(&w, crate::notify::WEBHOOK_BODY)));
            g.add(&r);
            let code = gtk::Label::builder().label(crate::notify::WEBHOOK_BODY).wrap(true).wrap_mode(gtk::pango::WrapMode::Char).selectable(true).xalign(0.0).css_classes(["mono", "caption"]).margin_start(20).margin_end(20).margin_top(4).margin_bottom(4).build();
            g.add(&gtk::ListBoxRow::builder().child(&code).activatable(false).build());
            let note = widgets::text(t("If your ntfy server is on your home network, Paperless may block webhooks to local addresses: set PAPERLESS_WEBHOOKS_ALLOW_INTERNAL_REQUESTS=true on the server, or use ntfy's public HTTPS address."), &["caption", "dim-label"]);
            note.set_margin_start(20);
            note.set_margin_end(20);
            note.set_margin_top(10);
            note.set_margin_bottom(10);
            g.add(&gtk::ListBoxRow::builder().child(&note).activatable(false).build());
            body.append(&g.root);
        })
    };
    draw.replace(Some(fill.clone()));
    // (It holds itself, and with it the whole page: let go when the page closes.)
    crate::ui::release::on_close(&body, move || drop(draw.take()));
    fill();
    {
        let f2 = fill.clone();
        crate::notify::watch(&body, move || f2());
    }
    win.push(&page);
}
