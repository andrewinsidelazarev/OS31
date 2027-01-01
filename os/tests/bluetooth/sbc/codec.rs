//! Наш кодек SBC (`modules/bluetooth/src/sbc.rs`) как библиотека для Python.
#![allow(clippy::missing_safety_doc)]

extern crate self as os; // кодек берёт память из `os::alloc`: здесь это обычная библиотека Rust
/// На плате это одна команда процессора.
pub fn fma(a: f32, b: f32, c: f32) -> f32 {
    a * b + c
}
pub mod alloc {
    pub use std::{boxed, vec};
}
#[path = "../../../modules/bluetooth/src/sbc.rs"]
mod sbc;
use sbc::{Decoder, Encoder, Format};

#[unsafe(no_mangle)]
pub extern "C" fn encoder(rate: u8, blocks: u8, mode: u8, snr: bool, bitpool: u8) -> *mut Encoder {
    Box::into_raw(Box::new(Encoder::new(Format { rate, blocks, mode, snr, bands: 8, bitpool })))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn encode(encoder: *mut Encoder, sound: *const [i32; 2], out: *mut u8) -> usize {
    let encoder = unsafe { &mut *encoder };
    let mut data = Vec::new();
    encoder.encode(unsafe { std::slice::from_raw_parts(sound, encoder.format.samples()) }, &mut data);
    assert_eq!(data.len(), encoder.format.size());
    unsafe { out.copy_from_nonoverlapping(data.as_ptr(), data.len()) };
    data.len()
}
#[unsafe(no_mangle)]
pub extern "C" fn decoder() -> *mut Decoder {
    Box::into_raw(Box::new(Decoder::new()))
}
/// Сколько кадров звука получилось; -1 и -2 — ошибки.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn decode(decoder: *mut Decoder, data: *const u8, size: usize, out: *mut [i32; 2], used: *mut usize) -> i32 {
    let mut sound = Vec::new();
    match unsafe { &mut *decoder }.decode(unsafe { std::slice::from_raw_parts(data, size) }, &mut sound) {
        Err(sbc::Fault::Shape) => -1,
        Err(sbc::Fault::Sum) => -2,
        Ok(done) => {
            unsafe { *used = done };
            unsafe { out.copy_from_nonoverlapping(sound.as_ptr(), sound.len()) };
            sound.len() as i32
        }
    }
}
