#![allow(deprecated)] // Id::new sigue siendo la forma estable de crear ids con nombre

//! Ventana para administrar las quotes y los ajustes. Se abre como un proceso aparte
//! (`quote-widget --manager`): así el widget se mantiene liviano y, al cerrarla,
//! se libera toda su memoria.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, pos2, vec2, Align, Align2, Button, Color32, CornerRadius, Frame, Id, Layout, Margin, Order, RichText,
    ScrollArea, Sense, Slider, Stroke, StrokeKind, TextEdit, Ui,
};

use crate::core::apply_settings;
use crate::model::{clean_quote, now_ms, Data, Mode, Settings, Size};
use crate::platform;
use crate::store::{export_json, parse_import, spawn_watcher, Signals, Store};
use crate::theme;

const PRESETS: [(u64, &str); 7] =
    [(10, "10 s"), (60, "1 min"), (300, "5 min"), (1800, "30 min"), (3600, "1 h"), (21600, "6 h"), (86400, "1 día")];
const UNITS: [(u64, &str); 4] = [(1, "segundos"), (60, "minutos"), (3600, "horas"), (86400, "días")];

enum Act {
    Show(String),
    Edit(String),
    Delete(String),
}

pub struct ManagerApp {
    store: Store,
    pub data: Data,
    signals: Option<Arc<Signals>>,

    // formulario
    pub editing: Option<String>,
    pub f_text: String,
    pub f_author: String,
    search: String,

    // ajustes
    title_text: String,
    interval_text: String,
    interval_unit: u64,
    last_opacity_write: Instant,

    // importar
    paste_text: String,
    show_paste: bool,
    pub import: Option<Vec<(String, String)>>,

    // avisos
    pub toast: Option<(String, bool, Instant)>,
    confirm_delete: Option<(String, Instant)>,
    flash: Option<(String, Instant)>,
    scroll_to: Option<String>,

    shot: crate::shot::Shot,
}

// ───────────────────────── lógica (sin ventana) ─────────────────────────

impl ManagerApp {
    pub fn with_store(store: Store) -> Self {
        let data = store.load();
        let (n, unit) = split_interval(data.settings.interval_sec);
        Self {
            store,
            title_text: data.settings.title.clone(),
            interval_text: n.to_string(),
            interval_unit: unit,
            data,
            signals: None,
            editing: None,
            f_text: String::new(),
            f_author: String::new(),
            search: String::new(),
            last_opacity_write: Instant::now(),
            paste_text: String::new(),
            show_paste: false,
            import: None,
            toast: None,
            confirm_delete: None,
            flash: None,
            scroll_to: None,
            shot: crate::shot::Shot::from_env(),
        }
    }

    /// Solo para pruebas visuales (compilaciones de depuración): QW_DEMO=edit|import|toast|error|search
    #[cfg(debug_assertions)]
    fn demo(&mut self) {
        match std::env::var("QW_DEMO").as_deref() {
            Ok("edit") => {
                if let Some(id) = self.data.quotes.get(1).map(|q| q.id.clone()) {
                    self.begin_edit(&id);
                }
            }
            Ok("import") => self.begin_import("Hola mundo | Ana\n\"Otra frase\" - Pedro\nSin autor", "x.txt"),
            Ok("toast") => self.notify("Quote agregada", false),
            Ok("error") => self.notify("Escribe la quote primero.", true),
            Ok("search") => self.search = "steve".into(),
            _ => {}
        }
    }

    pub fn new(cc: &eframe::CreationContext<'_>, store: Store) -> Self {
        theme::setup(&cc.egui_ctx);
        let mut app = Self::with_store(store.clone());
        #[cfg(debug_assertions)]
        app.demo();
        app.signals = Some(spawn_watcher(store.clone(), store.signal_file("manager.poke"), cc.egui_ctx.clone()));
        app
    }

    fn mutate(&mut self, f: impl FnOnce(&mut Data)) {
        self.data = self.store.update(f);
    }

    pub fn notify(&mut self, msg: impl Into<String>, err: bool) {
        self.toast = Some((msg.into(), err, Instant::now() + Duration::from_millis(3400)));
    }

    pub fn reload(&mut self) {
        self.data = self.store.load();
        if let Some(id) = &self.editing {
            if self.data.find(id).is_none() {
                self.cancel_edit();
            }
        }
    }

    pub fn begin_edit(&mut self, id: &str) {
        if let Some(q) = self.data.find(id) {
            self.f_text = q.text.clone();
            self.f_author = q.author.clone();
            self.editing = Some(id.to_string());
        }
    }

    pub fn cancel_edit(&mut self) {
        self.editing = None;
        self.f_text.clear();
        self.f_author.clear();
    }

