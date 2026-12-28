//! Translations through gettext. English is the source language.

use std::path::{Path, PathBuf};

use gettextrs::{bind_textdomain_codeset, bindtextdomain, setlocale, textdomain, LocaleCategory};

pub use gettextrs::gettext;

const DOMAIN: &str = "ulanzi-dial";

pub fn init() {
    // SAFETY: called first thing in main, before any other thread exists.
    unsafe { setlocale(LocaleCategory::LcAll, "") };
    let bound = bindtextdomain(DOMAIN, locale_dir())
        .and_then(|_| bind_textdomain_codeset(DOMAIN, "UTF-8"))
        .and_then(|_| textdomain(DOMAIN));
    if let Err(e) = bound {
        tracing::warn!("translations unavailable: {e}");
    }
}

/// `<prefix>/share/locale` when installed as `<prefix>/bin/ulanzi-dial`,
/// otherwise the catalogues compiled by `build.rs`.
fn locale_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.parent()?.join("share/locale")))
        .filter(|dir| has_catalogue(dir))
        .unwrap_or_else(|| PathBuf::from(env!("BUILD_LOCALE_DIR")))
}

fn has_catalogue(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| e.path().join("LC_MESSAGES/ulanzi-dial.mo").exists())
    })
}

/// Marks a string for extraction where it can't be translated yet (statics).
pub const fn gettext_noop(msgid: &'static str) -> &'static str {
    msgid
}

/// Translates and then fills in `{name}` placeholders.
pub fn gettext_f(msgid: &str, args: &[(&str, &str)]) -> String {
    args.iter().fold(gettext(msgid), |text, (name, value)| {
        text.replace(&format!("{{{name}}}"), value)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_filled() {
        assert_eq!(
            gettext_f("{a} → {b}", &[("a", "Wheel"), ("b", "Volume")]),
            "Wheel → Volume"
        );
    }
}
