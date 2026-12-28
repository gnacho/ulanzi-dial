//! Pestaña "General": opciones genéricas (ruleta, comportamiento, aplicaciones).

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;

use super::app_dialog;
use super::apps::{Apps, GLOBAL_ICON};
use crate::config::Config;
use crate::i18n::{gettext, gettext_f};

/// Fills the Applications group: Global and one row per profile.
fn fill_apps(list: &Rc<AppList>) {
    for row in list.rows.borrow_mut().drain(..) {
        list.group.remove(&row);
    }
    let apps = Apps::load();

    let global = adw::ActionRow::builder()
        .title(gettext("Global"))
        .subtitle(gettext("Used everywhere else"))
        .activatable(true)
        .build();
    global.add_prefix(&gtk::Image::from_icon_name(GLOBAL_ICON));
    global.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    global.connect_activated({
        let list = list.clone();
        move |_| (list.on_edit)(None)
    });
    list.add_row(&global);

    let profiles: Vec<(String, usize)> = list
        .config
        .borrow()
        .profiles
        .iter()
        .map(|(id, profile)| (id.clone(), profile.changes()))
        .collect();
    for (id, changes) in profiles {
        let app = apps.get(&id);
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&app.name))
            .subtitle(match changes {
                0 => gettext("No actions changed"),
                1 => gettext("1 action changed"),
                n => gettext_f("{count} actions changed", &[("count", &n.to_string())]),
            })
            .activatable(true)
            .build();
        let icon = gtk::Image::from_gicon(&app.icon);
        icon.set_icon_size(gtk::IconSize::Large);
        row.add_prefix(&icon);

        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text(gettext("Remove"))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        remove.connect_clicked({
            let list = list.clone();
            let id = id.clone();
            let name = app.name.clone();
            move |_| remove_app(&list, &id, &name)
        });
        row.add_suffix(&remove);
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        row.connect_activated({
            let list = list.clone();
            move |_| (list.on_edit)(Some(id.clone()))
        });
        list.add_row(&row);
    }

    let add = adw::ActionRow::builder()
        .title(gettext("Add application"))
        .activatable(true)
        .build();
    add.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
    add.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    add.connect_activated({
        let list = list.clone();
        move |row| {
            let parent = row.root().and_downcast::<gtk::Window>();
            choose_app(&list, parent.as_ref());
        }
    });
    list.add_row(&add);
}

/// Offers the applications that have no profile yet.
fn choose_app(list: &Rc<AppList>, parent: Option<&gtk::Window>) {
    let apps = Apps::load();
    let added: Vec<String> = list
        .config
        .borrow()
        .profiles
        .keys()
        .map(|id| apps.resolve(id))
        .collect();
    let mut recent = list.recent.borrow().clone();
    recent.retain(|id| !added.contains(id));
    let mut others = apps.shown().to_vec();
    others.retain(|id| !added.contains(id) && !recent.contains(id));

    let list = list.clone();
    app_dialog::present(parent, &apps, &recent, &others, move |id| {
        {
            let mut config = list.config.borrow_mut();
            config.profiles.entry(id.clone()).or_default();
            config.save();
        }
        (list.on_change)();
        (list.on_edit)(Some(id));
    });
}

fn remove_app(list: &Rc<AppList>, id: &str, name: &str) {
    let removed = {
        let mut config = list.config.borrow_mut();
        let removed = config.profiles.remove(id);
        config.save();
        removed
    };
    let Some(profile) = removed else {
        return;
    };
    refresh_later(list);

    let toast = adw::Toast::new(&glib::markup_escape_text(&gettext_f(
        "{app} removed",
        &[("app", name)],
    )));
    toast.set_button_label(Some(&gettext("Undo")));
    toast.connect_button_clicked({
        let list = list.clone();
        let id = id.to_string();
        move |_| {
            {
                let mut config = list.config.borrow_mut();
                config.profiles.insert(id.clone(), profile.clone());
                config.save();
            }
            refresh_later(&list);
        }
    });
    (list.on_toast)(toast);
}

