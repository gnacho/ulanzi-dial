//! Icon of the menu entry, matching the dial in use.
//!
//! On Wayland GNOME takes the icon of an application from its menu entry. The
//! installed one shows the D100N; for the D100H a personal copy overrides it.

use std::path::Path;

use gtk4::glib;

use crate::backend::keymap::Model;

/// Tells our copy from an entry the user made.
const MARK: &str = "X-UlanziDial-Generated=true";

pub fn icon(model: Model) -> &'static str {
    match model {
        Model::D100H => "dev.ulanzi.dial.d100h",
        Model::D100N => "dev.ulanzi.dial",
    }
}

/// Brings the copy up to date with the installed entry, if there is a copy.
pub fn refresh(model: Model) {
    if personal().exists() {
        update(model);
    }
}

pub fn update(model: Model) {
    let installed = glib::system_data_dirs()
        .into_iter()
        .map(|dir| dir.join(entry()))
        .find_map(|path| std::fs::read_to_string(path).ok());
    if let Some(installed) = installed {
        if let Err(e) = sync(&installed, &personal(), model) {
            tracing::warn!("no se pudo cambiar el icono del menú: {e}");
        }
    }
}

fn entry() -> String {
    format!("applications/{}.desktop", crate::APP_ID)
}

fn personal() -> std::path::PathBuf {
    glib::user_data_dir().join(entry())
}

fn sync(installed: &str, personal: &Path, model: Model) -> std::io::Result<()> {
    let current = std::fs::read_to_string(personal).ok();
    if current.as_ref().is_some_and(|text| !text.contains(MARK)) {
        return Ok(());
    }
    if model == Model::D100N {
        return match current {
            Some(_) => std::fs::remove_file(personal),
            None => Ok(()),
        };
    }
    let copy = copy_of(installed, icon(model));
    if current.as_ref() == Some(&copy) {
        return Ok(());
    }
    if let Some(dir) = personal.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(personal, copy)
}

fn copy_of(installed: &str, icon: &str) -> String {
    installed
        .lines()
        .map(|line| match line {
            // TryExec hides the copy once the application is uninstalled.
            "[Desktop Entry]" => format!("{line}\n{MARK}\nTryExec=ulanzi-dial\n"),
            _ if line.starts_with("Icon=") => format!("Icon={icon}\n"),
            _ => format!("{line}\n"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTALLED: &str = include_str!("../../packaging/dev.ulanzi.dial.desktop");

    #[test]
    fn the_copy_follows_the_model_and_the_installed_entry() {
        let dir = std::env::temp_dir().join(format!("ulanzi-entry-test-{}", std::process::id()));
        let file = dir.join("applications/dev.ulanzi.dial.desktop");
        let read = || std::fs::read_to_string(&file).unwrap();

        sync(INSTALLED, &file, Model::D100N).unwrap();
        assert!(!file.exists());

        sync(INSTALLED, &file, Model::D100H).unwrap();
        assert!(read().contains("\nIcon=dev.ulanzi.dial.d100h\n"));
        assert!(read().contains("\nExec=ulanzi-dial\n"));
        assert!(read().contains("\nTryExec=ulanzi-dial\n"));

        let newer = format!("{INSTALLED}Keywords=dial;\n");
        sync(&newer, &file, Model::D100H).unwrap();
        assert!(read().contains("Keywords=dial;"));

        sync(INSTALLED, &file, Model::D100N).unwrap();
        assert!(!file.exists());

        std::fs::write(&file, INSTALLED).unwrap();
        sync(INSTALLED, &file, Model::D100H).unwrap();
        sync(INSTALLED, &file, Model::D100N).unwrap();
        assert_eq!(read(), INSTALLED, "an entry of the user is left alone");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
