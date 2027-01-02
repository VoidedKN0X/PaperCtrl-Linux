// SPDX-License-Identifier: GPL-3.0-only
//! Notifications (Notifications.kt, Push.kt, Background.kt): upload progress and results, the daily
//! inbox reminder, and push from Paperless through your own ntfy server.
//!
//! PaperCtrl keeps running with the window closed while something needs it (uploads waiting, the inbox
//! reminder, ntfy), and then also starts at login (an XDG autostart entry with --background).
//!
//! Push: PaperCtrl subscribes to its own ntfy topic over HTTP streaming (ntfy's /json endpoint); a
//! Paperless workflow webhook posts to it. Notification text never includes document contents, and with
//! the app lock on only the title is shown, never a file name or document title.

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use futures_util::StreamExt;
use gtk::{gio, glib};

use crate::data::{lock, prefs, queue, servers};
use crate::i18n::{p, t};
use crate::rt;

/// The body to paste into a Paperless workflow's webhook action (sent as JSON).
pub const WEBHOOK_BODY: &str = r#"{"event": "added", "id": "{{doc_id}}", "title": "{{doc_title}}", "correspondent": "{{correspondent}}"}"#;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PushState {
    Off,
    Connecting,
    Connected,
    Unavailable,
}

thread_local! {
    static APP: RefCell<Option<adw::Application>> = const { RefCell::new(None) };
    static PUSH: RefCell<Option<(String, rt::TaskGuard)>> = const { RefCell::new(None) };
    static PUSH_STATE: Cell<PushState> = const { Cell::new(PushState::Off) };
    static WATCHERS: RefCell<Vec<(glib::WeakRef<gtk::Widget>, std::rc::Weak<dyn Fn()>)>> = const { RefCell::new(Vec::new()) };
}

pub fn push_state() -> PushState {
    if crate::ntfyctrl::in_use() {
        // NtfyCtrl holds the stream: its state, in the same words.
        let p = prefs::load();
        if !(p.push_enabled && !p.push_server.is_empty() && !p.push_topic.is_empty()) {
            return PushState::Off;
        }
        return match crate::ntfyctrl::stream_state(&p.push_server, &p.push_topic).as_deref() {
            Some("connected") => PushState::Connected,
            Some("waiting") | Some("failed") => PushState::Unavailable,
            _ => PushState::Connecting,
        };
    }
    PUSH_STATE.with(|p| p.get())
}

pub fn watch(owner: &impl IsA<gtk::Widget>, f: impl Fn() + 'static) {
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    WATCHERS.with(|w| w.borrow_mut().push((weak, crate::ui::release::tie(owner, std::rc::Rc::new(f) as std::rc::Rc<dyn Fn()>))));
}

fn changed() {
    let list: Vec<_> = WATCHERS.with(|w| {
        let mut w = w.borrow_mut();
        w.retain(|(r, f)| r.upgrade().is_some() && f.strong_count() > 0);
        w.iter().filter_map(|(_, f)| f.upgrade()).collect()
    });
    for f in list {
        f();
    }
}

/// With the app lock on, notifications only show their title.
fn hide_names() -> bool {
    lock::enabled()
}

/// Whether PaperCtrl keeps running with the window closed.
pub fn keeps_running() -> bool {
    let p = prefs::load();
    if !p.run_in_background {
        return false;
    }
    let uploads = queue::items().iter().any(|i| i.is_active());
    if crate::ntfyctrl::in_use() {
        // Handed over to NtfyCtrl, only waiting uploads need PaperCtrl running.
        return uploads;
    }
    p.push_enabled || p.inbox_digest || uploads
}

/// Runs `f` with the application on the main loop (from any thread).
fn with_app(f: impl FnOnce(&adw::Application) + Send + 'static) {
    glib::MainContext::default().invoke(move || {
        if let Some(app) = APP.with(|a| a.borrow().clone()) {
            f(&app);
        }
    });
}

fn notification(title: &str, body: Option<&str>, open: &str) -> crate::ntfyctrl::Note {
    let mut n = crate::ntfyctrl::Note::new(title);
    if let Some(b) = body.filter(|b| !b.is_empty()) {
        n.set_body(Some(b));
    }
    n.set_icon(&gio::ThemedIcon::new(crate::APP_ID));
    n.set_default_action_and_target_value("app.open", Some(&open.to_variant()));
    n
}

// ---------------------------------------------------------------- uploads

