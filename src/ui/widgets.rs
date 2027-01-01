// SPDX-License-Identifier: GPL-3.0-only
//! Ctrl building blocks shared by every screen (Ui.kt, Ctrl.kt, Cards.kt): pages with a header,
//! groups of rows with a label and footer, switches, choices, confirmations, empty and error states,
//! chips, progress bars and the server chips.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::i18n::t;
use crate::rt;
use crate::ui::window::Window;

/// Space under a tab's content for the floating tab bar.
pub const BOTTOM_CLEARANCE: i32 = 88;

// ---------------------------------------------------------------- pages

/// A pushed screen with Android's CtrlBackBar on top (a 44 square back button with a thin edge, the
/// title on the left in bold), `content` below (put it in [scroll] yourself when it should scroll).
/// Returns the page and its header (for actions: pack_end). The title follows the page's title.
pub fn page(title: &str, content: &impl IsA<gtk::Widget>) -> (adw::NavigationPage, adw::HeaderBar) {
    let header = back_bar();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header.0);
    tv.set_content(Some(content));
    let page = adw::NavigationPage::builder().title(if title.is_empty() { "PaperCtrl" } else { title }).child(&tv).build();
    let tl = header.1;
    tl.set_label(title);
    tl.set_visible(!title.is_empty());
    page.connect_title_notify(move |p| {
        tl.set_label(&p.title());
        tl.set_visible(true);
    });
    (page, header.0)
}

/// CtrlBackBar: the header bar with the square back button and the left-aligned bold title label.
pub fn back_bar() -> (adw::HeaderBar, gtk::Label) {
    let hb = adw::HeaderBar::builder().show_back_button(false).show_start_title_buttons(false).show_end_title_buttons(false).css_classes(["ctrl-backbar"]).build();
    hb.set_title_widget(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
    let back = gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text(t("Back")).css_classes(["square-button", "back-button"]).valign(gtk::Align::Center).build();
    back.set_action_name(Some("navigation.pop"));
    hb.pack_start(&back);
    let tl = gtk::Label::builder().xalign(0.0).max_width_chars(26 * 98304 / gtk::Settings::default().map_or(98304, |s| s.gtk_xft_dpi()).max(98304)).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).natural_wrap_mode(gtk::NaturalWrapMode::None).lines(if large() { 4 } else { 2 }).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["back-title"]).valign(gtk::Align::Center).build();
    hb.pack_start(&tl);
    fit_title(&hb, &tl);
    (hb, tl)
}

/// Smaller letters when the widest word of `l` is wider than `room`.
pub fn word_fits(l: &gtk::Label, room: i32) {
    l.set_attributes(None);
    l.set_wrap_mode(gtk::pango::WrapMode::Word);
    let mut scale = 1.0;
    for _ in 0..3 {
        let word = l.measure(gtk::Orientation::Horizontal, -1).0;
        if word <= room || room <= 0 {
            break;
        }
        scale = f64::max(scale * room as f64 / word as f64 * 0.98, 0.65);
        let small = gtk::pango::AttrList::new();
        small.insert(gtk::pango::AttrFloat::new_scale(scale));
        l.set_attributes(Some(&small));
    }
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
}

/// The name in the tab bar's pill: smaller letters when the bar, with the icons beside it, would be wider than the window.
pub fn tab_fits(bar: &gtk::Box, name: &gtk::Label) {
    let bar = bar.downgrade();
    crate::ui::fit::when_sized(name, move |l, width| {
        let Some(bar) = bar.upgrade() else { return };
        l.set_attributes(None);
        l.set_ellipsize(gtk::pango::EllipsizeMode::None);
        let wide = |w: &gtk::Widget| w.measure(gtk::Orientation::Horizontal, -1).0;
        word_fits(l, width - 16 - (wide(bar.upcast_ref()) - wide(l.upcast_ref())));
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    });
}

