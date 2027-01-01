#!/bin/sh
# Regenerates the template and merges new strings into every translation.
set -e
cd "$(dirname "$0")/.."
# xgettext only parses Rust from gettext 0.24 on; C is close enough here.
find src -name '*.rs' ! -name i18n.rs | LC_ALL=C sort | xgettext --files-from=- --language=C \
    --from-code=UTF-8 --keyword --keyword=gettext --keyword=gettext_f \
    --keyword=gettext_noop --package-name=ulanzi-dial --sort-by-file \
    --add-location=file -o po/ulanzi-dial.pot
for po in po/*.po; do
    msgmerge --quiet --update --backup=none --add-location=file "$po" po/ulanzi-dial.pot
done
