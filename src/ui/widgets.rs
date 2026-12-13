// SPDX-License-Identifier: GPL-3.0-only
//! Ctrl building blocks shared by every screen (Ui.kt, Ctrl.kt, Cards.kt): pages with a header,
//! groups of rows with a label and footer, switches, choices, confirmations, empty and error states,
//! chips, progress bars and the server chips.

use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::i18n::t;
use crate::rt;
use crate::ui::window::Window;

/// Space under a tab's content for the floating tab bar.
pub const BOTTOM_CLEARANCE: i32 = 96;

// ---------------------------------------------------------------- pages

/// A pushed screen: header with back button and title, `content` below (put it in [scroll] yourself
/// when it should scroll). Returns the page and its header (for actions).
pub fn page(title: &str, content: &impl IsA<gtk::Widget>) -> (adw::NavigationPage, adw::HeaderBar) {
    let header = adw::HeaderBar::new();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(content));
    (adw::NavigationPage::builder().title(if title.is_empty() { "PaperCtrl" } else { title }).child(&tv).build(), header)
}

/// A vertical box in a scrolled, width-clamped column (the usual screen body).
pub fn scroll(body: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let clamp = adw::Clamp::builder().maximum_size(720).tightening_threshold(560).child(body).build();
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&clamp).build()
}

/// A vertical box for a screen body, with the usual bottom padding.
pub fn column() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.set_margin_bottom(24);
    b
}

/// Big tab title ("Movies").
pub fn tab_title(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).css_classes(["tab-title"]).build()
}

/// Mono, upper-case section label in the muted colour.
pub fn label(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text.to_uppercase()).xalign(0.0).css_classes(["ctrl-label"]).ellipsize(gtk::pango::EllipsizeMode::End).build()
}

// ---------------------------------------------------------------- groups and rows

/// A group of rows: optional label above, a rounded list, optional footer below.
#[derive(Clone)]
pub struct Group {
    pub root: gtk::Box,
    pub list: gtk::ListBox,
    footer: gtk::Label,
}

impl Group {
    pub fn new(title: Option<&str>) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let title_l = label(title.unwrap_or(""));
        title_l.add_css_class("group-title");
        title_l.set_visible(title.is_some());
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
        list.add_css_class("group-body");
        let footer = gtk::Label::builder().wrap(true).xalign(0.0).css_classes(["group-footer"]).visible(false).build();
        root.append(&title_l);
        root.append(&list);
        root.append(&footer);
        root.set_margin_top(if title.is_some() { 0 } else { 14 });
        Self { root, list, footer }
    }
    pub fn with_footer(self, text: &str) -> Self {
        self.set_footer(Some(text));
        self
    }
    pub fn set_footer(&self, text: Option<&str>) {
        self.footer.set_label(text.unwrap_or(""));
        self.footer.set_visible(text.is_some_and(|t| !t.is_empty()));
    }
    /// Adds a row (any widget).
    pub fn add(&self, w: &impl IsA<gtk::Widget>) {
        self.list.append(w);
    }
    pub fn clear(&self) {
        while let Some(c) = self.list.first_child() {
            self.list.remove(&c);
        }
    }
    pub fn is_empty(&self) -> bool {
        self.list.first_child().is_none()
    }
    /// Hides the whole group (label, list and footer).
    pub fn set_visible(&self, v: bool) {
        self.root.set_visible(v);
    }
}

fn prefix_icon(row: &adw::ActionRow, icon: Option<&str>) {
    if let Some(i) = icon {
        let img = gtk::Image::from_icon_name(i);
        img.add_css_class("dim-label");
        row.add_prefix(&img);
    }
}

/// A row with a title and optional subtitle and icon. Not tappable.
pub fn row(title: &str, subtitle: Option<&str>, icon: Option<&str>) -> adw::ActionRow {
    let r = adw::ActionRow::builder().title(glib::markup_escape_text(title)).build();
    if let Some(s) = subtitle.filter(|s| !s.is_empty()) {
        r.set_subtitle(&glib::markup_escape_text(s));
    }
    r.set_subtitle_lines(4);
    prefix_icon(&r, icon);
    r
}

