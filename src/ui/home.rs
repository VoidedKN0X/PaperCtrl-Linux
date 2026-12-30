// SPDX-License-Identifier: GPL-3.0-only
//! Inbox, Documents, Scan and Organise on the floating tab bar; the profile picture at the top right
//! opens You (AppRoot.kt, CtrlTopBar).

use adw::prelude::*;

use crate::data::servers;
use crate::i18n::t;
use crate::ui::window::Window;

/// The signed-in user's picture: a rounded square with their initials and a small accent dot while
/// connected. Tapping it opens the You page.
pub fn profile_button(win: &Window) -> gtk::Widget {
    let initials = servers::active_server().map(|s| s.initials()).unwrap_or_else(|| "?".into());
    let b = gtk::Button::builder().label(&initials).tooltip_text(t("You")).css_classes(["square-button", "profile-button"]).valign(gtk::Align::Center).build();
    // (Else a screen reader says only the initials.)
    b.reset_relation(gtk::AccessibleRelation::LabelledBy);
    b.update_property(&[gtk::accessible::Property::Label(t("You"))]);
    let w = win.clone();
    b.connect_clicked(move |_| crate::ui::you::open(&w));
    let o = gtk::Overlay::new();
    o.set_child(Some(&b));
    let badge = gtk::Box::builder().css_classes(["avatar-badge"]).halign(gtk::Align::End).valign(gtk::Align::End).can_target(false).build();
    badge.set_visible(servers::active().is_some());
    o.add_overlay(&badge);
    o.upcast()
}

