// SPDX-License-Identifier: GPL-3.0-only
//! Document lists shared by the Inbox and the Documents tab (DocumentListModel.kt,
//! DocumentComponents.kt): a paged list that loads as you scroll and falls back to the last saved first
//! page when the server can't be reached, its rows and grid cards, thumbnails and selection.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use crate::api::models::Document;
use crate::data::files;
use crate::data::metadata::Metadata;
use crate::data::query::Query;
use crate::data::servers;
use crate::i18n::t;
use crate::rt;

// ---------------------------------------------------------------- metadata

thread_local! {
    static THUMBS: RefCell<HashMap<String, gdk::Texture>> = RefCell::new(HashMap::new());
}

/// Tags, correspondents and the rest for the active server, from the cache or loaded once; `on` gets
/// them (twice when a cached copy is refreshed).
pub fn metadata(force: bool, on: impl Fn(Rc<Metadata>) + 'static) {
    let Some(s) = servers::active() else { return };
    if let Some(m) = crate::data::metadata::cached(&s.server.id) {
        on(Rc::new((*m).clone()));
        if !force {
            return;
        }
    }
    rt::spawn_local(async move {
        let c = s.client.clone();
        if let Ok(m) = rt::run(async move { crate::data::metadata::load(&c, force).await }).await {
            on(Rc::new((*m).clone()));
        }
    });
}

/// Like [metadata] without a forced reload, and `failed` hears why when nothing is cached and the
/// server can't be asked (a screen that needs the tags first can then say so instead of waiting).
pub fn metadata_or(on: impl Fn(Rc<Metadata>) + 'static, failed: impl Fn(String) + 'static) {
    let Some(s) = servers::active() else {
        if let Some(why) = servers::active_unread() {
            failed(why.into());
        }
        return;
    };
    if let Some(m) = crate::data::metadata::cached(&s.server.id) {
        on(Rc::new((*m).clone()));
        return;
    }
    rt::spawn_local(async move {
        let c = s.client.clone();
        match rt::run(async move { crate::data::metadata::load(&c, false).await }).await {
            Ok(m) => on(Rc::new((*m).clone())),
            Err(e) => failed(crate::api::humanize(&e)),
        }
    });
}

// ---------------------------------------------------------------- the paged list

#[derive(Default)]
pub struct State {
    pub query: Query,
    pub extra: Vec<(String, String)>,
    pub items: Vec<Document>,
    pub total: i64,
    pub loading: bool,
    pub refreshing: bool,
    pub error: Option<String>,
    pub offline: bool,
    pub loaded: bool,
    page: i64,
    end: bool,
    generation: u64,
    last_local: i64,
}

/// A paged document list (Documents tab, Inbox).
pub struct ListModel {
    pub state: RefCell<State>,
    cache_name: String,
    on_change: RefCell<Vec<Rc<dyn Fn()>>>,
}

impl ListModel {
    pub fn new(cache_name: &str) -> Rc<ListModel> {
        Rc::new(ListModel { state: RefCell::new(State::default()), cache_name: cache_name.to_string(), on_change: RefCell::new(vec![]) })
    }

    pub fn connect(&self, f: impl Fn() + 'static) {
        self.on_change.borrow_mut().push(Rc::new(f));
    }

    fn notify(&self) {
        // On a copy: a callback may add callbacks.
        let fs: Vec<_> = self.on_change.borrow().clone();
        for f in fs {
            f();
        }
    }

    fn params(&self) -> Vec<(String, String)> {
        let s = self.state.borrow();
        let mut p = s.query.to_params();
        for (k, v) in &s.extra {
            p.retain(|(x, _)| x != k);
            p.push((k.clone(), v.clone()));
        }
        p
    }

    /// Loads the first page for `q` (and extra raw parameters).
    pub fn load(self: &Rc<Self>, q: Query, extra: Option<Vec<(String, String)>>, pull: bool) {
        {
            let mut s = self.state.borrow_mut();
            s.query = q;
            if let Some(e) = extra {
                s.extra = e;
            }
            s.page = 0;
            s.end = false;
            s.generation += 1;
            if pull {
                s.refreshing = true;
            } else {
                s.loading = true;
            }
            s.error = None;
        }
        self.notify();
        self.fetch(true);
    }

