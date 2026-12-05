#![allow(deprecated)] // Id::new sigue siendo la forma estable de crear ids con nombre
//! La tarjeta flotante (el widget en sí).

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{
    self, pos2, text::LayoutJob, text::TextFormat, vec2, Align, Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect,
    Sense, Shape, Stroke, StrokeKind, ViewportCommand, WindowLevel,
};

use crate::core::Core;
use crate::model::{now_ms, WinPos};
use crate::store::{spawn_watcher, Signals, Store};
use crate::theme::{self, fade};

/// Tamaño base de la tarjeta (en puntos). El tamaño real lo da el zoom (S/M/L).
pub const BASE_W: f32 = 300.0;
pub const BASE_H: f32 = 280.0;

const PAD_X: f32 = 18.0;
const HEAD_TOP: f32 = 14.0;
const HEAD_H: f32 = 26.0;
const BOTTOM_PAD: f32 = 16.0;
const FIT_MARGIN: f32 = 14.0;
const MAX_FONT: i32 = 24;
const MIN_FONT: i32 = 11;
const AUTHOR_FONT: f32 = 13.0;
const AUTHOR_GAP: f32 = 14.0;
const FADE_SECS: f64 = 0.46;

#[derive(Clone, PartialEq)]
struct Shown {
    id: String,
    text: String,
    author: String,
}

type FitKey = (String, String, i32, i32);

pub struct WidgetApp {
    core: Core,
    signals: Arc<Signals>,
    shown: Option<Shown>,
    old: Option<Shown>,
    fade_start: f64,
    fit: Option<(FitKey, f32)>,
    applied_zoom: f32,
    resize_frames: u8,
    applied_top: Option<bool>,
    placed: bool,
    last_pos: Option<Pos2>,
    pos_dirty_at: Option<f64>,
    hidden: bool,
    shot: crate::shot::Shot,
    #[cfg(all(windows, feature = "tray"))]
    tray: Option<crate::tray::Tray>,
}

fn quote_job(text: &str, size: f32, width: f32, alpha: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.halign = Align::Center;
    job.wrap.max_width = width;
    let line = Some(size * 1.34);
    let font = FontId::proportional(size);
    let mark_font = FontId::proportional(size * 0.85);
    let mark = |font: &FontId| TextFormat { font_id: font.clone(), color: fade(theme::MARK, alpha), line_height: line, ..Default::default() };
    job.append("\u{201C}", 0.0, mark(&mark_font));
    job.append(
        text,
        2.0,
        TextFormat { font_id: font, color: fade(theme::FG, alpha), line_height: line, ..Default::default() },
    );
    job.append("\u{201D}", 2.0, mark(&mark_font));
    job
}

fn author_job(author: &str, width: f32, alpha: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.halign = Align::Center;
    job.wrap.max_width = width;
    job.append(
        &format!("- {author}"),
        0.0,
        TextFormat { font_id: FontId::proportional(AUTHOR_FONT), color: fade(theme::MUTED, alpha), ..Default::default() },
    );
    job
}

impl WidgetApp {
    pub fn new(cc: &eframe::CreationContext<'_>, core: Core, store: &Store) -> Self {
        theme::setup(&cc.egui_ctx);
        let zoom = core.data.settings.size.zoom();
        cc.egui_ctx.set_zoom_factor(zoom);
        let signals = spawn_watcher(store.clone(), store.signal_file("widget.poke"), cc.egui_ctx.clone());

        #[cfg(all(windows, feature = "tray"))]
        let tray = crate::tray::Tray::new(&cc.egui_ctx, &core.data.settings);

        Self {
            core,
            signals,
            shown: None,
            old: None,
            fade_start: 0.0,
            fit: None,
            applied_zoom: zoom,
            resize_frames: 0,
            applied_top: None,
            placed: false,
            last_pos: None,
            pos_dirty_at: None,
            hidden: false,
            shot: crate::shot::Shot::from_env(),
            #[cfg(all(windows, feature = "tray"))]
            tray,
        }
    }

