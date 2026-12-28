//! Ensamblado de la ventana principal y cableado backend ↔ UI.

pub mod app_dialog;
pub mod apps;
pub mod chord_dialog;
pub mod control_map;
pub mod device_page;
pub mod general_page;
pub mod hud;
pub mod light_group;
pub mod menu_entry;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;

use crate::backend::actions::{Action, ActionExecutor};
use crate::backend::decoder::DialEvent;
use crate::backend::device::{self, BackendMsg, ReaderConfig};
use crate::backend::gesture::{Gesture, PressTracker, Step};
use crate::backend::keymap::{ButtonId, Model};
use crate::backend::light::{self, Request, Route};
use crate::config::{Config, Slot, VolumeMode};
use crate::i18n::{gettext, gettext_f};
use control_map::Highlight;

/// How many recent applications are listed before the rest.
const RECENT_APPS: usize = 5;

/// Estado compartido entre la UI y el reenviador de eventos del backend.
struct Shared {
    config: Rc<RefCell<Config>>,
    executor: RefCell<Option<ActionExecutor>>,
    /// Avisa del fallo de uinput una sola vez, no en cada evento.
    executor_toasted: Cell<bool>,
    /// Valor sintético 0-100 para el HUD (volumen/brillo/zoom).
    hud_value: Cell<i32>,
    presses: RefCell<HashMap<ButtonId, PressTracker>>,
    overlay: adw::ToastOverlay,
    banner: adw::Banner,
}

impl Shared {
    fn toast(&self, msg: impl Into<String>) {
        // With the window hidden they would pile up until it is opened.
        if self.overlay.is_mapped() {
            self.overlay.add_toast(adw::Toast::new(&msg.into()));
        }
    }

    fn with_executor<R>(&self, f: impl FnOnce(&mut ActionExecutor) -> R) -> Option<R> {
        let mut slot = self.executor.borrow_mut();
        if slot.is_none() {
            match ActionExecutor::new() {
                Ok(exec) => {
                    *slot = Some(exec);
                    self.executor_toasted.set(false);
                }
                Err(e) => {
                    tracing::warn!("uinput no disponible: {e}");
                    // Sin esta bandera, cada tecla del dial sacaba un toast
                    // nuevo mientras /dev/uinput siguiera inaccesible.
                    if self.overlay.is_mapped() && !self.executor_toasted.replace(true) {
                        self.toast(gettext("Could not create the virtual device (check the permissions of /dev/uinput)"));
                    }
                    return None;
                }
            }
        }
        slot.as_mut().map(f)
    }
}

fn disconnected_hint(model: Model) -> String {
    match model {
        Model::D100H => {
            gettext("Dial disconnected. Turn on the D100H and hold down the pairing button.")
        }
        Model::D100N => gettext("Dial disconnected. To pair it over Bluetooth, hold the red button and the dial for 5 seconds."),
    }
}

fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(
        "
        .ctl-card {
            background: @card_bg_color;
            border: 1px solid alpha(@borders, 0.7);
            border-radius: 12px;
            padding: 7px 9px;
        }
        .ctl-card:hover {
            border-color: alpha(@accent_color, 0.45);
        }
        .ctl-card:focus-within,
        .ctl-card.ctl-selected {
            border-color: @accent_color;
            background: alpha(@accent_color, 0.08);
            box-shadow: 0 0 0 2px alpha(@accent_color, 0.28);
        }
        .ctl-active {
            border-color: @accent_color;
            box-shadow: 0 0 0 3px alpha(@accent_color, 0.35);
        }
        .ctl-name { font-size: 11px; font-weight: bold; opacity: 0.6; }
        .ctl-own > button:not(:checked) label, .ctl-own > button:not(:checked) image { color: @accent_color; }
        .ctl-inherited > button label, .ctl-inherited > button image { opacity: 0.6; }
        ctl-reset { border-radius: 6px; padding: 1px; color: @accent_color; }
        ctl-reset:hover { background: alpha(@accent_color, 0.2); }
        ctl-reset:focus-visible { outline: 2px solid @accent_color; }
        .hud-window {
            background: alpha(black, 0.85);
            color: white;
            border-radius: 12px;
        }
        .hud-window label { color: white; }
        .hud-value { font-size: 22px; font-weight: bold; }
        ",
    );
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

