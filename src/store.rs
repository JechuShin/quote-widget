//! Guardado en `quotes.json` con bloqueo de archivo, para que el widget y el
//! administrador (dos procesos) puedan escribir sin pisarse.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use fd_lock::RwLock;

use crate::model::{clean_quote, new_id, Data, Quote};

const DEFAULT_QUOTES: &str = include_str!("../assets/default_quotes.json");

/// Carpeta de datos: `%APPDATA%\Quote Widget` (la misma que usaba la versión Electron).
pub fn data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("QW_DATA_DIR") {
        return PathBuf::from(p);
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("Quote Widget")
}

#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn file(&self) -> PathBuf {
        self.dir.join("quotes.json")
    }

    pub fn signal_file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    pub fn mtime(&self) -> Option<SystemTime> {
        fs::metadata(self.file()).and_then(|m| m.modified()).ok()
    }

    /// Lee el archivo. Si no existe, crea los datos iniciales con las quotes de ejemplo.
    /// Si está dañado, lo aparta (no lo borra) y empieza limpio.
    pub fn load(&self) -> Data {
        match fs::read_to_string(self.file()) {
            Ok(raw) => match parse_data(&raw) {
                Some(d) => d,
                None => {
                    let stamp = crate::model::now_ms();
                    let _ = fs::rename(self.file(), self.dir.join(format!("quotes.json.corrupto-{stamp}")));
                    self.first_run()
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => self.first_run(),
            Err(_) => Data::default(),
        }
    }

    fn first_run(&self) -> Data {
        let mut d = Data::default();
        d.quotes = default_quotes();
        d.state.current_id = d.quotes.first().map(|q| q.id.clone());
        // last_change_at = 0 marca "primera vez": el núcleo inicia la cuenta con su propia hora.
        let _ = self.write(&d);
        d
    }

    fn write(&self, d: &Data) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join("quotes.json.tmp");
        {
            let mut f = File::create(&tmp)?;
            f.write_all(serde_json::to_string_pretty(d).map_err(io::Error::other)?.as_bytes())?;
            f.sync_all().ok();
        }
        fs::rename(&tmp, self.file())
    }

    /// Lee lo último del disco, aplica el cambio y guarda, todo bajo bloqueo.
    /// Devuelve los datos ya guardados.
    pub fn update(&self, change: impl FnOnce(&mut Data)) -> Data {
        let _ = fs::create_dir_all(&self.dir);
        let lock_file = OpenOptions::new().create(true).read(true).write(true).truncate(false).open(self.dir.join("quotes.lock"));
        let mut lock = lock_file.ok().map(RwLock::new);
        let _guard = lock.as_mut().and_then(|l| l.write().ok());

        let mut d = self.load();
        change(&mut d);
        d.settings.sanitize();
        if let Err(e) = self.write(&d) {
            eprintln!("No se pudo guardar: {e}");
        }
        d
    }
}

pub fn parse_data(raw: &str) -> Option<Data> {
    let mut d: Data = serde_json::from_str(raw).ok()?;
    d.settings.sanitize();
    // limpiar quotes y asegurar ids únicos
    let mut seen = std::collections::HashSet::new();
    d.quotes = d
        .quotes
        .into_iter()
        .filter_map(|q| {
            let (text, author) = clean_quote(&q.text, &q.author)?;
            let mut id = q.id;
            if id.is_empty() || !seen.insert(id.clone()) {
                id = new_id();
                seen.insert(id.clone());
            }
            Some(Quote { id, text, author })
        })
        .collect();
    Some(d)
}

pub fn default_quotes() -> Vec<Quote> {
    let list: Vec<serde_json::Value> = serde_json::from_str(DEFAULT_QUOTES).unwrap_or_default();
    list.iter()
        .filter_map(|v| {
            let (text, author) = clean_quote(v.get("text")?.as_str()?, v.get("author").and_then(|a| a.as_str()).unwrap_or(""))?;
            Some(Quote { id: new_id(), text, author })
        })
        .collect()
}

// ───────────── operaciones sobre los datos ─────────────

impl Data {
    pub fn add_quote(&mut self, text: &str, author: &str) -> Option<String> {
        let (text, author) = clean_quote(text, author)?;
        let id = new_id();
        self.quotes.push(Quote { id: id.clone(), text, author });
        Some(id)
    }

    pub fn update_quote(&mut self, id: &str, text: &str, author: &str) -> bool {
        let Some((text, author)) = clean_quote(text, author) else { return false };
        match self.quotes.iter_mut().find(|q| q.id == id) {
            Some(q) => {
                q.text = text;
                q.author = author;
                true
            }
            None => false,
        }
    }

