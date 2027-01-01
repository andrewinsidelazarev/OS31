//! Модуль формата JPEG (`abi/codec.h`): программа без единого права. Байты файла ей выдаёт служба formats, готовую картинку
//! она отдаёт ей же. Вся связь со службой — в `os::codec`; здесь только сам разбор, он в `jpeg.rs`.
//!
//! Что этот модуль понимает, написано рядом, в `format.txt`: по нему служба узнаёт файл, не запуская программу.
#![no_std]

mod jpeg;

os::program!(main);

fn main() -> os::Result {
    os::codec::pictures(|_, source, fit| jpeg::read(source, fit))
}
