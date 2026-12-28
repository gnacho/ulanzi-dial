//! Localización, apertura exclusiva y lectura del D100H por evdev.
//!
//! - Identifica el dispositivo por nombre (`Ulanzi Dial …`, `Dial Mini …`): el VID/PID
//!   `FFF1:0082` es un placeholder genérico y no sirve para identificarlo.
//! - `grab()` aplica EVIOCGRAB: las teclas multimedia del firmware no llegan
//!   al resto de aplicaciones mientras la app está activa.
//! - Hotplug con inotify sobre /dev/input, más un reescaneo periódico por si
//!   acaso (no requiere udev ni tokio).

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use async_channel::Sender;
use evdev::{AbsoluteAxisType, AttributeSetRef, BusType, Device, EventType, InputEvent, Key};

use gtk4::{gio, glib};

use super::decoder::{Decoder, DialEvent, RawKeyEvent};
use super::keymap::{KeyMap, Model};
use super::light::Light;

/// Mensajes del hilo lector hacia la UI.
#[derive(Clone, Debug)]
pub enum BackendMsg {
    Event(DialEvent),
    Connected {
        name: String,
        model: Model,
        usb: bool,
        /// Bluetooth address of the dial.
        address: Option<String>,
    },
    Disconnected,
    /// Battery level, 0-100.
    Battery(u8),
    /// Ring light of the dial, if it could be read.
    Light(Option<Light>),
}

const RESCAN_INTERVAL: Duration = Duration::from_secs(1);
/// The nodes of one dial don't all disappear at the same instant.
const SETTLE_DELAY: Duration = Duration::from_millis(500);
/// Techo del bloqueo de ppoll: los eventos despiertan el hilo al instante;
/// el timeout solo gobierna cada cuánto se mira desconexión y batería.
const POLL_TIMEOUT: Duration = Duration::from_millis(100);
/// La batería no cambia a la vista: con un refresco por minuto sobra.
const BATTERY_INTERVAL: Duration = Duration::from_secs(60);
/// BlueZ publishes the level a moment after the dial connects.
const BATTERY_RETRY_INTERVAL: Duration = Duration::from_secs(5);

/// Finds every evdev node that can emit one of the mapped keys. Over Bluetooth
/// that is a single "Keyboard" node; over USB the D100N splits its controls
/// between a keyboard node and a "Consumer Control" one.
pub fn find_devices(map: &KeyMap) -> Vec<(PathBuf, Device)> {
    evdev::enumerate()
        .filter(|(_, device)| {
            device.name().and_then(Model::from_device_name).is_some()
                && device
                    .supported_keys()
                    .is_some_and(|keys| emits_mapped_key(keys, map))
        })
        .collect()
}

fn emits_mapped_key(keys: &AttributeSetRef<Key>, map: &KeyMap) -> bool {
    [map.rotate_cw, map.rotate_ccw, map.dial_press]
        .into_iter()
        .chain(map.buttons.iter().map(|(_, combo)| combo.key))
        .any(|key| keys.contains(key))
}

/// Battery level as reported by BlueZ for the dial with this Bluetooth address.
fn bluez_battery(address: &str) -> Option<u8> {
    battery_in_objects(&bluez_objects()?, &bluez_path(address))
}

/// End of the BlueZ object path of the device with this address.
pub(super) fn bluez_path(address: &str) -> String {
    format!("/dev_{}", address.to_uppercase().replace(':', "_"))
}

pub(super) fn bluez_objects() -> Option<glib::Variant> {
    gio::bus_get_sync(gio::BusType::System, None::<&gio::Cancellable>)
        .ok()?
        .call_sync(
            Some("org.bluez"),
            "/",
            "org.freedesktop.DBus.ObjectManager",
            "GetManagedObjects",
            None,
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            1000,
            None::<&gio::Cancellable>,
        )
        .ok()
}