    pub fn save_form(&mut self) {
        if clean_quote(&self.f_text, &self.f_author).is_none() {
            self.notify("Escribe la quote primero.", true);
            return;
        }
        let (text, author) = (self.f_text.clone(), self.f_author.clone());
        if let Some(id) = self.editing.clone() {
            let mut ok = false;
            self.mutate(|d| ok = d.update_quote(&id, &text, &author));
            if ok {
                self.flash = Some((id, Instant::now() + Duration::from_millis(1400)));
                self.cancel_edit();
                self.notify("Quote actualizada", false);
            } else {
                self.notify("Esa quote ya no existe.", true);
                self.cancel_edit();
            }
        } else {
            let mut new_id = None;
            self.mutate(|d| new_id = d.add_quote(&text, &author));
            if let Some(id) = new_id {
                self.flash = Some((id.clone(), Instant::now() + Duration::from_millis(1400)));
                self.scroll_to = Some(id);
                self.f_text.clear();
                self.f_author.clear();
                self.notify("Quote agregada", false);
            }
        }
    }

    pub fn delete(&mut self, id: &str) {
        let id = id.to_string();
        self.mutate(|d| {
            d.remove_quote(&id);
        });
        if self.editing.as_deref() == Some(id.as_str()) {
            self.cancel_edit();
        }
    }

    /// "Mostrar ahora": el widget lo adopta al notar el cambio.
    pub fn show_now(&mut self, id: &str) {
        let (id, now) = (id.to_string(), now_ms());
        self.mutate(|d| {
            if d.find(&id).is_some() {
                d.state.current_id = Some(id.clone());
                d.state.last_change_at = now;
            }
        });
    }

    pub fn set_settings(&mut self, change: impl FnOnce(&mut Settings)) {
        let now = now_ms();
        self.mutate(|d| apply_settings(d, now, change));
    }

    /// Lee número + unidad y los aplica (mínimo 5 segundos).
    pub fn commit_interval(&mut self) {
        let n: u64 = self.interval_text.trim().parse().unwrap_or(0);
        let sec = n.saturating_mul(self.interval_unit);
        if n == 0 {
            self.sync_interval_fields();
            return;
        }
        if sec < crate::model::MIN_INTERVAL {
            self.notify("El mínimo es 5 segundos.", true);
            self.sync_interval_fields();
            return;
        }
        self.set_settings(|s| s.interval_sec = sec);
    }

    fn sync_interval_fields(&mut self) {
        let (n, unit) = split_interval(self.data.settings.interval_sec);
        self.interval_text = n.to_string();
        self.interval_unit = unit;
    }

    /// Prepara la importación (la persona elige después: agregar o reemplazar).
    pub fn begin_import(&mut self, raw: &str, name: &str) {
        match parse_import(raw, name) {
            Ok(list) if !list.is_empty() => self.import = Some(list),
            Ok(_) => self.notify("No encontré quotes en ese texto.", true),
            Err(e) => self.notify(e, true),
        }
    }

    pub fn apply_import(&mut self, replace: bool) {
        let Some(list) = self.import.take() else { return };
        let n = list.len();
        self.mutate(|d| {
            if replace {
                d.quotes.clear();
                d.state.current_id = None;
            }
            for (t, a) in &list {
                d.add_quote(t, a);
            }
        });
        self.paste_text.clear();
        self.notify(if replace { format!("Se reemplazaron las quotes por {n} importadas") } else { format!("Se importaron {n} quotes") }, false);
    }

    /// Guarda un .json con todas las quotes en la carpeta `dir` y devuelve la ruta.
    pub fn export_to(&mut self, dir: &std::path::Path) -> Result<PathBuf, String> {
        let _ = std::fs::create_dir_all(dir);
        let mut path = dir.join("Quote Widget - quotes.json");
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("Quote Widget - quotes ({n}).json"));
            n += 1;
        }
        std::fs::write(&path, export_json(&self.data.quotes)).map_err(|e| e.to_string())?;
        Ok(path)
    }

    fn export(&mut self) {
        let dir = dirs::document_dir().unwrap_or_else(|| self.store.dir().to_path_buf());
        match self.export_to(&dir) {
            Ok(path) => {
                self.notify(format!("Se exportaron {} quotes a Documentos", self.data.quotes.len()), false);
                if let Some(parent) = path.parent() {
                    platform::open_folder(parent);
                }
            }
            Err(e) => self.notify(format!("No pude guardar el archivo: {e}"), true),
        }
    }

    fn set_autostart(&mut self, on: bool) {
        match platform::set_autostart(on) {
            Ok(()) => self.set_settings(|s| s.start_with_windows = on),
            Err(e) => self.notify(format!("No pude cambiar el inicio con Windows: {e}"), true),
        }
    }

    fn next_info(&self) -> String {
        if self.data.state.paused {
            return "Rotación en pausa".into();
        }
        if self.data.quotes.is_empty() {
            return String::new();
        }
        let due = self.data.state.last_change_at.min(now_ms()) + self.data.settings.interval_sec * 1000;
        format!("Siguiente cambio en {}", fmt_duration(due.saturating_sub(now_ms()) / 1000))
    }
}

