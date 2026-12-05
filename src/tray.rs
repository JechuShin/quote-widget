//! Icono junto al reloj de Windows (bandeja del sistema) con un menú de clic derecho.
//! Solo se compila en Windows y con la característica `tray`.

use std::cell::Cell;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::model::Settings;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrayCmd {
    ToggleVisible,
    Next,
    Prev,
    Pause,
    Manager,
    Recenter,
    AlwaysOnTop,
    Autostart,
    Quit,
}

pub struct Tray {
    _icon: TrayIcon,
    rx: Receiver<TrayCmd>,
    toggle: MenuItem,
    pause: MenuItem,
    top: CheckMenuItem,
    start: CheckMenuItem,
    /// (en pausa, oculto, siempre visible, iniciar con Windows) de la última sincronización
    last: Cell<Option<(bool, bool, bool, bool)>>,
}

fn id_to_cmd(id: &str) -> Option<TrayCmd> {
    Some(match id {
        "toggle" => TrayCmd::ToggleVisible,
        "next" => TrayCmd::Next,
        "prev" => TrayCmd::Prev,
        "pause" => TrayCmd::Pause,
        "manager" => TrayCmd::Manager,
        "recenter" => TrayCmd::Recenter,
        "top" => TrayCmd::AlwaysOnTop,
        "start" => TrayCmd::Autostart,
        "quit" => TrayCmd::Quit,
        _ => return None,
    })
}

fn load_icon() -> Option<Icon> {
    let img = image::load_from_memory_with_format(include_bytes!("../assets/icon.png"), image::ImageFormat::Png).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Icon::from_rgba(rgba.into_raw(), w, h).ok()
}

impl Tray {
    /// Crea el icono. Devuelve `None` si Windows no lo permite (el widget sigue funcionando igual).
    pub fn new(ctx: &egui::Context, settings: &Settings) -> Option<Self> {
        let toggle = MenuItem::with_id("toggle", "Ocultar widget", true, None);
        let next = MenuItem::with_id("next", "Siguiente quote", true, None);
        let prev = MenuItem::with_id("prev", "Quote anterior", true, None);
        let pause = MenuItem::with_id("pause", "Pausar rotación", true, None);
        let manager = MenuItem::with_id("manager", "Administrar quotes…", true, None);
        let recenter = MenuItem::with_id("recenter", "Traer widget a la pantalla", true, None);
        let top = CheckMenuItem::with_id("top", "Siempre visible", true, settings.always_on_top, None);
        let start = CheckMenuItem::with_id("start", "Iniciar con Windows", true, settings.start_with_windows, None);
        let quit = MenuItem::with_id("quit", "Salir", true, None);
        let sep = || PredefinedMenuItem::separator();

        let menu = Menu::new();
        menu.append_items(&[
            &manager,
            &sep(),
            &toggle,
            &next,
            &prev,
            &pause,
            &sep(),
            &recenter,
            &top,
            &start,
            &sep(),
            &quit,
        ])
        .ok()?;

        let mut builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("Quote Widget");
        if let Some(icon) = load_icon() {
            builder = builder.with_icon(icon);
        }
        let icon = builder.build().ok()?;

        // los eventos llegan desde el bucle de mensajes de Windows: los pasamos a un canal
        // y despertamos a egui (sin esto el widget dormiría hasta el siguiente cambio de quote)
        let (tx, rx) = channel::<TrayCmd>();
        {
            let (tx, ctx) = (tx.clone(), ctx.clone());
            MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
                if let Some(cmd) = id_to_cmd(e.id.as_ref()) {
                    send(&tx, &ctx, cmd);
                }
            })));
        }
        {
            let ctx = ctx.clone();
            TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| match e {
                // clic izquierdo (al soltar) o doble clic: mostrar / ocultar
                TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }
                | TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => send(&tx, &ctx, TrayCmd::ToggleVisible),
                _ => {}
            }));
        }

        Some(Self { _icon: icon, rx, toggle, pause, top, start, last: Cell::new(None) })
    }

    /// Órdenes pendientes desde el menú.
    pub fn drain(&self) -> Vec<TrayCmd> {
        self.rx.try_iter().collect()
    }

    /// Mantiene los textos y las marcas del menú al día (solo toca Windows si algo cambió).
    pub fn sync(&self, settings: &Settings, paused: bool, hidden: bool) {
        let now = (paused, hidden, settings.always_on_top, settings.start_with_windows);
        if self.last.get() == Some(now) {
            return;
        }
        self.last.set(Some(now));
        self.pause.set_text(if paused { "Reanudar rotación" } else { "Pausar rotación" });
        self.toggle.set_text(if hidden { "Mostrar widget" } else { "Ocultar widget" });
        self.top.set_checked(settings.always_on_top);
        self.start.set_checked(settings.start_with_windows);
    }
}

fn send(tx: &Sender<TrayCmd>, ctx: &egui::Context, cmd: TrayCmd) {
    let _ = tx.send(cmd);
    ctx.request_repaint();
    if cmd == TrayCmd::Quit {
        // red de seguridad: si por algo la ventana no procesa el cierre, salimos igual
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(2500));
            std::process::exit(0);
        });
    }
}
