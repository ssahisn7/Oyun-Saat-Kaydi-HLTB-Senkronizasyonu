//! Güncelleme imzalama aracı (yalnız geliştirici makinesinde; sürüme girmez).
//!   cargo run --example update-sign -- keygen ~/KEYS/oyun-saat-guncelleme.key
//!   cargo run --example update-sign -- sign ~/KEYS/oyun-saat-guncelleme.key dist/update-manifest.json
//! `sign`, yanına <dosya>.sig yazar: 128 karakter onaltılık Ed25519 imzası.
use ed25519_compact::{KeyPair, Seed};
use std::{env, fs, io::Read, os::unix::fs::OpenOptionsExt};

fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["keygen", path] => {
            let mut seed = [0u8; 32];
            fs::File::open("/dev/urandom").unwrap().read_exact(&mut seed).unwrap();
            let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
                .expect("anahtar dosyası zaten var ya da yazılamıyor");
            std::io::Write::write_all(&mut file, &seed).unwrap();
            let pk = KeyPair::from_seed(Seed::new(seed)).pk;
            println!("pub const UPDATE_PUBLIC_KEY: [u8; 32] = {:?};", *pk);
        }
        ["sign", key, file] => {
            let seed: [u8; 32] = fs::read(key).unwrap().try_into().expect("anahtar 32 bayt olmalı");
            let pair = KeyPair::from_seed(Seed::new(seed));
            let data = fs::read(file).unwrap();
            let sig = pair.sk.sign(&data, None);
            pair.pk.verify(&data, &sig).unwrap();
            fs::write(format!("{file}.sig"), hex(sig.as_ref())).unwrap();
            println!("imzalandı: {file}.sig");
        }
        _ => eprintln!("kullanım: keygen <anahtar> | sign <anahtar> <dosya>"),
    }
}
