[English](README.md) | [Español](README.es.md)

# Ulanzi Dial

GTK4 + libadwaita (Rust) configurator for the **Ulanzi Dial D100H** and
**Ulanzi/JOBY Dial Mini D100N** on Linux.

<p align="center">
  <img src="assets/device-d100h.svg" width="260" alt="Ulanzi Dial D100H">
  <img src="assets/device-d100n.svg" width="260" alt="Dial Mini D100N">
</p>

## What it does

- Reads the dial through **evdev** (the kernel HID channel; the `0x1971` GATT
  service is not a real-time event channel, see AetherSDR #3232).
- **Exclusive grab** (`EVIOCGRAB`): the multimedia keys the firmware emits do
  not leak to other applications.
- Every control is assignable, each with its own action: the wheel (turn and
  press) and the buttons, 7 on the D100H (3 on top + 2 per side) and 1 on the
  D100N.
- Per-application profiles on GNOME, and control of the D100N's ring light.
- Actions go through **uinput** (virtual keyboard/mouse): volume, brightness,
  scroll, zoom, tracks, play/pause, mute, undo/redo, copy/paste, screenshot,
  lock, Super, shortcuts and custom commands.
- On-screen HUD when turning (floating window; see the Wayland limitation
  below).
- Keeps running when you close the window; launch it again to reopen it, or
  choose Quit in the menu to stop it. `--background` starts it hidden, which is
  what "Start at login" does.
- Config at `~/.config/ulanzi-dial/config.toml` (readable TOML, no GSettings).

## Install on Debian and Ubuntu

Download the `.deb` from the
[releases page](https://github.com/gnacho/ulanzi-dial/releases) and install it
(Debian 13, Ubuntu 24.04 or newer, amd64):

```bash
sudo apt install ./ulanzi-dial_*_amd64.deb
```

It includes the menu entry, the translations, the udev rules and the GNOME
extension for per-application profiles, which you still have to enable.

## Build and run

System dependencies (Rust 1.85 or newer; Ubuntu 24.04 packages an older one, use
[rustup](https://rustup.rs) there):

```bash
# Fedora
sudo dnf install gtk4-devel libadwaita-devel gettext rust cargo

# Debian/Ubuntu
sudo apt install libgtk-4-dev libadwaita-1-dev gettext cargo
```

```bash
cargo run --release
```

## System install (optional)

```bash
install -Dm755 target/release/ulanzi-dial ~/.local/bin/ulanzi-dial
```

Translations, looked up in `share/locale` next to the `bin` directory:

```bash
for po in po/*.po; do
  dir=~/.local/share/locale/$(basename "$po" .po)/LC_MESSAGES
  mkdir -p "$dir" && msgfmt -o "$dir/ulanzi-dial.mo" "$po"
done
```

Menu entry and icons, one per model:

```bash
install -Dm644 packaging/dev.ulanzi.dial.desktop -t ~/.local/share/applications
icons=~/.local/share/icons/hicolor/scalable/apps
install -Dm644 assets/device-d100n.svg $icons/dev.ulanzi.dial.svg
install -Dm644 assets/device-d100h.svg $icons/dev.ulanzi.dial.d100h.svg
```

This menu entry always shows the D100N. For the D100H, set
`Icon=dev.ulanzi.dial.d100h` in it; only the one from the `.deb` follows the
connected dial.

## Permissions (required for evdev + uinput)

Without permissions the app cannot open `/dev/input/event*` nor write to
`/dev/uinput`.

If your user is already in the `input` group and `/dev/uinput` is
`root:input 660`, there is nothing to do: check with `id` and
`ls -l /dev/uinput`. The D100N's ring light over USB does need its rule.

Otherwise, install the included udev rules:

```bash
sudo install -m644 udev/70-dial-mini.rules /etc/udev/rules.d/
sudo install -m644 udev/99-ulanzi-dial.rules /etc/udev/rules.d/70-ulanzi-dial.rules
sudo udevadm control --reload-rules && sudo udevadm trigger
```

Log out and back in (or reboot) for them to take effect.

The `.deb` already includes them. Remove these copies if you switch to it: the
ones in `/etc` take precedence and would hide later changes.

## D100H key map

The default map was measured on a real D100H (capturing evdev exclusively,
2026-10-27):

| Control | Code it emits |
|---|---|
| Wheel right | `KEY_VOLUMEUP` |
| Wheel left | `KEY_VOLUMEDOWN` |
| Wheel press | `KEY_MUTE` |
| Top left | `KEY_PREVIOUSSONG` |
| Top center | `KEY_PLAYPAUSE` |
| Top right | `KEY_NEXTSONG` |
| Left side upper | `Ctrl+V` |
| Left side lower | `Ctrl+C` |
| Right side upper | `Ctrl+Y` |
| Right side lower | `Ctrl+Z` |

Three quirks of this firmware, measured with the device in hand:

- It releases Ctrl before the letter of the combo (the decoder resolves the
  release by the key, not by the Ctrl state).
- It does not report a held press on the wheel: it sends press and release
  back to back, so there is no long press.
- While a button is held the wheel emits nothing: wheel and buttons cannot be
  combined, so each one has a single action.

### D100N (Dial Mini)

The Device tab switches to the connected model. The D100N emits the same wheel
codes and `KEY_LEFTMETA` for its red button, over Bluetooth and over USB. Its
udev rule is `udev/70-dial-mini.rules`.

Its ring light can be off, steady, breathing or blinking, with adjustable
brightness (General tab). Over Bluetooth that needs no extra permissions; over
USB, the udev rule. Breathing and blinking only last while the app is running.

The red button takes three actions: press, double press and long press. A press
is only delayed when one of the other two is assigned.

With the dial connected you can check the map on your unit. Quit the app first,
because it captures the dial:

```bash
evtest   # pick the "Ulanzi Dial" or "Dial Mini" keyboard
```

If your unit differs, edit `~/.config/ulanzi-dial/config.toml`:

```toml
[keymap]
TopLeft = "Ctrl+X"
TopCenter = "Ctrl+B"
# buttons: TopLeft, TopCenter, TopRight,
#          SideLeftUpper, SideLeftLower, SideRightUpper, SideRightLower,
#          Pop (the red button of the D100N)
```

## Volume

By default the wheel sends the system volume keys, so the desktop's native OSD
shows up and the step is whatever your desktop uses (6% on GNOME, adjustable
with `gsettings set org.gnome.settings-daemon.plugins.media-keys volume-step 3`).

If you prefer your own step and do not mind losing the desktop OSD, the dial
can talk to PipeWire (`wpctl`) or PulseAudio (`pactl`) directly and apply the
step you choose:

```toml
volume_mode = "mixer"   # "keys" (default) or "mixer"
volume_step = 3         # volume points per detent, mixer mode only
sensitivity = 5         # only affects scroll, horizontal scroll and zoom
```

In `mixer` mode the app's HUD shows the real volume returned by the mixer, not
an internal counter. With `keys` the HUD does not show for volume because the
desktop OSD already does it. Sensitivity never multiplies volume or track
changes: that was what made a single detent jump 30 points.

## Per-application profiles

Each application can have its own actions for the buttons and the wheel (turn
and press). They apply while that application is in front.

In the General tab, "Add application" lists the installed applications, the
ones you used last first. Adding one opens it in the Device tab, where the menu at the top
right chooses whose actions you are changing. Actions you do not touch keep
following the global ones, and the × next to a changed one makes it global again.

For the app to know which window is focused it needs a GNOME Shell extension,
because GNOME does not let a regular program query it (Mutter's introspection
API answers `AccessDenied` and Mutter does not implement
`wlr-foreign-toplevel-management`):

```bash
mkdir -p ~/.local/share/gnome-shell/extensions/ulanzi-dial-focus@gnacho
cp gnome-extension/metadata.json gnome-extension/extension.js \
   ~/.local/share/gnome-shell/extensions/ulanzi-dial-focus@gnacho/
# enable it in the Extensions app, or:
gnome-extensions enable ulanzi-dial-focus@gnacho
```

The extension publishes the focused application id on the
`dev.ulanzi.Dial.Focus` bus. After installing it you must log out and back in:
on Wayland GNOME Shell cannot be reloaded live. If the extension is missing or
disabled, the app works the same and stays on the global profile, with no
errors.

## Custom commands

Any button, or pressing the wheel, can run a shell command. In the app, pick
"Run command…" in the control's action menu and type it: the command runs
through `sh` every time you press the control.

In `config.toml` the same binding is stored as a table:

```toml
[buttons.SideRightUpper]
press = { command = "gnome-calculator" }
```

Recorded keyboard shortcuts are stored the same way:

```toml
[buttons.TopLeft]
press = { chord = "Ctrl+Shift+T" }
```

## Translations

The interface follows the system language. English is the source language and
translations live in `po/`.

- New language: `msginit -l <lang> -i po/ulanzi-dial.pot -o po/<lang>.po`,
  translate it and run `cargo run`: the build compiles every `po/*.po`.
- After changing strings in the code: `po/update.sh`.
- To try a language: `LANGUAGE=es cargo run`.

## Releasing

Set `version` in `Cargo.toml` and push a matching tag, e.g. `v0.1.0`: CI builds
the `.deb`, installs it on Ubuntu 24.04 and Debian 13, and publishes the
release. `packaging/build-deb.sh` builds the same package locally into `dist/`.

## Layout

```
src/
  main.rs            entry point (adw::Application)
  i18n.rs            gettext setup
  config.rs          config.toml: load/save, per-app profiles, keymap overrides
  backend/
    keymap.rs        physical codes to logical identity (tested)
    decoder.rs       raw events to semantic gestures (tested)
    gesture.rs       press, long press and double press (tested)
    device.rs        evdev: detection, exclusive grab, hotplug, battery
    light.rs         D100N ring light, over hidraw or Bluetooth (tested)
    focus.rs         D-Bus listener for the focused window (GNOME extension)
    actions.rs       uinput executor + UI options (tested)
  ui/
    mod.rs           window, ViewSwitcher, banner, toasts, wiring
    device_page.rs   Device tab (status + map)
    control_map.rs   control map (drawing + leader lines + cards)
    general_page.rs  General tab (wheel, light, behaviour, applications)
    light_group.rs   ring light settings in the General tab
    apps.rs          installed applications, matched to their windows
    app_dialog.rs    dialog to add an application
    chord_dialog.rs  keyboard shortcut recorder dialog
    hud.rs           on-screen indicator
    menu_entry.rs    menu icon matching the connected dial
po/                  translations (gettext)
assets/              dial pictures and icons
gnome-extension/     extension publishing the focused window
udev/                udev rules for access to the dials
packaging/           .deb package, menu entry
```

## Known limitations / roadmap

- **Wayland**: the HUD is a small regular window (no `gtk4-layer-shell`, so no
  real overlay). Moving the HUD to layer-shell is the first improvement
  candidate.
- **Per-application profiles**: they need the GNOME extension (see above),
  because GNOME does not expose the focused window to regular programs.
- **Fixed-size window** (1020x760): the map uses fixed geometry in v1.
- **Battery**: read from BlueZ over Bluetooth; not shown over USB. On the D100H
  it falls back to the sibling `ABS_MISC` node (0-255 range).
- UI in imperative gtk4-rs; structure meant to migrate to **relm4**.

## Security

Please report vulnerabilities privately through the Security tab
([report a vulnerability](https://github.com/gnacho/ulanzi-dial/security/advisories/new))
instead of opening a public issue. See [SECURITY.md](SECURITY.md).

## Credits

- Protocol analysis and key map: AetherSDR #3232.
