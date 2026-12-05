//! Cosas propias del sistema: abrir carpetas e "iniciar con Windows".

use std::path::Path;
use std::process::Command;

pub fn open_folder(path: &Path) {
    #[cfg(windows)]
    let _ = Command::new("explorer").arg(path).spawn();
    #[cfg(not(windows))]
    let _ = Command::new("xdg-open").arg(path).spawn();
}

/// Lanza otra copia de este programa en modo administrador de quotes.
pub fn spawn_manager() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).arg("--manager").spawn();
    }
}

#[cfg(windows)]
mod autostart_impl {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "Quote Widget";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    pub fn enabled() -> bool {
        Command::new("reg")
            .args(["query", KEY, "/v", NAME])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    pub fn set(on: bool) -> Result<(), String> {
        let out = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let value = format!("\"{}\"", exe.display());
            Command::new("reg")
                .args(["add", KEY, "/v", NAME, "/t", "REG_SZ", "/d", &value, "/f"])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
        } else {
            Command::new("reg").args(["delete", KEY, "/v", NAME, "/f"]).creation_flags(CREATE_NO_WINDOW).output()
        }
        .map_err(|e| e.to_string())?;
        if out.status.success() || !on {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
}

#[cfg(not(windows))]
mod autostart_impl {
    pub fn enabled() -> bool {
        false
    }
    pub fn set(_on: bool) -> Result<(), String> {
        Ok(())
    }
}

pub use autostart_impl::{enabled as autostart_enabled, set as set_autostart};