pub fn split_interval(sec: u64) -> (u64, u64) {
    for unit in [86400, 3600, 60] {
        if sec % unit == 0 {
            return (sec / unit, unit);
        }
    }
    (sec, 1)
}

pub fn fmt_duration(s: u64) -> String {
    if s < 60 {
        return format!("{s} s");
    }
    let m = s / 60;
    if m < 60 {
        return format!("{m} min");
    }
    let h = m / 60;
    if h < 24 {
        return if m % 60 > 0 { format!("{h} h {} min", m % 60) } else { format!("{h} h") };
    }
    let d = h / 24;
    if h % 24 > 0 { format!("{d} d {} h", h % 24) } else { format!("{d} d") }
}

fn norm(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'Á' | 'À' | 'Ä' => 'a',
            'é' | 'è' | 'ë' | 'É' | 'È' | 'Ë' => 'e',
            'í' | 'ì' | 'ï' | 'Í' | 'Ì' | 'Ï' => 'i',
            'ó' | 'ò' | 'ö' | 'Ó' | 'Ò' | 'Ö' => 'o',
            'ú' | 'ù' | 'ü' | 'Ú' | 'Ù' | 'Ü' => 'u',
            'ñ' | 'Ñ' => 'n',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

// ───────────────────────── piezas de interfaz ─────────────────────────

fn panel_frame() -> Frame {
    Frame::new()
        .fill(theme::PANEL)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(16))
}

fn section_title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text.to_uppercase()).size(11.0).color(theme::MUTED).extra_letter_spacing(1.4));
}

fn field_label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(11.0).color(Color32::from_rgb(0xcf, 0xcf, 0xcf)));
}

fn primary_button(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add(
        Button::new(RichText::new(text).color(Color32::from_rgb(0x11, 0x11, 0x11)))
            .fill(theme::FG)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(0.0, 32.0)),
    )
}

fn plain_button(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add(Button::new(text).corner_radius(CornerRadius::same(8)).min_size(vec2(0.0, 32.0)))
}

fn chip(ui: &mut Ui, text: &str, on: bool) -> egui::Response {
    ui.add(
        Button::new(RichText::new(text).size(10.0).color(if on { Color32::from_rgb(0x0e, 0x0e, 0x0e) } else { theme::MUTED }))
            .fill(if on { theme::ACCENT } else { Color32::TRANSPARENT })
            .stroke(Stroke::new(1.0, if on { theme::ACCENT } else { theme::BORDER }))
            .corner_radius(CornerRadius::same(99))
            .min_size(vec2(0.0, 22.0)),
    )
}

/// Botones tipo pestaña (p. ej. Aleatorio / En orden). Devuelve la opción elegida.
fn segmented<T: PartialEq + Copy>(ui: &mut Ui, current: T, options: &[(T, &str)]) -> Option<T> {
    let mut picked = None;
    Frame::new()
        .fill(theme::FIELD)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let w = (ui.available_width() - 3.0 * (options.len() as f32 - 1.0)) / options.len() as f32;
            ui.horizontal(|ui| {
                for (value, label) in options {
                    let on = *value == current;
                    let b = Button::new(RichText::new(*label).size(12.0).color(if on { Color32::WHITE } else { theme::MUTED }))
                        .fill(if on { Color32::from_rgb(0x3a, 0x3a, 0x3a) } else { Color32::TRANSPARENT })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(6))
                        .min_size(vec2(w, 28.0));
                    if ui.add(b).clicked() {
                        picked = Some(*value);
                    }
                }
            });
        });
    picked
}

/// Interruptor tipo "switch". Devuelve `true` si lo cambiaron.
fn toggle(ui: &mut Ui, on: &mut bool, label: &str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let (rect, resp) = ui.allocate_exact_size(vec2(34.0, 20.0), Sense::click());
        let how = ui.ctx().animate_bool_with_time(resp.id, *on, 0.12);
        let track = Color32::from_rgb(0x33, 0x33, 0x33).lerp_to_gamma(theme::ACCENT, how);
        let knob = Color32::from_rgb(0xbb, 0xbb, 0xbb).lerp_to_gamma(Color32::from_rgb(0x0e, 0x0e, 0x0e), how);
        ui.painter().rect_filled(rect, CornerRadius::same(10), track);
        ui.painter().circle_filled(pos2(rect.left() + 10.0 + 14.0 * how, rect.center().y), 7.0, knob);
        let lab = ui.add(egui::Label::new(RichText::new(label).size(12.0)).wrap().sense(Sense::click()));
        if resp.clicked() || lab.clicked() {
            *on = !*on;
            changed = true;
        }
    });
    changed
}