/// Shows the window, building it first if needed. With `background` it stays
/// hidden and the dial works all the same.
pub fn activate(app: &adw::Application, background: bool) {
    // Con la app ya abierta, un clic en el icono reenvía activate: trae la
    // ventana existente al frente en vez de construir otra (sin esta guarda,
    // cada activate montaba un lector, una ventana y una suscripción D-Bus
    // nuevos: el nuevo lector moría con EVIOCGRAB ocupado por el primero).
    if let Some(existing) = app.windows().first() {
        existing.present();
        return;
    }

    load_css();

    let config = Config::load();
    if config.autostart {
        // Refreshes entries written by older versions or from another path.
        general_page::set_autostart(true);
    }

    // --- backend ---
    let (tx, rx) = async_channel::unbounded::<BackendMsg>();
    device::spawn_reader(
        ReaderConfig {
            keymap: config.keymap(),
            exclusive_grab: config.exclusive_grab,
        },
        tx.clone(),
    );
    let light_requests = light::spawn(tx);

    // --- ventana ---
    let window = adw::ApplicationWindow::new(app);
    window.set_title(Some("Ulanzi Dial"));
    // The hidden window keeps the application, and so the dial, running.
    window.set_hide_on_close(true);
    // Ancha y no demasiado alta: tres columnas y tres filas de tarjetas.
    window.set_default_size(1020, 760);
    window.set_resizable(false); // el mapa se compone en un Grid de tamaño fijo

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();

    // Menú de la derecha.
    let quit_action = gtk::gio::SimpleAction::new("quit", None);
    {
        let app = app.clone();
        quit_action.connect_activate(move |_, _| app.quit());
    }
    app.add_action(&quit_action);
    app.set_accels_for_action("app.quit", &["<Control>q"]);
    let menu = gtk::gio::Menu::new();
    menu.append(Some(&gettext("About")), Some("app.about"));
    menu.append(Some(&gettext("Quit")), Some("app.quit"));
    let menu_btn = gtk::MenuButton::new();
    menu_btn.set_icon_name("open-menu-symbolic");
    menu_btn.set_tooltip_text(Some(&gettext("Main menu")));
    menu_btn.set_menu_model(Some(&menu));
    header.pack_end(&menu_btn);

    let stack = adw::ViewStack::new();
    let switcher = adw::ViewSwitcher::new();
    switcher.set_stack(Some(&stack));
    switcher.set_policy(adw::ViewSwitcherPolicy::Wide);
    header.set_title_widget(Some(&switcher));
    toolbar.add_top_bar(&header);

    let banner = adw::Banner::default();
    banner.set_title(&disconnected_hint(config.model));
    toolbar.add_top_bar(&banner);

    let overlay = adw::ToastOverlay::new();
    toolbar.set_content(Some(&overlay));
    window.set_content(Some(&toolbar));

    let shared = Rc::new(Shared {
        config: Rc::new(RefCell::new(config)),
        executor: RefCell::new(None),
        executor_toasted: Cell::new(false),
        hud_value: Cell::new(45),
        presses: RefCell::new(HashMap::new()),
        overlay: overlay.clone(),
        banner: banner.clone(),
    });

    let about_action = gtk::gio::SimpleAction::new("about", None);
    {
        let window = window.clone();
        let shared = shared.clone();
        about_action.connect_activate(move |_, _| {
            let model = shared.config.borrow().model;
            let about = adw::AboutWindow::builder()
                .application_name("Ulanzi Dial")
                .application_icon(menu_entry::icon(model))
                .version(env!("CARGO_PKG_VERSION"))
                .developer_name("gnacho")
                .website("https://github.com/gnacho/ulanzi-dial")
                .issue_url("https://github.com/gnacho/ulanzi-dial/issues")
                .license_type(gtk::License::Gpl30)
                .build();
            about.set_transient_for(Some(&window));
            about.present();
        });
    }
    app.add_action(&about_action);

    menu_entry::refresh(shared.config.borrow().model);

    // --- páginas ---
    let device = device_page::DevicePage::new(shared.config.clone(), {
        let shared = shared.clone();
        move |msg| shared.toast(msg)
    });
    let device_tab = stack.add_titled(&device.borrow().widget, Some("device"), &gettext("Device"));
    device_tab.set_icon_name(Some("input-keyboard-symbolic"));

    let hud = hud::Hud::new();

    // Perfiles por aplicación: la extensión de GNOME publica la ventana activa.
    let recent: Rc<RefCell<Vec<String>>> = Rc::default();
    {
        let shared = shared.clone();
        let hud = hud.clone();
        let recent = recent.clone();
        let apps = Rc::new(RefCell::new(apps::Apps::load()));
        let monitor = gtk::gio::AppInfoMonitor::get();
        monitor.connect_changed({
            let apps = apps.clone();
            move |_| *apps.borrow_mut() = apps::Apps::load()
        });
        crate::backend::focus::spawn_watcher(move |app| {
            // Emits only while someone holds it.
            let _ = &monitor;
            // Profiles written by hand may use the id as reported.
            let app = app.map(
                |id| match shared.config.borrow().profiles.contains_key(&id) {
                    true => id,
                    false => apps.borrow().resolve(&id),
                },
            );
            if app.as_deref() == Some(crate::APP_ID) {
                // The HUD can take the focus while the wheel turns: the
                // application behind it is still the one in use.
                if hud.is_visible() {
                    return;
                }
            } else if let Some(app) = &app {
                let mut recent = recent.borrow_mut();
                let app = apps.borrow().resolve(app);
                recent.retain(|id| *id != app);
                recent.insert(0, app);
                recent.truncate(RECENT_APPS);
            }
            shared.config.borrow_mut().set_active_app(app);
        });
    }

    let light = light_group::LightGroup::new({
        let requests = light_requests.clone();
        let config = shared.config.clone();
        move |light| {
            {
                let mut config = config.borrow_mut();
                config.light = Some(light);
                config.save();
            }
            let _ = requests.send(Request::Set(light));
        }
    });
    let general = general_page::build(
        shared.config.clone(),
        recent,
        &light.widget,
        {
            let overlay = overlay.clone();
            move |toast| overlay.add_toast(toast)
        },
        {
            let device = device.clone();
            let stack = stack.clone();
            move |app| {
                device.borrow().edit(app);
                stack.set_visible_child_name("device");
            }
        },
        {
            let device = device.clone();
            move || device.borrow().refresh_apps()
        },
    );
    let general_tab = stack.add_titled(&general, Some("general"), &gettext("General"));
    general_tab.set_icon_name(Some("emblem-system-symbolic"));

    // Alto fijo: el contenido se compone a tamaño constante; si algún tema lo
    // agranda, el scrolled absorbe la diferencia en vertical sin recortar.
    let scrolled = gtk::ScrolledWindow::new();
    scrolled.set_child(Some(&stack));
    scrolled.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scrolled.set_vexpand(true);
    overlay.set_child(Some(&scrolled));

    // Sin botón de "Buscar": el hilo lector reescanea /dev/input cada
    // segundo y el banner se oculta solo al reconectar el dial.

    // --- reenviador backend → UI ---
    {
        let shared = shared.clone();
        let device = device.clone();
        let hud = hud.clone();
        gtk::glib::spawn_future_local(async move {
            while let Ok(msg) = rx.recv().await {
                match msg {
                    BackendMsg::Connected {
                        name,
                        model,
                        usb,
                        address,
                    } => {
                        let route = match address {
                            _ if usb => Some(Route::Usb),
                            address => address.map(Route::Bluetooth),
                        };
                        if let (Model::D100N, Some(route)) = (model, route) {
                            let _ = light_requests
                                .send(Request::Connect(route, shared.config.borrow().light));
                        }
                        if shared.config.borrow().model != model {
                            let mut cfg = shared.config.borrow_mut();
                            cfg.model = model;
                            cfg.save();
                        }
                        menu_entry::update(model);
                        shared.banner.set_title(&disconnected_hint(model));
                        device.borrow_mut().set_model(model);
                        shared.banner.set_revealed(false);
                        device.borrow_mut().set_connected(usb);
                        shared.toast(gettext_f("{name} connected", &[("name", &name)]));
                    }
                    BackendMsg::Disconnected => {
                        for press in shared.presses.borrow_mut().values_mut() {
                            press.cancel();
                        }
                        shared.banner.set_revealed(true);
                        let _ = light_requests.send(Request::Disconnect);
                        light.show(None);
                        device.borrow_mut().set_disconnected();
                        shared.toast(gettext("Dial disconnected"));
                    }
                    BackendMsg::Battery(pct) => {
                        device.borrow_mut().set_battery(pct);
                    }
                    // It can arrive after the dial has gone.
                    BackendMsg::Light(state) if !shared.banner.is_revealed() => light.show(state),
                    BackendMsg::Light(_) => {}
                    BackendMsg::Event(ev) => {
                        handle_event(&shared, &device, &hud, ev);
                    }
                }
            }
        });
    }

    if !background {
        window.present();
    }
}

