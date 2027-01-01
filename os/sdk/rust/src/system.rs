//! Команда `ecall`, ошибки и время.
use crate::abi;
use core::{fmt, time::Duration};

/// Вызвать ядро. Возвращает регистры `a0` и `a1`.
///
/// # Safety
/// Ядро пишет по переданным адресам, а компилятор этого не видит: адреса должны вести в память, которую
/// вызывающий вправе менять. Чужую память ядро не тронет — вернёт `OS_E_BAD_ADDRESS`.
#[cfg(target_arch = "riscv32")]
#[inline(always)]
pub unsafe fn system(number: u32, a: [usize; 5]) -> (i32, u32) {
    let (low, high);
    unsafe {
        // Целые регистры, кроме a0 и a1, ядро сохраняет; временные регистры FPU — нет.
        core::arch::asm!("ecall", in("a7") number, inlateout("a0") a[0] => low, inlateout("a1") a[1] => high,
             in("a2") a[2], in("a3") a[3], in("a4") a[4],
             lateout("ft0") _, lateout("ft1") _, lateout("ft2") _, lateout("ft3") _, lateout("ft4") _, lateout("ft5") _,
             lateout("ft6") _, lateout("ft7") _, lateout("ft8") _, lateout("ft9") _, lateout("ft10") _, lateout("ft11") _,
             lateout("fa0") _, lateout("fa1") _, lateout("fa2") _, lateout("fa3") _, lateout("fa4") _, lateout("fa5") _,
             lateout("fa6") _, lateout("fa7") _, options(nostack));
    }
    (low, high)
}

/// То же на ПК: отвечает ядро-заменитель.
///
/// # Safety
/// Как у настоящего.
#[cfg(not(target_arch = "riscv32"))]
pub unsafe fn system(number: u32, a: [usize; 5]) -> (i32, u32) {
    unsafe extern "C" {
        fn host_system(number: u32, a: *const usize, high: *mut u32) -> i32;
    }
    let mut high = 0;
    let low = unsafe { host_system(number, a.as_ptr(), &mut high) };
    (low, high)
}

/// То же, но с ответом «число или ошибка».
#[inline(always)]
pub(crate) unsafe fn ask(number: u32, a: [usize; 5]) -> Result<u32> {
    result(unsafe { system(number, a) }.0)
}
pub(crate) fn result(status: i32) -> Result<u32> {
    u32::try_from(status).map_err(|_| Error(status))
}

/// Ошибка ядра или службы: число `OS_E_...`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Error(i32);
pub type Result<T = (), E = Error> = core::result::Result<T, E>;

impl Error {
    pub const BAD_ADDRESS: Error = Error(abi::OS_E_BAD_ADDRESS);
    pub const BAD_VALUE: Error = Error(abi::OS_E_BAD_VALUE);
    pub const NO_MEMORY: Error = Error(abi::OS_E_NO_MEMORY);
    pub const BAD_HANDLE: Error = Error(abi::OS_E_BAD_HANDLE);
    pub const ABSENT: Error = Error(abi::OS_E_ABSENT);
    pub const DENIED: Error = Error(abi::OS_E_DENIED);
    pub const TIMEOUT: Error = Error(abi::OS_E_TIMEOUT);
    /// Служба упала и запущена заново: открытых файлов и подписок этого клиента она уже не помнит.
    pub const RESTARTED: Error = Error(abi::OS_E_RESTARTED);
    pub const STOPPED: Error = Error(abi::OS_E_STOPPED);
    pub const TOO_BIG: Error = Error(abi::OS_E_TOO_BIG);
    pub const FULL: Error = Error(abi::OS_E_FULL);
    pub const NOT_FOUND: Error = Error(abi::OS_E_NOT_FOUND);
    pub const EXISTS: Error = Error(abi::OS_E_EXISTS);
    pub const IO: Error = Error(abi::OS_E_IO);
    pub const NO_SPACE: Error = Error(abi::OS_E_NO_SPACE);
    pub const NO_OPERATION: Error = Error(abi::OS_E_NO_OPERATION);
    pub const BAD_MODULE: Error = Error(abi::OS_E_BAD_MODULE);
    pub const CHANGED: Error = Error(abi::OS_E_CHANGED);
    pub const NO_MEDIA: Error = Error(abi::OS_E_NO_MEDIA);
    pub const READ_ONLY: Error = Error(abi::OS_E_READ_ONLY);
    pub const BUSY: Error = Error(abi::OS_E_BUSY);
    /// Программа собрана для более новой ОС.
    pub const NEWER: Error = Error(abi::OS_E_NEWER);

    /// Человек не пускает программу так далеко в сеть (`abi/net.h`, «Кому можно в сеть»). У ядра ошибок с такими числами нет: их ставит этот SDK,
    /// чтобы запрет не выглядел молчащим сервером.
    pub(crate) fn closed(wanted: u32) -> Error {
        Error(CLOSED - wanted.min(abi::NET_ACCESS_ALL) as i32)
    }
    /// Какого доступа к сети программе не хватило; `None` — дело не в нём.
    pub fn barred(self) -> Option<crate::net::Access> {
        u32::try_from(CLOSED - self.0).ok().filter(|wanted| *wanted <= abi::NET_ACCESS_ALL).map(crate::net::Access::from)
    }

    /// Число для ответа клиенту или кода завершения.
    pub fn code(self) -> i32 {
        self.0
    }
    /// Ошибка по её числу `OS_E_...`: так её пересылают через службу. Число не отрицательное — это не ошибка: тогда `BAD_VALUE`.
    pub fn of(code: i32) -> Error {
        if code < 0 { Error(code) } else { Error::BAD_VALUE }
    }
}
const CLOSED: i32 = -1000;
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.barred().is_some() {
            return f.write_str("the user does not let it use the network");
        }
        match abi::ERRORS.iter().find(|known| known.0 == self.0) {
            Some(known) => f.write_str(known.1),
            None => write!(f, "error {}", self.0),
        }
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// Ждать без ограничения времени.
pub const FOREVER: Duration = Duration::MAX;

/// Ядро считает сроки в миллисекундах. Неполная округляется вверх: ждать меньше просимого нельзя.
pub(crate) fn milliseconds(time: Duration) -> usize {
    if time == FOREVER {
        return abi::OS_FOREVER as usize;
    }
    let rest = u64::from(time.subsec_nanos().div_ceil(1_000_000));
    let whole = time.as_secs().saturating_mul(1000).saturating_add(rest);
    whole.min(u64::from(abi::OS_FOREVER - 1)) as usize
}

/// Микросекунды с включения.
pub fn clock_us() -> u64 {
    let (low, high) = unsafe { system(abi::OS_SYS_CLOCK, [0; 5]) };
    u64::from(high) << 32 | u64::from(low as u32)
}

/// Заполнить случайными числами. Их нельзя ни предсказать, ни повторить: годятся для ключей.
pub fn random(to: &mut [u8]) -> Result {
    unsafe { ask(abi::OS_SYS_RANDOM, [to.as_mut_ptr() as usize, to.len(), 0, 0, 0]) }.map(|_| ())
}

/// Заснуть.
pub fn sleep(time: Duration) {
    unsafe { system(abi::OS_SYS_SLEEP, [milliseconds(time), 0, 0, 0, 0]) };
}
