//! Solo para pruebas (compilaciones de depuración): si existe la variable de entorno
//! QW_SCREENSHOT guarda una captura de la ventana y cierra el programa.

#[cfg(debug_assertions)]
pub struct Shot {
    path: Option<std::path::PathBuf>,
    requested: bool,
}

#[cfg(debug_assertions)]
impl Shot {
    pub fn from_env() -> Self {
        Self { path: std::env::var_os("QW_SCREENSHOT").map(Into::into), requested: false }
    }

    pub fn drive(&mut self, ctx: &eframe::egui::Context) {
        use eframe::egui::ViewportCommand;
        let Some(path) = self.path.clone() else { return };
        let delay: f64 = std::env::var("QW_SHOT_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(2.0);
        if !self.requested && ctx.input(|i| i.time) > delay {
            self.requested = true;
            let c = ctx.clone();
            ctx.request_screenshot(move |image| {
                let _ = image::save_buffer(&path, image.as_raw(), image.width() as u32, image.height() as u32, image::ColorType::Rgba8);
                c.send_viewport_cmd(ViewportCommand::Close);
                c.request_repaint();
            });
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
    }
}

#[cfg(not(debug_assertions))]
pub struct Shot;

#[cfg(not(debug_assertions))]
impl Shot {
    pub fn from_env() -> Self {
        Shot
    }
    pub fn drive(&mut self, _ctx: &eframe::egui::Context) {}
}
