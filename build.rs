// Windows exe'ye uygulama simgesini gömer. Kaynaklar assets/ içinde önceden derlenmiştir
// (windres): GNU hedefi COFF nesnesini, MSVC hedefi .res dosyasını bağlar. Derleme
// sırasında ek araç gerekmez.
fn main() {
    // Cargo needs semver, so a four-part release such as 0.3.7.1 is written 0.3.7-1.
    let version = std::env::var("CARGO_PKG_VERSION").unwrap().replace('-', ".");
    println!("cargo:rustc-env=APP_VERSION={version}");
    println!("cargo:rerun-if-changed=assets/app-res.o");
    println!("cargo:rerun-if-changed=assets/app.res");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let file = match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => "app.res",
        _ => "app-res.o",
    };
    println!("cargo:rustc-link-arg-bins={dir}/assets/{file}");
}