/// The upload notification while a file is sent (`sending`) or Paperless processes it.
pub fn progress(item: &queue::Item, sending: bool) {
    let (id, name) = (item.id.clone(), item.file_name.clone());
    with_app(move |app| {
        let body = if hide_names() {
            None
        } else if sending {
            Some(crate::i18n::f("Sending {name}", &[("name", &name)]))
        } else {
            Some(crate::i18n::f("Paperless is processing {name}", &[("name", &name)]))
        };
        let mut n = notification(t("Uploading to Paperless"), body.as_deref(), "queue");
        n.set_priority(gio::NotificationPriority::Low);
        n.set_category(Some("transfer"));
        crate::ntfyctrl::send(app, Some(&format!("progress:{id}")), &n);
    });
}

pub fn progress_done(id: &str) {
    let id = id.to_string();
    with_app(move |app| crate::ntfyctrl::withdraw(app, &format!("progress:{id}")));
}

pub fn added(item: &queue::Item, title: Option<String>) {
    let (id, name, doc) = (item.id.clone(), item.file_name.clone(), item.document_id);
    with_app(move |app| {
        crate::ntfyctrl::withdraw(app, &format!("progress:{id}"));
        if !prefs::load().notify_added {
            return;
        }
        let body = if hide_names() { None } else { Some(title.unwrap_or(name)) };
        let open = doc.map(|d| format!("document/{d}")).unwrap_or_else(|| "queue".into());
        let mut n = notification(t("Document added"), body.as_deref(), &open);
        n.set_category(Some("transfer.complete"));
        crate::ntfyctrl::send(app, Some(&format!("result:{id}")), &n);
    });
}

pub fn failed(item: &queue::Item, message: &str) {
    let (id, name, message) = (item.id.clone(), item.file_name.clone(), message.to_string());
    with_app(move |app| {
        crate::ntfyctrl::withdraw(app, &format!("progress:{id}"));
        if !prefs::load().notify_failed {
            return;
        }
        let body = if hide_names() { None } else { Some(format!("{name}: {message}")) };
        let mut n = notification(t("Upload failed"), body.as_deref(), "queue");
        n.set_category(Some("transfer.error"));
        crate::ntfyctrl::send(app, Some(&format!("result:{id}")), &n);
    });
}

/// Removes an item's notifications (it was removed, or its server was).
pub fn cancel_item(id: &str) {
    let id = id.to_string();
    with_app(move |app| {
        crate::ntfyctrl::withdraw(app, &format!("progress:{id}"));
        crate::ntfyctrl::withdraw(app, &format!("result:{id}"));
    });
}

/// The queue changed: keep running (and start at login) while uploads wait.
pub fn queue_changed() {
    apply_background();
}

/// Paperless refused the saved token: said once, for nothing arrives any more. Not while the window shows it itself.
pub fn post_refused() {
    with_app(|app| {
        if crate::ui::window::Window::current().is_some_and(|w| w.widget().is_visible()) {
            return;
        }
        let n = notification(t("Can't sign in to Paperless"), Some(t("Your server refused the saved sign-in, so no reminders arrive. Open PaperCtrl to sign in again.")), "inbox");
        crate::ntfyctrl::send(app, Some("refused"), &n);
    });
}

/// The window is open: it says so itself.
pub fn withdraw_refused() {
    with_app(|app| crate::ntfyctrl::withdraw(app, "refused"));
}

// ---------------------------------------------------------------- the inbox reminder

/// The daily "documents in your inbox" reminder, around 9:00 when documents wait.
fn digest_tick() {
    digest_then(|| {});
}

/// `digest_tick`, then `done`.
fn digest_then(done: impl FnOnce() + 'static) {
    let pr = prefs::load();
    if !pr.inbox_digest || servers::sealed_shut() {
        done();
        return;
    }
    let now = glib::DateTime::now_local().ok();
    let hour = now.as_ref().map(|d| d.hour()).unwrap_or(0);
    let today = crate::fmt::today();
    if hour < 9 || pr.digest_day == today {
        done();
        return;
    }
    let Some(session) = servers::active() else {
        done();
        return;
    };
    rt::spawn_local(async move {
        let _done = Finally(Some(Box::new(done)));
        let client = session.client.clone();
        let count = rt::run(async move {
            let md = crate::data::metadata::load(&client, false).await.ok()?;
            let inbox = md.inbox_tags();
            if inbox.is_empty() {
                return Some(0);
            }
            let ids = inbox.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
            client.documents(&[("tags__id__in".into(), ids)], 1, 1).await.ok().map(|p| p.count)
        })
        .await;
        let Some(count) = count else { return };
        prefs::update(|p| p.digest_day = today.clone());
        if count > 0 {
            if let Some(app) = APP.with(|a| a.borrow().clone()) {
                let mut n = notification(&p("{n} document in your inbox", "{n} documents in your inbox", count, &[]), Some(t("Tap to sort them.")), "inbox");
                n.set_priority(gio::NotificationPriority::Low);
                crate::ntfyctrl::send(&app, Some("digest"), &n);
            }
        }
    });
}