    pub fn refresh(self: &Rc<Self>) {
        let (q, e) = {
            let s = self.state.borrow();
            (s.query.clone(), s.extra.clone())
        };
        self.load(q, Some(e), true);
    }

    pub fn load_more(self: &Rc<Self>) {
        {
            let mut s = self.state.borrow_mut();
            if s.loading || s.end || s.offline || !s.loaded || s.refreshing {
                return;
            }
            s.loading = true;
        }
        self.fetch(false);
    }

    fn fetch(self: &Rc<Self>, reset: bool) {
        let Some(session) = servers::active() else {
            let why = servers::active_unread();
            {
                let mut s = self.state.borrow_mut();
                s.loading = false;
                s.refreshing = false;
                if why.is_none() {
                    return;
                }
                s.loaded = true;
                s.error = why.map(str::to_string);
            }
            self.notify();
            return;
        };
        let params = self.params();
        let mut sorted = params.clone();
        sorted.sort();
        let key = format!("{}|{:?}", self.cache_name, sorted);
        let (next, generation) = {
            let s = self.state.borrow();
            (s.page + 1, s.generation)
        };
        let me = self.clone();
        let server = session.server.id.clone();
        rt::spawn_local(async move {
            let (c, p, k, sv) = (session.client.clone(), params.clone(), key.clone(), server.clone());
            let r = rt::run(async move {
                let r = c.documents(&p, next, 25).await;
                if let Ok(page) = &r {
                    if next == 1 {
                        files::list_save(&sv, &k, page);
                    }
                }
                r
            })
            .await;
            if me.state.borrow().generation != generation {
                return;
            }
            let mut fallback = None;
            if let Err(e) = &r {
                let p = crate::api::classify(e);
                if reset && (crate::api::is_unreachable(e) || (p.kind == crate::api::Kind::Unreachable) || (p.code.is_none() && e.downcast_ref::<crate::api::PaperlessError>().is_some())) {
                    let (sv, k) = (server.clone(), key.clone());
                    fallback = rt::run(async move { files::list_load(&sv, &k) }).await;
                }
            }
            {
                let mut s = me.state.borrow_mut();
                match r {
                    Ok(page) => {
                        s.page = next;
                        if reset {
                            s.items = page.results;
                        } else {
                            for d in page.results {
                                if !s.items.iter().any(|x| x.id == d.id) {
                                    s.items.push(d);
                                }
                            }
                        }
                        s.total = page.count;
                        s.end = page.next.is_none() || s.items.len() as i64 >= page.count;
                        s.offline = false;
                    }
                    Err(e) => match fallback {
                        Some(c) => {
                            s.items = c.results;
                            s.total = c.count;
                            s.offline = true;
                            s.end = true;
                        }
                        None => s.error = Some(crate::api::humanize(&e)),
                    },
                }
                s.loading = false;
                s.refreshing = false;
                s.loaded = true;
            }
            me.notify();
        });
    }

    /// Live updates: reads the first page again without a spinner and shows it when something changed.
    pub fn quiet_refresh(self: &Rc<Self>) {
        let (ok, generation) = {
            let s = self.state.borrow();
            (s.loaded && !s.loading && !s.refreshing && !s.offline && crate::fmt::now_ms() - s.last_local > 20_000, s.generation)
        };
        if !ok {
            return;
        }
        let Some(session) = servers::active() else { return };
        let params = self.params();
        let me = self.clone();
        rt::spawn_local(async move {
            let c = session.client.clone();
            let p = params.clone();
            let Ok(page) = rt::run(async move { c.documents(&p, 1, 25).await }).await else { return };
            {
                let mut s = me.state.borrow_mut();
                if s.generation != generation || s.loading || s.refreshing || crate::fmt::now_ms() - s.last_local < 20_000 {
                    return;
                }
                let head: Vec<_> = s.items.iter().take(page.results.len()).collect();
                let same = page.count == s.total && head.len() == page.results.len() && head.iter().zip(page.results.iter()).all(|(a, b)| a.id == b.id && a.modified == b.modified);
                if same {
                    return;
                }
                if s.page <= 1 {
                    s.end = page.next.is_none() || page.results.len() as i64 >= page.count;
                    s.items = page.results;
                } else {
                    let ids: Vec<i64> = page.results.iter().map(|d| d.id).collect();
                    let rest: Vec<Document> = s.items.iter().skip(head.len()).filter(|d| !ids.contains(&d.id)).cloned().collect();
                    let mut v = page.results;
                    v.extend(rest);
                    s.items = v;
                }
                s.total = page.count;
            }
            me.notify();
        });
    }