/// A tappable row with a chevron.
pub fn nav_row(title: &str, subtitle: Option<&str>, icon: Option<&str>, on: impl Fn() + 'static) -> adw::ActionRow {
    let r = row(title, subtitle, icon);
    r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    r.set_activatable(true);
    r.connect_activated(move |_| on());
    r
}

/// A tappable row without a chevron.
pub fn button_row(title: &str, subtitle: Option<&str>, icon: Option<&str>, on: impl Fn() + 'static) -> adw::ActionRow {
    let r = row(title, subtitle, icon);
    r.set_activatable(true);
    r.connect_activated(move |_| on());
    r
}

/// A row with a value on the right (details tables).
pub fn value_row(title: &str, value: &str) -> adw::ActionRow {
    let r = adw::ActionRow::builder().title(glib::markup_escape_text(title)).build();
    let v = gtk::Label::builder().label(value).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(1.0).selectable(true).css_classes(["dim-label"]).build();
    v.set_max_width_chars(28);
    r.add_suffix(&v);
    r
}

/// A switch row; `on` gets the new value when you flip it.
pub fn switch_row(title: &str, subtitle: Option<&str>, icon: Option<&str>, active: bool, on: impl Fn(bool) + 'static) -> adw::SwitchRow {
    let r = adw::SwitchRow::builder().title(glib::markup_escape_text(title)).active(active).build();
    if let Some(s) = subtitle.filter(|s| !s.is_empty()) {
        r.set_subtitle(&glib::markup_escape_text(s));
    }
    if let Some(i) = icon {
        let img = gtk::Image::from_icon_name(i);
        img.add_css_class("dim-label");
        r.add_prefix(&img);
    }
    r.connect_active_notify(move |r| on(r.is_active()));
    r
}

/// A row showing the current choice; tapping it opens [choose].
pub fn choice_row<T: Clone + PartialEq + 'static>(win: &Window, title: &str, icon: Option<&str>, options: Vec<(T, String)>, selected: T, on: impl Fn(T) + 'static) -> adw::ActionRow {
    let current = options.iter().find(|(v, _)| *v == selected).map(|(_, l)| l.clone()).unwrap_or_default();
    let r = row(title, Some(&current), icon);
    r.add_suffix(&gtk::Image::from_icon_name("pan-down-symbolic"));
    r.set_activatable(true);
    let state = Rc::new(RefCell::new(selected));
    let on = Rc::new(on);
    let (w, t2) = (win.clone(), title.to_string());
    r.connect_activated(move |row| {
        let (row, state, on, options) = (row.clone(), state.clone(), on.clone(), options.clone());
        let sel = state.borrow().clone();
        choose(&w, &t2, None, options.clone(), Some(sel), move |v| {
            row.set_subtitle(&glib::markup_escape_text(&options.iter().find(|(x, _)| *x == v).map(|(_, l)| l.clone()).unwrap_or_default()));
            state.replace(v.clone());
            on(v);
        });
    });
    r
}

/// A text entry row.
pub fn entry_row(title: &str, text: &str) -> adw::EntryRow {
    adw::EntryRow::builder().title(title).text(text).build()
}

// ---------------------------------------------------------------- dialogs

/// A bottom sheet / dialog listing `options`; the chosen one goes to `on` (ChoiceSheet).
pub fn choose<T: Clone + PartialEq + 'static>(win: &Window, title: &str, body: Option<&str>, options: Vec<(T, String)>, selected: Option<T>, on: impl Fn(T) + 'static) {
    let d = adw::Dialog::builder().title(title).content_width(420).build();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let on = Rc::new(on);
    let mut group: Option<gtk::CheckButton> = None;
    for (v, l) in options {
        let r = adw::ActionRow::builder().title(glib::markup_escape_text(&l)).activatable(true).build();
        let check = gtk::CheckButton::new();
        if let Some(g) = &group {
            check.set_group(Some(g));
        } else {
            group = Some(check.clone());
        }
        check.set_active(selected.as_ref() == Some(&v));
        check.set_can_target(false);
        r.add_prefix(&check);
        let (d, on) = (d.clone(), on.clone());
        r.connect_activated(move |_| {
            d.close();
            on(v.clone());
        });
        list.append(&r);
    }
    let body_box = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body_box.set_margin_start(12);
    body_box.set_margin_end(12);
    body_box.set_margin_bottom(18);
    if let Some(b) = body {
        body_box.append(&gtk::Label::builder().label(b).wrap(true).xalign(0.0).css_classes(["dim-label"]).build());
    }
    body_box.append(&list);
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(560).child(&body_box).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
}

