//! Dialog to choose an application among the installed ones.

use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;

use super::apps::Apps;
use crate::i18n::gettext;

/// Lists `recent` first and then `others`; calls `on_choose` with the id.
pub fn present(
    parent: Option<&gtk::Window>,
    apps: &Apps,
    recent: &[String],
    others: &[String],
    on_choose: impl Fn(String) + 'static,
) {
    let window = adw::Window::builder()
        .title(gettext("Add application"))
        .modal(true)
        .default_width(420)
        .default_height(560)
        .build();
    window.set_transient_for(parent);

    let search = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search applications"))
        .margin_top(6)
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(12)
        .build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .valign(gtk::Align::Start)
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(12)
        .build();
    let nothing = gtk::Label::new(Some(&gettext("No applications found")));
    nothing.add_css_class("dim-label");
    nothing.set_margin_top(24);
    nothing.set_margin_bottom(24);
    list.set_placeholder(Some(&nothing));

    let ids: Rc<Vec<String>> = Rc::new(recent.iter().chain(others).cloned().collect());
    let names: Rc<Vec<String>> = Rc::new(
        ids.iter()
            .map(|id| {
                let app = apps.get(id);
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&app.name))
                    .activatable(true)
                    .build();
                let icon = gtk::Image::from_gicon(&app.icon);
                icon.set_icon_size(gtk::IconSize::Large);
                row.add_prefix(&icon);
                list.append(&row);
                app.name.to_lowercase()
            })
            .collect(),
    );
    for row in 0..recent.len() {
        if let Some(row) = list.row_at_index(row as i32) {
            let tag = gtk::Label::new(Some(&gettext("Recently used")));
            tag.add_css_class("dim-label");
            tag.add_css_class("caption");
            if let Some(row) = row.downcast_ref::<adw::ActionRow>() {
                row.add_suffix(&tag);
            }
        }
    }

    let matches = {
        let search = search.clone();
        move |index: usize| {
            names
                .get(index)
                .is_some_and(|name| name.contains(&search.text().trim().to_lowercase()))
        }
    };
    list.set_filter_func({
        let matches = matches.clone();
        move |row| matches(row.index() as usize)
    });
    search.connect_search_changed({
        let list = list.clone();
        move |_| list.invalidate_filter()
    });

    let choose = {
        let window = window.downgrade();
        let ids = ids.clone();
        Rc::new(move |index: usize| {
            if let Some(window) = window.upgrade() {
                window.close();
            }
            on_choose(ids[index].clone());
        })
    };
    list.connect_row_activated({
        let choose = choose.clone();
        move |_, row| choose(row.index() as usize)
    });
    search.connect_activate(move |_| {
        if let Some(first) = (0..ids.len()).find(|index| matches(*index)) {
            choose(first);
        }
    });
    search.connect_stop_search({
        let window = window.downgrade();
        move |_| {
            if let Some(window) = window.upgrade() {
                window.close();
            }
        }
    });

    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    let content = adw::ToolbarView::new();
    content.add_top_bar(&adw::HeaderBar::new());
    content.add_top_bar(&search);
    content.set_content(Some(&scroll));
    window.set_content(Some(&content));
    window.present();
    search.grab_focus();
}
