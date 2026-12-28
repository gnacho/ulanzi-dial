[English](README.md) | Español

# Ulanzi Dial

Configurador GTK4 + libadwaita (Rust) para el **Ulanzi Dial D100H** y el
**Ulanzi/JOBY Dial Mini D100N** en Linux.

<p align="center">
  <img src="assets/device-d100h.svg" width="260" alt="Ulanzi Dial D100H">
  <img src="assets/device-d100n.svg" width="260" alt="Dial Mini D100N">
</p>

## Qué hace

- Lee el dial por **evdev** (el canal HID del kernel; el servicio GATT `0x1971`
  no es un canal de eventos en tiempo real — ver AetherSDR #3232).
- **Captura exclusiva** (`EVIOCGRAB`): las teclas multimedia que emite el
  firmware no se filtran a otras aplicaciones.
- Todos los controles son asignables, cada uno con su propia acción: la rueda
  (giro y pulsación) y los botones, 7 en el D100H (3 superiores + 2 por lado) y
  1 en el D100N.
- Perfiles por aplicación en GNOME y control de la luz del anillo del D100N.
- Acciones vía **uinput** (teclado/ratón virtual): volumen, brillo, scroll,
  zoom, pistas, reproducir/pausar, silenciar, deshacer/rehacer, copiar/pegar,
  captura, bloqueo, Super, atajos y comandos personalizados.
- HUD en pantalla al girar (ventana flotante; ver limitación Wayland abajo).
- Sigue funcionando al cerrar la ventana; ábrela de nuevo desde el lanzador o
  elige Salir en el menú para detenerla. `--background` la arranca oculta, que
  es lo que hace "Arrancar al iniciar sesión".
- Config en `~/.config/ulanzi-dial/config.toml` (TOML legible, sin GSettings).

## Instalar en Debian y Ubuntu

Descarga el `.deb` de la
[página de versiones](https://github.com/gnacho/ulanzi-dial/releases) e
instálalo (Debian 13, Ubuntu 24.04 o posterior, amd64):

```bash
sudo apt install ./ulanzi-dial_*_amd64.deb
```

Incluye la entrada de menú, las traducciones, las reglas udev y la extensión de
GNOME para los perfiles por aplicación, que hay que activar aparte.

## Compilar y ejecutar

Dependencias de sistema (Rust 1.85 o posterior; Ubuntu 24.04 trae uno más
antiguo, usa ahí [rustup](https://rustup.rs)):

```bash
# Fedora
sudo dnf install gtk4-devel libadwaita-devel gettext rust cargo

# Debian/Ubuntu
sudo apt install libgtk-4-dev libadwaita-1-dev gettext cargo
```

```bash
cargo run --release
```

## Instalar en el sistema (opcional)

```bash
install -Dm755 target/release/ulanzi-dial ~/.local/bin/ulanzi-dial
```

Traducciones, que se buscan en `share/locale` junto al directorio `bin`:

```bash
for po in po/*.po; do
  dir=~/.local/share/locale/$(basename "$po" .po)/LC_MESSAGES
  mkdir -p "$dir" && msgfmt -o "$dir/ulanzi-dial.mo" "$po"
done
```

Entrada de menú e iconos, uno por modelo:

```bash
install -Dm644 packaging/dev.ulanzi.dial.desktop -t ~/.local/share/applications
icons=~/.local/share/icons/hicolor/scalable/apps
install -Dm644 assets/device-d100n.svg $icons/dev.ulanzi.dial.svg
install -Dm644 assets/device-d100h.svg $icons/dev.ulanzi.dial.d100h.svg
```

Esta entrada de menú siempre muestra el D100N. Para el D100H, pon en ella
`Icon=dev.ulanzi.dial.d100h`; solo la del `.deb` sigue al dial conectado.

## Permisos (necesario para evdev + uinput)

Sin permisos, la app no puede abrir `/dev/input/event*` ni escribir en
`/dev/uinput`.

Si tu usuario ya está en el grupo `input` y `/dev/uinput` es `root:input 660`,
no hay que hacer nada: comprueba con `id` y `ls -l /dev/uinput`. La luz del
D100N por USB sí necesita su regla.

En caso contrario, instala las reglas udev incluidas:

```bash
sudo install -m644 udev/70-dial-mini.rules /etc/udev/rules.d/
sudo install -m644 udev/99-ulanzi-dial.rules /etc/udev/rules.d/70-ulanzi-dial.rules
sudo udevadm control --reload-rules && sudo udevadm trigger
```

Cierra sesión y vuelve a entrar (o reinicia) para que surtan efecto.

El `.deb` ya las incluye. Borra estas copias si te pasas a él: las de `/etc`
tienen prioridad y ocultarían cambios posteriores.

## Mapa de teclas del D100H

El mapa por defecto está medido en un D100H real (capturando evdev en
exclusiva, 27-Oct-2026):

| Control | Código que emite |
|---|---|
| Rueda a la derecha | `KEY_VOLUMEUP` |
| Rueda a la izquierda | `KEY_VOLUMEDOWN` |
| Pulsar la rueda | `KEY_MUTE` |
| Superior izquierdo | `KEY_PREVIOUSSONG` |
| Superior central | `KEY_PLAYPAUSE` |
| Superior derecho | `KEY_NEXTSONG` |
| Lateral izquierdo arriba | `Ctrl+V` |
| Lateral izquierdo abajo | `Ctrl+C` |
| Lateral derecho arriba | `Ctrl+Y` |
| Lateral derecho abajo | `Ctrl+Z` |

Tres particularidades de este firmware, medidas con el aparato en la mano:

- Suelta Ctrl antes que la letra del combo (el decoder resuelve la liberación
  por la tecla, no por el estado de Ctrl).
- No informa de una pulsación mantenida en la rueda: manda pulsación y
  liberación seguidas, así que no existe la pulsación larga.
- Mientras un botón está pulsado no emite giros: la rueda y los botones no se
  pueden combinar, así que cada uno tiene una sola acción.

### D100N (Dial Mini)

La pestaña Dispositivo cambia según el modelo conectado. El D100N emite los
mismos códigos de rueda y `KEY_LEFTMETA` en su botón rojo, por Bluetooth y por
USB. Su regla udev es `udev/70-dial-mini.rules`.

La luz de su anillo puede estar apagada, fija, respirando o parpadeando, con
brillo ajustable (pestaña General). Por Bluetooth no necesita más permisos; por
USB, la regla udev. Respirar y parpadear solo duran mientras la app está en
marcha.

El botón rojo admite tres acciones: pulsación, doble pulsación y pulsación
larga. La pulsación solo se retrasa si alguna de las otras dos está asignada.

Con el dial conectado puedes comprobar el mapa en tu unidad. Cierra antes la
app con Salir, porque captura el dial:

```bash
evtest   # elige el teclado "Ulanzi Dial" o "Dial Mini"
```

Si tu unidad difiere, edita `~/.config/ulanzi-dial/config.toml`:

```toml
[keymap]
TopLeft = "Ctrl+X"
TopCenter = "Ctrl+B"
# botones: TopLeft, TopCenter, TopRight,
#          SideLeftUpper, SideLeftLower, SideRightUpper, SideRightLower,
#          Pop (el botón rojo del D100N)
```

## Volumen

Por defecto la rueda manda las teclas de volumen del sistema, así que se ve el OSD nativo del escritorio y el salto es el que tenga configurado (6% en GNOME, ajustable con `gsettings set org.gnome.settings-daemon.plugins.media-keys volume-step 3`).

Si prefieres un salto propio y no te importa perder el OSD del escritorio, el dial puede hablar directamente con PipeWire (`wpctl`) o PulseAudio (`pactl`) y aplicar el salto que le digas:

```toml
volume_mode = "mixer"   # "keys" (por defecto) o "mixer"
volume_step = 3         # puntos de volumen por muesca, solo en modo mixer
sensitivity = 5         # solo afecta a scroll, scroll horizontal y zoom
```

En modo `mixer` el HUD de la app muestra el volumen real que devuelve el mezclador, no un contador interno. Con `keys` el HUD no se muestra para el volumen porque el OSD del escritorio ya lo hace. La sensibilidad no multiplica el volumen ni el cambio de pista: era lo que hacía que una muesca saltara 30 puntos.

## Perfiles por aplicación

Cada aplicación puede tener sus propias acciones para los botones y la rueda (girar y pulsar). Se aplican mientras esa aplicación está en primer plano.

En la pestaña General, «Añadir aplicación» muestra las aplicaciones instaladas, primero las últimas que has usado. Al añadir una se abre en la pestaña Dispositivo, donde el menú de arriba a la derecha elige de quién son las acciones que cambias. Las que no toques siguen las globales, y la × junto a una acción cambiada la devuelve a la global.

Para que la app sepa qué ventana está activa hace falta una extensión de GNOME Shell, porque GNOME no permite a un programa normal consultarlo (la API de introspección de Mutter responde `AccessDenied` y Mutter no implementa `wlr-foreign-toplevel-management`):

```bash
mkdir -p ~/.local/share/gnome-shell/extensions/ulanzi-dial-focus@gnacho
cp gnome-extension/metadata.json gnome-extension/extension.js \
   ~/.local/share/gnome-shell/extensions/ulanzi-dial-focus@gnacho/
# actívala en la app Extensiones, o:
gnome-extensions enable ulanzi-dial-focus@gnacho
```

La extensión publica el identificador de la aplicación enfocada en el bus `dev.ulanzi.Dial.Focus`. Tras instalarla hay que cerrar y abrir sesión: en Wayland no se puede recargar GNOME Shell en caliente. Si la extensión no está o está desactivada, la app funciona igual y se queda en el perfil global, sin errores.

## Comandos personalizados

Cualquier botón, o la pulsación de la rueda, puede ejecutar un comando de
shell. En la app, elige "Ejecutar comando…" en el menú de acción del control y
escríbelo: se ejecuta con `sh` cada vez que pulses el control.

En `config.toml` esa asignación se guarda como tabla:

```toml
[buttons.SideRightUpper]
press = { command = "gnome-calculator" }
```

Los atajos de teclado grabados se guardan igual:

```toml
[buttons.TopLeft]
press = { chord = "Ctrl+Shift+T" }
```

## Traducciones

La interfaz sigue el idioma del sistema. El idioma de origen es el inglés y las
traducciones están en `po/`.

- Idioma nuevo: `msginit -l <idioma> -i po/ulanzi-dial.pot -o po/<idioma>.po`,
  tradúcelo y ejecuta `cargo run`: la compilación procesa cada `po/*.po`.
- Tras cambiar textos en el código: `po/update.sh`.
- Para probar un idioma: `LANGUAGE=es cargo run`.

## Publicar una versión

Cambia `version` en `Cargo.toml` y sube una etiqueta igual, p. ej. `v0.1.0`: la
CI compila el `.deb`, lo instala en Ubuntu 24.04 y Debian 13 y publica la
versión. `packaging/build-deb.sh` genera el mismo paquete en local, en `dist/`.

## Estructura

```
src/
  main.rs            entrada (adw::Application)
  i18n.rs            configuración de gettext
  config.rs          config.toml: carga/guardado, perfiles, keymap overrides
  backend/
    keymap.rs        códigos físicos → identidad lógica (testeado)
    decoder.rs       eventos crudos → gestos semánticos (testeado)
    gesture.rs       pulsación, pulsación larga y doble (testeado)
    device.rs        evdev: detección, grab exclusivo, hotplug, batería
    light.rs         luz del anillo del D100N, por hidraw o Bluetooth (testeado)
    focus.rs         escucha D-Bus de la ventana activa (extensión de GNOME)
    actions.rs       ejecutor uinput + opciones de la UI (testeado)
  ui/
    mod.rs           ventana, ViewSwitcher, banner, toasts, cableado
    device_page.rs   pestaña Dispositivo (estado + mapa)
    control_map.rs   mapa de controles (dibujo + líneas + tarjetas)
    general_page.rs  pestaña General (rueda, luz, comportamiento, aplicaciones)
    light_group.rs   ajustes de la luz en la pestaña General
    apps.rs          aplicaciones instaladas y cuál es la de cada ventana
    app_dialog.rs    diálogo para añadir una aplicación
    chord_dialog.rs  diálogo de captura de atajos de teclado
    hud.rs           indicador en pantalla
    menu_entry.rs    icono del menú según el dial conectado
po/                  traducciones (gettext)
assets/              imágenes e iconos de los diales
gnome-extension/     extensión que publica la ventana activa
udev/                reglas udev para acceder a los diales
packaging/           paquete .deb, entrada de menú
```

## Limitaciones conocidas / hoja de ruta

- **Wayland**: el HUD es una ventana pequeña normal (sin `gtk4-layer-shell` no
  hay overlay real). Migrar el HUD a layer-shell es el primer candidato de
  mejora.
- **Perfiles por aplicación**: necesitan la extensión de GNOME (ver arriba),
  porque GNOME no expone la ventana activa a programas normales.
- **Ventana de tamaño fijo** (1020×760): el mapa usa geometría fija en v1.
- **Batería**: se lee de BlueZ por Bluetooth; por USB no se muestra. En el D100H
  recurre al nodo `ABS_MISC` hermano (rango 0-255).
- UI en gtk4-rs imperativo; estructura pensada para migrar a **relm4**.

## Seguridad

Informa de las vulnerabilidades en privado desde la pestaña Security
([informar de una vulnerabilidad](https://github.com/gnacho/ulanzi-dial/security/advisories/new))
en lugar de abrir una incidencia pública. Consulta [SECURITY.md](SECURITY.md).

## Créditos

- Análisis del protocolo y mapa de teclas: AetherSDR #3232.
