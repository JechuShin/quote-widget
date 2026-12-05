//! Núcleo del widget (sin interfaz): qué quote se ve y cuándo cambia.
//! Todas las funciones reciben la hora (`now`, en ms) para poder probarlas.

use crate::model::{Data, Settings, WinPos};
use crate::rotator::Rotator;
use crate::store::Store;

pub struct Core {
    pub store: Store,
    pub data: Data,
    rot: Rotator,
}

/// Cambia ajustes; si cambia el intervalo, reinicia la cuenta regresiva.
pub fn apply_settings(d: &mut Data, now: u64, change: impl FnOnce(&mut Settings)) {
    let old = d.settings.interval_sec;
    change(&mut d.settings);
    d.settings.sanitize();
    if d.settings.interval_sec != old {
        d.state.last_change_at = now;
    }
}

impl Core {
    pub fn new(store: Store, now: u64) -> Self {
        let data = store.load();
        let mut c = Core { store, data, rot: Rotator::default() };
        c.init_rotation(now);
        c
    }

    fn interval_ms(&self) -> u64 {
        self.data.settings.interval_sec * 1000
    }

    fn init_rotation(&mut self, now: u64) {
        let cur = self.data.current().map(|q| q.id.clone());
        self.rot.reset(cur.as_deref());
        if self.data.quotes.is_empty() {
            return;
        }
        if cur.is_some() && self.data.state.last_change_at == 0 {
            // primera vez: se queda la quote de ejemplo y empieza la cuenta regresiva
            self.commit_current(cur, now);
        } else if cur.is_none() || (!self.data.state.paused && self.is_due(now)) {
            self.advance(now);
        }
    }

    fn is_due(&self, now: u64) -> bool {
        let last = self.data.state.last_change_at.min(now); // por si cambió el reloj
        now >= last + self.interval_ms()
    }

    /// Milisegundos que faltan para el próximo cambio (`None` si está en pausa o no hay quotes).
    pub fn remaining_ms(&self, now: u64) -> Option<u64> {
        if self.data.state.paused || self.data.quotes.is_empty() {
            return None;
        }
        let last = self.data.state.last_change_at.min(now);
        Some((last + self.interval_ms()).saturating_sub(now))
    }

    fn commit_current(&mut self, id: Option<String>, now: u64) {
        let fresh = self.store.update(|d| {
            d.state.current_id = id.clone();
            d.state.last_change_at = now;
        });
        self.adopt(fresh);
    }

    /// Reemplaza los datos por unos más nuevos y pone al día la rotación.
    fn adopt(&mut self, fresh: Data) {
        for q in &self.data.quotes {
            if fresh.find(&q.id).is_none() {
                self.rot.remove(&q.id);
            }
        }
        for q in &fresh.quotes {
            if self.data.find(&q.id).is_none() {
                self.rot.added(&q.id);
            }
        }
        if fresh.settings.mode != self.data.settings.mode {
            self.rot.clear_bag();
        }
        self.data = fresh;
    }

    fn advance(&mut self, now: u64) {
        let id = self.rot.next(&self.data.quotes, self.data.settings.mode);
        self.commit_current(id, now);
    }

    pub fn next(&mut self, now: u64) {
        self.advance(now);
    }

    pub fn prev(&mut self, now: u64) {
        if let Some(id) = self.rot.prev() {
            self.commit_current(Some(id), now);
        }
    }

    pub fn toggle_pause(&mut self, now: u64) {
        let paused = !self.data.state.paused;
        let fresh = self.store.update(|d| {
            d.state.paused = paused;
            if !paused {
                d.state.last_change_at = now;
            }
        });
        self.adopt(fresh);
    }

    pub fn change_settings(&mut self, now: u64, change: impl FnOnce(&mut Settings)) {
        let fresh = self.store.update(|d| apply_settings(d, now, change));
        self.adopt(fresh);
    }

    pub fn set_window_pos(&mut self, pos: WinPos) {
        let fresh = self.store.update(|d| d.window = Some(pos));
        self.adopt(fresh);
    }

    /// Cambia de quote si ya toca. `true` si cambió.
    pub fn tick(&mut self, now: u64) -> bool {
        if self.data.state.paused || self.data.quotes.is_empty() || !self.is_due(now) {
            return false;
        }
        self.advance(now);
        true
    }