    pub fn remove_quote(&mut self, id: &str) -> bool {
        let before = self.quotes.len();
        self.quotes.retain(|q| q.id != id);
        self.quotes.len() != before
    }
}

// ───────────── importar / exportar ─────────────

/// Acepta `[{text,author}]`, `{"quotes":[...]}` o texto plano (una quote por línea,
/// con el autor tras ` | `, ` — `, ` – ` o ` - `).
pub fn parse_import(raw: &str, file_name: &str) -> Result<Vec<(String, String)>, String> {
    let raw = raw.trim_start_matches('\u{feff}');
    let looks_json = file_name.to_lowercase().ends_with(".json") || raw.trim_start().starts_with(['[', '{']);
    if !looks_json {
        return Ok(parse_txt(raw));
    }
    let v: serde_json::Value = serde_json::from_str(raw).map_err(|e| format!("JSON no válido: {e}"))?;
    let arr = match &v {
        serde_json::Value::Array(a) => a,
        serde_json::Value::Object(o) => match o.get("quotes") {
            Some(serde_json::Value::Array(a)) => a,
            _ => return Err("El JSON debe ser una lista de quotes o un objeto con \"quotes\".".into()),
        },
        _ => return Err("El JSON debe ser una lista de quotes.".into()),
    };
    Ok(arr
        .iter()
        .filter_map(|x| {
            let text = x.get("text")?.as_str()?;
            let author = x.get("author").and_then(|a| a.as_str()).unwrap_or("");
            clean_quote(text, author)
        })
        .collect())
}

pub fn parse_txt(raw: &str) -> Vec<(String, String)> {
    const SEPS: [&str; 4] = [" | ", " — ", " – ", " - "];
    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (mut text, mut author) = (line, "");
        for sep in SEPS {
            if let Some(i) = line.rfind(sep) {
                if i > 0 {
                    text = &line[..i];
                    author = &line[i + sep.len()..];
                    break;
                }
            }
        }
        let text = text
            .trim_start_matches(['"', '“', '«'])
            .trim_start()
            .trim_end_matches(['"', '”', '»'])
            .trim_end();
        if let Some(q) = clean_quote(text, author) {
            out.push(q);
        }
    }
    out
}

pub fn export_json(quotes: &[Quote]) -> String {
    let list: Vec<serde_json::Value> =
        quotes.iter().map(|q| serde_json::json!({ "text": q.text, "author": q.author })).collect();
    serde_json::to_string_pretty(&list).unwrap_or_else(|_| "[]".into())
}

// ───────────── una sola instancia / avisos entre procesos ─────────────

/// Intenta tomar un bloqueo exclusivo y lo mantiene mientras viva el proceso.
/// `false` si otro proceso ya lo tiene.
pub fn hold_instance_lock(path: &Path) -> bool {
    let _ = fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
    let Ok(file) = OpenOptions::new().create(true).read(true).write(true).truncate(false).open(path) else {
        return true; // si no se puede bloquear, mejor dejar que abra
    };
    let lock: &'static mut RwLock<File> = Box::leak(Box::new(RwLock::new(file)));
    match lock.try_write() {
        Ok(guard) => {
            std::mem::forget(guard); // el bloqueo dura hasta que el proceso termine
            true
        }
        Err(_) => false,
    }
}

/// Un "aviso" a otro proceso: se toca un archivo y el otro proceso lo nota.
pub fn touch(path: &Path) {
    let _ = fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
    let _ = fs::write(path, crate::model::now_ms().to_string());
}

/// Qué cambió desde la última vez (lo marca el hilo vigilante).
#[derive(Default)]
pub struct Signals {
    pub data_changed: AtomicBool,
    pub poke: AtomicBool,
}