/// Rebuilds the rows once the click that asked for it is over: it may come
/// from one of them.
fn refresh_later(list: &Rc<AppList>) {
    let list = list.clone();
    glib::idle_add_local_once(move || {
        fill_apps(&list);
        (list.on_change)();
    });
}

struct AppList {
    config: Rc<RefCell<Config>>,
    /// Ids of the applications used lately, last one first.
    recent: Rc<RefCell<Vec<String>>>,
    group: adw::PreferencesGroup,
    rows: RefCell<Vec<adw::ActionRow>>,
    on_toast: Rc<dyn Fn(adw::Toast)>,
    /// Opens the actions of an application, or the global ones.
    on_edit: Box<dyn Fn(Option<String>)>,
    /// The list of applications changed.
    on_change: Box<dyn Fn()>,
}

impl AppList {
    fn add_row(&self, row: &adw::ActionRow) {
        self.group.add(row);
        self.rows.borrow_mut().push(row.clone());
    }
}

pub fn build(
    config: Rc<RefCell<Config>>,
    recent: Rc<RefCell<Vec<String>>>,
    light: &adw::PreferencesGroup,
    on_toast: impl Fn(adw::Toast) + 'static,
    on_edit: impl Fn(Option<String>) + 'static,
    on_change: impl Fn() + 'static,
) -> gtk::Widget {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.set_margin_start(18);
    page.set_margin_end(18);
    page.set_margin_top(6);
    page.set_margin_bottom(18);

    let clamp = adw::Clamp::new();
    let groups = gtk::Box::new(gtk::Orientation::Vertical, 18);
    clamp.set_child(Some(&groups));
    page.append(&clamp);

    let on_toast: Rc<dyn Fn(adw::Toast)> = Rc::new(on_toast);

    // ---------- Ruleta ----------
    let grp_dial = adw::PreferencesGroup::new();
    grp_dial.set_title(&gettext("Wheel"));

    let sens = adw::ActionRow::new();
    sens.set_title(&gettext("Sensitivity"));
    sens.set_subtitle(&gettext(
        "Only applies to scroll and zoom. Volume and brightness move one step at a time",
    ));
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 1.0, 10.0, 1.0);
    scale.set_round_digits(0);
    scale.set_size_request(250, -1);
    scale.set_valign(gtk::Align::Center);
    let default = Config::default().sensitivity as f64;
    scale.add_mark(1.0, gtk::PositionType::Bottom, Some(&gettext("Slow")));
    scale.add_mark(default, gtk::PositionType::Bottom, None);
    scale.add_mark(10.0, gtk::PositionType::Bottom, Some(&gettext("Fast")));
    scale.update_property(&[gtk::accessible::Property::Label(&gettext("Sensitivity"))]);
    scale.set_value(config.borrow().sensitivity as f64);
    sens.add_suffix(&scale);
    {
        let config = config.clone();
        scale.connect_value_changed(move |scale| {
            let mut c = config.borrow_mut();
            c.sensitivity = scale.value().round() as u8;
            c.save();
        });
    }
    grp_dial.add(&sens);

    let invert = adw::SwitchRow::new();
    invert.set_title(&gettext("Invert direction"));
    invert.set_subtitle(&gettext("Turning left increases instead of decreasing"));
    invert.set_active(config.borrow().invert);
    {
        let config = config.clone();
        invert.connect_active_notify(move |row| {
            let mut c = config.borrow_mut();
            c.invert = row.is_active();
            c.save();
        });
    }
    grp_dial.add(&invert);

    groups.append(&grp_dial);
    groups.append(light);

    // ---------- Comportamiento ----------
    let grp_beh = adw::PreferencesGroup::new();
    grp_beh.set_title(&gettext("Behavior"));

    let hud = adw::SwitchRow::new();
    hud.set_title(&gettext("Show HUD when turning"));
    hud.set_subtitle(&gettext("Only appears for zoom and for volume in mixer mode: the desktop already shows its own indicator for the rest"));
    hud.set_active(config.borrow().show_hud);
    {
        let config = config.clone();
        hud.connect_active_notify(move |row| {
            let mut c = config.borrow_mut();
            c.show_hud = row.is_active();
            c.save();
        });
    }
    grp_beh.add(&hud);

    let grab = adw::SwitchRow::new();
    grab.set_title(&gettext("Exclusive dial capture"));
    grab.set_subtitle(&gettext(
        "The dial's media keys don't reach other applications",
    ));
    grab.set_active(config.borrow().exclusive_grab);
    {
        let config = config.clone();
        let toast = on_toast.clone();
        grab.connect_active_notify(move |row| {
            let mut c = config.borrow_mut();
            c.exclusive_grab = row.is_active();
            c.save();
            toast(adw::Toast::new(&gettext(
                "Takes effect the next time the dial reconnects",
            )));
        });
    }
    grp_beh.add(&grab);

    let autostart = adw::SwitchRow::new();
    autostart.set_title(&gettext("Start at login"));
    autostart.set_subtitle(&gettext(
        "Runs in the background, without opening the window",
    ));
    autostart.set_active(config.borrow().autostart);
    {
        let config = config.clone();
        autostart.connect_active_notify(move |row| {
            let enabled = row.is_active();
            config.borrow_mut().autostart = enabled;
            config.borrow().save();
            set_autostart(enabled);
        });
    }
    grp_beh.add(&autostart);
    groups.append(&grp_beh);

    // ---------- Aplicaciones ----------
    let group = adw::PreferencesGroup::new();
    group.set_title(&gettext("Applications"));
    let list = Rc::new(AppList {
        config,
        recent,
        group: group.clone(),
        rows: RefCell::default(),
        on_toast,
        on_edit: Box::new(on_edit),
        on_change: Box::new(on_change),
    });
    // Se rehace al entrar en la pestaña: mientras tanto han podido cambiar
    // las acciones y las aplicaciones usadas.
    group.connect_map(move |_| fill_apps(&list));
    groups.append(&group);

    page.upcast()
}