/// Runs its function when dropped (at every way out).
struct Finally(Option<Box<dyn FnOnce()>>);

impl Drop for Finally {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

/// NtfyCtrl woke PaperCtrl: a push from Paperless on its topic (shown, as from its own stream) or the
/// inbox reminder's time.
pub fn on_wake(trigger: crate::ntfyctrl::Trigger, work: crate::ntfyctrl::Work) {
    match trigger {
        crate::ntfyctrl::Trigger::Push { message, .. } => {
            if prefs::load().push_enabled {
                show_push(&message);
            }
            work.finish();
        }
        _ => digest_then(move || work.finish()),
    }
}

/// What NtfyCtrl does for PaperCtrl: the push topic and the daily inbox reminder (around 9:00).
fn registration(p: &prefs::Prefs) -> crate::ntfyctrl::Registration {
    let push = p.push_enabled && !p.push_server.is_empty() && !p.push_topic.is_empty();
    let uploads = queue::items().iter().any(|i| i.is_active());
    crate::ntfyctrl::Registration {
        name: "PaperCtrl",
        enabled: push || p.inbox_digest || uploads,
        topics: if push { vec![(p.push_server.clone(), p.push_topic.clone())] } else { vec![] },
        check_every_min: 0,
        first_check_after_s: 0,
        push_min_gap_s: 0,
        // At 9:00, and 30 seconds after login in case 9:00 went by with the phone off.
        extra_checks: if p.inbox_digest { vec![crate::ntfyctrl::Extra { kind: "digest".into(), every_min: 0, first_after_s: 30, daily_at_min: Some(9 * 60) }] } else { vec![] },
        // Waiting uploads are sent by PaperCtrl itself.
        resident: uploads,
        background_args: vec!["--background".into()],
        categories: vec![],
        settings_action: String::new(),
    }
}

// ---------------------------------------------------------------- push from Paperless (ntfy)

/// A new random ntfy topic ("up" + 12 letters and digits, as ntfy's own UnifiedPush topics).
pub fn new_topic() -> String {
    use rand::Rng;
    let chars: Vec<char> = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789".chars().collect();
    let mut r = rand::thread_rng();
    format!("up{}", (0..22).map(|_| chars[r.gen_range(0..chars.len())]).collect::<String>())
}

/// PaperCtrl's push address: <ntfy server>/<topic>.
pub fn endpoint() -> Option<String> {
    let p = prefs::load();
    if p.push_server.is_empty() || p.push_topic.is_empty() {
        return None;
    }
    Some(format!("{}/{}", p.push_server.trim_end_matches('/'), p.push_topic))
}

enum PushEvent {
    Open,
    Message(String),
    Down,
}

fn start_push(server: String, topic: String) {
    let key = format!("{server}/{topic}");
    if PUSH.with(|p| p.borrow().as_ref().map(|(k, _)| k == &key)).unwrap_or(false) {
        return;
    }
    PUSH_STATE.with(|p| p.set(PushState::Connecting));
    let url = format!("{}/{}/json", server.trim_end_matches('/'), topic);
    let guard = rt::forward(
        move || subscribe(url),
        |ev: PushEvent| {
            match ev {
                PushEvent::Open => PUSH_STATE.with(|p| p.set(PushState::Connected)),
                PushEvent::Down => PUSH_STATE.with(|p| p.set(PushState::Unavailable)),
                PushEvent::Message(m) => {
                    PUSH_STATE.with(|p| p.set(PushState::Connected));
                    if prefs::load().push_enabled {
                        show_push(&m);
                    }
                }
            }
            changed();
        },
    );
    PUSH.with(|p| p.replace(Some((key, guard))));
}

/// Follows the ntfy topic, reconnecting with a growing pause, for as long as somebody asks.
async fn listen(url: &str, tx: &async_channel::Sender<PushEvent>) {
    let client = reqwest::Client::builder()
        .referer(false)
        .use_preconfigured_tls(crate::api::tls::client_config(None))
        .user_agent(crate::api::USER_AGENT)
        .connect_timeout(std::time::Duration::from_secs(15))
        // ntfy sends a keepalive every 45 s.
        .read_timeout(std::time::Duration::from_secs(120))
        .build();
    let Ok(client) = client else { return };
    let mut pause = 5u64;
    loop {
        if let Ok(r) = client.get(url).send().await {
            if r.status().is_success() {
                pause = 5;
                let mut body = r.bytes_stream();
                let mut buf = Vec::new();
                while let Some(Ok(chunk)) = body.next().await {
                    buf.extend_from_slice(&chunk);
                    while let Some(i) = buf.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = buf.drain(..=i).collect();
                        let v = serde_json::from_slice::<serde_json::Value>(&line).ok();
                        let out = match v.as_ref().and_then(|v| v.get("event")).and_then(|e| e.as_str()) {
                            Some("open") => Some(PushEvent::Open),
                            Some("message") => Some(PushEvent::Message(v.as_ref().and_then(|v| v.get("message")).and_then(|m| m.as_str()).unwrap_or("").to_string())),
                            _ => None,
                        };
                        if let Some(o) = out {
                            if tx.send(o).await.is_err() {
                                return;
                            }
                        }
                    }
                }
            }
        }
        if tx.send(PushEvent::Down).await.is_err() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_secs(pause)).await;
        pause = (pause * 2).min(300);
    }
}