/// A title that needs more than two lines beside the bar's buttons gets a little smaller, and else ends in "…":
/// the bar gives it the width two lines need, even when that runs off the screen.
fn fit_title(hb: &adw::HeaderBar, tl: &gtk::Label) {
    let fit = {
        let (hb, tl) = (hb.downgrade(), tl.downgrade());
        move || {
            let (Some(hb), Some(tl)) = (hb.upgrade(), tl.upgrade()) else { return };
            let least = |w: &gtk::Widget| w.measure(gtk::Orientation::Horizontal, -1).0;
            let Some(window) = hb.root().map(|r| r.width()).filter(|w| *w > 0) else { return };
            // (Everything in the bar but the title has a fixed width.)
            let room = window - (least(hb.upcast_ref()) - least(tl.upcast_ref())) - 2;
            let smaller = |scale: f64| {
                let a = gtk::pango::AttrList::new();
                if scale < 1.0 {
                    a.insert(gtk::pango::AttrFloat::new_scale(scale));
                }
                a
            };
            let two_lines = |scale: f64, mode: gtk::pango::WrapMode| {
                let l = tl.create_pango_layout(Some(tl.text().as_str()));
                l.set_attributes(Some(&smaller(scale)));
                l.set_wrap(mode);
                l.set_width(room * gtk::pango::SCALE);
                l.line_count() <= 2 && l.pixel_size().0 <= room
            };
            // (With its words whole if that's possible.)
            let sizes = [1.0, 0.9, 0.8, 0.72];
            let fits = [gtk::pango::WrapMode::Word, gtk::pango::WrapMode::WordChar].into_iter().find_map(|mode| sizes.into_iter().find(|s| two_lines(*s, mode)));
            tl.set_attributes(Some(&smaller(fits.unwrap_or(1.0))));
            tl.set_wrap(fits.is_some());
        }
    };
    let fit = std::rc::Rc::new(fit);
    let f = fit.clone();
    tl.connect_label_notify(move |_| f());
    // (Once the bar has its size: buttons may be added to it after it was made. A turned phone gives it a new one, which
    // the window has a frame after its surface.)
    let soon = std::rc::Rc::new(move |hb: &adw::HeaderBar, turned: bool| {
        let (f, wait) = (fit.clone(), std::cell::Cell::new(turned));
        hb.add_tick_callback(move |hb, _| {
            if wait.replace(false) || hb.width() == 0 {
                return glib::ControlFlow::Continue;
            }
            f();
            glib::ControlFlow::Break
        });
    });
    let watched = std::rc::Rc::new(std::cell::RefCell::new(None));
    let w = watched.clone();
    hb.connect_map(move |hb| {
        soon(hb, false);
        let (Some(surface), s, weak) = (hb.native().and_then(|n| n.surface()), soon.clone(), hb.downgrade()) else { return };
        let id = surface.connect_width_notify(move |_| {
            if let Some(hb) = weak.upgrade() {
                s(&hb, true);
            }
        });
        w.replace(Some((surface, id)));
    });
    hb.connect_unmap(move |_| {
        if let Some((surface, id)) = watched.take() {
            surface.disconnect(id);
        }
    });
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
pub fn tab_title(win: &crate::ui::window::Window, text: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).css_classes(["tab-title"]).build();
    crate::ui::room::only_with(win.widget(), &l);
    l
}

/// Mono, upper-case section label in the muted colour.
pub fn label(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text.to_uppercase()).xalign(0.0).css_classes(["ctrl-label"]).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).build()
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
        let footer = gtk::Label::builder().wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).css_classes(["group-footer"]).visible(false).build();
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
            crate::ui::release::removed(&c);
        }
    }
}

/// A row's icon in its small rounded tile (GroupRow: 36, corners 12, the raised tone).
pub fn row_tile(name: &str) -> gtk::Image {
    let i = gtk::Image::from_icon_name(name);
    i.add_css_class("row-tile");
    i.set_valign(gtk::Align::Center);
    i
}

fn prefix_icon(row: &adw::ActionRow, icon: Option<&str>) {
    if let Some(i) = icon {
        row.add_prefix(&row_tile(i));
    }
}