    /// Relee el archivo (otro proceso, p. ej. el administrador, pudo cambiarlo).
    /// `true` si había algo distinto.
    pub fn reload(&mut self, now: u64) -> bool {
        let fresh = self.store.load();
        if fresh == self.data {
            return false;
        }
        self.adopt(fresh);
        let valid = self.data.current().map(|q| q.id.clone());
        match valid {
            Some(id) => {
                if self.rot.current() != Some(id.as_str()) {
                    self.rot.jump_to(&id); // p. ej. "Mostrar ahora" desde el administrador
                }
            }
            None => {
                if !self.data.quotes.is_empty() {
                    self.advance(now); // la quote en pantalla fue eliminada
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::new_id;
    use std::path::PathBuf;

    const T0: u64 = 1_800_000_000_000;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("qw-core-{name}-{}", new_id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn la_primera_vez_muestra_la_quote_de_ejemplo() {
        let dir = tmp("first");
        let c = Core::new(Store::new(dir.clone()), T0);
        assert_eq!(c.data.current().unwrap().author, "Benjamin Franklin");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rota_sola_al_cumplirse_el_intervalo() {
        let dir = tmp("rota");
        let mut c = Core::new(Store::new(dir.clone()), T0);
        c.change_settings(T0, |s| s.interval_sec = 60);
        let first = c.data.state.current_id.clone();
        assert!(!c.tick(T0 + 59_000));
        assert_eq!(c.remaining_ms(T0 + 59_000), Some(1000));
        assert!(c.tick(T0 + 60_000));
        assert_ne!(c.data.state.current_id, first);
        // y la cuenta regresiva se reinicia
        assert_eq!(c.remaining_ms(T0 + 60_000), Some(60_000));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pausa_detiene_y_reanudar_reinicia_la_cuenta() {
        let dir = tmp("pausa");
        let mut c = Core::new(Store::new(dir.clone()), T0);
        c.change_settings(T0, |s| s.interval_sec = 60);
        c.toggle_pause(T0);
        assert!(!c.tick(T0 + 10 * 60_000));
        assert_eq!(c.remaining_ms(T0), None);
        c.toggle_pause(T0 + 10 * 60_000);
        assert!(!c.tick(T0 + 10 * 60_000 + 30_000));
        assert!(c.tick(T0 + 10 * 60_000 + 60_000));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn despues_de_dormir_la_pc_cambia_una_sola_vez() {
        let dir = tmp("sleep");
        let mut c = Core::new(Store::new(dir.clone()), T0);
        c.change_settings(T0, |s| s.interval_sec = 60);
        assert!(c.tick(T0 + 8 * 3600_000));
        assert!(!c.tick(T0 + 8 * 3600_000 + 1000));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn al_abrir_conserva_la_quote_si_aun_no_toca_y_cambia_si_ya_toco() {
        let dir = tmp("reopen");
        let id;
        {
            let mut c = Core::new(Store::new(dir.clone()), T0);
            c.change_settings(T0, |s| s.interval_sec = 3600);
            id = c.data.state.current_id.clone();
        }
        let c = Core::new(Store::new(dir.clone()), T0 + 10 * 60_000);
        assert_eq!(c.data.state.current_id, id);
        let c = Core::new(Store::new(dir.clone()), T0 + 2 * 3600_000);
        assert_ne!(c.data.state.current_id, id);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn anterior_vuelve_y_siguiente_avanza() {
        let dir = tmp("prev");
        let mut c = Core::new(Store::new(dir.clone()), T0);
        let a = c.data.state.current_id.clone();
        c.next(T0 + 1);
        let b = c.data.state.current_id.clone();
        assert_ne!(a, b);
        c.prev(T0 + 2);
        assert_eq!(c.data.state.current_id, a);
        c.next(T0 + 3);
        assert_eq!(c.data.state.current_id, b);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn el_administrador_muestra_ahora_y_el_widget_lo_adopta() {
        let dir = tmp("showNow");
        let store = Store::new(dir.clone());
        let mut widget = Core::new(store.clone(), T0);
        let target = widget.data.quotes[10].id.clone();
        store.update(|d| {
            d.state.current_id = Some(target.clone());
            d.state.last_change_at = T0 + 5;
        });
        assert!(widget.reload(T0 + 6));
        assert_eq!(widget.data.state.current_id.as_deref(), Some(target.as_str()));
        // "anterior" funciona desde ahí
        widget.prev(T0 + 7);
        assert_ne!(widget.data.state.current_id.as_deref(), Some(target.as_str()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn si_borran_la_quote_en_pantalla_el_widget_pasa_a_otra() {
        let dir = tmp("del");
        let store = Store::new(dir.clone());
        let mut widget = Core::new(store.clone(), T0);
        let cur = widget.data.state.current_id.clone().unwrap();
        store.update(|d| {
            d.remove_quote(&cur);
        });
        assert!(widget.reload(T0 + 1));
        let now_cur = widget.data.state.current_id.clone().unwrap();
        assert_ne!(now_cur, cur);
        assert!(widget.data.find(&now_cur).is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn editar_la_quote_visible_se_refleja_y_vaciar_deja_estado_vacio() {
        let dir = tmp("edit");
        let store = Store::new(dir.clone());
        let mut widget = Core::new(store.clone(), T0);
        let cur = widget.data.state.current_id.clone().unwrap();
        store.update(|d| {
            d.update_quote(&cur, "Texto nuevo", "Yo");
        });
        assert!(widget.reload(T0 + 1));
        assert_eq!(widget.data.current().unwrap().text, "Texto nuevo");
        store.update(|d| d.quotes.clear());
        assert!(widget.reload(T0 + 2));
        assert!(widget.data.current().is_none());
        assert!(!widget.tick(T0 + 10 * 3600_000));
        // agregar la primera de nuevo la muestra
        store.update(|d| {
            d.add_quote("La primera", "");
        });
        assert!(widget.reload(T0 + 3));
        assert_eq!(widget.data.current().unwrap().text, "La primera");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cambiar_el_intervalo_reinicia_la_cuenta() {
        let dir = tmp("int");
        let mut c = Core::new(Store::new(dir.clone()), T0);
        c.change_settings(T0 + 1000, |s| s.interval_sec = 120);
        assert_eq!(c.remaining_ms(T0 + 1000), Some(120_000));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn modo_en_orden_sigue_el_orden_de_la_lista() {
        let dir = tmp("seq");
        let mut c = Core::new(Store::new(dir.clone()), T0);
        c.change_settings(T0, |s| s.mode = crate::model::Mode::Sequential);
        let ids: Vec<_> = c.data.quotes.iter().map(|q| q.id.clone()).collect();
        let cur = c.data.state.current_id.clone().unwrap();
        c.next(T0 + 1);
        let i = ids.iter().position(|x| *x == cur).unwrap();
        assert_eq!(c.data.state.current_id.as_deref(), Some(ids[(i + 1) % ids.len()].as_str()));
        let _ = std::fs::remove_dir_all(dir);
    }
}