/// Looks `object` up in a `GetManagedObjects` reply (`(a{oa{sa{sv}}})`).
fn battery_in_objects(reply: &glib::Variant, object: &str) -> Option<u8> {
    let device = reply.child_value(0).iter().find(|entry| {
        entry
            .child_value(0)
            .str()
            .is_some_and(|p| p.ends_with(object))
    })?;
    let battery = device
        .child_value(1)
        .iter()
        .find(|iface| iface.child_value(0).str() == Some("org.bluez.Battery1"))?;
    glib::VariantDict::new(Some(&battery.child_value(1)))
        .lookup::<u8>("Percentage")
        .ok()?
}

/// Lectura best-effort de la batería desde el nodo ABS_MISC hermano.
/// El firmware la expone como un eje absoluto con rango 0-255.
/// D100H only: on the D100N that axis carries vendor data, not the battery.
fn abs_misc_battery() -> Option<u8> {
    for (_path, device) in evdev::enumerate() {
        let Some(name) = device.name() else { continue };
        if Model::from_device_name(name) != Some(Model::D100H) || name.contains("Keyboard") {
            continue;
        }
        // Solo el eje ABS_MISC es la batería; tomar el primer eje del nodo
        // leía valores ajenos si el firmware añade ejes nuevos.
        let Some(axes) = device.supported_absolute_axes() else {
            continue;
        };
        if !axes.contains(AbsoluteAxisType::ABS_MISC) {
            continue;
        }
        let Ok(state) = device.get_abs_state() else {
            continue;
        };
        // get_abs_state devuelve un array indexado por código de eje.
        let raw = state[AbsoluteAxisType::ABS_MISC.0 as usize].value;
        return Some(battery_percent(raw));
    }
    None
}

/// ABS_MISC va de 0 a 255; fuera de rango se satura, nunca se envuelve.
fn battery_percent(raw: i32) -> u8 {
    let clamped = raw.clamp(0, 255);
    ((clamped as u32) * 100 / 255) as u8
}

pub struct ReaderConfig {
    pub keymap: KeyMap,
    /// Si es true, aplica EVIOCGRAB al abrir el dispositivo.
    pub exclusive_grab: bool,
}

/// Lanza el hilo lector. Devuelve un handle para poder desconectarlo al salir.
pub fn spawn_reader(cfg: ReaderConfig, tx: Sender<BackendMsg>) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("ulanzi-dial-reader".into())
        .spawn(move || reader_loop(cfg, tx))
        .expect("no se pudo crear el hilo lector")
}

/// Reports changes in /dev/input, so that a dial is taken over as soon as it
/// connects: until then its keys act on the desktop.
struct NodeWatch(OwnedFd);

impl NodeWatch {
    fn new() -> std::io::Result<Self> {
        // SAFETY: plain syscall; the result is checked before taking ownership.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd == -1 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: fd is valid and nobody else owns it.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        // IN_ATTRIB: a new node can't be opened until udev sets its permissions.
        let events = libc::IN_CREATE | libc::IN_ATTRIB;
        // SAFETY: valid fd and NUL-terminated path.
        let watch =
            unsafe { libc::inotify_add_watch(fd.as_raw_fd(), c"/dev/input".as_ptr(), events) };
        if watch == -1 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self(fd))
    }

    /// Discards the pending notifications.
    fn drain(&self) {
        let mut buf = [0u8; 4096];
        // SAFETY: the buffer is valid for its whole length.
        while unsafe { libc::read(self.0.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
    }

    fn wait(&self, timeout: Duration) {
        let mut fd = poll_fd(&self.0);
        // SAFETY: a single valid pollfd.
        unsafe { libc::poll(&mut fd, 1, timeout.as_millis() as libc::c_int) };
        self.drain();
    }
}

fn poll_fd(fd: &impl AsRawFd) -> libc::pollfd {
    libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    }
}

