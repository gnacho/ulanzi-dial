//! Configuración persistente en `~/.config/ulanzi-dial/config.toml`.
//!
//! Elegimos TOML en lugar de GSettings para que la app funcione sin instalar
//! esquemas (cargo run directo). Migrar a GSettings es trivial si se empaqueta.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::backend::actions::Action;
use crate::backend::gesture::Gesture;
use crate::backend::keymap::{parse_combo, ButtonId, KeyMap, Model};
use crate::backend::light::Light;

/// Something of the dial that takes an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    DialRotate,
    DialPress,
    Button(ButtonId, Gesture),
}

/// Actions of a button. Unset in a profile means the global one.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlBinding {
    pub press: Option<Action>,
    pub long_press: Option<Action>,
    pub double_press: Option<Action>,
}

impl ControlBinding {
    fn new(press: Action) -> Self {
        Self {
            press: Some(press),
            ..Default::default()
        }
    }

    fn get(&self, gesture: Gesture) -> Option<&Action> {
        match gesture {
            Gesture::Press => self.press.as_ref(),
            Gesture::LongPress => self.long_press.as_ref(),
            Gesture::DoublePress => self.double_press.as_ref(),
        }
    }

    fn set(&mut self, gesture: Gesture, action: Option<Action>) {
        match gesture {
            Gesture::Press => self.press = action,
            Gesture::LongPress => self.long_press = action,
            Gesture::DoublePress => self.double_press = action,
        }
    }

    fn count(&self) -> usize {
        [&self.press, &self.long_press, &self.double_press]
            .into_iter()
            .flatten()
            .count()
    }
}

/// Cómo se aplica el volumen al girar la rueda.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum VolumeMode {
    /// Teclas multimedia: el escritorio pinta su propio OSD y aplica su salto.
    #[default]
    Keys,
    /// Mezclador de audio (wpctl/pactl): salto `volume_step`, sin OSD del escritorio.
    Mixer,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Last dial connected: decides which layout is shown.
    pub model: Model,
    /// Muescas por evento en las acciones continuas (scroll, zoom).
    pub sensitivity: u8,
    /// Cómo se aplica el volumen de la rueda.
    pub volume_mode: VolumeMode,
    /// Salto de volumen en tanto por ciento por muesca (solo `volume_mode = "mixer"`).
    pub volume_step: u8,
    pub invert: bool,
    pub show_hud: bool,
    pub exclusive_grab: bool,
    pub autostart: bool,

    pub dial_rotate: Action,
    pub dial_press: Action,

    /// Ring light of the D100N; None until it is changed in the app.
    pub light: Option<Light>,

    /// Asignación por botón físico (claves kebab-case: "top-left", …).
    pub buttons: HashMap<ButtonId, ControlBinding>,

    /// Overrides del mapa físico, p. ej. "top-left" = "Ctrl+X".
    /// Úsalos con la salida de `evtest` si el firmware difiere.
    pub keymap: HashMap<ButtonId, String>,

    /// Perfiles por aplicación; manda el de la ventana activa.
    /// BTreeMap para que [profiles.*] salga siempre en el mismo orden.
    pub profiles: BTreeMap<String, Profile>,
    /// Perfil impuesto por la ventana activa. No se guarda en el fichero.
    #[serde(skip)]
    pub active_profile: Option<String>,
}

/// Asignaciones propias de una aplicación concreta; lo que falta es global.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub dial_rotate: Option<Action>,
    pub dial_press: Option<Action>,
    pub buttons: HashMap<ButtonId, ControlBinding>,
}

impl Profile {
    fn set(&mut self, slot: Slot, action: Option<Action>) {
        match slot {
            Slot::DialRotate => self.dial_rotate = action,
            Slot::DialPress => self.dial_press = action,
            Slot::Button(id, gesture) => {
                self.buttons.entry(id).or_default().set(gesture, action);
                self.buttons.retain(|_, binding| binding.count() > 0);
            }
        }
    }

    /// How many actions differ from the global ones.
    pub fn changes(&self) -> usize {
        let dial = [&self.dial_rotate, &self.dial_press];
        dial.into_iter().flatten().count()
            + self
                .buttons
                .values()
                .map(ControlBinding::count)
                .sum::<usize>()
    }
}

fn pop_default() -> ControlBinding {
    ControlBinding::new(Action::PlayPause)
}