/// The ntfy subscription as a stream of events; its connection goes when nobody listens any more (turned off, or
/// another address).
fn subscribe(url: String) -> async_channel::Receiver<PushEvent> {
    let (tx, rx) = async_channel::unbounded::<PushEvent>();
    rt::rt().spawn(async move {
        tokio::select! {
            _ = listen(&url, &tx) => {}
            _ = tx.closed() => {}
        }
    });
    rx
}

/// Turns a pushed message into a notification (Push.show).
pub fn show_push(text: &str) {
    let Some(app) = APP.with(|a| a.borrow().clone()) else { return };
    let text = text.trim();
    let json: Option<serde_json::Value> = serde_json::from_str(text).ok().filter(|v: &serde_json::Value| v.is_object());
    let Some(j) = json else {
        let body = if hide_names() { None } else { Some(text.chars().take(300).collect::<String>()) };
        let n = notification(t("Paperless"), body.as_deref(), "inbox");
        crate::ntfyctrl::send(&app, Some(&format!("event:{}", crate::fmt::now_ms() % 10000)), &n);
        return;
    };
    let s = |k: &str| j.get(k).map(|v| match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    });
    let id = s("id").and_then(|x| x.parse::<i64>().ok());
    let title = s("title").filter(|x| !x.trim().is_empty() && !x.contains("{{"));
    let corr = s("correspondent").filter(|x| !x.trim().is_empty() && x != "None" && !x.contains("{{"));
    let event = s("event").unwrap_or_default();
    let heading = match event.as_str() {
        "added" | "" => t("Document added to Paperless").to_string(),
        "updated" => t("Document updated").to_string(),
        // Anyone who knows the topic can post, so their own wording only becomes the title while the app
        // lock is off.
        other if hide_names() => {
            let _ = other;
            t("Paperless").to_string()
        }
        other => {
            let e: String = other.chars().take(60).collect();
            let mut c = e.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    };
    let body = [title, corr].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let body = if hide_names() || body.is_empty() { None } else { Some(body) };
    let open = id.map(|d| format!("document/{d}")).unwrap_or_else(|| "inbox".into());
    let n = notification(&heading, body.as_deref(), &open);
    let key = id.map(|d| format!("event:{d}")).unwrap_or_else(|| format!("event:{}", crate::fmt::now_ms() % 10000));
    crate::ntfyctrl::send(&app, Some(&key), &n);
}

/// Posts a test message to the push address, as a Paperless workflow would.
pub async fn send_test(endpoint: String) -> bool {
    let client = reqwest::Client::builder().referer(false).use_preconfigured_tls(crate::api::tls::client_config(None)).user_agent(crate::api::USER_AGENT).timeout(std::time::Duration::from_secs(15)).build();
    let Ok(client) = client else { return false };
    let body = serde_json::json!({"event": "test", "title": t("Test from PaperCtrl")}).to_string();
    client.post(&endpoint).header("Content-Type", "application/json").body(body).send().await.map(|r| r.status().is_success()).unwrap_or(false)
}

// ---------------------------------------------------------------- running in the background

thread_local! {
    static HELD: RefCell<Option<gio::ApplicationHoldGuard>> = const { RefCell::new(None) };
}

