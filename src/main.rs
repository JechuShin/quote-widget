#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod core;
mod manager;
mod model;
mod platform;
mod rotator;
mod shot;
mod store;
mod theme;
#[cfg(all(windows, feature = "tray"))]
mod tray;
mod widget;

use model::now_ms;
use store::{data_dir, hold_instance_lock, touch, Store};

fn run_widget(store: Store) -> eframe::Result {
    // una sola copia: si ya está abierto, solo lo traemos a la pantalla
    if !hold_instance_lock(&store.signal_file("widget.lock")) {
        touch(&store.signal_file("widget.poke"));
        return Ok(());
    }
    let core = core::Core::new(store.clone(), now_ms());
    // si el .exe cambió de carpeta, el arranque con Windows debe apuntar a la ubicación actual
    if core.data.settings.start_with_windows && platform::autostart_enabled() {
        let _ = platform::set_autostart(true);
    }
    let options = eframe::NativeOptions {
        viewport: widget::initial_viewport(&core),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "Quote Widget",
        options,
        Box::new(move |cc| Ok(Box::new(widget::WidgetApp::new(cc, core, &store)))),
    )
}

fn run_manager(store: Store) -> eframe::Result {
    // una sola ventana de administración: si ya hay una, la traemos al frente
    if !hold_instance_lock(&store.signal_file("manager.lock")) {
        touch(&store.signal_file("manager.poke"));
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: manager::viewport(),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "Quote Widget · Administrar quotes",
        options,
        Box::new(move |cc| Ok(Box::new(manager::ManagerApp::new(cc, store)))),
    )
}

fn main() -> eframe::Result {
    let store = Store::new(data_dir());
    if std::env::args().any(|a| a == "--manager") {
        run_manager(store)
    } else {
        run_widget(store)
    }
}
