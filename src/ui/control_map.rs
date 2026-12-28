//! Mapa del dispositivo estilo OpenLogi: una sola foto frontal con un punto
//! sobre cada control real y una tarjeta por control alrededor, unida a su
//! punto por una línea guía.
//!
//! Las tarjetas viven en un `gtk::Fixed` con coordenadas fijas, pero la línea
//! y el punto se dibujan en una capa aparte que calcula la caja real de cada
//! tarjeta al pintar (`compute_bounds`), así que la guía sigue apuntando al
//! control correcto aunque el tema o la fuente cambien el alto de la tarjeta.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk4 as gtk;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::backend::actions::{self, Action};
use crate::backend::gesture::Gesture;
use crate::backend::keymap::{ButtonId, Model};
use crate::config::Config;
use crate::i18n::{gettext, gettext_noop};

/// Lienzo del mapa, en píxeles lógicos.
const CANVAS_W: f64 = 960.0;
const CANVAS_H: f64 = 542.0;

const CARD_W: i32 = 290;

/// Where a control is on the picture and where its card goes.
struct Control {
    target: Highlight,
    /// Fractions of the picture (0..1).
    dot: (f64, f64),
    /// Canvas position, around the picture and not over it.
    card: (f64, f64),
}

const fn control(target: Highlight, dot: (f64, f64), card: (f64, f64)) -> Control {
    Control { target, dot, card }
}

struct Layout {
    png: &'static [u8],
    /// Picture position and size on the canvas.
    origin: (f64, f64),
    size: (f64, f64),
    controls: &'static [Control],
}

impl Layout {
    fn dots(&self) -> HashMap<Highlight, (f64, f64)> {
        self.controls
            .iter()
            .map(|c| {
                let x = self.origin.0 + c.dot.0 * self.size.0;
                let y = self.origin.1 + c.dot.1 * self.size.1;
                (c.target, (x, y))
            })
            .collect()
    }
}

/// Puntos sacados de la foto real: tres botones en la franja superior, dos
/// pulsadores en cada canto lateral y la rueda en el centro.
static D100H: Layout = Layout {
    png: include_bytes!("../../assets/device.png"),
    origin: (330.0, 120.0),
    size: (300.0, 330.0),
    controls: &[
        control(
            Highlight::Button(ButtonId::TopLeft),
            (0.17, 0.11),
            (6.0, 6.0),
        ),
        control(
            Highlight::Button(ButtonId::TopCenter),
            (0.50, 0.11),
            (335.0, 6.0),
        ),
        control(
            Highlight::Button(ButtonId::TopRight),
            (0.83, 0.11),
            (664.0, 6.0),
        ),
        control(
            Highlight::Button(ButtonId::SideLeftUpper),
            (0.05, 0.37),
            (6.0, 176.0),
        ),
        control(
            Highlight::Button(ButtonId::SideLeftLower),
            (0.05, 0.59),
            (6.0, 330.0),
        ),
        control(
            Highlight::Button(ButtonId::SideRightUpper),
            (0.95, 0.37),
            (664.0, 176.0),
        ),
        control(
            Highlight::Button(ButtonId::SideRightLower),
            (0.95, 0.59),
            (664.0, 330.0),
        ),
        control(Highlight::DialRotate, (0.31, 0.78), (167.0, 470.0)),
        control(Highlight::DialPress, (0.50, 0.59), (503.0, 470.0)),
    ],
};

static D100N: Layout = Layout {
    png: include_bytes!("../../assets/device-d100n.png"),
    origin: (330.0, 100.0),
    size: (300.0, 300.0),
    controls: &[
        control(Highlight::Button(ButtonId::Pop), (0.18, 0.82), (6.0, 247.0)),
        control(Highlight::DialRotate, (0.75, 0.33), (664.0, 165.0)),
        control(Highlight::DialPress, (0.50, 0.50), (664.0, 312.0)),
    ],
};

fn layout(model: Model) -> &'static Layout {
    match model {
        Model::D100H => &D100H,
        Model::D100N => &D100N,
    }
}

/// Qué tarjeta resaltar cuando llega un evento real del dial.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Highlight {
    Button(ButtonId),
    DialRotate,
    DialPress,
}

/// Tarjeta con su punto de la foto y el control al que representa.
struct Link {
    card: gtk::Box,
    dot: (f64, f64),
    target: Highlight,
}