/// Asks before doing something. `destructive` paints the confirm button red.
pub fn confirm(win: &Window, title: &str, body: Option<&str>, confirm_label: &str, destructive: bool, on: impl Fn() + 'static) {
    let d = adw::AlertDialog::new(Some(title), body);
    d.add_responses(&[("cancel", t("Cancel")), ("ok", confirm_label)]);
    d.set_response_appearance("ok", if destructive { adw::ResponseAppearance::Destructive } else { adw::ResponseAppearance::Suggested });
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    d.connect_response(None, move |_, r| {
        if r == "ok" {
            on();
        }
    });
    d.present(Some(win.widget()));
}

/// Like [confirm], with check boxes (e.g. "Also delete the files"); `on` gets their states.
pub fn confirm_checks(win: &Window, title: &str, body: Option<&str>, checks: Vec<(String, bool)>, confirm_label: &str, destructive: bool, on: impl Fn(Vec<bool>) + 'static) {
    let d = adw::AlertDialog::new(Some(title), body);
    let b = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let boxes: Vec<gtk::CheckButton> = checks.iter().map(|(l, v)| gtk::CheckButton::builder().label(l).active(*v).build()).collect();
    for c in &boxes {
        if let Some(l) = c.child().and_downcast::<gtk::Label>() {
            l.set_wrap(true);
        }
        b.append(c);
    }
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", confirm_label)]);
    d.set_response_appearance("ok", if destructive { adw::ResponseAppearance::Destructive } else { adw::ResponseAppearance::Suggested });
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    d.connect_response(None, move |_, r| {
        if r == "ok" {
            on(boxes.iter().map(|c| c.is_active()).collect());
        }
    });
    d.present(Some(win.widget()));
}

/// Asks for a line of text.
pub fn prompt(win: &Window, title: &str, body: Option<&str>, initial: &str, placeholder: &str, confirm_label: &str, purpose: gtk::InputPurpose, on: impl Fn(String) + 'static) {
    let d = adw::AlertDialog::new(Some(title), body);
    let e = gtk::Entry::builder().text(initial).placeholder_text(placeholder).input_purpose(purpose).activates_default(true).build();
    d.set_extra_child(Some(&e));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", confirm_label)]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    let e2 = e.clone();
    d.connect_response(None, move |_, r| {
        if r == "ok" {
            on(e2.text().to_string());
        }
    });
    d.present(Some(win.widget()));
    e.grab_focus();
}

/// A message with an OK button.
pub fn message(win: &Window, title: &str, body: &str) {
    let d = adw::AlertDialog::new(Some(title), Some(body));
    d.add_response("ok", t("OK"));
    d.present(Some(win.widget()));
}

// ---------------------------------------------------------------- states

/// A centred message with an icon and optional button (MessageView).
pub fn empty(icon: &str, title: &str, body: Option<&str>) -> adw::StatusPage {
    let s = adw::StatusPage::builder().icon_name(icon).title(title).build();
    if let Some(b) = body {
        s.set_description(Some(&glib::markup_escape_text(b)));
    }
    s.add_css_class("compact");
    s
}

pub fn empty_with_button(icon: &str, title: &str, body: Option<&str>, button: &str, on: impl Fn() + 'static) -> adw::StatusPage {
    let s = empty(icon, title, body);
    let b = gtk::Button::builder().label(button).halign(gtk::Align::Center).css_classes(["pill", "suggested-action"]).build();
    b.connect_clicked(move |_| on());
    s.set_child(Some(&b));
    s
}