#[derive(Clone, Copy)]
enum Ico {
    Play,
    Pencil,
    Trash,
}

fn icon_button(ui: &mut Ui, kind: Ico, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    let c = rect.center();
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(7), Color32::from_rgb(0x2c, 0x2c, 0x2c));
    }
    let col = if resp.hovered() { Color32::WHITE } else { Color32::from_rgb(0xbd, 0xbd, 0xbd) };
    let st = Stroke::new(1.8, col);
    let p = ui.painter();
    match kind {
        Ico::Play => {
            p.add(egui::Shape::convex_polygon(vec![pos2(c.x - 4.0, c.y - 6.0), pos2(c.x + 6.0, c.y), pos2(c.x - 4.0, c.y + 6.0)], Color32::TRANSPARENT, st));
        }
        Ico::Pencil => {
            p.line_segment([pos2(c.x - 6.0, c.y + 6.0), pos2(c.x + 5.0, c.y - 5.0)], Stroke::new(2.6, col));
            p.line_segment([pos2(c.x - 6.5, c.y + 6.5), pos2(c.x - 3.0, c.y + 6.5)], st);
        }
        Ico::Trash => {
            p.line_segment([pos2(c.x - 6.0, c.y - 4.0), pos2(c.x + 6.0, c.y - 4.0)], st);
            p.line_segment([pos2(c.x - 2.5, c.y - 4.0), pos2(c.x - 2.5, c.y - 6.5)], st);
            p.line_segment([pos2(c.x + 2.5, c.y - 4.0), pos2(c.x + 2.5, c.y - 6.5)], st);
            p.line_segment([pos2(c.x - 2.5, c.y - 6.5), pos2(c.x + 2.5, c.y - 6.5)], st);
            p.rect_stroke(
                egui::Rect::from_min_max(pos2(c.x - 4.5, c.y - 3.0), pos2(c.x + 4.5, c.y + 6.5)),
                CornerRadius::same(1),
                st,
                StrokeKind::Middle,
            );
        }
    }
    resp.on_hover_text(tip)
}

// ───────────────────────── ventana ─────────────────────────