/// Crea/elimina el .desktop de autostart en ~/.config/autostart.
pub fn set_autostart(enabled: bool) {
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let dir = std::path::Path::new(&home).join(".config/autostart");
    let file = dir.join("ulanzi-dial.desktop");
    if enabled {
        let _ = std::fs::create_dir_all(&dir);
        // Ruta absoluta: un .desktop no hereda el PATH de la sesión y
        // "ulanzi-dial" a secas no arrancaba si ~/.local/bin no estaba en
        // él. Icon = el que instala hicolor (dev.ulanzi.dial).
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "ulanzi-dial".to_string());
        let _ = std::fs::write(
            &file,
            format!(
                "[Desktop Entry]\n\
                 Type=Application\n\
                 Name=Ulanzi Dial\n\
                 Exec=\"{exe}\" --background\n\
                 Icon=dev.ulanzi.dial\n\
                 X-GNOME-Autostart-enabled=true\n"
            ),
        );
    } else {
        let _ = std::fs::remove_file(&file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_entry_has_absolute_exec_and_icon() {
        // HOME propio y lock para no pisar a otros tests en paralelo.
        static HOME_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = HOME_LOCK.lock().unwrap();
        let home = std::env::temp_dir().join(format!("ulanzi-home-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let previous = std::env::var_os("HOME");
        std::env::set_var("HOME", &home);

        set_autostart(true);
        let file = home.join(".config/autostart/ulanzi-dial.desktop");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(
            text.contains("Exec=\""),
            "Exec debe ir con ruta absoluta entre comillas"
        );
        assert!(text.contains("\" --background\n"));
        assert!(text.contains("Icon=dev.ulanzi.dial"));
        assert!(text.contains("X-GNOME-Autostart-enabled=true"));

        set_autostart(false);
        assert!(!file.exists());

        match previous {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
        let _ = std::fs::remove_dir_all(&home);
    }
}