fn take_over(path: &Path, device: &mut Device, exclusive_grab: bool) {
    tracing::info!(?path, name = device.name(), "dial encontrado");

    if exclusive_grab {
        if let Err(e) = device.grab() {
            tracing::warn!("EVIOCGRAB falló: {e} (¿permisos? ver README, regla udev)");
        }
    }

    // evdev 0.12 no expone set_nonblocking: fcntl directo sobre el fd.
    // SAFETY: fd válido y abierto; F_SETFL con O_NONBLOCK es seguro.
    if unsafe { libc::fcntl(device.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } == -1 {
        tracing::warn!("no se pudo poner el fd en non-blocking");
    }
}

fn send_battery(address: Option<&str>, tx: &Sender<BackendMsg>) -> bool {
    let level = address.and_then(bluez_battery).or_else(abs_misc_battery);
    if let Some(pct) = level {
        let _ = tx.send_blocking(BackendMsg::Battery(pct));
    }
    level.is_some()
}

fn reader_loop(cfg: ReaderConfig, tx: Sender<BackendMsg>) {
    let watch = NodeWatch::new()
        .inspect_err(|e| tracing::warn!("no se puede vigilar /dev/input: {e}"))
        .ok();
    loop {
        let mut devices = find_devices(&cfg.keymap);
        let Some((_, first)) = devices.first() else {
            match &watch {
                Some(watch) => watch.wait(RESCAN_INTERVAL),
                None => thread::sleep(RESCAN_INTERVAL),
            }
            continue;
        };
        let name = first.name().unwrap_or("Ulanzi Dial").to_string();
        let model = Model::from_device_name(&name).unwrap_or_default();
        let address = first.unique_name().map(str::to_string);
        let bus = first.input_id().bus_type();
        let usb = bus == BusType::BUS_USB;

        for (path, device) in &mut devices {
            take_over(path, device, cfg.exclusive_grab);
        }

        let _ = tx.send_blocking(BackendMsg::Connected {
            name,
            model,
            usb,
            address: address.clone(),
        });
        // BlueZ can be slow to answer while the dial connects: the first read
        // must not hold up the events.
        {
            let (address, tx) = (address.clone(), tx.clone());
            thread::spawn(move || send_battery(address.as_deref(), &tx));
        }
        let mut battery_known = false;
        let mut last_battery = std::time::Instant::now();

        let mut decoder = Decoder::new(cfg.keymap.clone());

        // Espera con ppoll en vez de sondeo: el hilo duerme en el kernel
        // hasta que llegan eventos o vence el timeout (batería y
        // desconexión). El sondeo de 25 ms eran ~40 despertares por segundo
        // con el dial conectado aunque no pasara nada.
        let mut fds: Vec<libc::pollfd> =
            devices.iter().map(|(_, device)| poll_fd(device)).collect();
        fds.extend(watch.as_ref().map(|watch| poll_fd(&watch.0)));

        // Bucle de lectura hasta que el dispositivo desaparece o da error.
        'read: loop {
            // SAFETY: fds es un array válido de fds.len() elementos y el
            // timespec está completo; ppoll solo lo lee.
            let ready = unsafe {
                libc::ppoll(
                    fds.as_mut_ptr(),
                    fds.len() as libc::nfds_t,
                    &libc::timespec {
                        tv_sec: 0,
                        tv_nsec: POLL_TIMEOUT.as_nanos() as libc::c_long,
                    },
                    std::ptr::null_mut(),
                )
            };
            if ready > 0 {
                for ((_, device), fd) in devices.iter_mut().zip(&fds) {
                    if fd.revents == 0 {
                        continue;
                    }
                    match device.fetch_events() {
                        Ok(events) => {
                            for ev in events {
                                handle_raw(ev, &mut decoder, &tx);
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                        Err(e) => {
                            tracing::info!("dispositivo perdido: {e}");
                            break 'read;
                        }
                    }
                }
            }

            // The nodes of one dial don't all appear at the same instant.
            if let Some(watch) = watch.as_ref().filter(|_| fds[devices.len()].revents != 0) {
                watch.drain();
                for (path, mut device) in find_devices(&cfg.keymap) {
                    if device.input_id().bus_type() == bus
                        && devices.iter().all(|(known, _)| *known != path)
                    {
                        take_over(&path, &mut device, cfg.exclusive_grab);
                        fds.insert(devices.len(), poll_fd(&device));
                        devices.push((path, device));
                    }
                }
            }

            // Detección de desconexión por desaparición del nodo.
            if devices.iter().any(|(path, _)| !path.exists()) {
                break 'read;
            }
            // La batería se refresca en sesión: al conectar solo se lee una
            // vez y el nivel quedaba congelado hasta reconectar.
            let interval = if battery_known {
                BATTERY_INTERVAL
            } else {
                BATTERY_RETRY_INTERVAL
            };
            if !usb && last_battery.elapsed() >= interval {
                last_battery = std::time::Instant::now();
                battery_known = send_battery(address.as_deref(), &tx);
            }
        }

        for (_, device) in &mut devices {
            let _ = device.ungrab();
        }
        let _ = tx.send_blocking(BackendMsg::Disconnected);
        drop(devices);
        thread::sleep(SETTLE_DELAY);
    }
}

fn handle_raw(ev: InputEvent, decoder: &mut Decoder, tx: &Sender<BackendMsg>) {
    if ev.event_type() != EventType::KEY {
        return;
    }
    let raw = RawKeyEvent {
        key: Key(ev.code()),
        value: ev.value(),
        time_ms: 0,
    };
    for gesture in decoder.feed(raw) {
        let _ = tx.send_blocking(BackendMsg::Event(gesture));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use evdev::AttributeSet;

    #[test]
    fn both_dial_models_are_recognised() {
        let model = Model::from_device_name;
        assert_eq!(model("Ulanzi Dial Keyboard"), Some(Model::D100H));
        assert_eq!(model("Dial Mini Keyboard"), Some(Model::D100N)); // Bluetooth
                                                                     // USB
        assert_eq!(
            model("Dial Mini Dial Mini Consumer Control"),
            Some(Model::D100N)
        );
        assert_eq!(model("ulanzi-dial-virtual"), None);
    }

    #[test]
    fn only_nodes_with_mapped_keys_are_read() {
        let map = KeyMap::default();
        let consumer: AttributeSet<Key> = [Key::KEY_VOLUMEUP, Key::KEY_MUTE].into_iter().collect();
        let mouse: AttributeSet<Key> = [Key::BTN_LEFT, Key::BTN_RIGHT].into_iter().collect();
        assert!(emits_mapped_key(&consumer, &map));
        assert!(!emits_mapped_key(&mouse, &map));
    }

    #[test]
    fn battery_comes_from_the_matching_bluez_device() {
        let reply = glib::Variant::parse(
            None,
            "({objectpath '/org/bluez/hci0/dev_AA_BB': {'org.bluez.Battery1': {'Percentage': <byte 0x0a>}}, \
              '/org/bluez/hci0/dev_CA_61': {'org.bluez.Device1': {'Connected': <true>}, \
              'org.bluez.Battery1': {'Percentage': <byte 0x64>}}},)",
        )
        .unwrap();
        assert_eq!(reply.type_().as_str(), "(a{oa{sa{sv}}})");
        assert_eq!(battery_in_objects(&reply, "/dev_CA_61"), Some(100));
        assert_eq!(battery_in_objects(&reply, "/dev_FF_FF"), None);
    }

    #[test]
    fn battery_percent_scales_and_saturates() {
        assert_eq!(battery_percent(0), 0);
        assert_eq!(battery_percent(255), 100);
        assert_eq!(battery_percent(128), 50);
        assert_eq!(battery_percent(-5), 0);
        assert_eq!(battery_percent(300), 100);
    }
}
