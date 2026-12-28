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
use crate::config::{Config, Slot};
use crate::i18n::gettext;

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

pub struct ControlMap {
    pub widget: gtk::Fixed,
    cards: Rc<RefCell<HashMap<Highlight, gtk::Box>>>,
    transient: Rc<RefCell<Option<Highlight>>>,
    overlay: gtk::DrawingArea,
    editor: Rc<Editor>,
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

/// Desplegable plano con las opciones dadas; `repaint` marca la actual.
fn dropdown(options: &'static [(Action, &'static str)]) -> gtk::DropDown {
    let labels: Vec<String> = options.iter().map(|(_, l)| gettext(*l)).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let dd = gtk::DropDown::from_strings(&labels);
    dd.add_css_class("flat");
    dd.set_size_request(100, -1);
    dd.set_hexpand(true);
    dd.set_factory(Some(&icon_factory(options, gtk::pango::EllipsizeMode::End)));
    dd.set_list_factory(Some(&icon_factory(
        options,
        gtk::pango::EllipsizeMode::None,
    )));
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

/// Actions of a control, each with its title.
fn slots(target: Highlight) -> Vec<(Slot, String)> {
    let button = |id, gesture| Slot::Button(id, gesture);
    match target {
        Highlight::DialRotate => vec![(Slot::DialRotate, gettext("Wheel · turn"))],
        Highlight::DialPress => vec![(Slot::DialPress, gettext("Wheel · press"))],
        Highlight::Button(id @ ButtonId::Pop) => vec![
            (button(id, Gesture::Press), gettext("Red button · press")),
            (
                button(id, Gesture::DoublePress),
                gettext("Red button · double press"),
            ),
            (
                button(id, Gesture::LongPress),
                gettext("Red button · long press"),
            ),
        ],
        Highlight::Button(id) => vec![(button(id, Gesture::Press), id.label())],
    }
}

fn options(slot: Slot) -> &'static [(Action, &'static str)] {
    match slot {
        Slot::DialRotate => actions::rotate_options(),
        Slot::DialPress | Slot::Button(..) => actions::press_options(),
    }
}

/// Widgets of one action.
struct Row {
    slot: Slot,
    dropdown: gtk::DropDown,
    /// Botón con el atajo de teclado actual; solo lo llevan los botones.
    chord: Option<(gtk::Button, gtk::Label)>,
    /// Shown while editing an application: the action is the global one…
    inherited: gtk::Label,
    /// …or its own, and this goes back to the global one.
    reset: gtk::Button,
}

struct Editor {
    config: Rc<RefCell<Config>>,
    /// Application whose actions are shown; `None` is Global.
    editing: Rc<RefCell<Option<String>>>,
    rows: RefCell<Vec<Row>>,
    on_toast: Rc<dyn Fn(String)>,
    /// Activa durante repaint(): los desplegables cambian sin persistir.
    updating: Cell<bool>,
}

impl Editor {
    fn current(&self, slot: Slot) -> Action {
        self.config
            .borrow()
            .action_in(self.editing.borrow().as_deref(), slot)
    }

    fn set(&self, slot: Slot, title: &str, action: Action) {
        {
            let mut config = self.config.borrow_mut();
            config.set_action(self.editing.borrow().as_deref(), slot, action.clone());
            config.save();
        }
        self.repaint();
        (self.on_toast)(format!("{title} → {}", action.label()));
    }

    fn reset(&self, slot: Slot) {
        if let Some(app) = self.editing.borrow().as_deref() {
            let mut config = self.config.borrow_mut();
            config.reset_action(app, slot);
            config.save();
        }
        self.repaint();
    }

    fn repaint(&self) {
        self.updating.set(true);
        let editing = self.editing.borrow();
        for row in self.rows.borrow().iter() {
            let action = self.current(row.slot);
            // Un atajo guardado no tiene una entrada que lo represente: se
            // deja sin selección y manda el botón de al lado.
            row.dropdown.set_selected(match action {
                Action::Chord(_) => gtk::INVALID_LIST_POSITION,
                _ => actions::index_of(options(row.slot), &action),
            });
            if let Some((button, label)) = &row.chord {
                let combo = action.shortcut();
                button.set_sensitive(combo.is_some());
                button.set_tooltip_text(Some(&match &combo {
                    Some(_) => gettext("Record another keyboard shortcut"),
                    None => gettext("This action does not run through a shortcut"),
                }));
                label.set_label(&match &combo {
                    Some(combo) => chord_display(combo),
                    None => gettext("No shortcut"),
                });
            }

            let own = self
                .config
                .borrow()
                .own_action(editing.as_deref(), row.slot)
                .is_some();
            row.reset.set_visible(editing.is_some() && own);
            row.inherited.set_visible(editing.is_some() && !own);
            for (class, on) in [
                ("ctl-own", editing.is_some() && own),
                ("ctl-inherited", editing.is_some() && !own),
            ] {
                if on {
                    row.dropdown.add_css_class(class);
                } else {
                    row.dropdown.remove_css_class(class);
                }
            }
        }
        self.updating.set(false);
    }

