//! Modelo de datos. El formato de `quotes.json` es el mismo que usaba la versión
//! de Electron, así que tus quotes se conservan al cambiar de versión.

use serde::{Deserialize, Serialize};

pub const MAX_TEXT: usize = 600;
pub const MAX_AUTHOR: usize = 80;
pub const MIN_INTERVAL: u64 = 5; // segundos
pub const MAX_INTERVAL: u64 = 7 * 24 * 3600;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quote {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub author: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Random,
    Sequential,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Size {
    #[serde(rename = "s")]
    S,
    #[serde(rename = "m")]
    M,
    #[serde(rename = "l")]
    L,
}

impl Size {
    pub fn zoom(self) -> f32 {
        match self {
            Size::S => 0.85,
            Size::M => 1.0,
            Size::L => 1.3,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub title: String,
    pub interval_sec: u64,
    pub mode: Mode,
    pub size: Size,
    pub opacity: f32,
    pub always_on_top: bool,
    pub start_with_windows: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            title: "Quote of the Day".into(),
            interval_sec: 30 * 60,
            mode: Mode::Random,
            size: Size::M,
            opacity: 1.0,
            always_on_top: true,
            start_with_windows: false,
        }
    }
}

impl Settings {
    /// Corrige valores fuera de rango (por si alguien edita el archivo a mano).
    pub fn sanitize(&mut self) {
        self.title = self.title.trim().chars().take(40).collect();
        self.interval_sec = self.interval_sec.clamp(MIN_INTERVAL, MAX_INTERVAL);
        self.opacity = if self.opacity.is_finite() { self.opacity.clamp(0.35, 1.0) } else { 1.0 };
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct State {
    pub current_id: Option<String>,
    /// Milisegundos desde 1970 del último cambio de quote.
    pub last_change_at: u64,
    pub paused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WinPos {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub version: u32,
    pub settings: Settings,
    pub quotes: Vec<Quote>,
    pub state: State,
    pub window: Option<WinPos>,
}

impl Default for Data {
    fn default() -> Self {
        Self { version: 1, settings: Settings::default(), quotes: vec![], state: State::default(), window: None }
    }
}

impl Data {
    pub fn find(&self, id: &str) -> Option<&Quote> {
        self.quotes.iter().find(|q| q.id == id)
    }

    pub fn current(&self) -> Option<&Quote> {
        self.state.current_id.as_deref().and_then(|id| self.find(id))
    }
}

pub fn new_id() -> String {
    format!("{:012x}", fastrand::u64(..) & 0xffff_ffff_ffff)
}

/// Limpia una quote: espacios repetidos fuera y largo máximo. `None` si queda vacía.
pub fn clean_quote(text: &str, author: &str) -> Option<(String, String)> {
    let squash = |s: &str, max: usize| -> String {
        s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
    };
    let text = squash(text, MAX_TEXT);
    if text.is_empty() {
        return None;
    }
    Some((text, squash(author, MAX_AUTHOR)))
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
