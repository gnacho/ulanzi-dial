//! Pestaña "Dispositivo": tarjeta de estado + mapa de controles.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;

use super::control_map::ControlMap;
use crate::config::Config;
use crate::i18n::{gettext, gettext_f};

pub struct DevicePage {
    pub widget: gtk::Box,
    pub map: ControlMap,
    status_subtitle: gtk::Label,
    connected: bool,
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
        row.set_title("Ulanzi Dial D100H");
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

        let desc = gtk::Label::new(Some(&gettext("Press is the button's action. The wheel always keeps its own: the firmware sends no turns while you hold a button. Changes are saved instantly.")));
        desc.set_xalign(0.0);
        desc.set_wrap(true);
        desc.add_css_class("dim-label");
        desc.set_margin_start(12);
        page.append(&desc);

        // --- mapa ---
        let map = ControlMap::new(config, on_toast);
        page.append(&map.widget);

        Rc::new(RefCell::new(Self {
            widget: page,
            map,
            status_subtitle: subtitle,
            connected: false,
            battery: None,
        }))
    }

    pub fn set_connected(&mut self, connected: bool) {
        self.connected = connected;
        self.refresh_subtitle();
    }

    pub fn set_battery(&mut self, pct: u8) {
        self.battery = Some(pct);
        self.refresh_subtitle();
    }

    fn refresh_subtitle(&self) {
        let text = if self.connected {
            match self.battery {
                Some(pct) => gettext_f(
                    "Connected over Bluetooth · Battery {percent}%",
                    &[("percent", &pct.to_string())],
                ),
                None => gettext("Connected over Bluetooth"),
            }
        } else {
            gettext("Disconnected")
        };
        self.status_subtitle.set_text(&text);
    }
}