    /// Local changes after an edit, so the list doesn't wait for a reload.
    pub fn replace(&self, doc: Document) {
        {
            let mut s = self.state.borrow_mut();
            s.last_local = crate::fmt::now_ms();
            if let Some(x) = s.items.iter_mut().find(|x| x.id == doc.id) {
                let hit = x.search_hit.take();
                *x = doc;
                x.search_hit = hit;
            }
        }
        self.notify();
    }

    pub fn remove(&self, ids: &[i64]) {
        {
            let mut s = self.state.borrow_mut();
            s.last_local = crate::fmt::now_ms();
            s.items.retain(|d| !ids.contains(&d.id));
            s.total = (s.total - ids.len() as i64).max(0);
        }
        self.notify();
    }

    pub fn restore(&self, docs: Vec<Document>, at: usize) {
        {
            let mut s = self.state.borrow_mut();
            s.last_local = crate::fmt::now_ms();
            let n = docs.len() as i64;
            let at = at.min(s.items.len());
            let new: Vec<Document> = docs.into_iter().filter(|d| !s.items.iter().any(|x| x.id == d.id)).collect();
            for (i, d) in new.into_iter().enumerate() {
                s.items.insert(at + i, d);
            }
            s.total += n;
        }
        self.notify();
    }
}

// ---------------------------------------------------------------- rows and cards

/// The document's thumbnail from the server (kept in memory only).
pub fn thumbnail(doc: &Document, width: i32, height: i32) -> gtk::Widget {
    let o = gtk::Overlay::new();
    o.add_css_class("thumb");
    o.set_size_request(width, height);
    o.set_overflow(gtk::Overflow::Hidden);
    let icon = gtk::Image::builder().icon_name("text-x-generic-symbolic").pixel_size(22).css_classes(["dim-label"]).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
    o.set_child(Some(&icon));
    let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
    o.add_overlay(&pic);
    let Some(s) = servers::active() else { return o.upcast() };
    let key = format!("{}|{}|{}", s.server.id, doc.id, doc.modified.as_deref().unwrap_or(""));
    if let Some(t) = THUMBS.with(|c| c.borrow().get(&key).cloned()) {
        pic.set_paintable(Some(&t));
        return o.upcast();
    }
    let id = doc.id;
    let weak = pic.downgrade();
    // Only once the row is on screen or within a screen of it: every picture is a download and a
    // decode (the system's image loader starts a helper process for each), and most rows of a long
    // list are never scrolled to.
    crate::ui::widgets::when_near_view(&o, move || rt::spawn_local(async move {
        // A few at a time (a long list asks for each), and none for rows that are gone meanwhile.
        static GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(6);
        let _turn = GATE.acquire().await;
        if weak.upgrade().is_none() {
            return;
        }
        let c = s.client.clone();
        // Decoded and scaled to the size it shows at on a worker thread, so a fast scroll through a
        // long list never waits for a picture on the main thread.
        let max = (width.max(height).max(1) * 3) as usize;
        let Ok(Some(img)) = rt::run(async move {
            let bytes = c.thumbnail(id).await?;
            Ok::<_, anyhow::Error>(tokio::task::spawn_blocking(move || {
                if !crate::picsize::sent_opens(&bytes) {
                    return None;
                }
                let _turn = crate::picsize::turn_for(&bytes);
                crate::pdf::decode_bytes_max(&bytes, max).ok()
            }).await.ok().flatten())
        })
        .await
        else {
            return;
        };
        let tex = crate::pdf::texture(&img);
        THUMBS.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() > 400 {
                c.clear();
            }
            c.insert(key, tex.clone());
        });
        if let Some(p) = weak.upgrade() {
            p.set_paintable(Some(&tex));
        }
    }));
    o.upcast()
}