impl ManagerApp {
    fn side(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Quote Widget").size(20.0));
        let info = self.next_info();
        ui.label(RichText::new(info).size(11.0).color(theme::MUTED));
        ui.add_space(4.0);

        // ── agregar / editar ──
        panel_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_title(ui, if self.editing.is_some() { "Editar quote" } else { "Nueva quote" });
            field_label(ui, "Quote");
            let r1 = ui.add(
                TextEdit::multiline(&mut self.f_text)
                    .desired_rows(4)
                    .desired_width(f32::INFINITY)
                    .char_limit(600)
                    .hint_text("Escribe la frase…"),
            );
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                ui.label(RichText::new(format!("{}/600", self.f_text.chars().count())).size(10.0).color(theme::MUTED));
            });
            field_label(ui, "Autor (opcional)");
            let r2 = ui.add(
                TextEdit::singleline(&mut self.f_author).desired_width(f32::INFINITY).char_limit(80).hint_text("Nombre del autor"),
            );
            let ctrl_enter = ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));
            let enter_in_author = r2.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let mut save = (ctrl_enter && (r1.has_focus() || r2.has_focus())) || enter_in_author;
            ui.horizontal(|ui| {
                let label = if self.editing.is_some() { "Guardar cambios" } else { "Agregar" };
                save |= primary_button(ui, label).clicked();
                if self.editing.is_some() && plain_button(ui, "Cancelar").clicked() {
                    self.cancel_edit();
                }
            });
            ui.label(RichText::new("Ctrl + Enter para guardar").size(10.0).color(theme::MUTED));
            if save {
                self.save_form();
            }
        });

        // ── ajustes ──
        panel_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_title(ui, "Ajustes");

            field_label(ui, "Título del widget");
            let r = ui.add(TextEdit::singleline(&mut self.title_text).desired_width(f32::INFINITY).char_limit(40).hint_text("Quote of the Day"));
            if r.changed() {
                let t = self.title_text.clone();
                self.set_settings(|s| s.title = t);
            } else if !r.has_focus() && self.title_text != self.data.settings.title {
                self.title_text = self.data.settings.title.clone();
            }

            field_label(ui, "Cambiar la quote cada");
            let mut commit = false;
            ui.horizontal(|ui| {
                let r = ui.add(TextEdit::singleline(&mut self.interval_text).desired_width(70.0).char_limit(6));
                self.interval_text.retain(|c| c.is_ascii_digit());
                commit |= r.lost_focus();
                let current = UNITS.iter().find(|(u, _)| *u == self.interval_unit).map_or("segundos", |(_, l)| *l);
                egui::ComboBox::from_id_salt("unit").selected_text(current).width(110.0).show_ui(ui, |ui| {
                    for (u, label) in UNITS {
                        if ui.selectable_value(&mut self.interval_unit, u, label).clicked() {
                            commit = true;
                        }
                    }
                });
            });
            if commit {
                self.commit_interval();
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for (sec, label) in PRESETS {
                    if chip(ui, label, self.data.settings.interval_sec == sec).clicked() {
                        self.set_settings(|s| s.interval_sec = sec);
                        self.sync_interval_fields();
                    }
                }
            });
            // si cambió desde afuera y no se está editando, refrescar los campos
            if !ui.memory(|m| m.focused().is_some()) {
                let (n, u) = split_interval(self.data.settings.interval_sec);
                if self.interval_text != n.to_string() || self.interval_unit != u {
                    self.sync_interval_fields();
                }
            }

            field_label(ui, "Orden");
            if let Some(m) = segmented(ui, self.data.settings.mode, &[(Mode::Random, "Aleatorio"), (Mode::Sequential, "En orden")]) {
                self.set_settings(|s| s.mode = m);
            }

            field_label(ui, "Tamaño del widget");
            if let Some(sz) = segmented(ui, self.data.settings.size, &[(Size::S, "Pequeño"), (Size::M, "Mediano"), (Size::L, "Grande")]) {
                self.set_settings(|s| s.size = sz);
            }

            field_label(ui, "Opacidad");
            let mut pct = (self.data.settings.opacity * 100.0).round();
            let r = ui
                .horizontal(|ui| {
                    ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(80.0);
                    ui.visuals_mut().widgets.inactive.bg_fill = Color32::from_rgb(0x3a, 0x3a, 0x3a);
                    ui.visuals_mut().selection.bg_fill = theme::ACCENT;
                    let r = ui.add(Slider::new(&mut pct, 35.0..=100.0).step_by(5.0).show_value(false).trailing_fill(true));
                    ui.label(RichText::new(format!("{pct:.0}%")).size(12.0).color(theme::MUTED));
                    r
                })
                .inner;
            if r.changed() && (r.drag_stopped() || self.last_opacity_write.elapsed() > Duration::from_millis(120) || !r.dragged()) {
                self.last_opacity_write = Instant::now();
                self.set_settings(|s| s.opacity = pct / 100.0);
            }
            if r.drag_stopped() {
                self.set_settings(|s| s.opacity = pct / 100.0);
            }

            let mut top = self.data.settings.always_on_top;
            if toggle(ui, &mut top, "Siempre visible, encima de todo") {
                self.set_settings(|s| s.always_on_top = top);
            }
            let mut start = self.data.settings.start_with_windows;
            if toggle(ui, &mut start, "Iniciar con Windows") {
                self.set_autostart(start);
            }
        });

        // ── datos ──
        panel_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_title(ui, "Datos");
            ui.horizontal_wrapped(|ui| {
                if plain_button(ui, "Exportar").clicked() {
                    self.export();
                }
                if plain_button(ui, "Copiar todas").clicked() {
                    ui.ctx().copy_text(export_json(&self.data.quotes));
                    self.notify("Quotes copiadas al portapapeles (JSON)", false);
                }
                if plain_button(ui, "Abrir carpeta").clicked() {
                    platform::open_folder(self.store.dir());
                }
            });
            if plain_button(ui, if self.show_paste { "Ocultar importar" } else { "Importar quotes…" }).clicked() {
                self.show_paste = !self.show_paste;
            }
            if self.show_paste {
                ui.add(
                    TextEdit::multiline(&mut self.paste_text)
                        .desired_rows(5)
                        .desired_width(f32::INFINITY)
                        .hint_text("Pega aquí tus quotes, una por línea:\ntexto | autor"),
                );
                if primary_button(ui, "Importar lo pegado").clicked() {
                    let raw = self.paste_text.clone();
                    self.begin_import(&raw, "pegado.txt");
                }
            }
            ui.label(
                RichText::new("También puedes arrastrar un archivo .json o .txt a esta ventana.").size(10.0).color(theme::MUTED),
            );
        });
    }

    fn list(&mut self, ui: &mut Ui) {
        let q = norm(self.search.trim());
        let total = self.data.quotes.len();
        let items: Vec<_> = self
            .data
            .quotes
            .iter()
            .filter(|x| q.is_empty() || norm(&format!("{} {}", x.text, x.author)).contains(&q))
            .cloned()
            .collect();

        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut self.search).desired_width(340.0).hint_text("Buscar quotes…"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let txt = if q.is_empty() {
                    format!("{total} {}", if total == 1 { "quote" } else { "quotes" })
                } else {
                    format!("{} de {total}", items.len())
                };
                ui.label(RichText::new(txt).size(11.0).color(theme::MUTED));
            });
        });
        ui.add_space(6.0);

        if items.is_empty() {
            let msg = if total > 0 {
                format!("Sin resultados para “{}”.", self.search.trim())
            } else {
                "Aún no tienes quotes. Agrega la primera con el formulario de la izquierda.".to_string()
            };
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.label(RichText::new(msg).size(12.0).color(theme::MUTED)));
            return;
        }

        let cur = self.data.state.current_id.clone();
        let mut act: Option<Act> = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            for it in &items {
                let is_cur = cur.as_deref() == Some(it.id.as_str());
                let editing = self.editing.as_deref() == Some(it.id.as_str());
                let flashing = self.flash.as_ref().map_or(false, |(id, _)| *id == it.id);
                let border = if editing {
                    theme::ACCENT
                } else if is_cur {
                    Color32::from_rgb(0x3f, 0x5f, 0x64)
                } else {
                    theme::BORDER
                };
                let fill = if flashing { Color32::from_rgb(0x26, 0x39, 0x3c) } else { theme::PANEL };
                let resp = Frame::new()
                    .fill(fill)
                    .stroke(Stroke::new(1.0, border))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.set_width((ui.available_width() - 118.0).max(120.0));
                                if is_cur {
                                    let (r, _) = ui.allocate_exact_size(vec2(84.0, 17.0), Sense::hover());
                                    ui.painter().rect_filled(r, CornerRadius::same(99), theme::ACCENT);
                                    ui.painter().text(
                                        r.center(),
                                        Align2::CENTER_CENTER,
                                        "EN PANTALLA",
                                        egui::FontId::proportional(9.0),
                                        Color32::from_rgb(0x0e, 0x0e, 0x0e),
                                    );
                                    ui.add_space(2.0);
                                }
                                ui.add(egui::Label::new(RichText::new(format!("\u{201C}{}\u{201D}", it.text)).size(15.0)).wrap());
                                if !it.author.is_empty() {
                                    ui.label(RichText::new(format!("- {}", it.author)).size(11.0).color(theme::MUTED));
                                }
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let confirming = self.confirm_delete.as_ref().map_or(false, |(id, _)| *id == it.id);
                                if confirming {
                                    let b = Button::new(RichText::new("¿Seguro?").size(11.0).color(Color32::WHITE))
                                        .fill(theme::DANGER)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(7))
                                        .min_size(vec2(70.0, 32.0));
                                    if ui.add(b).clicked() {
                                        act = Some(Act::Delete(it.id.clone()));
                                    }
                                } else if icon_button(ui, Ico::Trash, "Eliminar").clicked() {
                                    self.confirm_delete = Some((it.id.clone(), Instant::now() + Duration::from_secs(3)));
                                }
                                if icon_button(ui, Ico::Pencil, "Editar").clicked() {
                                    act = Some(Act::Edit(it.id.clone()));
                                }
                                if icon_button(ui, Ico::Play, "Mostrar ahora en el widget").clicked() {
                                    act = Some(Act::Show(it.id.clone()));
                                }
                            });
                        });
                    });
                if self.scroll_to.as_deref() == Some(it.id.as_str()) {
                    ui.scroll_to_rect(resp.response.rect, Some(Align::Center));
                    self.scroll_to = None;
                }
            }
        });

        match act {
            Some(Act::Show(id)) => self.show_now(&id),
            Some(Act::Edit(id)) => self.begin_edit(&id),
            Some(Act::Delete(id)) => {
                self.confirm_delete = None;
                self.delete(&id);
            }
            None => {}
        }
    }

    fn overlays(&mut self, ctx: &egui::Context) {
        // aviso temporal
        if let Some((msg, err, until)) = &self.toast {
            if Instant::now() < *until {
                egui::Area::new(Id::new("toast")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -22.0)).order(Order::Tooltip).show(ctx, |ui| {
                    Frame::new()
                        .fill(Color32::from_rgb(0x26, 0x26, 0x26))
                        .stroke(Stroke::new(1.0, if *err { theme::DANGER } else { Color32::from_rgb(0x3a, 0x3a, 0x3a) }))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(16, 10))
                        .show(ui, |ui| ui.label(RichText::new(msg.as_str()).size(12.0)));
                });
            }
        }

        // importar: ¿agregar o reemplazar?
        if let Some(list) = &self.import {
            let n = list.len();
            let mut choice: Option<Option<bool>> = None; // Some(None)=cancelar, Some(Some(replace))
            let frame = Frame::new()
                .fill(theme::PANEL)
                .stroke(Stroke::new(1.0, theme::CARD_BORDER))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(22));
            let modal = egui::Modal::new(Id::new("import-modal")).frame(frame).show(ctx, |ui| {
                ui.set_width(400.0);
                ui.label(RichText::new(format!("Se encontraron {n} quotes")).size(16.0));
                ui.add_space(4.0);
                ui.label(RichText::new("¿Quieres agregarlas a las que ya tienes o reemplazar todas?").size(12.0).color(theme::MUTED));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, "Agregar a las existentes").clicked() {
                        choice = Some(Some(false));
                    }
                    if plain_button(ui, "Reemplazar todas").clicked() {
                        choice = Some(Some(true));
                    }
                    if plain_button(ui, "Cancelar").clicked() {
                        choice = Some(None);
                    }
                });
            });
            if modal.should_close() && choice.is_none() {
                choice = Some(None);
            }
            match choice {
                Some(Some(replace)) => self.apply_import(replace),
                Some(None) => self.import = None,
                None => {}
            }
        }

        // aviso al arrastrar un archivo encima
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            egui::Area::new(Id::new("drop-hint")).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).order(Order::Tooltip).show(ctx, |ui| {
                Frame::new()
                    .fill(Color32::from_rgb(0x1f, 0x33, 0x36))
                    .stroke(Stroke::new(2.0, theme::ACCENT))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(28, 20))
                    .show(ui, |ui| ui.label(RichText::new("Suelta el archivo para importar las quotes").size(15.0)));
            });
        }
    }
}

