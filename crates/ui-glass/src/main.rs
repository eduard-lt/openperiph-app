//! The redesigned OpenPeriph window, drawn with rust-glass.
//!
//! Work in progress. This first step is the mouse page: a rail of devices, a
//! header with the profile menu, tabs, and the Buttons tab where you click a
//! button on the mouse picture and pick what it does. It runs on demo data
//! and writes nothing to devices yet.
//!
//! - `openperiph-glass`: the window.
//! - `openperiph-glass --import FILE`: opens the import dialog for a Synapse
//!   export (`.synapse4`). Dropping the file on the window does the same.
//! - `openperiph-glass --shot DIR [--import FILE]`: renders the main states
//!   to PNG without a window and exits.

mod model;
mod synapse;
mod ui;

use rust_glass::prelude::*;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let mut app = ui::Window::new();
    if let Some(path) = arg("--import") {
        app.open_import(std::path::Path::new(&path));
    }
    if let Some(dir) = arg("--shot") {
        return ui::shots(app, &dir);
    }
    let options = Options {
        title: "OpenPeriph".into(),
        size: (1280.0, 800.0),
        min_size: (980.0, 640.0),
        title_bar_follows_theme: true,
        ..Default::default()
    };
    run(options, app)
}