/// The floating tab bar (CtrlBottomBar): a pill only as wide as its tabs, centred, in the see-through
/// bar tone with a thin edge and a soft shadow. The selected tab is a soft pill of a deeper accent tone
/// with its icon and name; the others show just their icon.
fn tab_bar(stack: &adw::ViewStack, tabs: &[(&'static str, &'static str, &'static str)]) -> gtk::Box {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    bar.add_css_class("ctrl-tabbar");
    bar.set_halign(gtk::Align::Center);
    bar.set_valign(gtk::Align::End);
    let mut parts: Vec<(&'static str, gtk::Button, gtk::Image, gtk::Label)> = vec![];
    for (name, title, icon_name) in tabs {
        let img = gtk::Image::from_icon_name(icon_name);
        let label = gtk::Label::builder().label(*title).css_classes(["ctrl-tab-label"]).ellipsize(gtk::pango::EllipsizeMode::End).build();
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        inner.set_halign(gtk::Align::Center);
        inner.append(&img);
        inner.append(&label);
        let b = gtk::Button::builder().child(&inner).css_classes(["ctrl-tab"]).tooltip_text(*title).build();
        b.update_property(&[gtk::accessible::Property::Label(title)]);
        let (st, n) = (stack.clone(), *name);
        b.connect_clicked(move |_| {
            if st.visible_child_name().as_deref() != Some(n) {
                crate::haptic(crate::haptic::TOUCH);
            } else if let Some(page) = st.visible_child() {
                // The tab you are on: back to the top of its list.
                to_top(&page);
            }
            st.set_visible_child_name(n);
        });
        bar.append(&b);
        crate::ui::widgets::tab_fits(&bar, &label);
        parts.push((name, b, img, label));
    }
    let update = move |st: &adw::ViewStack| {
        let cur = st.visible_child_name();
        for (name, b, img, label) in &parts {
            let sel = cur.as_deref() == Some(*name);
            if sel {
                b.add_css_class("selected");
            } else {
                b.remove_css_class("selected");
            }
            img.set_pixel_size(if sel { 18 } else { 20 });
            label.set_visible(sel);
            b.set_has_tooltip(!sel);
        }
    };
    update(stack);
    stack.connect_visible_child_name_notify(update);
    // Opening a tab never puts the cursor in its search field (that would pop up the keyboard), as
    // on Android; the window's first focus doesn't either. (Search asks for the cursor itself.)
    stack.connect_visible_child_name_notify(|s| {
        if let Some(r) = s.root() {
            r.set_focus(None::<&gtk::Widget>);
        }
    });
    stack.connect_map(|s| {
        let w = s.downgrade();
        gtk::glib::idle_add_local_once(move || {
            if let Some(r) = w.upgrade().and_then(|s| s.root()) {
                if r.focus().is_some_and(|f| f.is::<gtk::Text>()) {
                    r.set_focus(None::<&gtk::Widget>);
                }
            }
        });
    });
    bar
}

pub fn page(win: &Window) -> adw::NavigationPage {
    crate::ui::doclist::clear_thumbnails();
    let stack = adw::ViewStack::new();
    // (Each tab as high as it needs to be, not as the highest of them.)
    stack.set_vhomogeneous(false);
    let tabs: [(&'static str, &'static str, &'static str); 4] = [
        ("inbox", t("Inbox"), "paper-inbox-symbolic"),
        ("documents", t("Documents"), "x-office-document-symbolic"),
        ("scan", t("Scan"), "paper-scan-symbolic"),
        ("organise", t("Organise"), "paper-tag-symbolic"),
    ];
    let mut headers = vec![];
    for (name, title, icon) in tabs {
        let h = adw::HeaderBar::builder().css_classes(["tab-top"]).build();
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
    let bar = tab_bar(&stack, &tabs);
    // The bar floats over the page with the documents blurred behind it (blurbar.rs).
    // What the bar blurs gets the page colour, so nothing sharp shows through the blur.
    stack.add_css_class("ctrl-blur-source");
    let bar = crate::ui::blurbar::BlurBar::new(&bar, &stack, 999.0, false);
    bar.set_halign(gtk::Align::Center);
    bar.set_valign(gtk::Align::End);
    // (In a box of its own, which goes while documents are selected: whether the bar itself shows is the breakpoint's.)
    let holder = gtk::Box::builder().halign(gtk::Align::Center).valign(gtk::Align::End).build();
    holder.append(&bar);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&stack));
    overlay.add_overlay(&holder);
    crate::ui::room::bar(win.widget(), &holder);
    win.set_tab_bar(&holder);
    // PAPERCTRL_TEST_FRAMES=12 (test instances): after 12 s, scrolls the visible tab for 4 s and prints
    // the frame times (with or without blur: CTRL_BLUR=0).
    #[cfg(feature = "testhooks")]
    crate::ui::frametest::schedule(&stack, "PAPERCTRL_TEST_FRAMES");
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
    if let Ok(t) = crate::hook!("PAPERCTRL_TAB") {
        stack.set_visible_child_name(&t);
    }
    if let Ok(p) = crate::hook!("PAPERCTRL_PAGE") {
        let w = win.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || w.open_target(&p));
    }
    // PAPERCTRL_TEST_SOAK=<secs> (test builds): every few seconds the next tab or screen, for long runs.
    #[cfg(feature = "testhooks")]
    {
        let steps = ["inbox", "documents", "document/3", "scan-tab", "organise", "settings", "search", "document/7", "you", "queue", "servers", "filters", "offline"]
            .into_iter()
            .map(|t| {
                let w = win.clone();
                (t, std::rc::Rc::new(move || w.open_target(t)) as std::rc::Rc<dyn Fn()>)
            })
            .collect();
        crate::ui::soak::start(win.widget(), "PAPERCTRL_TEST_SOAK", "PAPERCTRL_TEST_FONT", steps);
    }
    adw::NavigationPage::builder().title("PaperCtrl").tag("home").child(&overlay).build()
}

/// Scrolls the tab's main list back to its top (a tap on the tab that is already open): the first
/// scrolled list on screen under `page` that isn't at its top. Animated over a quarter of a second;
/// at once when animations are off or the way is long. At the top already: nothing happens.
fn to_top(page: &gtk::Widget) {
    use adw::prelude::*;
    let mut queue = std::collections::VecDeque::from([page.clone()]);
    while let Some(w) = queue.pop_front() {
        if !w.is_mapped() {
            continue;
        }
        if let Some(sc) = w.downcast_ref::<gtk::ScrolledWindow>() {
            let adj = sc.vadjustment();
            let from = adj.value();
            if from > adj.lower() {
                let animate = gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations()) && from - adj.lower() < 20.0 * adj.page_size().max(1.0);
                if animate {
                    let (a2, to) = (adj.clone(), adj.lower());
                    let target = adw::CallbackAnimationTarget::new(move |v| a2.set_value(v));
                    adw::TimedAnimation::builder().widget(sc).value_from(from).value_to(to).duration(250).easing(adw::Easing::EaseOutCubic).target(&target).build().play();
                } else {
                    adj.set_value(adj.lower());
                }
                return;
            }
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            c = x.next_sibling();
            queue.push_back(x);
        }
    }
}