/// Vigila `quotes.json` y un archivo de aviso. Casi no consume: despierta una vez
/// por segundo y solo pide repintar si algo cambió.
pub fn spawn_watcher(store: Store, poke_file: PathBuf, ctx: eframe::egui::Context) -> Arc<Signals> {
    let signals = Arc::new(Signals::default());
    let sig = signals.clone();
    std::thread::spawn(move || {
        let stat = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
        let mut last_data = stat(&store.file());
        let mut last_poke = stat(&poke_file);
        loop {
            std::thread::sleep(Duration::from_millis(1000));
            let (d, p) = (stat(&store.file()), stat(&poke_file));
            let mut wake = false;
            if d != last_data {
                last_data = d;
                sig.data_changed.store(true, Ordering::SeqCst);
                wake = true;
            }
            if p != last_poke {
                last_poke = p;
                sig.poke.store(true, Ordering::SeqCst);
                wake = true;
            }
            if wake {
                ctx.request_repaint();
            }
        }
    });
    signals
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("qw-test-{name}-{}", new_id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn primera_carga_crea_archivo_con_ejemplos() {
        let dir = tmpdir("first");
        let s = Store::new(dir.clone());
        let d = s.load();
        assert_eq!(d.quotes.len(), 26);
        assert_eq!(d.current().unwrap().text, "Well done is better than well said.");
        assert!(s.file().exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn leer_archivo_hecho_por_la_version_electron() {
        let raw = include_str!("../tests/fixtures/electron_quotes.json");
        let d = parse_data(raw).expect("debe leer el formato de Electron");
        assert_eq!(d.quotes.len(), 26);
        assert_eq!(d.settings.interval_sec, 1800);
        assert_eq!(d.settings.mode, crate::model::Mode::Random);
        assert_eq!(d.settings.size, crate::model::Size::M);
        assert!(d.settings.always_on_top);
        assert!(d.current().is_some());
        assert!(d.window.is_some());
    }

    #[test]
    fn agregar_editar_eliminar_persisten() {
        let dir = tmpdir("crud");
        let s = Store::new(dir.clone());
        s.load();
        let mut id = String::new();
        let d = s.update(|d| id = d.add_quote("  Nueva   frase  ", " Alguien ").unwrap());
        assert_eq!(d.find(&id).unwrap().text, "Nueva frase");
        assert_eq!(d.find(&id).unwrap().author, "Alguien");
        s.update(|d| assert!(d.update_quote(&id, "Editada", "")));
        assert_eq!(s.load().find(&id).unwrap().text, "Editada");
        s.update(|d| assert!(d.remove_quote(&id)));
        assert_eq!(s.load().quotes.len(), 26);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rechaza_vacias_y_recorta_largas() {
        let mut d = Data::default();
        assert!(d.add_quote("   ", "x").is_none());
        let id = d.add_quote(&"x".repeat(2000), "").unwrap();
        assert_eq!(d.find(&id).unwrap().text.chars().count(), 600);
    }

    #[test]
    fn borrar_todas_no_trae_de_vuelta_los_ejemplos() {
        let dir = tmpdir("empty");
        let s = Store::new(dir.clone());
        s.load();
        s.update(|d| d.quotes.clear());
        assert_eq!(s.load().quotes.len(), 0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn archivo_danado_se_aparta() {
        let dir = tmpdir("bad");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("quotes.json"), "{no es json").unwrap();
        let d = Store::new(dir.clone()).load();
        assert_eq!(d.quotes.len(), 26);
        assert!(fs::read_dir(&dir).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().starts_with("quotes.json.corrupto-")));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn ajustes_se_corrigen() {
        let mut s = crate::model::Settings { interval_sec: 1, opacity: 9.0, title: "T".repeat(100), ..Default::default() };
        s.sanitize();
        assert_eq!(s.interval_sec, 5);
        assert_eq!(s.opacity, 1.0);
        assert_eq!(s.title.chars().count(), 40);
    }

    #[test]
    fn importar_json_y_txt() {
        assert_eq!(parse_import(r#"[{"text":"a","author":"b"},{"text":""},{"x":1}]"#, "x.json").unwrap().len(), 1);
        assert_eq!(parse_import(r#"{"quotes":[{"text":"a"}]}"#, "x.json").unwrap().len(), 1);
        let txt = parse_import("# comentario\n\"Hola mundo\" | Ana\nOtra frase - con guion - Pedro\n\nSolo texto\n", "x.txt").unwrap();
        assert_eq!(
            txt,
            vec![
                ("Hola mundo".to_string(), "Ana".to_string()),
                ("Otra frase - con guion".to_string(), "Pedro".to_string()),
                ("Solo texto".to_string(), String::new()),
            ]
        );
        assert!(parse_import(r#"{"a":1}"#, "x.json").is_err());
    }

    #[test]
    fn el_bloqueo_de_instancia_es_exclusivo() {
        let dir = tmpdir("lock");
        let p = dir.join("a.lock");
        assert!(hold_instance_lock(&p));
        // en el mismo proceso el segundo intento sobre el mismo archivo también debe fallar
        assert!(!hold_instance_lock(&p));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn dos_procesos_no_se_pisan_al_guardar() {
        let dir = tmpdir("race");
        let s = Store::new(dir.clone());
        s.load();
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let s = s.clone();
                std::thread::spawn(move || {
                    for j in 0..10 {
                        s.update(|d| {
                            d.add_quote(&format!("q{i}-{j}"), "");
                        });
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(s.load().quotes.len(), 26 + 80);
        let _ = fs::remove_dir_all(dir);
    }
}