    fn recenter(&mut self, ctx: &egui::Context) {
        self.placed = false;
        self.core.data.window = None;
        self.hidden = false;
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn zoom(&self) -> f32 {
        self.core.data.settings.size.zoom()
    }

    fn sync_shown(&mut self, ctx: &egui::Context) {
        let cur = self.core.data.current().map(|q| Shown { id: q.id.clone(), text: q.text.clone(), author: q.author.clone() });
        if cur != self.shown {
            let had = self.shown.is_some();
            self.old = if had { self.shown.take() } else { None };
            self.shown = cur;
            self.fade_start = ctx.input(|i| i.time);
            ctx.request_repaint();
        }
    }

    fn sync_window(&mut self, ctx: &egui::Context) {
        let settings = self.core.data.settings.clone();
        let z = settings.size.zoom();
        if (z - self.applied_zoom).abs() > 1e-3 {
            ctx.set_zoom_factor(z);
            self.applied_zoom = z;
            self.resize_frames = 3;
        }
        if self.resize_frames > 0 {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(BASE_W, BASE_H)));
            self.resize_frames -= 1;
            ctx.request_repaint();
        }
        if self.applied_top != Some(settings.always_on_top) {
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if settings.always_on_top {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            }));
            self.applied_top = Some(settings.always_on_top);
        }

        // primera colocación (si no hay posición guardada): arriba a la derecha
        if !self.placed {
            if self.core.data.window.is_some() {
                self.placed = true;
            } else if let Some(ms) = ctx.input(|i| i.viewport().monitor_size) {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2((ms.x - BASE_W - 48.0).max(0.0), 64.0)));
                self.placed = true;
            } else {
                ctx.request_repaint();
            }
        }

        // recordar dónde la dejas (en píxeles lógicos, independientes del zoom)
        let time = ctx.input(|i| i.time);
        if let Some(r) = ctx.input(|i| i.viewport().outer_rect) {
            let p = r.min;
            if self.last_pos.map_or(true, |lp| (lp - p).length() > 0.5) {
                if self.last_pos.is_some() {
                    self.pos_dirty_at = Some(time);
                }
                self.last_pos = Some(p);
            }
        }
        if let Some(t) = self.pos_dirty_at {
            if time - t > 0.7 {
                self.pos_dirty_at = None;
                if let Some(p) = self.last_pos {
                    self.core.set_window_pos(WinPos { x: p.x * z, y: p.y * z });
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(750));
            }
        }
    }

    fn schedule(&self, ctx: &egui::Context, now: u64) {
        if let Some(rem) = self.core.remaining_ms(now) {
            let total = self.core.data.settings.interval_sec * 1000;
            let tick = (total / 200).clamp(1000, 30_000);
            ctx.request_repaint_after(Duration::from_millis(rem.min(tick) + 30));
        }
    }

    #[cfg(all(windows, feature = "tray"))]
    fn poll_tray(&mut self, ctx: &egui::Context, now: u64) {
        use crate::tray::TrayCmd;
        let Some(tray) = self.tray.as_ref() else { return };
        let cmds: Vec<TrayCmd> = tray.drain();
        for cmd in cmds {
            match cmd {
                TrayCmd::ToggleVisible => {
                    self.hidden = !self.hidden;
                    ctx.send_viewport_cmd(ViewportCommand::Visible(!self.hidden));
                }
                TrayCmd::Next => self.core.next(now),
                TrayCmd::Prev => self.core.prev(now),
                TrayCmd::Pause => self.core.toggle_pause(now),
                TrayCmd::Manager => crate::platform::spawn_manager(),
                TrayCmd::Recenter => self.recenter(ctx),
                TrayCmd::AlwaysOnTop => {
                    let on = !self.core.data.settings.always_on_top;
                    self.core.change_settings(now, |s| s.always_on_top = on);
                }
                TrayCmd::Autostart => {
                    let on = !self.core.data.settings.start_with_windows;
                    if crate::platform::set_autostart(on).is_ok() {
                        self.core.change_settings(now, |s| s.start_with_windows = on);
                    }
                }
                TrayCmd::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
            }
        }
        if let Some(tray) = self.tray.as_ref() {
            tray.sync(&self.core.data.settings, self.core.data.state.paused, self.hidden);
        }
    }

    // ───────────────────────── dibujo ─────────────────────────

    fn fit_size(&mut self, painter: &egui::Painter, s: &Shown, w: f32, h: f32) -> f32 {
        let key: FitKey = (s.text.clone(), s.author.clone(), w as i32, h as i32);
        if let Some((k, sz)) = &self.fit {
            if *k == key {
                return *sz;
            }
        }
        let author_h = if s.author.is_empty() {
            0.0
        } else {
            painter.layout_job(author_job(&s.author, w, 1.0)).size().y + AUTHOR_GAP
        };
        let mut size = MIN_FONT as f32;
        for sz in (MIN_FONT..=MAX_FONT).rev() {
            let q = painter.layout_job(quote_job(&s.text, sz as f32, w, 1.0));
            if q.size().y + author_h <= h - FIT_MARGIN {
                size = sz as f32;
                break;
            }
        }
        self.fit = Some((key, size));
        size
    }

    fn draw_quote(&mut self, painter: &egui::Painter, body: Rect, s: &Shown, alpha: f32) {
        let w = body.width();
        let size = self.fit_size(painter, s, w, body.height());
        let q = painter.layout_job(quote_job(&s.text, size, w, alpha));
        let a = (!s.author.is_empty()).then(|| painter.layout_job(author_job(&s.author, w, alpha)));
        let gap = if a.is_some() { AUTHOR_GAP } else { 0.0 };
        let total = q.size().y + gap + a.as_ref().map_or(0.0, |g| g.size().y);
        let top = body.center().y - total / 2.0;
        let cx = body.center().x;
        let q_h = q.size().y;
        painter.galley(pos2(cx, top), q, Color32::WHITE);
        if let Some(a) = a {
            painter.galley(pos2(cx, top + q_h + gap), a, Color32::WHITE);
        }
    }

    fn icon(painter: &egui::Painter, kind: usize, r: Rect, color: Color32, paused: bool) {
        let c = r.center();
        let st = Stroke::new(2.0, color);
        match kind {
            0 => {
                painter.line_segment([pos2(c.x + 2.5, c.y - 5.0), pos2(c.x - 3.0, c.y)], st);
                painter.line_segment([pos2(c.x - 3.0, c.y), pos2(c.x + 2.5, c.y + 5.0)], st);
            }
            1 if paused => {
                painter.add(Shape::convex_polygon(
                    vec![pos2(c.x - 4.0, c.y - 5.5), pos2(c.x + 5.5, c.y), pos2(c.x - 4.0, c.y + 5.5)],
                    color,
                    Stroke::NONE,
                ));
            }
            1 => {
                painter.line_segment([pos2(c.x - 3.0, c.y - 5.0), pos2(c.x - 3.0, c.y + 5.0)], st);
                painter.line_segment([pos2(c.x + 3.0, c.y - 5.0), pos2(c.x + 3.0, c.y + 5.0)], st);
            }
            2 => {
                painter.line_segment([pos2(c.x - 2.5, c.y - 5.0), pos2(c.x + 3.0, c.y)], st);
                painter.line_segment([pos2(c.x + 3.0, c.y), pos2(c.x - 2.5, c.y + 5.0)], st);
            }
            _ => {
                // lápiz
                painter.line_segment([pos2(c.x - 5.0, c.y + 5.0), pos2(c.x + 4.0, c.y - 4.0)], Stroke::new(2.6, color));
                painter.line_segment([pos2(c.x - 5.5, c.y + 5.5), pos2(c.x - 2.5, c.y + 5.5)], Stroke::new(1.6, color));
            }
        }
    }
}