pub fn loading() -> gtk::Widget {
    let s = adw::Spinner::new();
    s.set_size_request(40, 40);
    s.set_halign(gtk::Align::Center);
    s.set_valign(gtk::Align::Center);
    s.set_vexpand(true);
    s.set_margin_top(40);
    s.set_margin_bottom(40);
    s.upcast()
}

/// "Couldn't load this" with the reason and a Retry button.
pub fn error_view(err: &anyhow::Error, retry: impl Fn() + 'static) -> adw::StatusPage {
    empty_with_button("dialog-warning-symbolic", t("Couldn't load this"), Some(&crate::api::humanize(err)), t("Retry"), retry)
}

/// A screen area that is loading, failed, or shows content. `load` runs on Tokio; `show` builds the
/// content on the main loop. Call [Loader::reload] again to refresh.
pub struct Loader<T: Send + 'static> {
    pub stack: gtk::Stack,
    load: Rc<dyn Fn() -> std::pin::Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send>>>,
    show: Rc<dyn Fn(T) -> gtk::Widget>,
    quiet: std::cell::Cell<bool>,
}

impl<T: Send + 'static> Loader<T> {
    pub fn new<F, Fut, S>(load: F, show: S) -> Rc<Self>
    where
        F: Fn() -> Fut + 'static,
        Fut: Future<Output = anyhow::Result<T>> + Send + 'static,
        S: Fn(T) -> gtk::Widget + 'static,
    {
        let stack = gtk::Stack::builder().vexpand(true).transition_type(gtk::StackTransitionType::Crossfade).build();
        stack.add_named(&loading(), Some("loading"));
        let me = Rc::new(Self { stack, load: Rc::new(move || Box::pin(load())), show: Rc::new(show), quiet: std::cell::Cell::new(false) });
        me.reload();
        me
    }

    /// Loads again; keeps the current content on screen while it loads (no spinner) once shown.
    pub fn reload(self: &Rc<Self>) {
        let fut = (self.load)();
        let me = self.clone();
        if self.stack.child_by_name("content").is_none() || !self.quiet.get() {
            if self.stack.child_by_name("content").is_none() {
                self.stack.set_visible_child_name("loading");
            }
        }
        rt::spawn_local(async move {
            let r = rt::run(fut).await;
            me.quiet.set(true);
            match r {
                Ok(v) => {
                    let w = (me.show)(v);
                    if let Some(old) = me.stack.child_by_name("content") {
                        me.stack.remove(&old);
                    }
                    me.stack.add_named(&w, Some("content"));
                    me.stack.set_visible_child_name("content");
                }
                Err(e) => {
                    if let Some(old) = me.stack.child_by_name("error") {
                        me.stack.remove(&old);
                    }
                    let m2 = me.clone();
                    let v = error_view(&e, move || m2.reload());
                    me.stack.add_named(&v, Some("error"));
                    me.stack.set_visible_child_name("error");
                }
            }
        });
    }
}

// ---------------------------------------------------------------- small pieces

/// A small rounded chip ("Downloaded", "4K"). `kind`: "", "accent", "strong", "error", "warning", "ok".
pub fn chip(text: &str, kind: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).css_classes(["chip"]).valign(gtk::Align::Center).build();
    if !kind.is_empty() {
        l.add_css_class(&format!("chip-{kind}"));
    }
    l
}

/// A 6px progress bar; `kind` "" (light), "accent", "error" or "warning".
pub fn progress(fraction: f64, kind: &str) -> gtk::ProgressBar {
    let p = gtk::ProgressBar::builder().fraction(fraction.clamp(0.0, 1.0)).css_classes(["ctrl-progress"]).valign(gtk::Align::Center).build();
    if !kind.is_empty() {
        p.add_css_class(kind);
    }
    p
}

/// An 8px square status dot; `kind` "", "on", "error" or "warning".
pub fn dot(kind: &str) -> gtk::Box {
    let b = gtk::Box::builder().css_classes(["status-dot"]).valign(gtk::Align::Center).halign(gtk::Align::Center).build();
    if !kind.is_empty() {
        b.add_css_class(kind);
    }
    b
}

