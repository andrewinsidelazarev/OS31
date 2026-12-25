//! Журнал ОС и сообщение о панике.
use crate::{abi, system::system};
use core::{fmt, fmt::Write};

#[derive(Clone, Copy)]
#[repr(u32)]
pub enum Level {
    Error = abi::OS_LOG_ERROR,
    Warning = abi::OS_LOG_WARNING,
    Info = abi::OS_LOG_INFO,
    Debug = abi::OS_LOG_DEBUG,
}

/// Строка собирается на стеке: журнал работает и тогда, когда память кончилась. Лишнее отрезается.
struct Line {
    text: [u8; 192],
    used: usize,
}
impl Write for Line {
    fn write_str(&mut self, part: &str) -> fmt::Result {
        let part = &part[..part.floor_char_boundary(self.text.len() - self.used)]; // букву пополам не режем
        self.text[self.used..self.used + part.len()].copy_from_slice(part.as_bytes());
        self.used += part.len();
        Ok(())
    }
}

/// Строка в журнал. Удобнее макросы [`info!`](crate::info), [`warn!`](crate::warn) и [`error!`](crate::error).
pub fn print(level: Level, text: fmt::Arguments) {
    let mut line = Line { text: [0; 192], used: 0 };
    let _ = line.write_fmt(text);
    unsafe { system(abi::OS_SYS_LOG, [level as usize, line.text.as_ptr() as usize, line.used, 0, 0]) };
}

#[macro_export]
macro_rules! info { ($($part:tt)*) => { $crate::print($crate::Level::Info, format_args!($($part)*)) } }
#[macro_export]
macro_rules! warn { ($($part:tt)*) => { $crate::print($crate::Level::Warning, format_args!($($part)*)) } }
#[macro_export]
macro_rules! error { ($($part:tt)*) => { $crate::print($crate::Level::Error, format_args!($($part)*)) } }

/// Паника — это сбой модуля: сообщение в журнал и запретная команда. Ядро снимет процесс и, если это
/// служба с `restart always`, запустит её заново. На ПК паникой занимается `std`: проверка кончается.
#[cfg(target_arch = "riscv32")]
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    match info.location() {
        Some(place) => crate::error!("panic, {}:{}: {}", place.file(), place.line(), info.message()),
        None => crate::error!("panic: {}", info.message()),
    }
    unsafe { core::arch::asm!("unimp", options(noreturn)) }
}
