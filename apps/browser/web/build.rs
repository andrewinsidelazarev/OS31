//! Перед сборкой: сжать prelude.js тем же способом, каким браузер хранит скрипты страниц (`js/src/packed.rs`). Текст нужен браузеру всё
//! время, пока он работает, а в сжатом виде занимает втрое меньше.
extern crate alloc;
#[allow(dead_code)]
#[path = "../js/src/packed.rs"]
mod packed;
use std::{env, fmt::Write, fs, path::Path};

fn main() {
    println!("cargo::rerun-if-changed=src/prelude.js");
    println!("cargo::rerun-if-changed=../js/src/packed.rs");
    let text = fs::read_to_string("src/prelude.js").expect("prelude.js");
    // Пояснения и отступы нужны только людям. Пустые строки остаются: по номеру строки в журнале ошибку находят в исходнике.
    let mut short = String::with_capacity(text.len());
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with("//") {
            short += line;
        }
        short.push('\n');
    }
    let packed = packed::Packed::new(short.as_bytes());
    let (size, starts, bytes) = packed.parts();
    let folder = env::var("OUT_DIR").expect("OUT_DIR");
    fs::write(Path::new(&folder).join("prelude.bin"), bytes).expect("prelude.bin");
    let mut code = String::new();
    let _ = writeln!(code, "const PRELUDE: Packed = Packed::ready({size}, &{starts:?}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/prelude.bin\")));");
    fs::write(Path::new(&folder).join("prelude.rs"), code).expect("prelude.rs");
}
