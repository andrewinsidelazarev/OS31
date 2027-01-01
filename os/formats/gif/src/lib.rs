//! Модуль формата GIF (`abi/codec.h`): программа без единого права. Байты файла ей выдаёт служба formats, готовую картинку
//! она отдаёт ей же. Вся связь со службой — в `os::codec`; здесь только сам разбор, он в `gif.rs`.
//!
//! Что этот модуль понимает, написано рядом, в `format.txt`: по нему служба узнаёт файл, не запуская программу.
#![no_std]

// Общий файл трёх модулей — PNG, GIF и WebP: каждому из него нужна своя часть, остальное в сборку не попадает.
#[allow(dead_code)]
#[path = "../../common/codes.rs"]
mod codes;
mod gif;

os::program!(main);

fn main() -> os::Result {
    os::codec::pictures(|_, source, fit| gif::read(source, fit))
}