impl Default for Config {
    fn default() -> Self {
        let mut buttons = HashMap::new();
        buttons.insert(ButtonId::TopLeft, ControlBinding::new(Action::Undo));
        buttons.insert(ButtonId::TopCenter, ControlBinding::new(Action::PlayPause));
        buttons.insert(ButtonId::TopRight, ControlBinding::new(Action::Redo));
        buttons.insert(ButtonId::SideLeftUpper, ControlBinding::new(Action::Copy));
        buttons.insert(ButtonId::SideLeftLower, ControlBinding::new(Action::Paste));
        buttons.insert(
            ButtonId::SideRightUpper,
            ControlBinding::new(Action::Screenshot),
        );
        buttons.insert(ButtonId::SideRightLower, ControlBinding::new(Action::Lock));
        buttons.insert(ButtonId::Pop, pop_default());
        Self {
            model: Model::default(),
            sensitivity: 5,
            volume_mode: VolumeMode::Keys,
            volume_step: 3,
            invert: false,
            show_hud: true,
            exclusive_grab: true,
            autostart: false,
            dial_rotate: Action::Volume,
            dial_press: Action::Mute,
            light: None,
            buttons,
            keymap: HashMap::new(),
            profiles: BTreeMap::new(),
            active_profile: None,
        }
    }
}

impl Config {
    /// Action set for a control: the global one, or the one of `app` if it has its own.
    pub fn own_action(&self, app: Option<&str>, slot: Slot) -> Option<&Action> {
        let Some(app) = app else {
            return match slot {
                Slot::DialRotate => Some(&self.dial_rotate),
                Slot::DialPress => Some(&self.dial_press),
                Slot::Button(id, gesture) => self.buttons.get(&id)?.get(gesture),
            };
        };
        let profile = self.profiles.get(app)?;
        match slot {
            Slot::DialRotate => profile.dial_rotate.as_ref(),
            Slot::DialPress => profile.dial_press.as_ref(),
            Slot::Button(id, gesture) => profile.buttons.get(&id)?.get(gesture),
        }
    }

    /// Action a control has in `app`, falling back to the global one.
    pub fn action_in(&self, app: Option<&str>, slot: Slot) -> Action {
        self.own_action(app, slot)
            .or_else(|| self.own_action(None, slot))
            .cloned()
            .unwrap_or(Action::None)
    }

    /// Action a control has right now, in the application in front.
    pub fn action_for(&self, slot: Slot) -> Action {
        self.action_in(self.active_profile.as_deref(), slot)
    }

    pub fn set_action(&mut self, app: Option<&str>, slot: Slot, action: Action) {
        let Some(app) = app else {
            match slot {
                Slot::DialRotate => self.dial_rotate = action,
                Slot::DialPress => self.dial_press = action,
                Slot::Button(id, gesture) => {
                    self.buttons
                        .entry(id)
                        .or_default()
                        .set(gesture, Some(action));
                }
            }
            return;
        };
        self.profiles
            .entry(app.to_string())
            .or_default()
            .set(slot, Some(action));
    }

    /// Makes a control of `app` follow the global action again.
    pub fn reset_action(&mut self, app: &str, slot: Slot) {
        if let Some(profile) = self.profiles.get_mut(app) {
            profile.set(slot, None);
        }
    }

    /// Fija la aplicación activa; las que no tienen perfil usan el global.
    pub fn set_active_app(&mut self, app: Option<String>) {
        self.active_profile = app.filter(|app| self.profiles.contains_key(app));
    }
}

pub fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("ulanzi-dial").join("config.toml")
}

