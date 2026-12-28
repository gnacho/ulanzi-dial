#!/bin/sh
# Builds dist/ulanzi-dial_<version>_<arch>.deb.
# Needs dpkg-dev and gettext, besides the build dependencies in the README.
set -eu
umask 022
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
arch=$(dpkg --print-architecture)
target=${CARGO_TARGET_DIR:-target}

cargo build --release --locked

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root=$work/root
share=$root/usr/share
extension=$share/gnome-shell/extensions/ulanzi-dial-focus@gnacho

install -Dm755 -s "$target/release/ulanzi-dial" "$root/usr/bin/ulanzi-dial"
install -Dm644 packaging/dev.ulanzi.dial.desktop -t "$share/applications"
install -Dm644 assets/device-d100n.svg "$share/icons/hicolor/scalable/apps/dev.ulanzi.dial.svg"
install -Dm644 assets/device-d100h.svg "$share/icons/hicolor/scalable/apps/dev.ulanzi.dial.d100h.svg"
install -Dm644 gnome-extension/metadata.json gnome-extension/extension.js -t "$extension"
# Both must sort before 73-seat-late.rules, which applies the uaccess tag.
install -Dm644 udev/70-dial-mini.rules -t "$root/usr/lib/udev/rules.d"
install -Dm644 udev/99-ulanzi-dial.rules "$root/usr/lib/udev/rules.d/70-ulanzi-dial.rules"
for po in po/*.po; do
    messages=$share/locale/$(basename "$po" .po)/LC_MESSAGES
    mkdir -p "$messages"
    msgfmt --check -o "$messages/ulanzi-dial.mo" "$po"
done
mkdir -p "$share/doc/ulanzi-dial"
cat > "$share/doc/ulanzi-dial/copyright" <<EOF
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: ulanzi-dial
Source: https://github.com/gnacho/ulanzi-dial

Files: *
Copyright: gnacho and contributors
License: GPL-3.0-or-later
 On Debian systems, the full text is in /usr/share/common-licenses/GPL-3.
EOF

# dpkg-shlibdeps insists on a debian/control in the current directory.
mkdir -p "$work/debian" "$root/DEBIAN"
printf 'Source: ulanzi-dial\n\nPackage: ulanzi-dial\nArchitecture: any\n' > "$work/debian/control"
depends=$(cd "$work" && dpkg-shlibdeps -O root/usr/bin/ulanzi-dial | sed -n 's/^shlibs:Depends=//p')

install -m755 packaging/postinst "$root/DEBIAN/postinst"
cat > "$root/DEBIAN/control" <<EOF
Package: ulanzi-dial
Version: $version
Architecture: $arch
Maintainer: Marko Marković <markomarkovic@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: $depends
Section: utils
Priority: optional
Homepage: https://github.com/gnacho/ulanzi-dial
Description: Configurator for the Ulanzi Dial and Dial Mini
 Assigns actions to the wheel and buttons of the Ulanzi Dial D100H and the
 Ulanzi/JOBY Dial Mini D100N, over Bluetooth or USB: volume, scrolling, zoom,
 media keys, keyboard shortcuts and custom commands.
 .
 Includes the udev rules for access to the dial, and an optional GNOME Shell
 extension for per-application profiles.
EOF

mkdir -p dist
dpkg-deb --root-owner-group --build "$root" "dist/ulanzi-dial_${version}_${arch}.deb"
