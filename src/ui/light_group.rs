//! "Light" group of the General tab: the D100N's ring.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;

use crate::backend::light::{Effect, Light};
use crate::i18n::gettext;

/// In the order they are listed.
const EFFECTS: [Effect; 4] = [
    Effect::Off,
    Effect::Steady,
    Effect::Breathing,
    Effect::Blinking,
];

#[derive(Clone)]
pub struct LightGroup {
    pub widget: adw::PreferencesGroup,
    effect: adw::ComboRow,
    brightness: gtk::Scale,
    /// The dial's own values are being shown: nothing to send.
    showing: Rc<Cell<bool>>,
}

impl LightGroup {
    pub fn new(on_change: impl Fn(Light) + 'static) -> Self {
        let widget = adw::PreferencesGroup::new();
        widget.set_title(&gettext("Light"));
        widget.set_visible(false);

        let effect = adw::ComboRow::new();
        effect.set_title(&gettext("Ring"));
        effect.set_model(Some(&gtk::StringList::new(&[
            &gettext("Off"),
            &gettext("Steady"),
            &gettext("Breathing"),
            &gettext("Blinking"),
        ])));
        widget.add(&effect);

        let row = adw::ActionRow::new();
        row.set_title(&gettext("Brightness"));
        let brightness = gtk::Scale::with_range(gtk::Orientation::Horizontal, 5.0, 100.0, 5.0);
        brightness.set_round_digits(0);
        brightness.set_size_request(250, -1);
        brightness.set_valign(gtk::Align::Center);
        brightness.update_property(&[gtk::accessible::Property::Label(&gettext("Brightness"))]);
        row.add_suffix(&brightness);
        widget.add(&row);
        effect
            .bind_property("selected", &row, "sensitive")
            .transform_to(|_, selected: u32| {
                Some(EFFECTS.get(selected as usize) != Some(&Effect::Off))
            })
            .sync_create()
            .build();

        let group = Self {
            widget,
            effect,
            brightness,
            showing: Rc::default(),
        };
        let changed = Rc::new({
            let effect = group.effect.downgrade();
            let brightness = group.brightness.downgrade();
            let showing = group.showing.clone();
            move || {
                let (Some(effect), Some(brightness)) = (effect.upgrade(), brightness.upgrade())
                else {
                    return;
                };
                if let (false, Some(effect)) =
                    (showing.get(), EFFECTS.get(effect.selected() as usize))
                {
                    on_change(Light {
                        effect: *effect,
                        brightness: brightness.value().round() as u8,
                    });
                }
            }
        });
        group.effect.connect_selected_notify({
            let changed = changed.clone();
            move |_| changed()
        });
        group.brightness.connect_value_changed(move |_| changed());
        group
    }

    /// Shows the light of the connected dial; without one the group is hidden.
    pub fn show(&self, light: Option<Light>) {
        if let Some(light) = light {
            self.showing.set(true);
            let selected = EFFECTS.iter().position(|effect| *effect == light.effect);
            self.effect
                .set_selected(selected.unwrap_or_default() as u32);
            self.brightness.set_value(light.brightness as f64);
            self.showing.set(false);
        }
        self.widget.set_visible(light.is_some());
    }
}