impl Config {
    pub fn load() -> Self {
        let path = config_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<Config>(&text) {
                Ok(mut cfg) => {
                    // Files saved before the D100N was supported lack its button.
                    cfg.buttons.entry(ButtonId::Pop).or_insert_with(pop_default);
                    return cfg;
                }
                Err(e) => {
                    // Conserva el fichero roto antes de que el siguiente
                    // save lo pise: sin esto, un TOML corrupto acababa
                    // sustituido por valores por defecto sin aviso.
                    let bak = path.with_extension("toml.bak");
                    match std::fs::copy(&path, &bak) {
                        Ok(_) => tracing::warn!(
                            "config.toml inválido ({e}); copia en config.toml.bak; usando valores por defecto"
                        ),
                        Err(_) => {
                            tracing::warn!("config.toml inválido ({e}); usando valores por defecto")
                        }
                    }
                }
            },
            Err(_) => tracing::info!("sin config.toml; usando valores por defecto"),
        }
        Config::default()
    }

    pub fn save(&self) {
        let path = config_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = match toml::to_string_pretty(self) {
            Ok(text) => text,
            Err(e) => {
                tracing::warn!("no se pudo serializar la config: {e}");
                return;
            }
        };
        // Escritura atómica: temporal con 0600 (los comandos personalizados
        // pueden contener tokens) y rename encima del destino. Un crash a
        // mitad ya no puede dejar un TOML a medias.
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let tmp = path.with_extension("toml.tmp");
        let written = std::fs::OpenOptions::new()
            .mode(0o600)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)
            .and_then(|mut file| file.write_all(text.as_bytes()));
        match written {
            Ok(()) => {
                if let Err(e) = std::fs::rename(&tmp, &path) {
                    tracing::warn!("no se pudo reemplazar config.toml: {e}");
                    let _ = std::fs::remove_file(&tmp);
                }
            }
            Err(e) => {
                tracing::warn!("no se pudo guardar config.toml: {e}");
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }

    /// KeyMap por defecto con los overrides del config aplicados.
    pub fn keymap(&self) -> KeyMap {
        let mut map = KeyMap::default();
        for (id, combo_str) in &self.keymap {
            if let Some(combo) = parse_combo(combo_str) {
                if let Some(entry) = map.buttons.iter_mut().find(|(b, _)| b == id) {
                    entry.1 = combo;
                }
            } else {
                tracing::warn!("keymap: combo '{combo_str}' no reconocido para {id:?}");
            }
        }
        map
    }
}