/// Forgets the thumbnails (another server, the app locked).
pub fn clear_thumbnails() {
    THUMBS.with(|c| c.borrow_mut().clear());
}

/// Paperless marks search matches with <span class="match">; shows them bold as Pango markup.
pub fn highlights(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html.to_string();
    // Drop every tag except span.
    let mut clean = String::new();
    let mut i = 0;
    let b = rest.as_bytes();
    while i < b.len() {
        if b[i] == b'<' {
            if let Some(end) = rest[i..].find('>') {
                let tag = &rest[i..i + end + 1];
                if tag.starts_with("<span") || tag.starts_with("</span") {
                    clean.push_str(tag);
                }
                i += end + 1;
                continue;
            }
        }
        let ch = rest[i..].chars().next().unwrap_or(' ');
        clean.push(ch);
        i += ch.len_utf8();
    }
    rest = clean;
    let unesc = |s: &str| s.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&#x27;", "'").replace("&quot;", "\"");
    loop {
        let Some(start) = rest.find("<span") else {
            out.push_str(&glib::markup_escape_text(&unesc(&rest)));
            break;
        };
        out.push_str(&glib::markup_escape_text(&unesc(&rest[..start])));
        let (Some(open), Some(close)) = (rest[start..].find('>').map(|x| x + start), rest.find("</span>")) else {
            out.push_str(&glib::markup_escape_text(&unesc(&rest[start..])));
            break;
        };
        if close < open {
            out.push_str(&glib::markup_escape_text(&unesc(&rest[start..])));
            break;
        }
        out.push_str(&format!("<b><span background=\"#A78BFA55\">{}</span></b>", glib::markup_escape_text(&unesc(&rest[open + 1..close]))));
        rest = rest[close + 7..].to_string();
    }
    out
}

/// Tags of a document as small chips, at most `max` with "+n".
pub fn tag_row(tags: &[i64], md: &Metadata, max: usize) -> Option<gtk::Box> {
    let list: Vec<_> = tags.iter().filter_map(|t| md.tag(*t)).collect();
    if list.is_empty() {
        return None;
    }
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    for t in list.iter().take(max) {
        b.append(&crate::ui::widgets::tag_chip(&t.name, t.color.as_deref(), true));
    }
    if list.len() > max {
        b.append(&gtk::Label::builder().label(format!("+{}", list.len() - max)).css_classes(["status-text", "dim-label"]).build());
    }
    Some(b)
}

pub fn title_of(doc: &Document) -> String {
    if doc.title.trim().is_empty() { doc.original_file_name.clone().unwrap_or_else(|| format!("#{}", doc.id)) } else { doc.title.clone() }
}

/// The leading mono meta: the document number, date and ASN.
fn meta_line(doc: &Document, asn: bool) -> String {
    let mut parts = vec![format!("#{}", doc.id)];
    if let Some(d) = doc.created_date() {
        parts.push(crate::fmt::date(&d));
    }
    if asn {
        if let Some(a) = doc.asn {
            parts.push(format!("ASN {a}"));
        }
    }
    parts.join(" · ").to_uppercase()
}

fn check_badge(selected: bool) -> gtk::Image {
    let i = gtk::Image::builder().icon_name(if selected { "object-select-symbolic" } else { "radio-symbolic" }).css_classes(["select-badge"]).halign(gtk::Align::Start).valign(gtk::Align::Start).margin_start(3).margin_top(3).build();
    if selected {
        i.add_css_class("selected");
    }
    i
}