    fn add_row(self: &Rc<Self>, card: &gtk::Box, slot: Slot, name: String) {
        let title = gtk::Label::new(Some(&name));
        title.add_css_class("ctl-name");
        title.set_xalign(0.0);
        title.set_hexpand(true);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);

        let inherited = gtk::Label::new(Some(&gettext("Global")));
        inherited.add_css_class("ctl-name");

        // Its own CSS name: themes give every `button` a minimum height that
        // does not fit next to the title.
        let reset = gtk::Button::builder()
            .css_name("ctl-reset")
            .icon_name("window-close-symbolic")
            .tooltip_text(gettext("Use the Global action"))
            .build();

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header.set_height_request(18);
        header.append(&title);
        header.append(&inherited);
        header.append(&reset);
        if card.first_child().is_some() {
            header.set_margin_top(4);
        }
        card.append(&header);

        let dropdown = dropdown(options(slot));
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        content.append(&dropdown);
        card.append(&content);

        dropdown.connect_selected_notify({
            let editor = Rc::downgrade(self);
            let name = name.clone();
            move |dd| {
                let Some(editor) = editor.upgrade().filter(|e| !e.updating.get()) else {
                    return;
                };
                let Some((action, _)) = options(slot).get(dd.selected() as usize) else {
                    return;
                };
                if !matches!(action, Action::Command(_)) {
                    editor.set(slot, &name, action.clone());
                    return;
                }
                // Fila centinela "Ejecutar comando…": no se guarda hasta que
                // el usuario escribe uno y acepta.
                editor.repaint();
                let root = dd.root().and_downcast::<adw::ApplicationWindow>();
                let name = name.clone();
                open_command_dialog(root.as_ref(), move |cmd| {
                    editor.set(slot, &name, Action::Command(cmd));
                });
            }
        });
        reset.connect_clicked({
            let editor = Rc::downgrade(self);
            move |_| {
                if let Some(editor) = editor.upgrade() {
                    editor.reset(slot);
                }
            }
        });

        let chord = matches!(slot, Slot::Button(..)).then(|| {
            // El botón lleva una etiqueta propia para poder recortarla: el
            // hueco de la tarjeta es fijo y un atajo largo la ensancharía
            // hasta pisar la tarjeta vecina.
            let label = gtk::Label::new(None);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.set_max_width_chars(12);
            let button = gtk::Button::new();
            button.add_css_class("flat");
            button.set_child(Some(&label));
            button.set_size_request(102, -1);
            content.append(&button);
            button.connect_clicked({
                let editor = Rc::downgrade(self);
                move |button| {
                    let Some(editor) = editor.upgrade() else {
                        return;
                    };
                    let parent = button.root().and_downcast::<gtk::Window>();
                    let start = match editor.current(slot) {
                        Action::Chord(chord) => Some(chord),
                        _ => None,
                    };
                    let name = name.clone();
                    super::chord_dialog::present(parent.as_ref(), start.as_deref(), move |chord| {
                        editor.set(slot, &name, Action::Chord(chord));
                    });
                }
            });
            (button, label)
        });

        self.rows.borrow_mut().push(Row {
            slot,
            dropdown,
            chord,
            inherited,
            reset,
        });
    }
}

impl ControlMap {
    pub fn new(
        config: Rc<RefCell<Config>>,
        editing: Rc<RefCell<Option<String>>>,
        model: Model,
        on_toast: Rc<dyn Fn(String)>,
    ) -> Self {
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
        let editor = Rc::new(Editor {
            config,
            editing,
            rows: RefCell::new(Vec::new()),
            on_toast,
            updating: Cell::new(false),
        });
        for control in layout.controls {
            let card = gtk::Box::new(gtk::Orientation::Vertical, 2);
            card.add_css_class("ctl-card");
            card.set_size_request(CARD_W, -1);
            for (slot, name) in slots(control.target) {
                editor.add_row(&card, slot, name);
            }
            cards.borrow_mut().insert(control.target, card);
        }
        editor.repaint();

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
            editor,
        }
    }

    /// Repaints the cards after changing the application being edited.
    pub fn refresh(&self) {
        self.editor.repaint();
    }

    /// Resalta brevemente la tarjeta del control que generó un evento real.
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