/// A wrapped body text label.
pub fn text(s: &str, css: &[&str]) -> gtk::Label {
    let l = gtk::Label::builder().label(s).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).build();
    for c in css {
        l.add_css_class(c);
    }
    l
}

/// The main call to action: accent fill, 52px tall.
pub fn cta(label: &str, icon: Option<&str>, on: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::builder().css_classes(["cta"]).build();
    set_content(&b, label, icon);
    b.connect_clicked(on);
    b
}

/// A header button with an icon and a tooltip.
pub fn icon_button(icon: &str, tooltip: &str, on: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).css_classes(["flat"]).build();
    b.connect_clicked(on);
    b
}

/// A row of toggle chips, one per item, exactly one checked (server chips, filter chips).
pub fn chips<T: Clone + PartialEq + 'static>(items: Vec<(T, String)>, selected: Option<T>, on: impl Fn(T) + 'static) -> gtk::ScrolledWindow {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    b.add_css_class("filter-chips");
    b.set_margin_start(14);
    b.set_margin_end(14);
    b.set_margin_top(4);
    b.set_margin_bottom(6);
    let on = Rc::new(on);
    let mut first: Option<gtk::ToggleButton> = None;
    for (v, l) in items {
        let tb = gtk::ToggleButton::builder().label(l).build();
        if let Some(f) = &first {
            tb.set_group(Some(f));
        } else {
            first = Some(tb.clone());
        }
        tb.set_active(selected.as_ref() == Some(&v));
        let on = on.clone();
        tb.connect_toggled(move |tb| {
            if tb.is_active() {
                on(v.clone());
            }
        });
        b.append(&tb);
    }
    gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&b).build()
}

/// Runs `fut` on Tokio; its result goes to `ok` on the main loop, an error becomes a toast.
pub fn spawn<T: Send + 'static>(win: &Window, fut: impl Future<Output = anyhow::Result<T>> + Send + 'static, ok: impl FnOnce(T) + 'static) {
    let w = win.clone();
    rt::spawn_local(async move {
        match rt::run(fut).await {
            Ok(v) => ok(v),
            Err(e) => w.toast(&crate::api::humanize(&e)),
        }
    });
}

/// Like [spawn], with a toast `done` on success.
pub fn act(win: &Window, fut: impl Future<Output = anyhow::Result<()>> + Send + 'static, done: &str, after: impl FnOnce() + 'static) {
    let (w, done) = (win.clone(), done.to_string());
    spawn(win, fut, move |_| {
        if !done.is_empty() {
            w.toast(&done);
        }
        after();
    });
}

/// Copies `text` to the clipboard and says so.
pub fn copy(win: &Window, text: &str) {
    win.widget().clipboard().set_text(text);
    win.toast(t("Copied"));
}

/// Opens a web link in the browser.
pub fn open_url(win: &Window, url: &str) {
    crate::ui::lock::expect_return();
    let launcher = gtk::UriLauncher::new(url);
    launcher.launch(Some(win.widget()), gtk::gio::Cancellable::NONE, |_| {});
}

// ---------------------------------------------------------------- PaperCtrl pieces

/// The PAPER/CTRL wordmark, with the slash in the accent colour.
pub fn wordmark() -> gtk::Label {
    let l = gtk::Label::builder().css_classes(["ctrl-wordmark"]).build();
    l.set_markup("PAPER<span foreground=\"#A78BFA\">/</span>CTRL");
    l
}

