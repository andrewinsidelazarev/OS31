//! Службы и программы ОС на Rust.
//!
//! Самая маленькая программа — папка с `module.txt`, `Cargo.toml` и `src/lib.rs`:
//!
//! ```ignore
//! #![no_std]
//! os::program!(main);
//!
//! fn main() {
//!     os::info!("привет, ядро работает {} мс", os::clock_us() / 1000);
//! }
//! ```
//!
//! Стандартной библиотеки `std` здесь нет, есть `core` и `alloc` (`Vec`, `String`, `Box`). Файлы, потоки и
//! замки — в этом ящике. Ядро отвечает на всё числом: меньше нуля — ошибка. Здесь это обычный `Result`.
//!
//! На ПК, для проверок, ящик собирается с `std`, а вместо ядра чипа — `tests/host/host.cpp`.
//!
//! Начало программы, память и атомарные операции — те же, что у программ на C: `sdk/runtime.c`, `sdk/atomic.c`.
#![no_std]
pub extern crate alloc;
#[cfg(not(target_arch = "riscv32"))]
extern crate std;

#[rustfmt::skip]
pub mod abi;
pub mod archive;
pub mod clipboard;
pub mod codec;
pub mod crc32;
pub mod download;
pub mod evo;
pub mod evorun;
mod exchange;
pub mod files;
pub mod formats;
pub mod http;
pub mod json;
pub mod weather;
#[rustfmt::skip]
pub mod icons;
pub mod float;
pub mod input;
pub mod library;
mod memory;
pub mod menu;
pub mod music;
pub mod names;
pub mod net;
pub mod passport;
pub mod picture;
pub mod playlist;
mod process;
pub mod screen;
pub mod settings;
pub mod shell;
pub mod sound;
pub mod spectrum;
mod sync;
mod system;
mod text;
pub mod thread;
pub mod time;
pub mod ui;
pub mod video;
mod watchers;
pub mod words;
pub mod worker;
pub mod xmem;

pub use exchange::{Answer, Call, Event, Message, Port, PortId, Request, Sender, Service, receive_any};
pub use float::{atan2, cos, fma, sin, sqrt};
pub use memory::{Plain, bytes_of, bytes_of_mut, fits, spare, wipe};
pub use process::{Exit, Launch, Outcome, Process, ProcessId, Program, arguments, load, memory, module, next_program, wait_any};
pub use sync::{Bell, Mutex, MutexGuard, wait, wake};
pub use system::{Error, FOREVER, Result, clock_us, random, sleep};
pub use text::{Level, print};
pub use watchers::{Owner, Watchers};