impl eframe::App for ManagerApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(s) = self.signals.clone() {
            if s.data_changed.swap(false, Ordering::SeqCst) {
                self.reload();
            }
            if s.poke.swap(false, Ordering::SeqCst) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }

        // archivos soltados sobre la ventana
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for f in dropped {
            let path = f.path().to_path_buf();
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            match f.bytes() {
                Ok(b) if b.len() <= 5 * 1024 * 1024 => self.begin_import(&String::from_utf8_lossy(&b), &name),
                Ok(_) => self.notify("El archivo es demasiado grande.", true),
                Err(e) => self.notify(format!("No pude leer el archivo: {e}"), true),
            }
        }

        // vencimientos (avisos, confirmación de borrado, destello) y cuenta regresiva
        let now = Instant::now();
        if self.toast.as_ref().map_or(false, |(_, _, u)| now >= *u) {
            self.toast = None;
        }
        if self.confirm_delete.as_ref().map_or(false, |(_, u)| now >= *u) {
            self.confirm_delete = None;
        }
        if self.flash.as_ref().map_or(false, |(_, u)| now >= *u) {
            self.flash = None;
        }
        let soonest = [
            self.toast.as_ref().map(|t| t.2),
            self.confirm_delete.as_ref().map(|t| t.1),
            self.flash.as_ref().map(|t| t.1),
        ]
        .into_iter()
        .flatten()
        .min();
        match soonest {
            Some(u) => ctx.request_repaint_after(u.saturating_duration_since(now) + Duration::from_millis(30)),
            None => ctx.request_repaint_after(Duration::from_secs(15)),
        }

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.editing.is_some() && self.import.is_none() {
            self.cancel_edit();
        }
        self.shot.drive(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::Panel::left("side")
            .exact_size(360.0)
            .resizable(false)
            .frame(Frame::new().fill(theme::BG).stroke(Stroke::new(1.0, theme::BORDER)).inner_margin(Margin::symmetric(18, 18)))
            .show_inside(ui, |ui| {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.side(ui));
            });
        egui::CentralPanel::default()
            .frame(Frame::new().fill(theme::BG).inner_margin(Margin::symmetric(22, 20)))
            .show_inside(ui, |ui| self.list(ui));
        self.overlays(&ctx);
    }
}

