//! Модуль формата PNG (`abi/codec.h`): программа без единого права. Байты файла ей выдаёт служба formats, готовую картинку
//! она отдаёт ей же. Вся связь со службой — в `os::codec`; здесь только сам разбор, он в `png.rs`.
//!
//! Что этот модуль понимает, написано рядом, в `format.txt`: по нему служба узнаёт файл, не запуская программу.
#![no_std]

// Общий файл трёх модулей — PNG, GIF и WebP: каждому из него нужна своя часть, остальное в сборку не попадает.
#[allow(dead_code)]
#[path = "../../common/codes.rs"]
mod codes;
#[path = "../../common/inflate.rs"]
mod inflate;
mod png;

os::program!(main);

fn main() -> os::Result {
    os::codec::pictures(|job, source, fit| {
        fit.separate(job.arg[3]);
        png::read(source, fit)
    })
}