// --- Serialización de Action como cadena plana en TOML ---
// Las variantes sin payload se guardan como "volume"; con payload como tabla.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_roundtrips_through_toml() {
        let cfg = Config::default();
        let text = toml::to_string_pretty(&cfg).expect("serialize");
        let back: Config = toml::from_str(&text).expect("deserialize");
        assert_eq!(back.sensitivity, 5);
        assert_eq!(back.buttons.len(), 8);
        assert_eq!(back.buttons[&ButtonId::TopLeft].press, Some(Action::Undo));
    }

    #[test]
    fn parses_minimal_toml_with_defaults() {
        let text = r#"
            sensitivity = 8
            invert = true
        "#;
        let cfg: Config = toml::from_str(text).expect("parse");
        assert_eq!(cfg.sensitivity, 8);
        assert!(cfg.invert);
        assert_eq!(cfg.buttons.len(), 8); // default rellenado
        assert_eq!(cfg.volume_mode, VolumeMode::Keys);
    }

    #[test]
    fn parses_volume_mode() {
        let cfg: Config = toml::from_str("volume_mode = \"mixer\"").expect("parse");
        assert_eq!(cfg.volume_mode, VolumeMode::Mixer);
        let cfg: Config = toml::from_str("volume_mode = \"keys\"").expect("parse");
        assert_eq!(cfg.volume_mode, VolumeMode::Keys);
    }

    #[test]
    fn keymap_override_applies() {
        let mut cfg = Config::default();
        cfg.keymap.insert(ButtonId::TopLeft, "Ctrl+Q".into());
        let map = cfg.keymap();
        let combo = map
            .buttons
            .iter()
            .find(|(b, _)| *b == ButtonId::TopLeft)
            .unwrap();
        assert_eq!(combo.1.key, evdev::Key::KEY_Q);
        assert!(combo.1.ctrl);
    }

    #[test]
    fn command_and_chord_roundtrip_through_toml() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct Wrapper {
            press: Action,
        }
        let w: Wrapper = toml::from_str("press = { command = \"notify-send hola\" }").unwrap();
        assert_eq!(w.press, Action::Command("notify-send hola".into()));
        let back: Wrapper = toml::from_str(&toml::to_string(&w).unwrap()).unwrap();
        assert_eq!(back.press, Action::Command("notify-send hola".into()));
        let c: Wrapper = toml::from_str("press = { chord = \"Ctrl+Z\" }").unwrap();
        assert_eq!(c.press, Action::Chord("Ctrl+Z".into()));
    }

    const TURN: Slot = Slot::DialRotate;
    const POP: Slot = Slot::Button(ButtonId::Pop, Gesture::Press);
    const POP_LONG: Slot = Slot::Button(ButtonId::Pop, Gesture::LongPress);

    #[test]
    fn profile_overrides_and_falls_back() {
        let mut cfg = Config::default();
        cfg.set_action(Some("gimp"), TURN, Action::Zoom);
        cfg.set_action(Some("gimp"), POP_LONG, Action::Undo);
        assert_eq!(cfg.action_for(TURN), Action::Volume, "gimp is not in front");

        cfg.set_active_app(Some("gimp".into()));
        assert_eq!(cfg.action_for(TURN), Action::Zoom);
        assert_eq!(cfg.action_for(POP_LONG), Action::Undo);
        assert_eq!(cfg.action_for(POP), Action::PlayPause);
        assert_eq!(cfg.action_for(Slot::DialPress), Action::Mute);

        cfg.set_action(None, POP, Action::Copy);
        assert_eq!(cfg.action_for(POP), Action::Copy, "follows the global one");
        assert_eq!(cfg.action_in(None, TURN), Action::Volume);

        cfg.set_active_app(Some("without-profile".into()));
        assert_eq!(cfg.action_for(TURN), Action::Volume);
    }

    #[test]
    fn reset_action_follows_the_global_one_again() {
        let mut cfg = Config::default();
        cfg.set_action(Some("gimp"), TURN, Action::Zoom);
        // "None" is an action of its own, not a missing one.
        cfg.set_action(Some("gimp"), POP, Action::None);
        assert_eq!(cfg.profiles["gimp"].changes(), 2);
        assert_eq!(cfg.action_in(Some("gimp"), POP), Action::None);

        cfg.reset_action("gimp", TURN);
        cfg.reset_action("gimp", POP);
        assert_eq!(cfg.action_in(Some("gimp"), POP), Action::PlayPause);
        assert_eq!(cfg.profiles["gimp"].changes(), 0);
        assert!(cfg.profiles["gimp"].buttons.is_empty());
    }

    #[test]
    fn profiles_roundtrip_and_older_files_load() {
        let mut cfg: Config = toml::from_str(
            "pinned_profile = \"gimp\"\n[buttons.Pop]\npress = \"undo\"\n[profiles.gimp.buttons.Pop]\npress = \"redo\"",
        )
        .unwrap();
        assert_eq!(cfg.action_for(POP), Action::Undo);
        assert_eq!(cfg.action_for(POP_LONG), Action::None);

        let command = Action::Command("true".into());
        cfg.set_action(Some("gimp"), TURN, Action::Zoom);
        cfg.set_action(Some("gimp"), Slot::DialPress, command.clone());
        cfg.set_action(Some("gimp"), POP_LONG, Action::Super);
        cfg.profiles.insert("empty".into(), Profile::default());
        let back: Config = toml::from_str(&toml::to_string_pretty(&cfg).unwrap()).unwrap();
        let gimp = Some("gimp");
        assert_eq!(back.action_in(gimp, TURN), Action::Zoom);
        assert_eq!(back.action_in(gimp, Slot::DialPress), command);
        assert_eq!(back.action_in(gimp, POP), Action::Redo);
        assert_eq!(back.action_in(gimp, POP_LONG), Action::Super);
        assert!(back.profiles.contains_key("empty"));
    }

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn temp_config_dir(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ulanzi-dial-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ulanzi-dial")).unwrap();
        dir
    }

    #[test]
    fn save_writes_atomically_with_private_permissions() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = temp_config_dir("save");
        std::env::set_var("XDG_CONFIG_HOME", &dir);
        let cfg = Config {
            autostart: true,
            ..Default::default()
        };
        cfg.save();

        let path = dir.join("ulanzi-dial/config.toml");
        assert!(path.exists());
        assert!(!dir.join("ulanzi-dial/config.toml.tmp").exists());
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(Config::load().autostart);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_keeps_a_backup_of_a_corrupt_file() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = temp_config_dir("corrupt");
        std::env::set_var("XDG_CONFIG_HOME", &dir);
        std::fs::write(dir.join("ulanzi-dial/config.toml"), "esto no es toml [[[ ").unwrap();

        let cfg = Config::load();
        assert!(!cfg.autostart, "cae a valores por defecto");
        assert!(dir.join("ulanzi-dial/config.toml.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
