//! Pestaña "General": opciones genéricas (ruleta, comportamiento, perfil).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;

use crate::config::Config;
use crate::i18n::{gettext, gettext_f};

/// Filas del selector de perfil y cuál queda marcada.
///
/// La fila 0 es siempre "Global" y no sale de la configuración, así que lo que
/// se devuelve son las demás y un índice ya desplazado. Va aparte del widget
/// para poder comprobarla sin levantar GTK.
fn opciones_perfil(cfg: &Config) -> (Vec<String>, u32) {
    // `profiles` es un BTreeMap, así que las claves ya salen ordenadas y no
    // hay que volver a ordenarlas aquí.
    let nombres: Vec<String> = cfg.profiles.keys().cloned().collect();
    let selected = cfg
        .pinned_profile
        .as_ref()
        // Un perfil fijado que ya no existe cae a "Global" en vez de dejar
        // marcada una fila que no está.
        .and_then(|p| nombres.iter().position(|k| k == p))
        .map(|i| i as u32 + 1)
        .unwrap_or(0);
    (nombres, selected)
}

pub fn build(
    config: Rc<RefCell<Config>>,
    on_toast: impl Fn(String) + 'static,
    on_profile_changed: impl Fn() + 'static,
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

    let on_toast = Rc::new(on_toast);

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
        "The D100H's media keys don't reach other applications",
    ));
    grab.set_active(config.borrow().exclusive_grab);
    {
        let config = config.clone();
        let toast = on_toast.clone();
        grab.connect_active_notify(move |row| {
            let mut c = config.borrow_mut();
            c.exclusive_grab = row.is_active();
            c.save();
            toast(gettext("Takes effect the next time the dial reconnects"));
        });
    }
    grp_beh.add(&grab);

    let autostart = adw::SwitchRow::new();
    autostart.set_title(&gettext("Start at login"));
    autostart.set_subtitle(&gettext("The service starts with your desktop session"));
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

    // ---------- Perfil ----------
    let grp_profile = adw::PreferencesGroup::new();
    grp_profile.set_title(&gettext("Profile"));
    let profile_row = adw::ComboRow::new();
    profile_row.set_title(&gettext("Application"));
    profile_row.set_subtitle(&gettext("Global uses the bindings from the Device tab. With an application selected, changes are saved only to its profile."));

    let model = gtk::StringList::new(&[&gettext("Global")]);
    profile_row.set_model(Some(&model));

    // Los perfiles nacen solos: editar un botón con una aplicación delante crea
    // el suyo (#22). La lista se rehace cada vez que se entra en la pestaña, o
    // el perfil recién creado no aparecería hasta reiniciar la app, que es
    // justo el primer camino que recorre quien estrena la función.
    //
    // `keys` va compartida porque el manejador del combo tiene que leer la
    // lista de AHORA y no la copia que había al construir la página.
    let keys: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    // `set_selected` emite `selected-notify`, así que sin este pestillo un
    // refresco escribiría en la configuración el perfil que acaba de leer de
    // ella. El manejador lo mira ANTES de pedir el `borrow_mut`: el pestillo
    // también evita que ese préstamo choque con el de lectura del refresco.
    let refrescando = Rc::new(Cell::new(false));

    let rellena: Rc<dyn Fn()> = {
        let config = config.clone();
        let keys = keys.clone();
        let model = model.clone();
        let row = profile_row.clone();
        let refrescando = refrescando.clone();
        Rc::new(move || {
            refrescando.set(true);

            let (nombres, selected) = opciones_perfil(&config.borrow());

            let refs: Vec<&str> = nombres.iter().map(|s| s.as_str()).collect();
            // Se conserva la fila 0 ("Global"), que no sale de la configuración.
            model.splice(1, model.n_items().saturating_sub(1), &refs);
            row.set_selected(selected);
            *keys.borrow_mut() = nombres;

            refrescando.set(false);
        })
    };
    rellena();

    {
        let toast = on_toast.clone();
        let refresh = on_profile_changed;
        let keys = keys.clone();
        let refrescando = refrescando.clone();
        profile_row.connect_selected_notify(move |row| {
            if refrescando.get() {
                return;
            }
            let idx = row.selected();
            let key = if idx == 0 {
                None
            } else {
                keys.borrow().get(idx as usize - 1).cloned()
            };
            let mut c = config.borrow_mut();
            c.pinned_profile = key.clone();
            c.save();
            drop(c);
            refresh();
            match key {
                Some(name) => toast(gettext_f("Pinned profile: {name}", &[("name", &name)])),
                None => toast(gettext("Global profile")),
            }
        });
    }

    // Al volver a la pestaña se rehace la lista: es el momento en el que el
    // usuario puede ver un perfil creado mientras estaba en otra.
    profile_row.connect_map(move |_| rellena());
    grp_profile.add(&profile_row);
    groups.append(&grp_profile);

    page.upcast()
}

/// Crea/elimina el .desktop de autostart en ~/.config/autostart.
pub(crate) fn set_autostart(enabled: bool) {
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
                 Exec=\"{exe}\" --hidden\n\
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

    fn cfg_con(perfiles: &[&str], pinned: Option<&str>) -> Config {
        let mut cfg = Config::default();
        for nombre in perfiles {
            cfg.profiles
                .insert((*nombre).to_string(), Default::default());
        }
        cfg.pinned_profile = pinned.map(|p| p.to_string());
        cfg
    }

    #[test]
    fn el_selector_lista_los_perfiles_en_orden_bajo_global() {
        // El orden lo pone el BTreeMap de la configuración, no esta función.
        // Se comprueba igualmente, y con ocho nombres, porque cambiarlo por un
        // HashMap haría que la lista bailase entre arranques y aquí es donde
        // se vería.
        let (nombres, selected) = opciones_perfil(&cfg_con(
            &[
                "kdenlive", "gimp", "inkscape", "firefox", "blender", "ardour", "zed", "mpv",
            ],
            None,
        ));
        assert_eq!(
            nombres,
            vec!["ardour", "blender", "firefox", "gimp", "inkscape", "kdenlive", "mpv", "zed"]
        );
        assert_eq!(selected, 0, "with no pinned profile, Global wins");
    }

    #[test]
    fn el_perfil_fijado_queda_marcado_contando_la_fila_global() {
        let (_, selected) = opciones_perfil(&cfg_con(&["kdenlive", "gimp"], Some("kdenlive")));
        assert_eq!(
            selected, 2,
            "gimp es la 1 y kdenlive la 2: Global ocupa la 0"
        );
    }

    #[test]
    fn un_perfil_fijado_que_ya_no_existe_cae_a_global() {
        // Pasa al borrar a mano un perfil del config.toml: la fila marcada no
        // puede quedar apuntando a algo que no está en la lista.
        let (_, selected) = opciones_perfil(&cfg_con(&["gimp"], Some("inkscape")));
        assert_eq!(selected, 0);
    }

    #[test]
    fn la_lista_sale_de_la_configuracion_de_ese_momento() {
        // El defecto de #22: un perfil nacido al editar un botón con una
        // aplicación delante tiene que aparecer sin reiniciar la app.
        let mut cfg = cfg_con(&["gimp"], None);
        assert_eq!(opciones_perfil(&cfg).0, vec!["gimp"]);
        cfg.profiles
            .insert("inkscape".to_string(), Default::default());
        assert_eq!(opciones_perfil(&cfg).0, vec!["gimp", "inkscape"]);
    }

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
        assert!(
            text.contains("--hidden"),
            "el arranque de sesión no debe abrir la ventana"
        );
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
