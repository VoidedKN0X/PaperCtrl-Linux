// SPDX-License-Identifier: GPL-3.0-only
//! Inbox, Documents, Scan and Organise on the floating tab bar; the profile picture at the top right
//! opens You (AppRoot.kt, CtrlTopBar).

use adw::prelude::*;

use crate::data::servers;
use crate::i18n::t;
use crate::ui::window::Window;

/// The signed-in user's picture: a square with their initials and a small accent square while
/// connected. Tapping it opens the You page.
pub fn profile_button(win: &Window) -> gtk::Widget {
    let initials = servers::active_server().map(|s| s.initials()).unwrap_or_else(|| "?".into());
    let b = gtk::Button::builder().label(&initials).tooltip_text(t("You")).css_classes(["square-button", "profile-button"]).valign(gtk::Align::Center).build();
    let w = win.clone();
    b.connect_clicked(move |_| crate::ui::you::open(&w));
    let o = gtk::Overlay::new();
    o.set_child(Some(&b));
    let badge = gtk::Box::builder().css_classes(["avatar-badge"]).halign(gtk::Align::End).valign(gtk::Align::End).can_target(false).build();
    badge.set_visible(servers::active().is_some());
    o.add_overlay(&badge);
    o.upcast()
}

pub fn page(win: &Window) -> adw::NavigationPage {
    crate::ui::doclist::clear_thumbnails();
    let stack = adw::ViewStack::new();
    let tabs: [(&str, &str, &str); 4] = [
        ("inbox", t("Inbox"), "paper-inbox-symbolic"),
        ("documents", t("Documents"), "x-office-document-symbolic"),
        ("scan", t("Scan"), "paper-scan-symbolic"),
        ("organise", t("Organise"), "paper-tag-symbolic"),
    ];
    let mut headers = vec![];
    for (name, title, icon) in tabs {
        let h = adw::HeaderBar::new();
        h.set_show_title(false);
        h.pack_start(&crate::ui::widgets::wordmark());
        h.pack_end(&profile_button(win));
        let content = match name {
            "inbox" => crate::ui::inbox::tab(win, &h),
            "documents" => crate::ui::documents::tab(win, &h),
            "scan" => crate::ui::scan_tab::tab(win, &h),
            _ => crate::ui::organise::tab(win, &h),
        };
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&h);
        tv.set_content(Some(&content));
        stack.add_titled_with_icon(&tv, Some(name), title, icon);
        headers.push(h);
    }
    let switcher = adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Narrow).build();
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    bar.add_css_class("ctrl-tabbar");
    bar.set_halign(gtk::Align::Center);
    bar.set_valign(gtk::Align::End);
    bar.append(&switcher);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&stack));
    overlay.add_overlay(&bar);
    // Tablets and foldables: the tabs move to the header, the floating bar goes.
    let wide = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MinWidth, 700.0, adw::LengthUnit::Sp));
    wide.add_setter(&bar, "visible", Some(&false.to_value()));
    for h in &headers {
        let top = adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).visible(false).build();
        h.set_title_widget(Some(&top));
        h.set_show_title(true);
        wide.add_setter(&top, "visible", Some(&true.to_value()));
    }
    win.widget().add_breakpoint(wide);
    win.set_tabs(Some(stack.clone()));
    // For checking screens on a device: PAPERCTRL_TAB=documents, PAPERCTRL_PAGE=you|settings|…
    if let Ok(t) = std::env::var("PAPERCTRL_TAB") {
        stack.set_visible_child_name(&t);
    }
    if let Ok(p) = std::env::var("PAPERCTRL_PAGE") {
        let w = win.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || crate::ui::open_target(&w, &p));
    }
    adw::NavigationPage::builder().title("PaperCtrl").tag("home").child(&overlay).build()
}
