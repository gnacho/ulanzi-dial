//! Pestaña "Dispositivo": tarjeta de estado + mapa de controles.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::gio;
use libadwaita as adw;

use super::apps::{Apps, GLOBAL_ICON};
use super::control_map::ControlMap;
use crate::backend::keymap::Model;
use crate::config::Config;
use crate::i18n::{gettext, gettext_f};

/// Row of the application switcher; `app` is `None` for Global.
struct Entry {
    app: Option<String>,
    name: String,
    icon: gio::Icon,
}

fn entry_factory(entries: Rc<RefCell<Vec<Entry>>>) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_bind(move |_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let entries = entries.borrow();
        let Some(entry) = entries.get(item.position() as usize) else {
            return;
        };
        let icon = gtk::Image::from_gicon(&entry.icon);
        icon.set_pixel_size(16);
        let label = gtk::Label::new(Some(&entry.name));
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_max_width_chars(20);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.append(&icon);
        row.append(&label);
        item.set_child(Some(&row));
    });
    factory
}

#[derive(Clone, Copy)]
enum Connection {
    Bluetooth,
    Usb,
}

pub struct DevicePage {
    pub widget: gtk::Box,
    pub map: ControlMap,
    config: Rc<RefCell<Config>>,
    on_toast: Rc<dyn Fn(String)>,
    model: Model,
    row: adw::ActionRow,
    icon: gtk::Image,
    desc: gtk::Label,
    status_subtitle: gtk::Label,
    connection: Option<Connection>,
    battery: Option<u8>,
    /// Application whose actions are shown; `None` is Global.
    editing: Rc<RefCell<Option<String>>>,
    switcher: gtk::DropDown,
    entries: Rc<RefCell<Vec<Entry>>>,
    /// Set while the switcher changes from code.
    switching: Rc<Cell<bool>>,
}

impl DevicePage {
    pub fn new(
        config: Rc<RefCell<Config>>,
        on_toast: impl Fn(String) + 'static,
    ) -> Rc<RefCell<Self>> {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.set_margin_start(18);
        page.set_margin_end(18);
        page.set_margin_top(18);
        page.set_margin_bottom(18);

        // --- tarjeta de estado ---
        let status_group = adw::PreferencesGroup::new();
        let row = adw::ActionRow::new();
        let icon = gtk::Image::from_icon_name("input-keyboard-symbolic");
        icon.set_pixel_size(28);
        row.add_prefix(&icon);

        let subtitle = gtk::Label::new(Some(&gettext("Looking for the dial…")));
        subtitle.set_xalign(0.0);
        subtitle.add_css_class("dim-label");
        row.add_suffix(&subtitle);

        status_group.add(&row);
        page.append(&status_group);

        // --- cabecera del mapa ---
        let title = gtk::Label::new(Some(&gettext("Control layout")));
        title.add_css_class("heading");
        title.set_xalign(0.0);

        let desc = gtk::Label::new(None);
        desc.set_xalign(0.0);
        desc.set_wrap(true);
        desc.add_css_class("dim-label");

        let texts = gtk::Box::new(gtk::Orientation::Vertical, 0);
        texts.set_hexpand(true);
        texts.append(&title);
        texts.append(&desc);

        let entries: Rc<RefCell<Vec<Entry>>> = Rc::default();
        let switcher = gtk::DropDown::builder()
            .model(&gtk::StringList::new(&[]))
            .factory(&entry_factory(entries.clone()))
            .valign(gtk::Align::Center)
            .tooltip_text(gettext("Application whose actions you are changing"))
            .build();

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        header.set_margin_top(18);
        header.set_margin_start(12);
        header.append(&texts);
        header.append(&switcher);
        page.append(&header);

        // --- mapa ---
        let on_toast: Rc<dyn Fn(String)> = Rc::new(on_toast);
        let model = config.borrow().model;
        let editing: Rc<RefCell<Option<String>>> = Rc::default();
        let map = ControlMap::new(config.clone(), editing.clone(), model, on_toast.clone());
        page.append(&map.widget);

        let page = Self {
            widget: page,
            map,
            config,
            on_toast,
            model,
            row,
            icon,
            desc,
            status_subtitle: subtitle,
            connection: None,
            battery: None,
            editing,
            switcher: switcher.clone(),
            entries: entries.clone(),
            switching: Rc::default(),
        };
        page.refresh_apps();

        let switching = page.switching.clone();
        let page = Rc::new(RefCell::new(page));
        let weak = Rc::downgrade(&page);
        switcher.connect_selected_notify(move |switcher| {
            if switching.get() {
                return;
            }
            let app = entries
                .borrow()
                .get(switcher.selected() as usize)
                .and_then(|entry| entry.app.clone());
            if let Some(page) = weak.upgrade() {
                page.borrow().edit(app);
            }
        });
        page
    }