/// A row with a title and optional subtitle and icon. Not tappable.
pub fn row(title: &str, subtitle: Option<&str>, icon: Option<&str>) -> adw::ActionRow {
    let r = adw::ActionRow::builder().title(glib::markup_escape_text(title)).build();
    if let Some(s) = subtitle.filter(|s| !s.is_empty()) {
        r.set_subtitle(&glib::markup_escape_text(s));
    }
    r.set_subtitle_lines(6);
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
    // Short values stay on one line: a wrapping label would otherwise be squeezed to one character a line.
    v.set_width_chars(value.chars().count().min(12) as i32);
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
        r.add_prefix(&row_tile(i));
    }
    r.connect_active_notify(move |r| {
        // A light tick when flipped, like the system switches (islandToggle).
        crate::haptic(if r.is_active() { crate::haptic::ON } else { crate::haptic::OFF });
        on(r.is_active());
    });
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
        body_box.append(&gtk::Label::builder().label(b).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).css_classes(["dim-label"]).build());
    }
    body_box.append(&list);
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(560).child(&body_box).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&sheet_bar(title));
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
}

/// The buttons of a question show their whole text, on two lines when it's long in large text.
pub fn whole_buttons(w: &gtk::Widget) {
    if let Some(l) = w.downcast_ref::<gtk::Button>().and_then(|b| b.child()).and_downcast::<gtk::Label>() {
        l.set_ellipsize(gtk::pango::EllipsizeMode::None);
        l.set_wrap(true);
        l.set_justify(gtk::Justification::Center);
        // (The dialog counts with one line: the room for a second one is asked for when its width is known.)
        l.add_tick_callback(|l, _| {
            if l.width() == 0 {
                return gtk::glib::ControlFlow::Continue;
            }
            l.set_height_request(-1); // (what was asked for a longer text)
            l.set_height_request(l.measure(gtk::Orientation::Vertical, l.width()).1);
            gtk::glib::ControlFlow::Break
        });
        return;
    }
    let mut c = w.first_child();
    while let Some(ch) = c {
        whole_buttons(&ch);
        c = ch.next_sibling();
    }
}

/// Asks before doing something. `destructive` paints the confirm button red.
pub fn confirm(win: &Window, title: &str, body: Option<&str>, confirm_label: &str, destructive: bool, on: impl Fn() + 'static) {
    let d = adw::AlertDialog::new(Some(title), body);
    d.connect_map(|d| whole_buttons(d.upcast_ref()));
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
/// Asks for a line of text.
pub fn prompt(win: &Window, title: &str, body: Option<&str>, initial: &str, placeholder: &str, confirm_label: &str, purpose: gtk::InputPurpose, on: impl Fn(String) + 'static) {
    let d = adw::AlertDialog::new(Some(title), body);
    let e = gtk::Entry::builder().text(initial).placeholder_text(placeholder).input_purpose(purpose).activates_default(true).build();
    crate::ui::hint::fits(&e);
    crate::ui::widgets::said_as(&e, title);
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
    words_whole(&b);
    b.connect_clicked(move |_| {
        // Somebody asked for it: a sign-in that was refused goes out once more.
        crate::refused::start_anew();
        on();
    });
    s.set_child(Some(&b));
    s
}

/// Something couldn't be loaded, because of `why`: with "Retry", or "Sign in" when only that helps.
pub fn load_failed(why: &str, retry: impl Fn() + 'static) -> adw::StatusPage {
    if why == t(crate::data::servers::DAMAGED) {
        return empty_with_button("dialog-warning-symbolic", t("Couldn't load this"), Some(why), t("Sign in"), || {
            if let Some(w) = Window::current() {
                crate::ui::setup::open(&w);
            }
        });
    }
    empty_with_button("network-offline-symbolic", t("Couldn't load this"), Some(why), t("Retry"), retry)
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
// ---------------------------------------------------------------- small pieces

/// A small rounded chip ("Downloaded", "4K"). `kind`: "", "accent", "strong", "error", "warning", "ok".
/// A 6px progress bar; `kind` "" (light), "accent", "error" or "warning".
pub fn progress(fraction: f64, kind: &str) -> gtk::ProgressBar {
    let p = gtk::ProgressBar::builder().fraction(fraction.clamp(0.0, 1.0)).css_classes(["ctrl-progress"]).valign(gtk::Align::Center).build();
    if !kind.is_empty() {
        p.add_css_class(kind);
    }
    p
}

/// An 8px square status dot; `kind` "", "on", "error" or "warning".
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

/// Whether the text is so large that two things beside each other don't fit any more.
pub fn large() -> bool {
    gtk::Settings::default().is_some_and(|s| s.gtk_xft_dpi() as f64 > 1.35 * 98304.0)
}

/// The name of the field for a document's number on paper; the whole of it doesn't fit in large text.
pub fn asn_title() -> &'static str {
    if large() { t("ASN") } else { t("Serial number (ASN)") }
}

/// The words of a button of its own, on more than one line when they are too long for the screen.
pub fn words_whole(b: &gtk::Button) {
    if let Some(l) = b.child().and_downcast::<gtk::Label>() {
        l.set_ellipsize(gtk::pango::EllipsizeMode::None);
        l.set_wrap(true);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        l.set_justify(gtk::Justification::Center);
    }
}

/// The top bar of a sheet. In large text its title may take two lines, where one was cut off.
pub fn sheet_bar(title: &str) -> adw::HeaderBar {
    let h = adw::HeaderBar::new();
    if large() {
        let l = gtk::Label::builder().label(title).css_classes(["title"]).justify(gtk::Justification::Center).build();
        l.set_wrap(true);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        l.set_lines(2);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        h.set_title_widget(Some(&l));
    }
    h
}

/// A button with words in the top bar; under it in large text, where it left no room for the title.
pub fn words_in_bar(header: &adw::HeaderBar, under: &gtk::Box, b: &gtk::Button) {
    if large() {
        words_whole(b);
        b.set_halign(gtk::Align::Start);
        b.set_margin_start(8);
        under.prepend(b);
    } else {
        header.pack_end(b);
    }
}

/// A header button with an icon and a tooltip.
pub fn icon_button(icon: &str, tooltip: &str, on: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).css_classes(["flat"]).build();
    if icon == "view-refresh-symbolic" {
        b.connect_clicked(|_| crate::refused::start_anew());
    }
    b.connect_clicked(on);
    b
}

