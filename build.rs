// Windows exe'ye uygulama simgesini gömer. Kaynaklar assets/ içinde önceden derlenmiştir
// (windres): GNU hedefi COFF nesnesini, MSVC hedefi .res dosyasını bağlar. Derleme
// sırasında ek araç gerekmez.
fn main() {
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