type ChordWidgets = HashMap<(ButtonId, Gesture), (gtk::Button, gtk::Label)>;

pub struct ControlMap {
    pub widget: gtk::Fixed,
    cards: Rc<RefCell<HashMap<Highlight, gtk::Box>>>,
    transient: Rc<RefCell<Option<Highlight>>>,
    overlay: gtk::DrawingArea,
    config: Rc<RefCell<Config>>,
    dropdowns: Rc<RefCell<HashMap<(ButtonId, Gesture), gtk::DropDown>>>,
    chord_ui: Rc<RefCell<ChordWidgets>>,
    /// Activa durante refresh(): los desplegables repintan sin persistir.
    updating: Rc<Cell<bool>>,
}

fn texture(bytes: &'static [u8]) -> gtk::gdk::Texture {
    gtk::gdk::Texture::from_bytes(&gtk::glib::Bytes::from_static(bytes))
        .expect("PNG de asset empaquetado")
}

fn picture(layout: &Layout) -> gtk::Picture {
    let pic = gtk::Picture::for_paintable(&texture(layout.png));
    pic.set_can_target(false);
    pic.set_content_fit(gtk::ContentFit::Contain);
    pic.set_size_request(layout.size.0 as i32, layout.size.1 as i32);
    pic.add_css_class("dev-photo");
    pic
}

/// Color de acento del sistema (el que tenga configurado el escritorio).
#[allow(deprecated)]
fn accent(widget: &impl IsA<gtk::Widget>) -> gtk::gdk::RGBA {
    widget
        .style_context()
        .lookup_color("accent_color")
        .unwrap_or_else(|| gtk::gdk::RGBA::new(0.21, 0.52, 0.89, 1.0))
}

/// Crea un desplegable plano con las opciones dadas y el callback de cambio.
/// Texto del atajo tal como se ensena en la tarjeta. Las teclas multimedia
/// se leen mejor con su nombre que con el codigo de evdev.
fn chord_display(combo: &crate::backend::keymap::KeyCombo) -> String {
    use evdev::Key;
    let plain = !combo.ctrl && !combo.shift && !combo.alt && !combo.logo;
    if plain {
        match combo.key {
            Key::KEY_PLAYPAUSE => return gettext("Play"),
            Key::KEY_MUTE => return gettext("Muted"),
            _ => {}
        }
    }
    combo.label()
}

fn dropdown(
    options: &'static [(Action, &'static str)],
    current: &Action,
    on_change: impl Fn(Action) + 'static,
) -> gtk::DropDown {
    let labels: Vec<String> = options.iter().map(|(_, l)| gettext(*l)).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let dd = gtk::DropDown::from_strings(&labels);
    dd.set_selected(actions::index_of(options, current));
    dd.add_css_class("flat");
    dd.set_size_request(150, -1);
    dd.set_hexpand(true);
    dd.set_factory(Some(&icon_factory(options, gtk::pango::EllipsizeMode::End)));
    dd.set_list_factory(Some(&icon_factory(
        options,
        gtk::pango::EllipsizeMode::None,
    )));
    dd.connect_selected_notify(move |dd| {
        let idx = dd.selected() as usize;
        if let Some((action, _)) = options.get(idx) {
            on_change(action.clone());
        }
    });
    dd
}

/// Diálogo para escribir el comando de una acción personalizada. Solo llama
/// a `on_save` con texto no vacío; cancelar o vacío deja la acción como estaba.
fn open_command_dialog(
    parent: Option<&adw::ApplicationWindow>,
    on_save: impl Fn(String) + 'static,
) {
    let dialog = adw::MessageDialog::new(
        parent,
        Some(&gettext("Custom command")),
        Some(&gettext("Runs in your shell when you press the control.")),
    );
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some(&gettext("notify-send \"Hello from the dial\"")));
    entry.set_width_chars(38);
    dialog.set_extra_child(Some(&entry));
    dialog.add_response("cancel", &gettext("Cancel"));
    dialog.add_response("save", &gettext("Save"));
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    {
        let dialog = dialog.clone();
        entry.connect_activate(move |_| dialog.response("save"));
    }
    dialog.connect_response(Some("save"), move |dialog, _| {
        let text = dialog
            .extra_child()
            .and_downcast::<gtk::Entry>()
            .map(|entry| entry.text().to_string())
            .unwrap_or_default();
        let trimmed = text.trim().to_string();
        if !trimmed.is_empty() {
            on_save(trimmed);
        }
    });
    dialog.present();
}

