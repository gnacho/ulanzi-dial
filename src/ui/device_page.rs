//! Pestaña "Dispositivo": tarjeta de estado + mapa de controles.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::gio;
use libadwaita as adw;

use super::control_map::ControlMap;
use crate::backend::keymap::Model;
use crate::config::Config;
use crate::i18n::{gettext, gettext_f};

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
        title.set_margin_top(18);
        title.set_margin_start(12);
        page.append(&title);

        let desc = gtk::Label::new(None);
        desc.set_xalign(0.0);
        desc.set_wrap(true);
        desc.add_css_class("dim-label");
        desc.set_margin_start(12);
        page.append(&desc);

        // --- mapa ---
        let on_toast: Rc<dyn Fn(String)> = Rc::new(on_toast);
        let model = config.borrow().model;
        let map = ControlMap::new(config.clone(), model, on_toast.clone());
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
        };
        page.describe_model();
        Rc::new(RefCell::new(page))
    }

    /// Swaps the control map for the one of the connected dial.
    pub fn set_model(&mut self, model: Model) {
        if model == self.model {
            return;
        }
        self.model = model;
        self.widget.remove(&self.map.widget);
        self.map = ControlMap::new(self.config.clone(), model, self.on_toast.clone());
        self.widget.append(&self.map.widget);
        self.describe_model();
    }

    fn describe_model(&self) {
        self.row.set_title(self.model.name());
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