/// The chosen chip is always in view, also one past the edge (large text, a page opened on it).
fn keep_chosen_in_view(sc: &gtk::ScrolledWindow, chips: &gtk::Box) {
    let show = {
        let (sc, chips) = (sc.downgrade(), chips.downgrade());
        Rc::new(move || {
            let (Some(sc), Some(chips)) = (sc.upgrade(), chips.upgrade()) else { return };
            let mut c = chips.first_child();
            while let Some(w) = c {
                if w.downcast_ref::<gtk::ToggleButton>().is_some_and(|b| b.is_active()) {
                    if let Some(r) = w.compute_bounds(&chips) {
                        let room = (chips.margin_start() + chips.margin_end()) as f32;
                        sc.hadjustment().clamp_page(r.x() as f64, (r.x() + r.width() + room) as f64);
                    }
                    return;
                }
                c = w.next_sibling();
            }
        })
    };
    // (Laid out for the first time, or for another width.)
    let s2 = show.clone();
    sc.hadjustment().connect_changed(move |_| {
        let s = s2.clone();
        glib::idle_add_local_once(move || s());
    });
    let mut c = chips.first_child();
    while let Some(w) = c {
        if let Some(b) = w.downcast_ref::<gtk::ToggleButton>() {
            let s = show.clone();
            b.connect_toggled(move |b| {
                if b.is_active() {
                    s();
                }
            });
        }
        c = w.next_sibling();
    }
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
    let sc = gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&b).build();
    keep_chosen_in_view(&sc, &b);
    sc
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

/// CtrlWordmark: the app's name, titleSmall in the muted tone.
pub fn wordmark() -> gtk::Label {
    gtk::Label::builder().label("PaperCtrl").css_classes(["ctrl-wordmark"]).build()
}