/// Fábrica de items del desplegable: icono simbólico más etiqueta.
///
/// The closed button has a fixed width, so its label is cut with an ellipsis;
/// the open list has room to show it whole.
fn icon_factory(
    options: &'static [(Action, &'static str)],
    ellipsize: gtk::pango::EllipsizeMode,
) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();

    factory.connect_setup(move |_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let image = gtk::Image::new();
        image.set_pixel_size(16);
        let label = gtk::Label::new(None);
        label.set_xalign(0.0);
        // El botón cerrado mide 150 px y la etiqueta más larga no cabe: sin esto
        // el desplegable se ensancha y descuadra la tarjeta de 290 px.
        label.set_ellipsize(ellipsize);
        row.append(&image);
        row.append(&label);
        item.set_child(Some(&row));
    });

    factory.connect_bind(move |_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let (Some(child), Some(object)) = (item.child(), item.item()) else {
            return;
        };
        let Ok(row) = child.downcast::<gtk::Box>() else {
            return;
        };
        let (Some(first), Ok(string)) = (row.first_child(), object.downcast::<gtk::StringObject>())
        else {
            return;
        };
        let Ok(image) = first.downcast::<gtk::Image>() else {
            return;
        };
        let Some(second) = image.next_sibling() else {
            return;
        };
        let Ok(label) = second.downcast::<gtk::Label>() else {
            return;
        };
        let text = string.string();
        let icon = options
            .iter()
            .find(|(_, label)| gettext(*label) == text.as_str())
            .map(|(action, _)| action.icon())
            .unwrap_or("action-unavailable-symbolic");
        image.set_icon_name(Some(icon));
        label.set_text(text.as_str());
    });

    factory
}

/// One titled row per action of the control.
fn control_card(sections: &[(String, gtk::Widget)]) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 2);
    card.add_css_class("ctl-card");
    card.set_size_request(CARD_W, -1);
    card.set_halign(gtk::Align::Fill);

    for (index, (name, content)) in sections.iter().enumerate() {
        let title = gtk::Label::new(Some(name));
        title.add_css_class("ctl-name");
        title.set_xalign(0.0);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_max_width_chars(1);
        if index > 0 {
            title.set_margin_top(6);
        }
        card.append(&title);
        card.append(content);
    }

    card
}

/// Gestures offered for a button, each with the title of its action.
fn gestures(id: ButtonId) -> Vec<(Gesture, String)> {
    match id {
        ButtonId::Pop => vec![
            (Gesture::Press, gettext("Red button · press")),
            (Gesture::DoublePress, gettext("Red button · double press")),
            (Gesture::LongPress, gettext("Red button · long press")),
        ],
        _ => vec![(Gesture::Press, id.label())],
    }
}