impl eframe::App for WidgetApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Rgba::TRANSPARENT.to_array() // ventana transparente: las esquinas redondas las dibujamos nosotros
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = now_ms();
        if self.signals.data_changed.swap(false, Ordering::SeqCst) {
            self.core.reload(now);
        }
        if self.signals.poke.swap(false, Ordering::SeqCst) {
            self.recenter(ctx);
        }
        #[cfg(all(windows, feature = "tray"))]
        self.poll_tray(ctx, now);
        self.core.tick(now);
        self.sync_shown(ctx);
        self.sync_window(ctx);
        self.schedule(ctx, now);
        self.shot.drive(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = now_ms();
        let time = ctx.input(|i| i.time);
        let opacity = self.core.data.settings.opacity;
        let rect = ui.max_rect();
        let painter = ui.painter().clone();

        // tarjeta
        painter.rect(
            rect,
            CornerRadius::same(12),
            fade(theme::CARD, opacity),
            Stroke::new(1.0, fade(theme::CARD_BORDER, opacity)),
            StrokeKind::Inside,
        );

        // arrastrar con el mouse (lo hace el sistema, así sigue fluido), doble clic = siguiente
        let card = ui.interact(rect, Id::new("card"), Sense::click_and_drag());
        if card.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if card.double_clicked() {
            self.core.next(now);
        }

        // zonas
        let head = Rect::from_min_size(rect.min + vec2(PAD_X, HEAD_TOP), vec2(rect.width() - 2.0 * PAD_X, HEAD_H));
        let body = Rect::from_min_max(pos2(head.min.x, head.max.y), pos2(head.max.x, rect.max.y - BOTTOM_PAD));

        // título
        let mut title = LayoutJob::default();
        title.wrap.max_width = head.width() - 104.0;
        title.wrap.max_rows = 1;
        title.append(
            &self.core.data.settings.title,
            0.0,
            TextFormat { font_id: FontId::proportional(13.0), color: fade(theme::FG, opacity), ..Default::default() },
        );
        let title_g = painter.layout_job(title);
        painter.galley(pos2(head.min.x, head.center().y - title_g.size().y / 2.0), title_g, Color32::WHITE);

        // botones (solo aparecen al pasar el mouse)
        let hovering = ctx.input(|i| i.pointer.hover_pos()).map_or(false, |p| rect.contains(p));
        let vis = ctx.animate_bool_with_time(Id::new("ctrl-vis"), hovering, 0.18);
        if vis > 0.01 {
            let x0 = head.max.x + 6.0 - (4.0 * 24.0 + 3.0 * 2.0);
            for k in 0..4 {
                let r = Rect::from_min_size(pos2(x0 + k as f32 * 26.0, head.center().y - 12.0), vec2(24.0, 24.0));
                let resp = ui.interact(r, Id::new(("btn", k)), Sense::click());
                if resp.hovered() {
                    painter.rect_filled(r, CornerRadius::same(6), fade(theme::HOVER, vis * opacity));
                }
                let col = if resp.hovered() { Color32::WHITE } else { theme::MUTED };
                Self::icon(&painter, k, r, fade(col, vis * opacity), self.core.data.state.paused);
                if resp.clicked() {
                    match k {
                        0 => self.core.prev(now),
                        1 => self.core.toggle_pause(now),
                        2 => self.core.next(now),
                        _ => crate::platform::spawn_manager(),
                    }
                }
            }
        }

        // quote (con fundido entre una y otra)
        let t = ((time - self.fade_start) / FADE_SECS) as f32;
        let fading = self.old.is_some() && t < 1.0;
        if t >= 1.0 {
            self.old = None;
        }
        if fading {
            ctx.request_repaint();
        }
        let (who, alpha) = if fading {
            if t < 0.5 { (self.old.clone(), 1.0 - 2.0 * t) } else { (self.shown.clone(), 2.0 * t - 1.0) }
        } else {
            (self.shown.clone(), 1.0)
        };
        match who {
            Some(s) => self.draw_quote(&painter, body, &s, alpha * opacity),
            None => {
                let msg = painter.layout_no_wrap(
                    "No hay quotes todavía.".into(),
                    FontId::proportional(14.0),
                    fade(theme::MUTED, opacity),
                );
                let btn = Rect::from_center_size(pos2(body.center().x, body.center().y + 26.0), vec2(124.0, 30.0));
                painter.galley(pos2(body.center().x - msg.size().x / 2.0, body.center().y - 10.0), msg, Color32::WHITE);
                let resp = ui.interact(btn, Id::new("add"), Sense::click());
                painter.rect(
                    btn,
                    CornerRadius::same(8),
                    fade(if resp.hovered() { Color32::from_rgb(0x36, 0x36, 0x36) } else { theme::HOVER }, opacity),
                    Stroke::new(1.0, fade(theme::CARD_BORDER, opacity)),
                    StrokeKind::Inside,
                );
                let g = painter.layout_no_wrap("Agregar una".into(), FontId::proportional(12.0), fade(theme::FG, opacity));
                painter.galley(btn.center() - g.size() / 2.0, g, Color32::WHITE);
                if resp.clicked() {
                    crate::platform::spawn_manager();
                }
            }
        }

        // barrita de tiempo hasta el próximo cambio
        if let Some(rem) = self.core.remaining_ms(now) {
            let total = (self.core.data.settings.interval_sec * 1000) as f32;
            let f = (rem as f32 / total).clamp(0.0, 1.0);
            let w = (rect.width() - 24.0) * f;
            painter.rect_filled(
                Rect::from_min_size(pos2(rect.min.x + 12.0, rect.max.y - 3.0), vec2(w, 2.0)),
                CornerRadius::ZERO,
                fade(Color32::from_rgb(0x3b, 0x3b, 0x3b), opacity),
            );
        }

        // menú con clic derecho
        card.context_menu(|ui| {
            let paused = self.core.data.state.paused;
            if ui.button("Siguiente quote").clicked() {
                self.core.next(now);
                ui.close();
            }
            if ui.button("Quote anterior").clicked() {
                self.core.prev(now);
                ui.close();
            }
            if ui.button(if paused { "Reanudar rotación" } else { "Pausar rotación" }).clicked() {
                self.core.toggle_pause(now);
                ui.close();
            }
            if ui.button("Administrar quotes…").clicked() {
                crate::platform::spawn_manager();
                ui.close();
            }
            let mut top = self.core.data.settings.always_on_top;
            if ui.checkbox(&mut top, "Siempre visible").changed() {
                self.core.change_settings(now, |s| s.always_on_top = top);
            }
            ui.separator();
            if ui.button("Salir").clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        });

        // teclado: ← → y barra espaciadora
        let (right, left, space) = ctx.input(|i| {
            (i.key_pressed(egui::Key::ArrowRight), i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::Space))
        });
        if right {
            self.core.next(now);
        } else if left {
            self.core.prev(now);
        } else if space {
            self.core.toggle_pause(now);
        }
        let _ = (Align2::CENTER_CENTER,); // (Align2 se usa en otros módulos)
    }
}

pub fn initial_viewport(core: &Core) -> egui::ViewportBuilder {
    let s = &core.data.settings;
    let z = s.size.zoom();
    let mut vb = egui::ViewportBuilder::default()
        .with_title("Quote Widget")
        .with_inner_size([BASE_W * z, BASE_H * z])
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_taskbar(false)
        .with_window_level(if s.always_on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal });
    if let Some(icon) = theme::window_icon() {
        vb = vb.with_icon(icon);
    }
    if let Some(p) = core.data.window {
        vb = vb.with_position([p.x, p.y]);
    }
    vb
}
