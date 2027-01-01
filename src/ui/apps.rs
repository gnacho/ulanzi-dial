//! Installed applications, and which one a window reported by the GNOME
//! extension belongs to.

use std::collections::HashMap;

use gtk4::gio;
use gtk4::prelude::*;

/// Stands for the actions used where no application has its own.
pub const GLOBAL_ICON: &str = "preferences-desktop-apps-symbolic";

#[derive(Clone)]
pub struct App {
    pub name: String,
    pub icon: gio::Icon,
}

/// What identifies a menu entry, in lowercase.
struct Entry {
    id: String,
    class: Option<String>,
    executable: Option<String>,
    /// Hidden entries (URL handlers…) repeat the class of the real one.
    shown: bool,
}

pub struct Apps {
    by_id: HashMap<String, App>,
    aliases: HashMap<String, String>,
    shown: Vec<String>,
}

impl Apps {
    pub fn load() -> Self {
        let mut by_id = HashMap::new();
        let mut entries = Vec::new();
        for info in gio::AppInfo::all() {
            let Some(id) = info.id() else {
                continue;
            };
            let id = id.trim_end_matches(".desktop").to_lowercase();
            entries.push(Entry {
                id: id.clone(),
                class: info
                    .downcast_ref::<gio::DesktopAppInfo>()
                    .and_then(|desktop| desktop.startup_wm_class())
                    .map(|class| class.to_lowercase()),
                // Not `executable()`: it crashes on entries without a command.
                executable: info.commandline().and_then(|command| {
                    let program = command.to_str()?.split_whitespace().next()?;
                    let name = program.trim_matches('"').rsplit('/').next()?;
                    Some(name.to_lowercase())
                }),
                shown: info.should_show(),
            });
            by_id.insert(
                id,
                App {
                    name: info.display_name().to_string(),
                    icon: info.icon().unwrap_or_else(generic_icon),
                },
            );
        }
        entries.sort_by(|a, b| a.id.cmp(&b.id));
        let aliases = aliases(&entries);

        let mut shown: Vec<String> = entries
            .into_iter()
            .filter(|entry| entry.shown && entry.id != crate::APP_ID)
            .map(|entry| entry.id)
            .collect();
        shown.sort_by_key(|id| by_id[id].name.to_lowercase());
        Self {
            by_id,
            aliases,
            shown,
        }
    }

    /// Id of the application a window belongs to, or the reported one if it
    /// matches none.
    pub fn resolve(&self, reported: &str) -> String {
        match self.aliases.get(reported) {
            Some(id) => id.clone(),
            None => reported.to_string(),
        }
    }

    /// Applications without a menu entry are shown by their id.
    pub fn get(&self, id: &str) -> App {
        self.by_id
            .get(&self.resolve(id))
            .cloned()
            .unwrap_or_else(|| App {
                name: id.to_string(),
                icon: generic_icon(),
            })
    }

    /// Ids of the applications in the menu, sorted by name.
    pub fn shown(&self) -> &[String] {
        &self.shown
    }
}

/// Names a window may report, each with the id of its application. The surest
/// ones win; the last two only count when a single application has them.
fn aliases(entries: &[Entry]) -> HashMap<String, String> {
    let mut found: HashMap<String, String> = entries
        .iter()
        .map(|entry| (entry.id.clone(), entry.id.clone()))
        .collect();
    let shown = || entries.iter().filter(|entry| entry.shown);
    for entry in shown() {
        if let Some(class) = &entry.class {
            found
                .entry(class.clone())
                .or_insert_with(|| entry.id.clone());
        }
    }

    let guesses: [fn(&Entry) -> Option<String>; 2] = [
        |entry| entry.executable.clone(),
        |entry| entry.id.rsplit('.').next().map(str::to_string),
    ];
    for guess in guesses {
        let mut owners: HashMap<String, Vec<&str>> = HashMap::new();
        for entry in shown() {
            if let Some(alias) = guess(entry) {
                owners.entry(alias).or_default().push(&entry.id);
            }
        }
        for (alias, ids) in owners {
            if let [id] = ids[..] {
                found.entry(alias).or_insert_with(|| id.to_string());
            }
        }
    }
    found
}

fn generic_icon() -> gio::Icon {
    gio::ThemedIcon::new("application-x-executable-symbolic").upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, class: &str, executable: &str, shown: bool) -> Entry {
        let text = |s: &str| (!s.is_empty()).then(|| s.to_string());
        Entry {
            id: id.to_string(),
            class: text(class),
            executable: text(executable),
            shown,
        }
    }

    #[test]
    fn windows_are_matched_to_their_application() {
        let found = aliases(&[
            entry("com.microsoft.vscode", "code", "code", true),
            entry("com.microsoft.vscode.urlhandler", "code", "code", false),
            entry("org.gimp.gimp", "", "flatpak", true),
            entry("org.inkscape.inkscape", "", "flatpak", true),
            entry("sublime_text", "", "sublime", true),
        ]);
        assert_eq!(found["code"], "com.microsoft.vscode");
        assert_eq!(
            found["com.microsoft.vscode.urlhandler"],
            "com.microsoft.vscode.urlhandler"
        );
        assert_eq!(found["gimp"], "org.gimp.gimp");
        assert_eq!(found["sublime"], "sublime_text");
        assert!(!found.contains_key("flatpak"), "shared by two applications");
    }

    #[test]
    fn an_id_wins_over_the_class_of_another_application() {
        let found = aliases(&[
            entry("editor", "", "", true),
            entry("other", "editor", "editor", true),
        ]);
        assert_eq!(found["editor"], "editor");
    }
}