/// A list row (DocumentRow).
pub fn row(doc: &Document, md: &Metadata, selected: bool, selecting: bool) -> gtk::Box {
    let r = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    r.add_css_class("doc-row");
    if selected {
        r.add_css_class("selected");
    }
    let th = gtk::Overlay::new();
    th.set_child(Some(&thumbnail(doc, 52, 68)));
    th.set_valign(gtk::Align::Start);
    if selecting {
        th.add_overlay(&check_badge(selected));
    }
    r.append(&th);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 3);
    col.set_hexpand(true);
    col.append(&gtk::Label::builder().label(meta_line(doc, true)).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).css_classes(["status-text", "dim-label"]).ellipsize(gtk::pango::EllipsizeMode::End).build());
    col.append(&gtk::Label::builder().label(title_of(doc)).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["doc-title"]).build());
    let meta: Vec<String> = [md.correspondent(doc.correspondent).map(|o| o.name.clone()), md.document_type(doc.document_type).map(|o| o.name.clone())].into_iter().flatten().collect();
    if !meta.is_empty() {
        col.append(&gtk::Label::builder().label(meta.join("  ·  ")).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["caption", "dim-label"]).build());
    }
    if let Some(h) = doc.search_hit.as_ref().and_then(|h| h.highlights.as_deref()).filter(|h| !h.trim().is_empty()) {
        let l = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["caption"]).build();
        l.set_markup(&highlights(h));
        col.append(&l);
    }
    let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    if let Some(tr) = tag_row(&doc.tags, md, 4) {
        tr.set_hexpand(true);
        bottom.append(&tr);
    } else {
        bottom.append(&gtk::Box::builder().hexpand(true).build());
    }
    if doc.note_count() > 0 {
        let n = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        n.append(&gtk::Image::builder().icon_name("paper-note-symbolic").pixel_size(14).css_classes(["accent-text"]).build());
        n.append(&gtk::Label::builder().label(doc.note_count().to_string()).css_classes(["status-text", "accent-text"]).build());
        bottom.append(&n);
    }
    col.append(&bottom);
    r.append(&col);
    r
}

/// A grid card (DocumentCard).
pub fn card(doc: &Document, md: &Metadata, selected: bool, selecting: bool) -> gtk::Box {
    let c = gtk::Box::new(gtk::Orientation::Vertical, 0);
    c.add_css_class("doc-card");
    if selected {
        c.add_css_class("selected");
    }
    c.set_overflow(gtk::Overflow::Hidden);
    let th = gtk::Overlay::new();
    let t = thumbnail(doc, 150, 200);
    t.set_hexpand(true);
    th.set_child(Some(&t));
    if selecting {
        th.add_overlay(&check_badge(selected));
    }
    c.append(&th);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
    col.set_margin_start(12);
    col.set_margin_end(12);
    col.set_margin_top(10);
    col.set_margin_bottom(12);
    col.append(&gtk::Label::builder().label(meta_line(doc, false)).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).css_classes(["status-text", "dim-label"]).ellipsize(gtk::pango::EllipsizeMode::End).build());
    col.append(&gtk::Label::builder().label(if doc.title.trim().is_empty() { format!("#{}", doc.id) } else { doc.title.clone() }).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build());
    col.append(&gtk::Label::builder().label(md.correspondent(doc.correspondent).map(|o| o.name.clone()).unwrap_or_default()).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["caption", "dim-label"]).build());
    if let Some(tr) = tag_row(&doc.tags, md, 2) {
        col.append(&tr);
    }
    c.append(&col);
    c
}

/// Tap, long-press and (optionally) horizontal swipe on a widget. A swipe calls `on_swipe` with +1
/// (right) or -1 (left); the widget follows the finger and `under` shows what a swipe does.
pub fn gestures(w: &impl IsA<gtk::Widget>, on_tap: impl Fn() + 'static, on_long: impl Fn() + 'static) {
    let long_fired = Rc::new(Cell::new(false));
    let lp = gtk::GestureLongPress::new();
    let lf = long_fired.clone();
    lp.connect_pressed(move |_, _, _| {
        lf.set(true);
        on_long();
    });
    w.add_controller(lp);
    let click = gtk::GestureClick::new();
    let lf = long_fired.clone();
    click.connect_pressed(move |_, _, _, _| lf.set(false));
    let lf = long_fired.clone();
    click.connect_released(move |g, _, _, _| {
        if !lf.get() {
            g.set_state(gtk::EventSequenceState::Claimed);
            on_tap();
        }
    });
    w.add_controller(click);
}

