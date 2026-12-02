//! WinLight: Spotlight para Windows con material Liquid Glass.
//!
//!   winlight                       queda en segundo plano; Alt+Espacio abre la búsqueda
//!   winlight --show                además abre la búsqueda al iniciar
//!   winlight --snapshot a.png --query "code" [--pattern] [--dark|--light]
//!                                  modo de prueba: dibuja una búsqueda, guarda el PNG y sale

// sin consola en la versión final
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod apps;
mod icons;
mod log;
mod files;
mod providers;
mod search;
mod textfield;
mod tray;
mod ui;

fn main() {
    // sin consola, un fallo no se vería: queda en el registro
    std::panic::set_hook(Box::new(|info| log::log(format!("FALLO: {info}"))));
    if let Err(e) = app::run(app::Options::parse()) {
        log::log(format!("error: {e}"));
        std::process::exit(1);
    }
}
