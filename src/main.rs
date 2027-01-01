//! Ulanzi Dial — configurador GTK4/libadwaita para el D100H.

mod backend;
mod config;
mod i18n;
mod ui;

use adw::prelude::*;
use libadwaita as adw;

const APP_ID: &str = "dev.ulanzi.dial";

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "ulanzi_dial=info".into()),
        )
        .init();

    i18n::init();

    // El .desktop de ~/.config/autostart arranca con --hidden: al iniciar
    // sesión queremos el lector del dial, no una ventana en la cara. Los
    // argumentos se consumen aquí y GTK arranca sin ninguno, porque aborta
    // con los que no conoce.
    let hidden = std::env::args().any(|a| a == "--hidden");

    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(move |app| ui::build_ui(app, !hidden));
    app.run_with_args::<&str>(&[]);
}