/// The one most important thing on a main screen (CtrlHeroCard): accent fill, a mono label row on
/// top and a giant number below. Returns the card, the number label and a box for what goes below.
pub fn hero(label_text: &str, trailing: Option<&str>) -> (gtk::Box, gtk::Label, gtk::Label, gtk::Box) {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.add_css_class("hero");
    card.set_margin_start(16);
    card.set_margin_end(16);
    card.set_margin_top(4);
    card.set_margin_bottom(14);
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let l = gtk::Label::builder().label(label_text.to_uppercase()).xalign(0.0).hexpand(true).css_classes(["hero-label"]).build();
    top.append(&l);
    let tr = gtk::Label::builder().label(trailing.unwrap_or("").to_uppercase()).css_classes(["hero-label"]).build();
    tr.set_visible(trailing.is_some());
    top.append(&tr);
    card.append(&top);
    let number = gtk::Label::builder().label("00").xalign(0.0).css_classes(["hero-number"]).build();
    card.append(&number);
    let below = gtk::Box::new(gtk::Orientation::Vertical, 2);
    card.append(&below);
    (card, number, tr, below)
}

/// Parses "#rrggbb" for tag dots.
pub fn parse_color(hex: Option<&str>) -> Option<gtk::gdk::RGBA> {
    hex.and_then(|h| gtk::gdk::RGBA::parse(h).ok())
}

/// A small square dot in `color` (tag colours).
pub fn color_dot(color: Option<&str>, size: i32) -> gtk::DrawingArea {
    let rgba = parse_color(color);
    let d = gtk::DrawingArea::builder().content_width(size).content_height(size).valign(gtk::Align::Center).build();
    d.set_draw_func(move |area, cr, w, h| {
        let c = rgba.unwrap_or_else(|| area.color());
        let c = if rgba.is_none() { gtk::gdk::RGBA::new(0.655, 0.545, 0.98, 1.0) } else { c };
        let r = (w.min(h) as f64) * 0.3;
        let (w, h) = (w as f64, h as f64);
        cr.new_sub_path();
        cr.arc(w - r, r, r, -std::f64::consts::FRAC_PI_2, 0.0);
        cr.arc(w - r, h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
        cr.arc(r, h - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
        cr.arc(r, r, r, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
        cr.close_path();
        cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, c.alpha() as f64);
        let _ = cr.fill();
    });
    d
}

/// A tag chip (TagChip): the tag's own colour as a square dot, its name in mono.
pub fn tag_chip(name: &str, color: Option<&str>, small: bool) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, if small { 5 } else { 6 });
    b.add_css_class("tag-chip");
    if small {
        b.add_css_class("small");
    }
    b.append(&color_dot(color, if small { 6 } else { 8 }));
    b.append(&gtk::Label::builder().label(name).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(22).build());
    b
}

/// A wrapping row of widgets (FlowRow).
pub fn flow() -> gtk::FlowBox {
    gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).column_spacing(4).row_spacing(4).homogeneous(false).max_children_per_line(30).build()
}

/// One entry in a picker: a tag, correspondent, document type or storage path.
#[derive(Clone, Debug)]
pub struct PickOption {
    pub id: i64,
    pub label: String,
    pub color: Option<String>,
    pub detail: Option<String>,
}

impl PickOption {
    pub fn new(id: i64, label: &str) -> Self {
        Self { id, label: label.to_string(), color: None, detail: None }
    }
}