impl ControlMap {
    pub fn new(config: Rc<RefCell<Config>>, model: Model, on_toast: Rc<dyn Fn(String)>) -> Self {
        let layout = layout(model);
        let fixed = gtk::Fixed::new();
        fixed.set_size_request(CANVAS_W as i32, CANVAS_H as i32);
        fixed.set_halign(gtk::Align::Center);
        fixed.set_valign(gtk::Align::Center);

        // 1) la foto, al fondo
        fixed.put(&picture(layout), layout.origin.0, layout.origin.1);

        // 2) capa de líneas y puntos, por encima de la foto
        let overlay = gtk::DrawingArea::new();
        overlay.set_size_request(CANVAS_W as i32, CANVAS_H as i32);
        overlay.set_can_target(false);
        fixed.put(&overlay, 0.0, 0.0);

        let cards: Rc<RefCell<HashMap<Highlight, gtk::Box>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let selected: Rc<RefCell<Option<Highlight>>> = Rc::new(RefCell::new(None));
        let transient: Rc<RefCell<Option<Highlight>>> = Rc::new(RefCell::new(None));
        let links: Rc<RefCell<Vec<Link>>> = Rc::new(RefCell::new(Vec::new()));
        let dropdowns: Rc<RefCell<HashMap<(ButtonId, Gesture), gtk::DropDown>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let chord_ui: Rc<RefCell<ChordWidgets>> = Rc::new(RefCell::new(HashMap::new()));

        let updating: Rc<Cell<bool>> = Rc::new(Cell::new(false));
        let mk_binding = |cfg: &Rc<RefCell<Config>>,
                          id: ButtonId,
                          gesture: Gesture,
                          label: String,
                          toast: Rc<dyn Fn(String)>| {
            let cfg = cfg.clone();
            move |action: Action| {
                {
                    let mut c = cfg.borrow_mut();
                    c.set_action(id, gesture, action.clone());
                    c.save();
                }
                toast(format!("{label} → {}", action.label()));
            }
        };

        // Fila de una acción de un botón. El desplegable
        // lleva las acciones habituales y, al lado, un botón con el atajo de
        // teclado actual (o "Atajo…" si la acción no es un atajo).
        let action_row = |id: ButtonId, gesture: Gesture, label: String| -> gtk::Box {
            let press_cur = config.borrow().action_for(id, gesture);
            let on_change = Rc::new(mk_binding(&config, id, gesture, label, on_toast.clone()));

            let chord_text = match press_cur.shortcut() {
                Some(combo) => chord_display(&combo),
                None => gettext("No shortcut"),
            };
            let chord_known = press_cur.shortcut().is_some();
            // El botón lleva una etiqueta propia para poder recortarla: el
            // hueco de la tarjeta es fijo y un atajo largo la ensancharía
            // hasta pisar la tarjeta vecina.
            let chord_label = gtk::Label::new(Some(&chord_text));
            chord_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            chord_label.set_max_width_chars(12);
            let chord_button = gtk::Button::new();
            chord_button.add_css_class("flat");
            chord_button.add_css_class("ctl-chord");
            chord_button.set_child(Some(&chord_label));
            chord_button.set_size_request(102, -1);
            chord_button.set_sensitive(chord_known);
            chord_button.set_tooltip_text(Some(&if chord_known {
                gettext("Record another keyboard shortcut")
            } else {
                gettext("This action does not run through a shortcut")
            }));

            let press_dd = dropdown(actions::press_options(), &press_cur, {
                let on_change = on_change.clone();
                let chord_label = chord_label.clone();
                let chord_button = chord_button.clone();
                let updating = updating.clone();
                move |action: Action| {
                    if updating.get() {
                        // Refresh() programático: repintar sin persistir,
                        // si no, cada cambio de perfil materializaba el
                        // fallback global como binding explícito del perfil.
                        return;
                    }
                    if matches!(&action, Action::Command(c) if c.is_empty()) {
                        // Fila centinela "Ejecutar comando…": pedir el
                        // comando; no se guarda hasta que el usuario escribe
                        // uno y acepta.
                        let root = chord_button.root().and_downcast::<adw::ApplicationWindow>();
                        open_command_dialog(root.as_ref(), {
                            let on_change = on_change.clone();
                            move |cmd| on_change(Action::Command(cmd))
                        });
                        return;
                    }
                    match action.shortcut() {
                        Some(combo) => {
                            chord_label.set_label(&chord_display(&combo));
                            chord_button.set_sensitive(true);
                            chord_button.set_tooltip_text(Some(&gettext(
                                "Record another keyboard shortcut",
                            )));
                        }
                        None => {
                            chord_label.set_label(&gettext("No shortcut"));
                            chord_button.set_sensitive(false);
                            chord_button.set_tooltip_text(Some(&gettext(
                                "This action does not run through a shortcut",
                            )));
                        }
                    }
                    on_change(action);
                }
            });
            // Con un atajo guardado el desplegable no tiene una entrada que lo
            // represente: se deja sin selección y manda el botón de al lado.
            if matches!(press_cur, Action::Chord(_)) {
                press_dd.set_selected(gtk::INVALID_LIST_POSITION);
            }
            dropdowns
                .borrow_mut()
                .insert((id, gesture), press_dd.clone());
            chord_ui
                .borrow_mut()
                .insert((id, gesture), (chord_button.clone(), chord_label.clone()));

            {
                let on_change = on_change.clone();
                let chord_label_weak = chord_label.downgrade();
                let chord_button_weak = chord_button.downgrade();
                let start = match &press_cur {
                    Action::Chord(value) => Some(value.clone()),
                    _ => None,
                };
                chord_button.connect_clicked(move |btn| {
                    let parent = btn.root().and_then(|r| r.downcast::<gtk::Window>().ok());
                    let on_change = on_change.clone();
                    let chord_label_weak = chord_label_weak.clone();
                    let chord_button_weak = chord_button_weak.clone();
                    let start = start.clone();
                    super::chord_dialog::present(parent.as_ref(), start.as_deref(), move |chord| {
                        if let Some(label) = chord_label_weak.upgrade() {
                            label.set_label(&chord);
                        }
                        if let Some(button) = chord_button_weak.upgrade() {
                            button.set_tooltip_text(Some(&chord));
                        }
                        on_change(Action::Chord(chord));
                    });
                });
            }

            press_dd.set_size_request(100, -1);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            row.append(&press_dd);
            row.append(&chord_button);
            row
        };

        for control in layout.controls {
            let Highlight::Button(id) = control.target else {
                continue;
            };
            let sections: Vec<(String, gtk::Widget)> = gestures(id)
                .into_iter()
                .map(|(gesture, title)| {
                    let row = action_row(id, gesture, title.clone());
                    (title, row.upcast())
                })
                .collect();
            let card = control_card(&sections);
            cards.borrow_mut().insert(Highlight::Button(id), card);
        }

        // Gestos de la rueda (un desplegable cada uno).
        type DialSpec = (
            Highlight,
            &'static str,
            fn(&Config) -> Action,
            &'static [(Action, &'static str)],
        );
        let dial_specs: &[DialSpec] = &[
            (
                Highlight::DialRotate,
                gettext_noop("Wheel · turn"),
                |c| c.dial_rotate.clone(),
                actions::rotate_options(),
            ),
            (
                Highlight::DialPress,
                gettext_noop("Wheel · press"),
                |c| c.dial_press.clone(),
                actions::press_options(),
            ),
        ];
        for (hl, name, getter, options) in dial_specs {
            let name = gettext(*name);
            let card_name = name.clone();
            let current = getter(&config.borrow());
            let cfg = config.clone();
            let updating = updating.clone();
            let hl2 = *hl;
            let toast = on_toast.clone();
            let dd = dropdown(options, &current, move |action| {
                if updating.get() {
                    // Refresh() programático: repintar sin persistir.
                    return;
                }
                {
                    let mut c = cfg.borrow_mut();
                    match hl2 {
                        Highlight::DialRotate => c.dial_rotate = action.clone(),
                        Highlight::DialPress => c.dial_press = action.clone(),
                        _ => {}
                    }
                    c.save();
                }
                toast(format!("{} → {}", name, action.label()));
            });
            let card = control_card(&[(card_name, dd.upcast())]);
            cards.borrow_mut().insert(*hl, card);
        }

        // 3) colocar cada tarjeta y registrar su enlace con el punto.
        let dot_map = layout.dots();
        for Control {
            target: hl,
            card: (x, y),
            ..
        } in layout.controls
        {
            let Some(card) = cards.borrow_mut().remove(hl) else {
                continue;
            };
            fixed.put(&card, *x, *y);

            // Al pulsar la tarjeta queda seleccionada (acento del sistema).
            let gesture = gtk::GestureClick::new();
            {
                let hl = *hl;
                let selected = selected.clone();
                let cards = cards.clone();
                let overlay = overlay.clone();
                gesture.connect_pressed(move |_, _, _, _| {
                    for card in cards.borrow().values() {
                        card.remove_css_class("ctl-selected");
                    }
                    *selected.borrow_mut() = Some(hl);
                    if let Some(card) = cards.borrow().get(&hl) {
                        card.add_css_class("ctl-selected");
                    }
                    overlay.queue_draw();
                });
            }
            card.add_controller(gesture);

            links.borrow_mut().push(Link {
                card: card.clone(),
                dot: *dot_map.get(hl).unwrap_or(&(0.0, 0.0)),
                target: *hl,
            });
            cards.borrow_mut().insert(*hl, card);
        }

        // 4) repintar durante los primeros fotogramas: al colocarse las tarjetas
        //    la caja real cambia, y la guía se calcula con esa caja.
        {
            let overlay_tick = overlay.clone();
            let frames = std::cell::Cell::new(0u32);
            fixed.add_tick_callback(move |_, _| {
                overlay_tick.queue_draw();
                frames.set(frames.get() + 1);
                if frames.get() < 20 {
                    gtk::glib::ControlFlow::Continue
                } else {
                    gtk::glib::ControlFlow::Break
                }
            });
        }

        // 5) pintura de líneas y puntos.
        {
            let links = links.clone();
            let selected = selected.clone();
            let transient = transient.clone();
            let dot_map = dot_map.clone();
            overlay.set_draw_func(move |area, cr, _, _| {
                let Some(parent) = area.parent() else {
                    return;
                };
                let accent = accent(area);

                // Líneas: del borde de la tarjeta más cercano al punto hasta el punto.
                for link in links.borrow().iter() {
                    let Some(rect) = link.card.compute_bounds(&parent) else {
                        continue;
                    };
                    let (dx, dy) = link.dot;
                    let x = dx.clamp(rect.x() as f64, (rect.x() + rect.width()) as f64);
                    let y = dy.clamp(rect.y() as f64, (rect.y() + rect.height()) as f64);
                    let highlighted = *selected.borrow() == Some(link.target)
                        || *transient.borrow() == Some(link.target);
                    if highlighted {
                        cr.set_source_rgba(
                            accent.red() as f64,
                            accent.green() as f64,
                            accent.blue() as f64,
                            0.85,
                        );
                        cr.set_line_width(2.0);
                    } else {
                        cr.set_source_rgba(0.45, 0.45, 0.5, 0.4);
                        cr.set_line_width(1.2);
                    }
                    cr.move_to(x, y);
                    cr.line_to(dx, dy);
                    let _ = cr.stroke();
                }

                // Puntos: uno por control, sobre la foto.
                let sel = *selected.borrow();
                let tr = *transient.borrow();
                for (target, (dx, dy)) in dot_map.iter() {
                    let active = sel == Some(*target) || tr == Some(*target);
                    if active {
                        cr.set_source_rgba(
                            accent.red() as f64,
                            accent.green() as f64,
                            accent.blue() as f64,
                            0.22,
                        );
                        cr.arc(*dx, *dy, 10.0, 0.0, std::f64::consts::TAU);
                        let _ = cr.fill();
                        cr.set_source_rgba(
                            accent.red() as f64,
                            accent.green() as f64,
                            accent.blue() as f64,
                            1.0,
                        );
                        cr.arc(*dx, *dy, 5.0, 0.0, std::f64::consts::TAU);
                    } else {
                        cr.set_source_rgba(0.30, 0.30, 0.34, 0.75);
                        cr.arc(*dx, *dy, 3.6, 0.0, std::f64::consts::TAU);
                    }
                    let _ = cr.fill_preserve();
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.9);
                    cr.set_line_width(1.4);
                    let _ = cr.stroke();
                }
            });
        }

        Self {
            widget: fixed,
            cards,
            transient,
            overlay,
            config,
            dropdowns,
            chord_ui,
            updating,
        }
    }

    /// Resalta brevemente la tarjeta del control que generó un evento real.
    /// Relee las asignaciones de la configuración y repinta las tarjetas.
    /// Se llama cuando cambia el perfil (aplicación activa o perfil fijado).
    pub fn refresh(&self) {
        // Los set_selected de aquí disparan connect_selected_notify: con la
        // bandera activa repintan sin escribir config ni toasts.
        self.updating.set(true);
        let cfg = self.config.borrow();
        for (key, dd) in self.dropdowns.borrow().iter() {
            let action = cfg.action_for(key.0, key.1);
            dd.set_selected(actions::index_of(actions::press_options(), &action));
            if matches!(action, Action::Chord(_)) {
                dd.set_selected(gtk::INVALID_LIST_POSITION);
            }
            if let Some((button, label)) = self.chord_ui.borrow().get(key) {
                match action.shortcut() {
                    Some(combo) => {
                        label.set_label(&chord_display(&combo));
                        button.set_sensitive(true);
                        button.set_tooltip_text(Some(&gettext("Record another keyboard shortcut")));
                    }
                    None => {
                        label.set_label(&gettext("No shortcut"));
                        button.set_sensitive(false);
                        button.set_tooltip_text(Some(&gettext(
                            "This action does not run through a shortcut",
                        )));
                    }
                }
            }
        }
        self.updating.set(false);
    }

    pub fn highlight(&self, target: Highlight) {
        *self.transient.borrow_mut() = Some(target);
        if let Some(card) = self.cards.borrow().get(&target) {
            card.add_css_class("ctl-active");
            let card = card.clone();
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
                card.remove_css_class("ctl-active");
            });
        }
        self.overlay.queue_draw();
        let transient = self.transient.clone();
        let overlay = self.overlay.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
            *transient.borrow_mut() = None;
            overlay.queue_draw();
        });
    }
}
