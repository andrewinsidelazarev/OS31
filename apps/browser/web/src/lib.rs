#![no_std]
#![allow(clippy::too_many_arguments)]
//! Страница браузера: от текста HTML до картинки на экране.
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod bind;
pub mod charset;
pub mod css;
pub mod dom;
pub mod float;
pub mod font;
pub mod geometry;
pub mod html;
pub mod input;
pub mod layout;
pub mod modules;
pub mod names;
pub mod net;
pub mod page;
pub mod paint;
pub mod pictures;
mod reading;
pub mod shared;
pub mod tab;
pub mod url;
pub mod world;
pub mod xml;