/// Searchable list to pick one item (tapping picks it) or several (with a Done button). A single-choice
/// list starts with `none_label` ("Automatic (let Paperless decide)" when None).
pub fn picker(win: &Window, title: &str, options: Vec<PickOption>, selected: Vec<i64>, multi: bool, none_label: Option<&str>, on_done: impl Fn(Vec<i64>) + 'static) {
    let d = adw::Dialog::builder().title(title).content_width(440).content_height(620).build();
    let header = adw::HeaderBar::new();
    let on_done = Rc::new(on_done);
    let chosen = Rc::new(RefCell::new(selected.clone()));
    if multi {
        let done = gtk::Button::builder().label(t("Done")).css_classes(["suggested-action"]).build();
        let (d2, on, ch) = (d.clone(), on_done.clone(), chosen.clone());
        done.connect_clicked(move |_| {
            d2.close();
            on(ch.borrow().clone());
        });
        header.pack_end(&done);
    }
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_bottom(12);
    let search = gtk::SearchEntry::builder().placeholder_text(t("Search")).build();
    body.append(&search);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let empty = gtk::Label::builder().label(t("Nothing found")).css_classes(["dim-label"]).margin_top(12).visible(false).build();
    body.append(&list);
    body.append(&empty);
    let auto_row = if !multi {
        let r = adw::ActionRow::builder().title(glib::markup_escape_text(none_label.unwrap_or(t("Automatic (let Paperless decide)")))).activatable(true).build();
        if selected.is_empty() {
            r.add_suffix(&gtk::Image::from_icon_name("object-select-symbolic"));
        }
        let (d2, on) = (d.clone(), on_done.clone());
        r.connect_activated(move |_| {
            d2.close();
            on(vec![]);
        });
        list.append(&r);
        Some(r)
    } else {
        None
    };
    let mut rows: Vec<(adw::ActionRow, String)> = vec![];
    for o in &options {
        let r = adw::ActionRow::builder().title(glib::markup_escape_text(&o.label)).activatable(true).build();
        r.set_title_lines(2);
        if let Some(det) = o.detail.as_deref().filter(|x| !x.is_empty()) {
            r.set_subtitle(&glib::markup_escape_text(det));
            r.set_subtitle_lines(1);
        }
        if o.color.is_some() {
            r.add_prefix(&color_dot(o.color.as_deref(), 10));
        }
        let id = o.id;
        if multi {
            let c = gtk::CheckButton::builder().active(selected.contains(&id)).valign(gtk::Align::Center).build();
            r.add_suffix(&c);
            r.set_activatable_widget(Some(&c));
            let ch = chosen.clone();
            c.connect_toggled(move |c| {
                let mut v = ch.borrow_mut();
                v.retain(|x| *x != id);
                if c.is_active() {
                    v.push(id);
                }
            });
        } else {
            if selected.contains(&id) {
                let i = gtk::Image::from_icon_name("object-select-symbolic");
                i.add_css_class("accent-text");
                r.add_suffix(&i);
            }
            let (d2, on) = (d.clone(), on_done.clone());
            r.connect_activated(move |_| {
                d2.close();
                on(vec![id]);
            });
        }
        list.append(&r);
        rows.push((r, o.label.to_lowercase()));
    }
    empty.set_visible(options.is_empty());
    let rows = Rc::new(rows);
    let (rows2, empty2) = (rows.clone(), empty.clone());
    search.connect_search_changed(move |s| {
        let q = s.text().trim().to_lowercase();
        let mut any = false;
        for (r, l) in rows2.iter() {
            let v = q.is_empty() || l.contains(&q);
            r.set_visible(v);
            any |= v;
        }
        if let Some(a) = &auto_row {
            a.set_visible(q.is_empty());
        }
        empty2.set_visible(!any);
    });
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&body).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
}

/// A calendar to pick a day (yyyy-mm-dd), starting on `initial` or today.
pub fn pick_date(win: &Window, title: &str, initial: Option<&str>, on: impl Fn(String) + 'static) {
    let d = adw::Dialog::builder().title(title).content_width(380).build();
    let cal = gtk::Calendar::new();
    if let Some(p) = initial.map(|s| s.chars().take(10).collect::<String>()) {
        let n: Vec<i32> = p.split('-').filter_map(|x| x.parse().ok()).collect();
        if n.len() == 3 {
            if let Ok(dt) = glib::DateTime::from_local(n[0], n[1], n[2], 12, 0, 0.0) {
                cal.select_day(&dt);
            }
        }
    }
    let header = adw::HeaderBar::new();
    let ok = gtk::Button::builder().label(t("OK")).css_classes(["suggested-action"]).build();
    header.pack_end(&ok);
    let (d2, c2) = (d.clone(), cal.clone());
    ok.connect_clicked(move |_| {
        d2.close();
        if let Ok(s) = c2.date().format("%Y-%m-%d") {
            on(s.to_string());
        }
    });
    cal.set_margin_start(12);
    cal.set_margin_end(12);
    cal.set_margin_bottom(12);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&cal));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
}

/// A secondary button: surface fill with the control border.
pub fn secondary(label: &str, icon: Option<&str>, on: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::builder().css_classes(["ctrl-secondary"]).build();
    set_content(&b, label, icon);
    b.connect_clicked(on);
    b
}

