//! Ulanzi Dial — configurador GTK4/libadwaita para el D100H.

mod backend;
mod config;
mod i18n;
mod ui;

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk4::{gio, glib};
use libadwaita as adw;

const APP_ID: &str = "dev.ulanzi.dial";
const BACKGROUND_OPTION: &str = "background";

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "ulanzi_dial=info".into()),
        )
        .init();

    i18n::init();

    let app = adw::Application::builder().application_id(APP_ID).build();
    app.add_main_option(
        BACKGROUND_OPTION,
        glib::Char::from(0),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        &i18n::gettext("Start without showing the window"),
        None,
    );

    let background = Rc::new(Cell::new(false));
    {
        let background = background.clone();
        app.connect_handle_local_options(move |app, options| {
            if options.contains(BACKGROUND_OPTION) {
                // Already running: leave its window as it is.
                if app.register(None::<&gio::Cancellable>).is_ok() && app.is_remote() {
                    return 0;
                }
                background.set(true);
            }
            -1 // carry on with the normal startup
        });
    }
    // Only the first activation can be silent; later ones ask for the window.
    app.connect_activate(move |app| ui::activate(app, background.take()));
    app.run();
}