fn handle_event(
    shared: &Rc<Shared>,
    device: &Rc<RefCell<device_page::DevicePage>>,
    hud: &Rc<hud::Hud>,
    ev: DialEvent,
) {
    let cfg = shared.config.borrow();

    match ev {
        DialEvent::Rotate { steps } => {
            let action = cfg.action_for(Slot::DialRotate);
            let detents = if cfg.invert { -steps } else { steps };
            // La sensibilidad solo tiene sentido en las acciones continuas:
            // aplicada al volumen multiplicaba cada muesca por cinco.
            let continuous = matches!(action, Action::Scroll | Action::HScroll | Action::Zoom);
            let amount = if continuous {
                detents * cfg.sensitivity as i32
            } else {
                detents
            };
            let volume_step = cfg.volume_step;
            let volume_mode = cfg.volume_mode;
            let show_hud = cfg.show_hud;
            drop(cfg);

            let measured = shared
                .with_executor(|exec| exec.rotate(&action, amount, volume_mode, volume_step))
                .flatten();

            // El escritorio ya pinta su propio OSD cuando mandamos las teclas
            // de volumen o brillo, así que el HUD solo hace falta cuando el
            // valor no lo muestra nadie (zoom y volumen por mezclador).
            let wants_hud = show_hud
                && match action {
                    Action::Zoom => true,
                    Action::Volume => volume_mode == VolumeMode::Mixer,
                    _ => false,
                };
            if wants_hud {
                let v = match measured {
                    // Volumen: el valor real que devuelve el mezclador.
                    Some(real) => real as i32,
                    None => {
                        // Brillo del escritorio: salta de 5 en 5. El zoom es
                        // un contador local sin medida real.
                        let delta = match action {
                            Action::Brightness => amount * 5,
                            _ => amount,
                        };
                        (shared.hud_value.get() + delta).clamp(0, 100)
                    }
                };
                shared.hud_value.set(v);
                hud.show(&action.label(), v);
            }
            device.borrow().map.highlight(Highlight::DialRotate);
        }
        DialEvent::DialPress => {
            let action = cfg.action_for(Slot::DialPress);
            drop(cfg);
            shared.with_executor(|exec| exec.press(&action));
            device.borrow().map.highlight(Highlight::DialPress);
        }
        DialEvent::ButtonPress(id) => {
            let assigned = |gesture| cfg.action_for(Slot::Button(id, gesture)) != Action::None;
            let (long, double) = (assigned(Gesture::LongPress), assigned(Gesture::DoublePress));
            drop(cfg);
            device.borrow().map.highlight(Highlight::Button(id));
            let step = shared
                .presses
                .borrow_mut()
                .entry(id)
                .or_default()
                .press(long, double);
            follow_press(shared, id, step);
        }
        DialEvent::ButtonRelease(id) => {
            drop(cfg);
            let step = shared.presses.borrow_mut().entry(id).or_default().release();
            follow_press(shared, id, step);
        }
    }
}

fn follow_press(shared: &Rc<Shared>, id: ButtonId, step: Step) {
    match step {
        Step::Nothing => {}
        Step::Fire(gesture) => {
            let action = shared.config.borrow().action_for(Slot::Button(id, gesture));
            shared.with_executor(|exec| exec.press(&action));
        }
        Step::Wait(time, serial) => {
            let shared = shared.clone();
            gtk::glib::timeout_add_local_once(time, move || {
                let step = shared
                    .presses
                    .borrow_mut()
                    .entry(id)
                    .or_default()
                    .timeout(serial);
                follow_press(&shared, id, step);
            });
        }
    }
}
