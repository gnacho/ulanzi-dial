//! The D100N's ring light, set through its vendor channel: a hidraw node over
//! USB, two GATT characteristics over Bluetooth. Both carry the same messages,
//! encrypted with TEA under a fixed key.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use async_channel::Sender;
use gtk4::gio::prelude::*;
use gtk4::{gio, glib};
use serde::{Deserialize, Serialize};

use super::device::{self, BackendMsg};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    Off,
    Steady,
    Breathing,
    Blinking,
}

impl Effect {
    /// The dial drops these on its own unless it keeps hearing from the app.
    fn is_animated(self) -> bool {
        matches!(self, Effect::Breathing | Effect::Blinking)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Light {
    pub effect: Effect,
    /// 0-100.
    pub brightness: u8,
}

/// What the dial reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reading {
    /// None: it was animated and the dial dropped the effect.
    effect: Option<Effect>,
    brightness: u8,
}

impl From<Light> for Reading {
    fn from(light: Light) -> Self {
        Self {
            effect: Some(light.effect),
            brightness: light.brightness,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Route {
    Usb,
    /// Address of the dial.
    Bluetooth(String),
}

#[derive(Debug)]
pub enum Request {
    /// A dial connected: gives it the light chosen in the app, if any, and
    /// reports the one it has with `BackendMsg::Light`.
    Connect(Route, Option<Light>),
    Disconnect,
    Set(Light),
}

const BLUEZ: &str = "org.bluez";
const CHARACTERISTIC: &str = "org.bluez.GattCharacteristic1";

const KEY: [u32; 4] = [0xcaa5_baca, 0xbc2a_8a6d, 0xca5a_9eba, 0x9bb8_8bca];
const DELTA: u32 = 0x9e37_79b9;
const ROUNDS: u32 = 32;

const GET: [u8; 4] = [0x01, 0x01, 0x43, 0x01];
const GET_REPLY: [u8; 4] = [0x01, 0x01, 0x43, 0x11];
const SET: [u8; 4] = [0x01, 0x01, 0x43, 0x04];
const SET_REPLY: [u8; 4] = [0x01, 0x01, 0x43, 0x14];
const KEEP_EFFECT: [u8; 5] = [0x01, 0x01, 0x44, 0x00, 0x01];
const KEEP_EFFECT_REPLY: [u8; 4] = [0x01, 0x01, 0x44, 0x10];

/// Settings of the light, in the order they have in the messages.
const MODE: u8 = 0;
const WORK_EFFECT: u8 = 1;
const BRIGHTNESS: u8 = 3;

const MODE_OFF: u8 = 0;
const MODE_STEADY: u8 = 1;
const MODE_WORK: u8 = 2;
const WORK_BREATHING: u8 = 2;
const WORK_BLINKING: u8 = 3;

const REPLY_TIMEOUT: Duration = Duration::from_secs(1);
/// The channel is not ready the instant the dial connects.
const CONNECT_ATTEMPTS: u32 = 6;
const RETRY_DELAY: Duration = Duration::from_secs(1);
/// The channel is released when the light has not been touched for a while.
const IDLE: Duration = Duration::from_secs(2);
/// The dial drops the animated effects after 5 or 6 seconds of silence.
const BEAT: Duration = Duration::from_secs(2);

fn encrypt(block: &mut [u8]) {
    let (mut v, mut w) = words(block);
    let mut sum = 0u32;
    for _ in 0..ROUNDS {
        sum = sum.wrapping_add(DELTA);
        v = v.wrapping_add(mix(w, sum, KEY[0], KEY[1]));
        w = w.wrapping_add(mix(v, sum, KEY[2], KEY[3]));
    }
    store(block, v, w);
}

fn decrypt(block: &mut [u8]) {
    let (mut v, mut w) = words(block);
    let mut sum = DELTA.wrapping_mul(ROUNDS);
    for _ in 0..ROUNDS {
        w = w.wrapping_sub(mix(v, sum, KEY[2], KEY[3]));
        v = v.wrapping_sub(mix(w, sum, KEY[0], KEY[1]));
        sum = sum.wrapping_sub(DELTA);
    }
    store(block, v, w);
}

fn mix(x: u32, sum: u32, a: u32, b: u32) -> u32 {
    (x << 4).wrapping_add(a) ^ x.wrapping_add(sum) ^ (x >> 5).wrapping_add(b)
}

fn words(block: &[u8]) -> (u32, u32) {
    let word =
        |at: usize| u32::from_le_bytes([block[at], block[at + 1], block[at + 2], block[at + 3]]);
    (word(0), word(4))
}

fn store(block: &mut [u8], v: u32, w: u32) {
    block[..4].copy_from_slice(&v.to_le_bytes());
    block[4..].copy_from_slice(&w.to_le_bytes());
}

fn set_message(setting: u8, value: u8) -> [u8; 9] {
    let mut message = [0; 9];
    message[..4].copy_from_slice(&SET);
    message[4] = setting;
    message[5 + setting as usize] = value;
    message
}

/// The settings to send to go from one light to another.
fn changes(from: Reading, to: Light) -> Vec<(u8, u8)> {
    let mut changes = Vec::new();
    if from.effect != Some(to.effect) {
        // Leaving the work mode resets its effect, so both go together.
        changes.extend(match to.effect {
            Effect::Off => vec![(MODE, MODE_OFF)],
            Effect::Steady => vec![(MODE, MODE_STEADY)],
            Effect::Breathing => vec![(MODE, MODE_WORK), (WORK_EFFECT, WORK_BREATHING)],
            Effect::Blinking => vec![(MODE, MODE_WORK), (WORK_EFFECT, WORK_BLINKING)],
        });
    }
    if from.brightness != to.brightness {
        changes.push((BRIGHTNESS, to.brightness));
    }
    changes
}

/// Reads the reply to `GET`: header, 0xff, mode, work effect, speed, brightness.
fn parse(reply: &[u8; 16]) -> Reading {
    Reading {
        effect: match (reply[5], reply[6]) {
            (MODE_OFF, _) => Some(Effect::Off),
            (MODE_WORK, WORK_BREATHING) => Some(Effect::Breathing),
            (MODE_WORK, WORK_BLINKING) => Some(Effect::Blinking),
            (MODE_WORK, _) => None,
            _ => Some(Effect::Steady),
        },
        brightness: reply[8].min(100),
    }
}

enum Link {
    Usb(File),
    Bluetooth(Gatt),
}

impl Link {
    fn open(route: &Route) -> io::Result<Self> {
        match route {
            Route::Usb => {
                let node = hidraw_node().ok_or(io::ErrorKind::NotFound)?;
                let file = File::options().read(true).write(true).open(node)?;
                Ok(Self::Usb(file))
            }
            Route::Bluetooth(address) => Gatt::open(address).map(Self::Bluetooth),
        }
    }

    /// Sends a message and waits for the answer that starts with `reply`.
    fn ask(&mut self, message: &[u8], reply: &[u8]) -> io::Result<[u8; 16]> {
        match self {
            Self::Usb(file) => file.write_all(&frame(message, true))?,
            Self::Bluetooth(gatt) => gatt.write(&frame(message, false))?,
        }
        let deadline = Instant::now() + REPLY_TIMEOUT;
        loop {
            let received = match self {
                Self::Usb(file) => receive(file, deadline)?,
                Self::Bluetooth(gatt) => gatt.receive(deadline)?,
            };
            let mut answer: [u8; 16] = received
                .get(..16)
                .and_then(|bytes| bytes.try_into().ok())
                .ok_or(io::ErrorKind::UnexpectedEof)?;
            answer.chunks_exact_mut(8).for_each(decrypt);
            if answer.starts_with(reply) {
                return Ok(answer);
            }
        }
    }

    fn read(&mut self) -> io::Result<Reading> {
        self.ask(&GET, &GET_REPLY).map(|reply| parse(&reply))
    }

    fn beat(&mut self) -> io::Result<()> {
        self.ask(&KEEP_EFFECT, &KEEP_EFFECT_REPLY).map(|_| ())
    }

    fn apply(&mut self, from: Reading, to: Light) -> io::Result<()> {
        for (setting, value) in changes(from, to) {
            let mut reply = SET_REPLY.to_vec();
            reply.push(setting);
            self.ask(&set_message(setting, value), &reply)?;
        }
        Ok(())
    }
}

fn receive(file: &mut File, deadline: Instant) -> io::Result<Vec<u8>> {
    let left = deadline.saturating_duration_since(Instant::now());
    let mut fd = libc::pollfd {
        fd: file.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: a single valid pollfd.
    if unsafe { libc::poll(&mut fd, 1, left.as_millis() as libc::c_int) } <= 0 {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let mut buf = vec![0; 64];
    let len = file.read(&mut buf)?;
    buf.truncate(len);
    Ok(buf)
}

/// The vendor characteristics of a dial, through BlueZ.
struct Gatt {
    bus: gio::DBusConnection,
    input: String,
    output: String,
    /// Where the notifications are delivered: this thread has no main loop.
    context: glib::MainContext,
    received: Rc<RefCell<VecDeque<Vec<u8>>>>,
    subscription: Option<gio::SignalSubscriptionId>,
}

impl Gatt {
    fn open(address: &str) -> io::Result<Self> {
        let objects = device::bluez_objects().ok_or(io::ErrorKind::NotConnected)?;
        let find = |uuid| characteristic(&objects, address, uuid).ok_or(io::ErrorKind::NotFound);
        let (input, output) = (find("0000fd00-")?, find("0000fd01-")?);
        let bus = gio::bus_get_sync(gio::BusType::System, None::<&gio::Cancellable>)
            .map_err(io::Error::other)?;
        let context = glib::MainContext::new();
        let received = Rc::<RefCell<VecDeque<Vec<u8>>>>::default();
        let subscription = context
            .with_thread_default(|| {
                let received = received.clone();
                bus.signal_subscribe(
                    Some(BLUEZ),
                    Some("org.freedesktop.DBus.Properties"),
                    Some("PropertiesChanged"),
                    Some(&input),
                    Some(CHARACTERISTIC),
                    gio::DBusSignalFlags::NONE,
                    move |_, _, _, _, _, params| {
                        let changed = glib::VariantDict::new(Some(&params.child_value(1)));
                        if let Ok(Some(value)) = changed.lookup::<Vec<u8>>("Value") {
                            received.borrow_mut().push_back(value);
                        }
                    },
                )
            })
            .map_err(io::Error::other)?;
        let gatt = Self {
            bus,
            input,
            output,
            context,
            received,
            subscription: Some(subscription),
        };
        gatt.call(&gatt.input, "StartNotify", None)?;
        Ok(gatt)
    }

    fn call(&self, path: &str, method: &str, params: Option<&glib::Variant>) -> io::Result<()> {
        self.bus
            .call_sync(
                Some(BLUEZ),
                path,
                CHARACTERISTIC,
                method,
                params,
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                5000,
                None::<&gio::Cancellable>,
            )
            .map(|_| ())
            .map_err(io::Error::other)
    }

    fn write(&self, frame: &[u8]) -> io::Result<()> {
        let options = glib::VariantDict::new(None);
        options.insert("type", "command");
        let params = glib::Variant::tuple_from_iter([frame.to_variant(), options.end()]);
        self.call(&self.output, "WriteValue", Some(&params))
    }

    fn receive(&self, deadline: Instant) -> io::Result<Vec<u8>> {
        loop {
            while self.context.iteration(false) {}
            if let Some(value) = self.received.borrow_mut().pop_front() {
                return Ok(value);
            }
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Gatt {
    fn drop(&mut self) {
        if let Some(subscription) = self.subscription.take() {
            self.bus.signal_unsubscribe(subscription);
        }
        let _ = self.call(&self.input, "StopNotify", None);
    }
}

/// Over USB, the report number (none: 0) and 64 encrypted bytes; over
/// Bluetooth, 16 encrypted bytes and 4 that stay as they are.
fn frame(message: &[u8], usb: bool) -> Vec<u8> {
    let encrypted = if usb { 64 } else { 16 };
    let mut body = vec![0; encrypted];
    body[..message.len()].copy_from_slice(message);
    body.chunks_exact_mut(8).for_each(encrypt);
    if usb {
        body.insert(0, 0);
    } else {
        body.extend([0; 4]);
    }
    body
}

/// The dial has several hidraw nodes; the vendor one uses usage page 0xFFFE.
fn hidraw_node() -> Option<PathBuf> {
    fs::read_dir("/sys/class/hidraw")
        .ok()?
        .flatten()
        .find(|entry| {
            let device = entry.path().join("device");
            fs::read_to_string(device.join("uevent"))
                .is_ok_and(|uevent| uevent.contains(":0000FFF1:000000D2"))
                && fs::read(device.join("report_descriptor"))
                    .is_ok_and(|descriptor| descriptor.starts_with(&[0x06, 0xfe, 0xff]))
        })
        .map(|entry| PathBuf::from("/dev").join(entry.file_name()))
}

/// Path of a characteristic of the dial in a `GetManagedObjects` reply.
fn characteristic(objects: &glib::Variant, address: &str, uuid: &str) -> Option<String> {
    let device = format!("{}/", device::bluez_path(address));
    objects.child_value(0).iter().find_map(|entry| {
        let path = entry.child_value(0).str()?.to_string();
        let interfaces = entry.child_value(1);
        let properties = interfaces
            .iter()
            .find(|i| i.child_value(0).str() == Some(CHARACTERISTIC))?
            .child_value(1);
        let found: String = glib::VariantDict::new(Some(&properties))
            .lookup("UUID")
            .ok()??;
        (path.contains(&device) && found.starts_with(uuid)).then_some(path)
    })
}

/// Starts the thread that talks to the light.
pub fn spawn(tx: Sender<BackendMsg>) -> mpsc::Sender<Request> {
    let (requests, rx) = mpsc::channel();
    thread::Builder::new()
        .name("ulanzi-dial-light".into())
        .spawn(move || light_loop(rx, tx))
        .expect("could not create the light thread");
    requests
}

fn light_loop(rx: mpsc::Receiver<Request>, tx: Sender<BackendMsg>) {
    let mut route: Option<Route> = None;
    let mut link: Option<Link> = None;
    let mut current: Option<Light> = None;
    let mut last_beat = Instant::now();
    loop {
        let animated = current.filter(|light| light.effect.is_animated());
        let timeout = match animated {
            Some(_) => BEAT.saturating_sub(last_beat.elapsed()),
            None => IDLE,
        };
        if let (Some(route), Some(light), true) = (&route, animated, timeout.is_zero()) {
            // Without a link the last beat failed: the effect may be gone.
            let result = match link.is_some() {
                true => opened(route, &mut link).and_then(Link::beat),
                false => start(route, &mut link, Some(light)).map(|_| ()),
            };
            if let Err(e) = result {
                tracing::warn!("could not keep the light effect: {e}");
                link = None;
            }
            last_beat = Instant::now();
            continue;
        }
        let mut request = match rx.recv_timeout(timeout) {
            Ok(request) => request,
            Err(mpsc::RecvTimeoutError::Timeout) if animated.is_some() => continue,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                link = None;
                match rx.recv() {
                    Ok(request) => request,
                    Err(_) => return,
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        // While the slider moves only its last position matters.
        while let Request::Set(_) = request {
            match rx.try_recv() {
                Ok(next) => request = next,
                Err(_) => break,
            }
        }

        match request {
            Request::Connect(to, wanted) => {
                link = None;
                current = None;
                for attempt in 0..CONNECT_ATTEMPTS {
                    if attempt > 0 {
                        thread::sleep(RETRY_DELAY);
                    }
                    match start(&to, &mut link, wanted) {
                        Ok(light) => {
                            current = Some(light);
                            break;
                        }
                        Err(e) => tracing::warn!("could not read the light: {e}"),
                    }
                }
                route = Some(to);
                last_beat = Instant::now();
                let _ = tx.send_blocking(BackendMsg::Light(current));
            }
            Request::Disconnect => {
                route = None;
                link = None;
                current = None;
            }
            Request::Set(light) => {
                let (Some(route), Some(from)) = (&route, current) else {
                    continue;
                };
                let result =
                    opened(route, &mut link).and_then(|link| link.apply(from.into(), light));
                match result {
                    Ok(()) => current = Some(light),
                    Err(e) => {
                        tracing::warn!("could not change the light: {e}");
                        link = None;
                        // Shows what the dial was left with.
                        current = start(route, &mut link, None).ok();
                        let _ = tx.send_blocking(BackendMsg::Light(current));
                    }
                }
            }
        }
    }
}

fn opened<'a>(route: &Route, link: &'a mut Option<Link>) -> io::Result<&'a mut Link> {
    let open = match link.take() {
        Some(open) => open,
        None => Link::open(route)?,
    };
    Ok(link.insert(open))
}

/// Leaves the dial with the wanted light, or with its own one.
fn start(route: &Route, link: &mut Option<Link>, wanted: Option<Light>) -> io::Result<Light> {
    let link = opened(route, link)?;
    let found = link.read()?;
    let light = wanted.unwrap_or(Light {
        effect: found.effect.unwrap_or(Effect::Steady),
        brightness: found.brightness,
    });
    link.apply(found, light)?;
    Ok(light)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(effect: Effect, brightness: u8) -> Light {
        Light { effect, brightness }
    }

    #[test]
    fn messages_are_encrypted_like_the_official_ones() {
        let sent = frame(&[0x06, 0x01, 0x23, 0x00, 0x01], false);
        assert_eq!(
            sent,
            [
                0x24, 0x56, 0x9e, 0xf2, 0x28, 0xe1, 0x45, 0xa1, 0x38, 0x90, 0xc4, 0x99, 0xa3, 0x60,
                0xaa, 0xad, 0, 0, 0, 0
            ]
        );
        let mut block = sent[..8].to_vec();
        decrypt(&mut block);
        assert_eq!(block, [0x06, 0x01, 0x23, 0, 0x01, 0, 0, 0]);
    }

    #[test]
    fn usb_frames_have_a_report_number_and_64_bytes() {
        let sent = frame(&GET, true);
        assert_eq!(sent.len(), 65);
        assert_eq!(sent[0], 0);
        assert_eq!(sent[1..17], frame(&GET, false)[..16]);
    }

    #[test]
    fn replies_measured_on_a_d100n_are_understood() {
        let reply = |mode, effect, brightness| {
            let mut reply = [0; 16];
            reply[..4].copy_from_slice(&GET_REPLY);
            reply[4..9].copy_from_slice(&[0xff, mode, effect, 3, brightness]);
            parse(&reply)
        };
        assert_eq!(reply(1, 1, 0x64), light(Effect::Steady, 100).into());
        assert_eq!(reply(1, 1, 0x14), light(Effect::Steady, 20).into());
        assert_eq!(reply(2, 2, 0x64), light(Effect::Breathing, 100).into());
        assert_eq!(reply(2, 3, 0x64), light(Effect::Blinking, 100).into());
        assert_eq!(reply(0, 1, 0x64), light(Effect::Off, 100).into());
        assert_eq!(reply(2, 0, 0x64).effect, None);
    }

    #[test]
    fn only_what_changed_is_sent() {
        let steady = Reading::from(light(Effect::Steady, 100));
        assert_eq!(changes(steady, light(Effect::Steady, 100)), []);
        let dropped = Reading {
            effect: None,
            brightness: 100,
        };
        assert_eq!(changes(dropped, light(Effect::Steady, 100)), [(0, 1)]);
        assert_eq!(changes(steady, light(Effect::Steady, 20)), [(3, 20)]);
        assert_eq!(changes(steady, light(Effect::Off, 100)), [(0, 0)]);
        assert_eq!(
            changes(steady, light(Effect::Breathing, 100)),
            [(0, 2), (1, 2)]
        );
        assert_eq!(set_message(3, 20), [1, 1, 0x43, 4, 3, 0, 0, 0, 20]);
        assert_eq!(set_message(0, 2), [1, 1, 0x43, 4, 0, 2, 0, 0, 0]);
    }

    #[test]
    fn the_characteristics_come_from_the_right_dial() {
        let objects = glib::Variant::parse(
            None,
            "({objectpath '/org/bluez/hci0/dev_AA_BB/service004b/char004c': \
              {'org.bluez.GattCharacteristic1': {'UUID': <'0000fd00-0000-1000-8000-00805f9b34fb'>}}, \
              '/org/bluez/hci0/dev_CA_61': {'org.bluez.Device1': {'Connected': <true>}}, \
              '/org/bluez/hci0/dev_CA_61/service004b/char004c': \
              {'org.bluez.GattCharacteristic1': {'UUID': <'0000fd00-0000-1000-8000-00805f9b34fb'>}}, \
              '/org/bluez/hci0/dev_CA_61/service004b/char004f': \
              {'org.bluez.GattCharacteristic1': {'UUID': <'0000fd01-0000-1000-8000-00805f9b34fb'>}}},)",
        )
        .unwrap();
        assert_eq!(
            characteristic(&objects, "ca:61", "0000fd01-").as_deref(),
            Some("/org/bluez/hci0/dev_CA_61/service004b/char004f")
        );
        assert_eq!(characteristic(&objects, "ff:ff", "0000fd01-"), None);
    }
}