/// Wraps `content` so it can be swiped: right (`on_right`, with `right_label`) or left.
pub fn swipeable(content: &gtk::Widget, enabled: Rc<dyn Fn() -> bool>, right_label: &str, left_label: &str, on_right: impl Fn() + 'static, on_left: impl Fn() + 'static) -> gtk::Widget {
    let o = gtk::Overlay::new();
    let under = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    under.add_css_class("swipe-under");
    let icon = gtk::Image::from_icon_name("object-select-symbolic");
    let label = gtk::Label::new(Some(right_label));
    under.append(&icon);
    under.append(&label);
    under.set_opacity(0.0);
    o.set_child(Some(&under));
    content.add_css_class("swipe-top");
    o.add_overlay(content);
    o.set_measure_overlay(content, true);
    o.set_clip_overlay(content, false);
    let drag = gtk::GestureDrag::new();
    let dx = Rc::new(Cell::new(0.0));
    let active = Rc::new(Cell::new(false));
    {
        let (content, under, icon, label, dx, active, enabled) = (content.clone(), under.clone(), icon.clone(), label.clone(), dx.clone(), active.clone(), enabled.clone());
        let (rl, ll) = (right_label.to_string(), left_label.to_string());
        drag.connect_drag_update(move |g, x, y| {
            if !enabled() {
                return;
            }
            if !active.get() {
                if x.abs() > 24.0 && x.abs() > y.abs() * 1.5 {
                    active.set(true);
                    g.set_state(gtk::EventSequenceState::Claimed);
                } else {
                    return;
                }
            }
            dx.set(x);
            let shift = x as i32;
            content.set_margin_start(shift.max(0));
            content.set_margin_end((-shift).max(0));
            under.set_opacity((x.abs() / 120.0).min(1.0));
            if x > 0.0 {
                under.remove_css_class("left");
                under.set_halign(gtk::Align::Fill);
                icon.set_icon_name(Some("object-select-symbolic"));
                label.set_label(&rl);
                under.set_direction(gtk::TextDirection::Ltr);
            } else {
                under.add_css_class("left");
                icon.set_icon_name(Some("document-edit-symbolic"));
                label.set_label(&ll);
                under.set_direction(gtk::TextDirection::Rtl);
            }
        });
    }
    {
        let (content, under, dx, active) = (content.clone(), under.clone(), dx.clone(), active.clone());
        drag.connect_drag_end(move |_, _, _| {
            let x = dx.replace(0.0);
            let was = active.replace(false);
            content.set_margin_start(0);
            content.set_margin_end(0);
            under.set_opacity(0.0);
            if !was {
                return;
            }
            if x > 120.0 {
                on_right();
            } else if x < -120.0 {
                on_left();
            }
        });
    }
    o.add_controller(drag);
    o.upcast()
}

/// "Offline: showing what was loaded last time." and, with a second address, the switch bar.
pub fn offline_bars(state: &State, retry: Rc<dyn Fn()>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    if state.offline {
        b.append(&crate::ui::widgets::banner(t("Offline: showing what was loaded last time."), None));
    }
    if state.offline || (state.loaded && state.items.is_empty() && state.error.is_some()) {
        if let Some(s) = servers::active_server().filter(|s| s.lan_url.is_some()) {
            let lan = s.uses_lan();
            let id = s.id.clone();
            b.append(&crate::ui::widgets::banner(
                if lan { t("Can't reach Paperless on the home-network address.") } else { t("Can't reach Paperless on the main address.") },
                Some((
                    if lan { t("Use main address") } else { t("Use home address") },
                    Box::new(move || {
                        if let (Err(e), Some(w)) = (servers::use_address(&id, !lan), crate::ui::window::Window::current()) {
                            w.toast(&e.to_string());
                        }
                        retry();
                    }),
                )),
            ));
        }
    }
    b
}
