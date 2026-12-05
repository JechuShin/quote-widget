// Pone el icono al .exe de Windows. Si falla (por ejemplo, sin rc.exe), el .exe se
// genera igual, solo que sin icono en el Explorador.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/app.rc");
    if std::env::var("CARGO_CFG_TARGET_OS").map(|o| o == "windows").unwrap_or(false) {
        let _ = embed_resource::compile("assets/app.rc", embed_resource::NONE);
    }
}
