//! Localización, apertura exclusiva y lectura del D100H por evdev.
//!
//! - Identifica el dispositivo por nombre (`Ulanzi Dial Keyboard`): el VID/PID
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
use evdev::{AbsoluteAxisType, Device, EventType, InputEvent, Key};

use super::decoder::{Decoder, DialEvent, RawKeyEvent};
use super::keymap::KeyMap;

/// Mensajes del hilo lector hacia la UI.
#[derive(Clone, Debug)]
pub enum BackendMsg {
    Event(DialEvent),
    Connected(String),
    Disconnected,
    /// Nivel de batería 0-100 si el nodo ABS_MISC hermano se puede leer.
    Battery(u8),
}

const DEVICE_NAME_PREFIX: &str = "Ulanzi";
const RESCAN_INTERVAL: Duration = Duration::from_secs(1);
/// Techo del bloqueo de ppoll: los eventos despiertan el hilo al instante;
/// el timeout solo gobierna cada cuánto se mira desconexión y batería.
const POLL_TIMEOUT: Duration = Duration::from_millis(100);
/// La batería no cambia a la vista: con un refresco por minuto sobra.
const BATTERY_INTERVAL: Duration = Duration::from_secs(60);
/// The battery node can appear a moment after the keyboard one.
const BATTERY_RETRY_INTERVAL: Duration = Duration::from_secs(5);

/// Busca el nodo evdev que lleva los eventos de teclado del dial.
pub fn find_device() -> Option<(PathBuf, Device)> {
    for (path, device) in evdev::enumerate() {
        if let Some(name) = device.name() {
            // El nodo útil es el de teclado; los nodos "Mouse" y los dos
            // sensores ABS_MISC no emiten eventos de rueda/botones.
            if name.starts_with(DEVICE_NAME_PREFIX) && name.contains("Keyboard") {
                return Some((path, device));
            }
        }
    }
    None
}

/// Lectura best-effort de la batería desde el nodo ABS_MISC hermano.
/// El firmware la expone como un eje absoluto con rango 0-255.
pub fn read_battery() -> Option<u8> {
    for (_path, device) in evdev::enumerate() {
        let Some(name) = device.name() else { continue };
        if !name.starts_with(DEVICE_NAME_PREFIX) || name.contains("Keyboard") {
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
        .expect("could not spawn the reader thread")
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

    /// Waits for a change, or for the timeout.
    fn wait(&self, timeout: Duration) {
        let mut fd = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: a single valid pollfd.
        unsafe { libc::poll(&mut fd, 1, timeout.as_millis() as libc::c_int) };
        let mut buf = [0u8; 4096];
        // SAFETY: the buffer is valid for its whole length.
        while unsafe { libc::read(self.0.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
    }
}

fn send_battery(tx: &Sender<BackendMsg>) -> bool {
    let level = read_battery();
    if let Some(pct) = level {
        let _ = tx.send_blocking(BackendMsg::Battery(pct));
    }
    level.is_some()
}

fn reader_loop(cfg: ReaderConfig, tx: Sender<BackendMsg>) {
    let watch = NodeWatch::new()
        .inspect_err(|e| tracing::warn!("cannot watch /dev/input: {e}"))
        .ok();
    loop {
        let Some((path, mut device)) = find_device() else {
            match &watch {
                Some(watch) => watch.wait(RESCAN_INTERVAL),
                None => thread::sleep(RESCAN_INTERVAL),
            }
            continue;
        };

        let name = device.name().unwrap_or("Ulanzi Dial").to_string();
        tracing::info!(?path, %name, "dial found");

        if cfg.exclusive_grab {
            if let Err(e) = device.grab() {
                tracing::warn!(
                    "EVIOCGRAB failed: {e} (permissions? see the udev rule in the README)"
                );
            }
        }

        // evdev 0.12 no expone set_nonblocking: fcntl directo sobre el fd.
        {
            let fd = device.as_raw_fd();
            // SAFETY: fd válido y abierto; F_SETFL con O_NONBLOCK es seguro.
            if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } == -1 {
                tracing::warn!("could not set the fd to non-blocking");
            }
        }

        let _ = tx.send_blocking(BackendMsg::Connected(name));
        let mut battery_known = send_battery(&tx);
        let mut last_battery = std::time::Instant::now();

        let mut decoder = Decoder::new(cfg.keymap.clone());

        // Espera con ppoll en vez de sondeo: el hilo duerme en el kernel
        // hasta que llegan eventos o vence el timeout (batería y
        // desconexión). El sondeo de 25 ms eran ~40 despertares por segundo
        // con el dial conectado aunque no pasara nada.
        let mut fds = [libc::pollfd {
            fd: device.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        }];

        // Bucle de lectura hasta que el dispositivo desaparece o da error.
        'read: loop {
            // SAFETY: fds apunta a un array válido de un elemento y el
            // timespec está completo; ppoll solo lo lee.
            let ready = unsafe {
                libc::ppoll(
                    fds.as_mut_ptr(),
                    1,
                    &libc::timespec {
                        tv_sec: 0,
                        tv_nsec: POLL_TIMEOUT.as_nanos() as libc::c_long,
                    },
                    std::ptr::null_mut(),
                )
            };
            if ready > 0 {
                match device.fetch_events() {
                    Ok(events) => {
                        for ev in events {
                            handle_raw(ev, &mut decoder, &tx);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => {
                        tracing::info!("device lost: {e}");
                        break 'read;
                    }
                }
            }

            // Detección de desconexión por desaparición del nodo.
            if !Path::new(&path).exists() {
                break 'read;
            }
            // La batería se refresca en sesión: al conectar solo se lee una
            // vez y el nivel quedaba congelado hasta reconectar.
            let interval = if battery_known {
                BATTERY_INTERVAL
            } else {
                BATTERY_RETRY_INTERVAL
            };
            if last_battery.elapsed() >= interval {
                last_battery = std::time::Instant::now();
                battery_known = send_battery(&tx);
            }
        }

        let _ = device.ungrab();
        let _ = tx.send_blocking(BackendMsg::Disconnected);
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

    #[test]
    fn battery_percent_scales_and_saturates() {
        assert_eq!(battery_percent(0), 0);
        assert_eq!(battery_percent(255), 100);
        assert_eq!(battery_percent(128), 50);
        assert_eq!(battery_percent(-5), 0);
        assert_eq!(battery_percent(300), 100);
    }
}