    /// Shows the actions of an application, or the global ones.
    pub fn edit(&self, app: Option<String>) {
        *self.editing.borrow_mut() = app;
        self.show_editing();
        self.map.refresh();
    }

    /// Rereads the applications with a profile.
    pub fn refresh_apps(&self) {
        let apps = Apps::load();
        let mut entries = vec![Entry {
            app: None,
            name: gettext("Global"),
            icon: gio::ThemedIcon::new(GLOBAL_ICON).upcast(),
        }];
        entries.extend(self.config.borrow().profiles.keys().map(|id| {
            let app = apps.get(id);
            Entry {
                app: Some(id.clone()),
                name: app.name,
                icon: app.icon,
            }
        }));
        let names: Vec<String> = entries.iter().map(|entry| entry.name.clone()).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        self.switcher.set_visible(entries.len() > 1);
        *self.entries.borrow_mut() = entries;

        self.switching.set(true);
        self.switcher.set_model(Some(&gtk::StringList::new(&names)));
        self.switching.set(false);

        let editing = self.editing.borrow().clone();
        self.edit(editing.filter(|app| self.config.borrow().profiles.contains_key(app)));
    }

    /// Swaps the control map for the one of the connected dial.
    pub fn set_model(&mut self, model: Model) {
        if model == self.model {
            return;
        }
        self.model = model;
        self.widget.remove(&self.map.widget);
        self.map = ControlMap::new(
            self.config.clone(),
            self.editing.clone(),
            model,
            self.on_toast.clone(),
        );
        self.widget.append(&self.map.widget);
        self.show_editing();
    }

    fn show_editing(&self) {
        self.row.set_title(self.model.name());

        let editing = self.editing.borrow();
        let entries = self.entries.borrow();
        let position = entries.iter().position(|entry| entry.app == *editing);
        self.switching.set(true);
        self.switcher.set_selected(position.unwrap_or(0) as u32);
        self.switching.set(false);

        if let Some(entry) = position.map(|i| &entries[i]).filter(|e| e.app.is_some()) {
            self.desc.set_text(&gettext_f(
                "Changes apply only while {app} is in front.",
                &[("app", &entry.name)],
            ));
            return;
        }
        self.desc.set_text(&match self.model {
            Model::D100H => gettext("Press is the button's action. The wheel always keeps its own: the firmware sends no turns while you hold a button. Changes are saved instantly."),
            Model::D100N => gettext("Choose what each control does. Changes are saved instantly."),
        });
    }

    pub fn set_connected(&mut self, usb: bool) {
        self.connection = Some(if usb {
            Connection::Usb
        } else {
            Connection::Bluetooth
        });
        self.battery = None;
        self.refresh_icon();
        self.refresh_subtitle();
    }

    pub fn set_disconnected(&mut self) {
        self.connection = None;
        self.refresh_icon();
        self.refresh_subtitle();
    }

    pub fn set_battery(&mut self, pct: u8) {
        self.battery = Some(pct);
        self.refresh_subtitle();
    }

    fn refresh_icon(&self) {
        let names: &[&str] = match self.connection {
            Some(Connection::Bluetooth) => &["bluetooth-symbolic"],
            // Adwaita has no plain USB icon: fall back to its USB stick.
            Some(Connection::Usb) => &["usb-symbolic", "media-removable-symbolic"],
            None => &["input-keyboard-symbolic"],
        };
        self.icon
            .set_from_gicon(&gio::ThemedIcon::from_names(names));
    }

    fn refresh_subtitle(&self) {
        let text = match (self.connection, self.battery) {
            (Some(Connection::Bluetooth), Some(pct)) => gettext_f(
                "Connected over Bluetooth · Battery {percent}%",
                &[("percent", &pct.to_string())],
            ),
            (Some(Connection::Bluetooth), None) => gettext("Connected over Bluetooth"),
            (Some(Connection::Usb), _) => gettext("Connected over USB"),
            (None, _) => gettext("Disconnected"),
        };
        self.status_subtitle.set_text(&text);
    }
}