pub fn viewport() -> egui::ViewportBuilder {
    #[allow(unused_mut)]
    let mut size = [1000.0, 700.0];
    #[cfg(debug_assertions)]
    if let Some((w, h)) = std::env::var("QW_WIN_SIZE").ok().and_then(|v| v.split_once('x').map(|(a, b)| (a.to_string(), b.to_string()))) {
        size = [w.parse().unwrap_or(1000.0), h.parse().unwrap_or(700.0)];
    }
    let mut vb = egui::ViewportBuilder::default()
        .with_title("Quote Widget · Administrar quotes")
        .with_inner_size(size)
        .with_min_inner_size([840.0, 560.0]);
    if let Some(icon) = theme::window_icon() {
        vb = vb.with_icon(icon);
    }
    vb
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::new_id;

    fn app(name: &str) -> (ManagerApp, PathBuf) {
        let dir = std::env::temp_dir().join(format!("qw-mgr-{name}-{}", new_id()));
        let _ = std::fs::remove_dir_all(&dir);
        (ManagerApp::with_store(Store::new(dir.clone())), dir)
    }

    #[test]
    fn agregar_editar_eliminar_desde_el_formulario() {
        let (mut m, dir) = app("crud");
        let n0 = m.data.quotes.len();
        // vacío no agrega
        m.save_form();
        assert_eq!(m.data.quotes.len(), n0);
        assert!(m.toast.as_ref().unwrap().1);
        // agregar
        m.f_text = "  Mi   quote ".into();
        m.f_author = "Yo".into();
        m.save_form();
        assert_eq!(m.data.quotes.len(), n0 + 1);
        let id = m.data.quotes.last().unwrap().id.clone();
        assert_eq!(m.data.find(&id).unwrap().text, "Mi quote");
        assert!(m.f_text.is_empty());
        // editar
        m.begin_edit(&id);
        assert_eq!(m.f_text, "Mi quote");
        m.f_text = "Editada".into();
        m.save_form();
        assert_eq!(m.data.find(&id).unwrap().text, "Editada");
        assert!(m.editing.is_none());
        // eliminar (también si se estaba editando)
        m.begin_edit(&id);
        m.delete(&id);
        assert!(m.data.find(&id).is_none());
        assert!(m.editing.is_none() && m.f_text.is_empty());
        // y todo quedó guardado en disco
        assert_eq!(Store::new(dir.clone()).load().quotes.len(), n0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn mostrar_ahora_marca_la_quote_para_el_widget() {
        let (mut m, dir) = app("show");
        let target = m.data.quotes[7].id.clone();
        m.show_now(&target);
        let on_disk = Store::new(dir.clone()).load();
        assert_eq!(on_disk.state.current_id.as_deref(), Some(target.as_str()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn intervalo_numero_y_unidad_con_minimo() {
        let (mut m, dir) = app("int");
        m.interval_text = "2".into();
        m.interval_unit = 3600;
        m.commit_interval();
        assert_eq!(m.data.settings.interval_sec, 7200);
        m.interval_text = "3".into();
        m.interval_unit = 1;
        m.commit_interval();
        assert_eq!(m.data.settings.interval_sec, 7200, "menos de 5 s se rechaza");
        assert!(m.toast.as_ref().unwrap().1);
        assert_eq!((m.interval_text.as_str(), m.interval_unit), ("2", 3600), "los campos vuelven al valor válido");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn importar_agregando_y_reemplazando() {
        let (mut m, dir) = app("imp");
        let n0 = m.data.quotes.len();
        m.begin_import("\"Hola\" | Ana\nChao - Pedro\n", "x.txt");
        assert_eq!(m.import.as_ref().unwrap().len(), 2);
        m.apply_import(false);
        assert_eq!(m.data.quotes.len(), n0 + 2);
        m.begin_import(r#"[{"text":"Solo una","author":"Z"}]"#, "x.json");
        m.apply_import(true);
        assert_eq!(m.data.quotes.len(), 1);
        assert!(m.data.state.current_id.is_none());
        m.begin_import("   \n# nada\n", "x.txt");
        assert!(m.import.is_none() && m.toast.as_ref().unwrap().1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn exportar_y_volver_a_importar() {
        let (mut m, dir) = app("exp");
        let out = dir.join("salida");
        let p1 = m.export_to(&out).unwrap();
        let p2 = m.export_to(&out).unwrap();
        assert_ne!(p1, p2, "no pisa un export anterior");
        let raw = std::fs::read_to_string(&p1).unwrap();
        let back = parse_import(&raw, "x.json").unwrap();
        assert_eq!(back.len(), m.data.quotes.len());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn utilidades() {
        assert_eq!(split_interval(1800), (30, 60));
        assert_eq!(split_interval(7200), (2, 3600));
        assert_eq!(split_interval(86400), (1, 86400));
        assert_eq!(split_interval(90), (90, 1));
        assert_eq!(fmt_duration(45), "45 s");
        assert_eq!(fmt_duration(29 * 60), "29 min");
        assert_eq!(fmt_duration(3600 + 5 * 60), "1 h 5 min");
        assert_eq!(norm("Séneca ÑANDÚ"), "seneca nandu");
    }
}
