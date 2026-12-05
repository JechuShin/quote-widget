//! Lógica de rotación (sin interfaz): historial para "anterior/siguiente" y una
//! "bolsa" barajada para el modo aleatorio sin repetir hasta mostrar todas.

use crate::model::{Mode, Quote};

const MAX_HISTORY: usize = 60;

#[derive(Default, Debug)]
pub struct Rotator {
    history: Vec<String>,
    idx: Option<usize>,
    bag: Vec<String>,
}

impl Rotator {
    pub fn reset(&mut self, current: Option<&str>) {
        self.history = current.map(|c| vec![c.to_string()]).unwrap_or_default();
        self.idx = if self.history.is_empty() { None } else { Some(0) };
        self.bag.clear();
    }

    pub fn current(&self) -> Option<&str> {
        self.idx.and_then(|i| self.history.get(i)).map(|s| s.as_str())
    }

    fn pick(&mut self, quotes: &[Quote], mode: Mode) -> Option<String> {
        match quotes.len() {
            0 => return None,
            1 => return Some(quotes[0].id.clone()),
            _ => {}
        }
        let cur = self.current().map(|s| s.to_string());
        if mode == Mode::Sequential {
            let i = cur.as_ref().and_then(|c| quotes.iter().position(|q| &q.id == c));
            let next = match i {
                Some(i) => (i + 1) % quotes.len(),
                None => 0,
            };
            return Some(quotes[next].id.clone());
        }
        // Aleatorio sin repetir hasta haberlas mostrado todas.
        self.bag.retain(|id| quotes.iter().any(|q| &q.id == id) && Some(id) != cur.as_ref());
        if self.bag.is_empty() {
            self.bag = quotes.iter().map(|q| q.id.clone()).filter(|id| Some(id) != cur.as_ref()).collect();
            fastrand::shuffle(&mut self.bag);
        }
        self.bag.pop()
    }

    /// Avanza: primero por el historial "hacia adelante"; si no hay, elige una nueva.
    pub fn next(&mut self, quotes: &[Quote], mode: Mode) -> Option<String> {
        if let Some(i) = self.idx {
            if i + 1 < self.history.len() {
                self.idx = Some(i + 1);
                return self.current().map(|s| s.to_string());
            }
        }
        let id = self.pick(quotes, mode)?;
        self.history.push(id.clone());
        if self.history.len() > MAX_HISTORY {
            self.history.remove(0);
        }
        self.idx = Some(self.history.len() - 1);
        Some(id)
    }

    pub fn prev(&mut self) -> Option<String> {
        if let Some(i) = self.idx {
            if i > 0 {
                self.idx = Some(i - 1);
            }
        }
        self.current().map(|s| s.to_string())
    }

    /// Muestra una quote concreta (descarta el historial "hacia adelante").
    pub fn jump_to(&mut self, id: &str) {
        if let Some(i) = self.idx {
            self.history.truncate(i + 1);
        } else {
            self.history.clear();
        }
        self.history.push(id.to_string());
        if self.history.len() > MAX_HISTORY {
            self.history.remove(0);
        }
        self.idx = Some(self.history.len() - 1);
        self.bag.retain(|b| b != id);
    }

    /// Una quote nueva entra en un lugar al azar de la bolsa.
    pub fn added(&mut self, id: &str) {
        let pos = fastrand::usize(..=self.bag.len());
        self.bag.insert(pos, id.to_string());
    }

    pub fn remove(&mut self, id: &str) {
        let old_idx = self.idx;
        let mut hist = Vec::new();
        let mut new_idx = None;
        for (i, h) in self.history.iter().enumerate() {
            if h != id {
                hist.push(h.clone());
                if old_idx.map_or(false, |o| i <= o) {
                    new_idx = Some(hist.len() - 1);
                }
            }
        }
        self.history = hist;
        self.idx = new_idx;
        self.bag.retain(|b| b != id);
    }

    pub fn clear_bag(&mut self) {
        self.bag.clear();
    }

    #[cfg(test)]
    pub fn history_len(&self) -> usize {
        self.history.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn mk(n: usize) -> Vec<Quote> {
        (0..n).map(|i| Quote { id: format!("q{i}"), text: format!("t{i}"), author: String::new() }).collect()
    }

    #[test]
    fn aleatorio_no_repite_hasta_mostrar_todas() {
        let qs = mk(8);
        let mut r = Rotator::default();
        r.reset(Some("q0"));
        let mut seen: HashSet<String> = ["q0".to_string()].into();
        for _ in 0..7 {
            seen.insert(r.next(&qs, Mode::Random).unwrap());
        }
        assert_eq!(seen.len(), 8);
    }

    #[test]
    fn aleatorio_nunca_repite_dos_seguidas() {
        let qs = mk(5);
        let mut r = Rotator::default();
        r.reset(Some("q0"));
        let mut last = "q0".to_string();
        for _ in 0..2000 {
            let id = r.next(&qs, Mode::Random).unwrap();
            assert_ne!(id, last);
            last = id;
        }
    }

    #[test]
    fn en_orden_da_la_vuelta() {
        let qs = mk(3);
        let mut r = Rotator::default();
        r.reset(Some("q0"));
        let got: Vec<_> = (0..3).map(|_| r.next(&qs, Mode::Sequential).unwrap()).collect();
        assert_eq!(got, ["q1", "q2", "q0"]);
    }

    #[test]
    fn casos_borde() {
        let mut r = Rotator::default();
        assert_eq!(r.next(&[], Mode::Random), None);
        r.reset(Some("q0"));
        assert_eq!(r.next(&mk(1), Mode::Random).as_deref(), Some("q0"));
    }

    #[test]
    fn anterior_y_siguiente_usan_el_historial() {
        let qs = mk(6);
        let mut r = Rotator::default();
        r.reset(Some("q0"));
        let a = r.next(&qs, Mode::Random).unwrap();
        let b = r.next(&qs, Mode::Random).unwrap();
        assert_eq!(r.prev().unwrap(), a);
        assert_eq!(r.prev().unwrap(), "q0");
        assert_eq!(r.prev().unwrap(), "q0");
        assert_eq!(r.next(&qs, Mode::Random).unwrap(), a);
        assert_eq!(r.next(&qs, Mode::Random).unwrap(), b);
    }

    #[test]
    fn jump_to_descarta_el_futuro() {
        let qs = mk(6);
        let mut r = Rotator::default();
        r.reset(Some("q0"));
        r.next(&qs, Mode::Random);
        r.next(&qs, Mode::Random);
        r.prev();
        r.jump_to("q5");
        assert_eq!(r.current(), Some("q5"));
        assert_eq!(r.history_len(), 3);
    }

    #[test]
    fn remove_deja_estado_valido() {
        let qs = mk(4);
        let mut r = Rotator::default();
        r.reset(Some("q0"));
        let a = r.next(&qs, Mode::Random).unwrap();
        r.remove(&a);
        assert_eq!(r.current(), Some("q0"));
        r.remove("q0");
        assert_eq!(r.current(), None);
    }

    #[test]
    fn quote_agregada_sale_en_el_ciclo() {
        let mut qs = mk(3);
        let mut r = Rotator::default();
        r.reset(Some("q0"));
        r.next(&qs, Mode::Random);
        qs.push(Quote { id: "new".into(), text: "n".into(), author: String::new() });
        r.added("new");
        let seen: HashSet<_> = (0..4).map(|_| r.next(&qs, Mode::Random).unwrap()).collect();
        assert!(seen.contains("new"));
    }
}