/// Applies the settings: the ntfy subscription, staying alive with the window closed and starting at login.
pub fn apply() {
    let p = prefs::load();
    if crate::ntfyctrl::in_use() {
        PUSH.with(|x| x.replace(None));
        PUSH_STATE.with(|x| x.set(PushState::Off));
        apply_background();
        changed();
        return;
    }
    if p.push_enabled && !p.push_server.is_empty() && !p.push_topic.is_empty() {
        start_push(p.push_server.clone(), p.push_topic.clone());
    } else {
        PUSH.with(|x| x.replace(None));
        PUSH_STATE.with(|x| x.set(PushState::Off));
    }
    apply_background();
    changed();
}

/// Brings the autostart entry and the NtfyCtrl registration in line with the settings.
pub fn refresh_background() {
    apply_background();
}

fn apply_background() {
    if !prefs::load().run_in_background {
        // "Run in the background" off: nothing starts PaperCtrl, and it ends with its window.
        crate::ntfyctrl::unregister();
        set_autostart(false);
        return;
    }
    if crate::ntfyctrl::in_use() {
        // NtfyCtrl listens and keeps the time (and starts PaperCtrl at login for waiting uploads).
        set_autostart(false);
        crate::ntfyctrl::register(&registration(&prefs::load()));
        return;
    }
    crate::ntfyctrl::unregister();
    let on = keeps_running();
    set_autostart(on);
}

fn set_autostart(on: bool) {
    let dir = glib::user_config_dir().join("autostart");
    let file = dir.join("com.vknxworks.PaperCtrl.Background.desktop");
    if !on {
        let _ = std::fs::remove_file(file);
        return;
    }
    // Written again when it differs (a path that changed, or one with " (deleted)" from an update).
    let exe = installed_exe();
    let _ = std::fs::create_dir_all(&dir);
    let text = format!("[Desktop Entry]\nType=Application\nName=PaperCtrl (background)\nComment=Uploads, the inbox reminder and push from Paperless\nExec={exe} --background\nIcon=com.vknxworks.PaperCtrl\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n");
    if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
        let _ = std::fs::write(file, text);
    }
}

/// Called once at start-up.
pub fn start(app: &adw::Application) {
    APP.with(|a| a.replace(Some(app.clone())));
    // Woken by NtfyCtrl without a window: it ends by itself once the wake-up is handled.
    if !crate::ntfyctrl::service_mode() {
        HELD.with(|h| h.replace(Some(app.hold())));
    }
    apply();
    if !crate::ntfyctrl::in_use() {
        glib::timeout_add_seconds_local_once(30, digest_tick);
        glib::timeout_add_seconds_local(15 * 60, || {
            digest_tick();
            glib::ControlFlow::Continue
        });
    }
    // Started in the background with nothing to do (the last upload finished): stop again.
    glib::timeout_add_seconds_local(60, || {
        let visible = crate::ui::window::Window::current().is_some_and(|w| w.widget().is_visible());
        if !visible && !keeps_running() {
            if let Some(app) = APP.with(|a| a.borrow().clone()) {
                app.quit();
            }
        }
        glib::ControlFlow::Continue
    });
}


/// The path to start this app by (autostart entries, NtfyCtrl): the running binary's, without the
/// " (deleted)" Linux adds to /proc/self/exe while an update replaces the file; if that file is gone,
/// the installed one in ~/.local/bin, or just the program's name.
pub fn installed_exe() -> String {
    let exe = std::env::current_exe().ok().map(|p| p.display().to_string()).unwrap_or_default();
    let exe = exe.strip_suffix(" (deleted)").unwrap_or(&exe).to_string();
    let name = std::path::Path::new(&exe).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let local = gtk::glib::home_dir().join(".local/bin").join(&name);
    if !exe.is_empty() && std::path::Path::new(&exe).is_file() {
        exe
    } else if !name.is_empty() && local.is_file() {
        local.display().to_string()
    } else {
        name
    }
}

#[cfg(test)]
mod push_tests {
    use std::io::{Read, Write};
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_connection_goes_when_push_is_turned_off() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let rx = subscribe(format!("http://{}/topic/json", l.local_addr().unwrap()));
        let (mut c, _) = l.accept().unwrap();
        c.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let mut b = [0u8; 4096];
        assert!(c.read(&mut b).unwrap() > 0);
        c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\n\r\n{\"event\":\"open\"}\n{\"event\":\"message\",\"message\":\"hello\"}\n").unwrap();
        assert!(matches!(rx.recv_blocking(), Ok(PushEvent::Open)));
        assert!(matches!(rx.recv_blocking(), Ok(PushEvent::Message(m)) if m == "hello"));
        drop(rx);
        // (Closed, not still open after a minute.)
        assert!(matches!(c.read(&mut b), Ok(0) | Err(_)) && c.peek(&mut b).is_ok_and(|n| n == 0));
    }
}