/// The one most important thing on a main screen (CtrlHeroCard): no box since Pulse, a label row in
/// the text colour on top and a giant number below. Returns the card, the number label and a box for what goes below.
pub fn hero(label_text: &str, trailing: Option<&str>) -> (gtk::Box, gtk::Label, gtk::Label, gtk::Box) {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.add_css_class("hero");
    card.set_margin_start(20);
    card.set_margin_end(20);
    card.set_margin_top(4);
    card.set_margin_bottom(14);
    // (Large text cut both when they stood side by side.)
    let top = if large() { gtk::Box::new(gtk::Orientation::Vertical, 2) } else { gtk::Box::new(gtk::Orientation::Horizontal, 8) };
    let l = gtk::Label::builder().label(label_text.to_uppercase()).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["hero-label"]).build();
    card.set_spacing(14);
    top.append(&l);
    let tr = gtk::Label::builder().label(trailing.unwrap_or("").to_uppercase()).ellipsize(gtk::pango::EllipsizeMode::End).xalign(if large() { 0.0 } else { 1.0 }).css_classes(["hero-label"]).build();
    // (A narrow screen cut the words on the right: two lines there.)
    tr.set_wrap(true);
    tr.set_lines(2);
    if large() {
        l.set_wrap(true);
    } else {
        // (The words on the left stay whole, whatever the right ones ask for.)
        l.set_ellipsize(gtk::pango::EllipsizeMode::None);
        l.set_wrap(true);
        tr.set_justify(gtk::Justification::Right);
    }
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
    let header = sheet_bar(title);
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
    crate::ui::hint::fits(&search);
    crate::ui::widgets::said_as(&search, t("Search"));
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
    let mut day = glib::DateTime::now_local().ok();
    if let Some(p) = initial.map(|s| s.chars().take(10).collect::<String>()) {
        let n: Vec<i32> = p.split('-').filter_map(|x| x.parse().ok()).collect();
        if n.len() == 3 {
            if let Ok(dt) = glib::DateTime::from_local(n[0], n[1], n[2], 12, 0, 0.0) {
                day = Some(dt);
            }
        }
    }
    let Some(day) = day else { return };
    let cal = super::month::Month::new(&day, crate::i18n::format_date, [t("Previous year"), t("Previous month"), t("Next month"), t("Next year")], t("Today"));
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
    cal.widget().set_margin_start(12);
    cal.widget().set_margin_end(12);
    cal.widget().set_margin_bottom(12);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(cal.widget()));
    d.set_child(Some(&tv));
    super::panel::scrolls(&d, win.widget());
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
    b.append(&gtk::Label::builder().label(text).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).hexpand(true).build());
    if let Some((l, f)) = button {
        let btn = gtk::Button::builder().label(l).css_classes(["flat"]).valign(gtk::Align::Center).build();
        btn.connect_clicked(move |_| f());
        b.append(&btn);
    }
    b
}

/// Whether a "⋮" menu inside `w` is open. A list that is made anew takes the open menu with it.
fn menu_open(w: &gtk::Widget) -> bool {
    if let Some(b) = w.downcast_ref::<gtk::MenuButton>() {
        return b.is_active() && b.is_mapped();
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        if menu_open(&x) {
            return true;
        }
        c = x.next_sibling();
    }
    false
}