/// A thin banner across a screen (offline notice, address switch).
pub fn banner(text: &str, button: Option<(&str, Box<dyn Fn()>)>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    b.add_css_class("ctrl-banner");
    b.append(&gtk::Label::builder().label(text).wrap(true).xalign(0.0).hexpand(true).build());
    if let Some((l, f)) = button {
        let btn = gtk::Button::builder().label(l).css_classes(["flat"]).valign(gtk::Align::Center).build();
        btn.connect_clicked(move |_| f());
        b.append(&btn);
    }
    b
}

/// Runs `f` every 30 seconds while `owner` is on screen and the window is active ("Live updates").
pub fn live(owner: &impl IsA<gtk::Widget>, f: impl Fn() + 'static) {
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    glib::timeout_add_seconds_local(30, move || {
        let Some(w) = weak.upgrade() else { return glib::ControlFlow::Break };
        let active = w.root().and_downcast::<gtk::Window>().is_some_and(|r| r.is_active() && r.is_visible());
        if w.is_mapped() && active && crate::data::prefs::load().live_updates && !crate::data::servers::sealed_shut() {
            f();
        }
        glib::ControlFlow::Continue
    });
}

/// Calls `f` when the scrolled window nears its end (paging).
pub fn on_near_end(sc: &gtk::ScrolledWindow, f: impl Fn() + 'static) {
    let adj = sc.vadjustment();
    adj.connect_value_changed(move |a| {
        if a.upper() > 0.0 && a.value() + a.page_size() >= a.upper() - 900.0 {
            f();
        }
    });
}

/// Removes every child of a box.
pub fn clear_box(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// A text area with a label, for longer text (notes, messages).
pub fn text_view(text: &str, min_height: i32) -> (gtk::ScrolledWindow, gtk::TextView) {
    let tv = gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar).css_classes(["ctrl-text"]).top_margin(10).bottom_margin(10).left_margin(12).right_margin(12).build();
    tv.buffer().set_text(text);
    let sc = gtk::ScrolledWindow::builder().child(&tv).min_content_height(min_height).hscrollbar_policy(gtk::PolicyType::Never).css_classes(["ctrl-text-frame"]).build();
    (sc, tv)
}

pub fn buffer_text(tv: &gtk::TextView) -> String {
    let b = tv.buffer();
    b.text(&b.start_iter(), &b.end_iter(), false).to_string()
}

/// A dialog with a body and a confirm button that's only sensitive when `valid` says so.
pub fn form_dialog(win: &Window, title: &str, body: &gtk::Widget, confirm: &str, on: impl Fn(&adw::Dialog) + 'static) -> adw::Dialog {
    let d = adw::Dialog::builder().title(title).content_width(440).content_height(560).build();
    let header = adw::HeaderBar::new();
    let ok = gtk::Button::builder().label(confirm).css_classes(["suggested-action"]).build();
    header.pack_end(&ok);
    let d2 = d.clone();
    ok.connect_clicked(move |_| on(&d2));
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(body).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
    d
}

/// A width-clamped column without its own scrolling (for dialogs that scroll themselves).
pub fn scroll_clamp(body: &impl IsA<gtk::Widget>) -> adw::Clamp {
    adw::Clamp::builder().maximum_size(720).tightening_threshold(560).child(body).build()
}

/// A button's label, with an icon in front when there is one.
pub fn set_content(b: &gtk::Button, label: &str, icon: Option<&str>) {
    match icon {
        Some(i) => b.set_child(Some(&adw::ButtonContent::builder().label(label).icon_name(i).build())),
        None => b.set_child(Some(&gtk::Label::builder().label(label).ellipsize(gtk::pango::EllipsizeMode::End).build())),
    }
}

/// Changes the text of a button made by [cta] or [secondary].
pub fn set_label(b: &gtk::Button, label: &str) {
    if let Some(c) = b.child().and_downcast::<adw::ButtonContent>() {
        c.set_label(label);
    } else if let Some(l) = b.child().and_downcast::<gtk::Label>() {
        l.set_label(label);
    }
}