/// Runs `f` every 30 seconds while `owner` is on screen and the window is active ("Live updates").
pub fn live(owner: &impl IsA<gtk::Widget>, f: impl Fn() + 'static) {
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    // Held weakly by the timer, kept by the owner (release.rs), so a closed screen stops it.
    let f = crate::ui::release::tie(owner, std::rc::Rc::new(f));
    glib::timeout_add_seconds_local(30, move || {
        let (Some(w), Some(f)) = (weak.upgrade(), f.upgrade()) else { return glib::ControlFlow::Break };
        let active = w.root().and_downcast::<gtk::Window>().is_some_and(|r| r.is_active() && r.is_visible());
        if w.is_mapped() && active && crate::data::prefs::load().live_updates && !crate::data::servers::sealed_shut() && !menu_open(&w) {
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

/// Before a part is built again: without this GTK gives the focus of a tapped button that goes to the first button of
/// the page, and the page jumps there.
pub fn let_go(part: &impl IsA<gtk::Widget>) {
    if let Some(root) = part.root().filter(|r| r.focus().is_some_and(|w| w.is_ancestor(part))) {
        root.set_focus(None::<&gtk::Widget>);
    }
}

/// Removes every child of a box.
pub fn clear_box(b: &gtk::Box) {
    let_go(b);
    while let Some(c) = b.first_child() {
        b.remove(&c);
        crate::ui::release::removed(&c);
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
    let header = sheet_bar(title);
    let ok = gtk::Button::builder().label(confirm).css_classes(["suggested-action"]).build();
    if !large() {
        header.pack_end(&ok);
    }
    let d2 = d.clone();
    ok.connect_clicked(move |_| on(&d2));
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(body).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    // (Beside a button with words there was no room for the title in large text.)
    if large() {
        words_whole(&ok);
        ok.add_css_class("pill");
        for side in [gtk::Widget::set_margin_start, gtk::Widget::set_margin_end, gtk::Widget::set_margin_top, gtk::Widget::set_margin_bottom] {
            side(ok.upcast_ref(), 12);
        }
        tv.add_bottom_bar(&ok);
    }
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    crate::ui::says::says(&d);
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
        Some(i) => {
            let c = adw::ButtonContent::builder().can_shrink(true).label(label).icon_name(i).build();
            if large() {
                // (Large text: on a second line instead of cut.)
                fn whole(w: &gtk::Widget) {
                    if let Some(l) = w.downcast_ref::<gtk::Label>() {
                        l.set_ellipsize(gtk::pango::EllipsizeMode::None);
                        l.set_wrap(true);
                        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                    }
                    let mut next = w.first_child();
                    while let Some(x) = next {
                        whole(&x);
                        next = x.next_sibling();
                    }
                }
                whole(c.upcast_ref());
            }
            b.set_child(Some(&c));
        }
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

/// Runs `f` once, when `w` first comes on screen or within a screen's height of it in the list it
/// scrolls in (at once when it is in no scrolling list). A row far down a long list, or on a tab
/// that is never opened, never runs it.
pub fn when_near_view(w: &impl IsA<gtk::Widget>, f: impl FnOnce() + 'static) {
    let w: gtk::Widget = w.clone().upcast();
    let f: Rc<RefCell<Option<Box<dyn FnOnce()>>>> = Rc::new(RefCell::new(Some(Box::new(f))));
    let watch: Rc<RefCell<Option<(gtk::Adjustment, Vec<gtk::glib::SignalHandlerId>)>>> = Rc::default();
    let weak = w.downgrade();
    let check: Rc<dyn Fn()> = {
        let (f, watch) = (f.clone(), watch.clone());
        Rc::new(move || {
            let Some(w) = weak.upgrade() else { return };
            if f.borrow().is_none() || !w.is_mapped() {
                return;
            }
            let near = match w.ancestor(gtk::ScrolledWindow::static_type()) {
                Some(sw) => match w.compute_bounds(&sw) {
                    Some(b) => {
                        let h = sw.height() as f32;
                        b.height() > 0.0 && b.y() < 2.0 * h && b.y() + b.height() > -h
                    }
                    None => false,
                },
                None => true,
            };
            if near {
                if let Some((adj, ids)) = watch.borrow_mut().take() {
                    for id in ids {
                        adj.disconnect(id);
                    }
                }
                let run = f.borrow_mut().take();
                if let Some(run) = run {
                    run();
                }
            }
        })
    };
    let on_map = {
        let (check, watch) = (check.clone(), watch.clone());
        move |w: &gtk::Widget| {
            if watch.borrow().is_none() {
                if let Some(sw) = w.ancestor(gtk::ScrolledWindow::static_type()).and_then(|s| s.downcast::<gtk::ScrolledWindow>().ok()) {
                    let adj = sw.vadjustment();
                    let (c1, c2) = (check.clone(), check.clone());
                    let ids = vec![adj.connect_value_changed(move |_| c1()), adj.connect_changed(move |_| c2())];
                    watch.replace(Some((adj, ids)));
                }
            }
            // After this round of layout, when the row has its place.
            let (c, c2) = (check.clone(), check.clone());
            gtk::glib::idle_add_local_once(move || c());
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || c2());
        }
    };
    if w.is_mapped() {
        on_map(&w);
    }
    w.connect_map(on_map);
}

/// The button's words take more lines when they don't fit on one (large text, longer languages): a
/// button that can't shrink makes the whole page wider than the screen.
pub fn wrap_label(b: &gtk::Button) {
    if let Some(l) = b.child().and_downcast::<gtk::Label>() {
        l.set_wrap(true);
        l.set_xalign(0.0);
    }
}

/// Choices side by side go below each other when their words don't fit across the screen (large text, longer
/// languages): when a word would break, or, for words that stay on one line, when they would be cut. `outer`: the
/// margins beside them.
pub fn stack_when_tight(b: &gtk::Box, outer: i32) {
    // (Below each other until the width is known: side by side, large text asked for more than the screen for a moment.)
    if gtk::Settings::default().is_some_and(|s| s.gtk_xft_dpi() > 98304) {
        b.set_orientation(gtk::Orientation::Vertical);
    }
    crate::ui::fit::when_sized(b, move |b, width| {
        b.set_orientation(gtk::Orientation::Horizontal);
        let one_line = b.first_child().and_then(|c| c.first_child()).and_downcast::<gtk::Label>().is_none_or(|l| !l.wraps());
        let (words, whole, _, _) = b.measure(gtk::Orientation::Horizontal, -1);
        if (if one_line { whole } else { words }) > width - outer {
            b.set_orientation(gtk::Orientation::Vertical);
        }
    });
}

/// A tick box's words go on in a next line when they don't fit on one: a tick box that can't shrink
/// makes its page or dialog wider than the screen (large text, longer languages).
pub fn wrap_check(c: &gtk::CheckButton) {
    if let Some(l) = c.last_child().and_downcast::<gtk::Label>() {
        l.set_wrap(true);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        l.set_xalign(0.0);
    }
}

/// Long-press and drag moves a child of [grid]; [done] gets the old and the new place when the finger is lifted.
/// Held near the upper or the lower end of its list, the list scrolls along.
/// (The children only change places while they're dragged. Building them again took the held one away, and the drag ended with it.)
pub fn drag_to_sort(grid: &gtk::FlowBox, done: impl Fn(usize, usize) + 'static) {
    type Held = Rc<RefCell<Option<(gtk::FlowBoxChild, usize)>>>;
    let held: Held = Rc::default();
    let order: Rc<RefCell<Vec<gtk::FlowBoxChild>>> = Rc::default();
    // Where the finger is in the list's window: that stays the same while the list scrolls under it.
    let finger: Rc<Cell<Option<gtk::graphene::Point>>> = Rc::default();
    // The held child goes to the place under (x, y) of the grid.
    let put = {
        let (held, order) = (held.clone(), order.clone());
        move |grid: &gtk::FlowBox, x: f64, y: f64| {
            let Some(child) = held.borrow().as_ref().map(|h| h.0.clone()) else { return };
            // (Above the first or under the last page: that page's place.)
            let Some(target) = grid.child_at_pos(x as i32, y.clamp(0.0, (grid.height() - 1).max(0) as f64) as i32) else { return };
            if target == child {
                return;
            }
            {
                let mut o = order.borrow_mut();
                let (Some(from), Some(to)) = (o.iter().position(|c| *c == child), o.iter().position(|c| *c == target)) else { return };
                let c = o.remove(from);
                o.insert(to, c);
            }
            grid.invalidate_sort();
        }
    };
    let lp = gtk::GestureLongPress::new();
    lp.set_touch_only(false);
    {
        let (held, order, finger, put) = (held.clone(), order.clone(), finger.clone(), put.clone());
        lp.connect_pressed(move |g, x, y| {
            let Some(grid) = g.widget().and_downcast::<gtk::FlowBox>() else { return };
            let Some(child) = grid.child_at_pos(x as i32, y as i32) else { return };
            g.set_state(gtk::EventSequenceState::Claimed);
            order.replace((0..).map_while(|i| grid.child_at_index(i)).collect());
            if let Some(c) = child.child() {
                lift(&c, true);
            }
            held.replace(Some((child.clone(), child.index() as usize)));
            finger.set(None);
            scroll_along(&grid, held.clone(), finger.clone(), put.clone());
            let order = order.clone();
            grid.set_sort_func(move |a, b| {
                let o = order.borrow();
                let at = |c: &gtk::FlowBoxChild| o.iter().position(|x| x == c);
                at(a).cmp(&at(b)).into()
            });
        });
    }
    let drag = gtk::GestureDrag::new();
    {
        let (held, finger) = (held.clone(), finger.clone());
        drag.connect_drag_update(move |g, dx, dy| {
            if held.borrow().is_none() {
                return;
            }
            let Some(grid) = g.widget().and_downcast::<gtk::FlowBox>() else { return };
            let Some((sx, sy)) = g.start_point() else { return };
            let (x, y) = (sx + dx, sy + dy);
            if let Some(list) = grid.ancestor(gtk::ScrolledWindow::static_type()) {
                finger.set(grid.compute_point(&list, &gtk::graphene::Point::new(x as f32, y as f32)));
            }
            put(&grid, x, y);
        });
    }
    let done = Rc::new(done);
    drag.connect_drag_end(move |g, _, _| {
        let Some((child, from)) = held.take() else { return };
        let Some(grid) = g.widget().and_downcast::<gtk::FlowBox>() else { return };
        let (order, done) = (order.clone(), done.clone());
        // (Later: the drag also ends when the grid is built again, in the middle of that. The held child is out of the grid
        // then, nothing is moved, and it must not be asked for its place: GTK ends the app there.)
        glib::idle_add_local_once(move || {
            order.replace(Vec::new());
            grid.unset_sort_func();
            if let Some(c) = child.child() {
                lift(&c, false);
            }
            if child.parent().as_ref() != Some(grid.upcast_ref()) {
                return;
            }
            let to = child.index();
            if to >= 0 && to as usize != from {
                done(from, to as usize);
            }
        });
    });
    grid.add_controller(lp.clone());
    grid.add_controller(drag.clone());
    drag.group_with(&lp);
}

/// As long as a child of [grid] is held: near an end of the list the list scrolls, faster the nearer the finger is to it.
fn scroll_along(grid: &gtk::FlowBox, held: Rc<RefCell<Option<(gtk::FlowBoxChild, usize)>>>, finger: Rc<Cell<Option<gtk::graphene::Point>>>, put: impl Fn(&gtk::FlowBox, f64, f64) + 'static) {
    const NEAR: f64 = 80.0;
    let Some(list) = grid.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() else { return };
    let last = Cell::new(0i64);
    grid.add_tick_callback(move |grid, clock| {
        if held.borrow().is_none() {
            return glib::ControlFlow::Break;
        }
        let now = clock.frame_time();
        let before = last.replace(now);
        let Some(p) = finger.get().filter(|_| before > 0) else { return glib::ControlFlow::Continue };
        let (y, h) = (p.y() as f64, list.height() as f64);
        let near = NEAR.min(h / 4.0).max(1.0);
        let pull = if y < near { (y - near) / near } else { (y - (h - near)).max(0.0) / near }.clamp(-1.0, 1.0);
        let adj = list.vadjustment();
        let to = (adj.value() + pull * 700.0 * ((now - before) as f64 / 1e6).min(0.05)).clamp(0.0, (adj.upper() - adj.page_size()).max(0.0));
        if to != adj.value() {
            adj.set_value(to);
            if let Some(p) = list.compute_point(grid, &p) {
                put(grid, p.x() as f64, p.y() as f64);
            }
        }
        glib::ControlFlow::Continue
    });
}

/// The held page stands out: its card, or the card inside its cell.
fn lift(w: &gtk::Widget, on: bool) {
    let card = if w.has_css_class("page-card") { Some(w.clone()) } else { w.first_child() };
    if let Some(c) = card {
        if on { c.add_css_class("lifted") } else { c.remove_css_class("lifted") }
    }
}

/// The name of a field for a screen reader, where the field shows it as a hint only.
pub fn said_as(e: &impl IsA<gtk::Editable>, name: &str) {
    let e: &gtk::Editable = e.as_ref();
    // (An entry has the focus itself; in an entry row it is the text in it, named by a label that may be empty.)
    e.update_property(&[gtk::accessible::Property::Label(name)]);
    if let Some(typed) = e.delegate().and_downcast::<gtk::Text>() {
        typed.reset_relation(gtk::AccessibleRelation::LabelledBy);
        typed.update_property(&[gtk::accessible::Property::Label(name)]);
    }
}
