//! Начало и конец программы, запуск других программ, сведения о модулях.
use crate::{abi, exchange::Handle, exchange::word, system::*};
use alloc::{string::String, vec::Vec};
use core::{ptr, time::Duration};

/// Объявить главную функцию. Она может вернуть ничего, число (код завершения) или `os::Result`.
#[macro_export]
macro_rules! program {
    ($main:path) => {
        #[cfg_attr(target_arch = "riscv32", unsafe(export_name = "main"))] // это имя ждёт sdk/runtime.c
        #[cfg_attr(not(target_arch = "riscv32"), unsafe(export_name = "host_start"))] // а это — ядро-заменитель на ПК
        extern "C" fn os_program_main() -> i32 {
            $crate::Outcome::code($main())
        }
    };
}

/// Чем может кончиться главная функция.
pub trait Outcome {
    fn code(self) -> i32;
}
impl Outcome for () {
    fn code(self) -> i32 {
        0
    }
}
impl Outcome for i32 {
    fn code(self) -> i32 {
        self
    }
}
impl<T: Outcome> Outcome for Result<T> {
    fn code(self) -> i32 {
        match self {
            Ok(done) => done.code(),
            Err(why) => {
                crate::error!("stops: {why}");
                why.code()
            }
        }
    }
}

/// Запущенная программа.
pub struct Process(Handle);
/// Номер ручки — чтобы узнать, какая из своих программ кончилась ([`wait_any`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ProcessId(usize);

/// Как запустить программу.
#[derive(Default)]
pub struct Launch<'a> {
    pub arguments: &'a [u8],
    /// Какие права из её описания ей разрешить, через пробел: дать можно только то, что есть у самого.
    pub rights: &'a str,
    /// Где лежит приложение: этот текст ядро хранит, но не читает (`abi/programs.h`). Назвать его может только служба.
    pub place: &'a str,
    /// Её работу человек слышит, и опаздывать ей нельзя (`OS_LAUNCH_URGENT`). Поручиться так может только служба.
    pub urgent: bool,
    /// Она работает только на того, кто её запустил: чужие интерфейсы ей закрыты (`OS_LAUNCH_ALONE`).
    pub alone: bool,
}
/// Отказ ядра и слово к нему: при `ABSENT` — какого интерфейса нет.
pub type Refusal = (Error, String);

/// Чем она кончилась.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Exit {
    Code(i32),
    /// Сбой: причина процессора, запретный адрес и адрес команды.
    Fault {
        cause: i32,
        address: u32,
        pc: u32,
    },
    Killed,
    /// Служба зациклилась, и ядро её остановило.
    Hung,
}

impl Process {
    /// Запустить программу из памяти. Нужно право `spawn`. `rights` — как в [`Launch`].
    pub fn spawn(image: &[u8], arguments: &[u8], rights: &str) -> Result<Process> {
        Process::launch(image, &Launch { arguments, rights, ..Launch::default() }).map(|done| done.0).map_err(|refusal| refusal.0)
    }
    /// То же, но с местом приложения. Возвращает и номер процесса, под которым её знает ядро.
    pub fn launch(image: &[u8], how: &Launch) -> core::result::Result<(Process, u32), Refusal> {
        let mut order = abi::os_launch {
            size: size_of::<abi::os_launch>() as u32,
            rights: how.rights.as_ptr().cast(),
            rights_size: how.rights.len() as u32,
            place: how.place.as_ptr().cast(),
            place_size: how.place.len() as u32,
            flags: if how.urgent { abi::OS_LAUNCH_URGENT } else { 0 } | if how.alone { abi::OS_LAUNCH_ALONE } else { 0 },
            ..Default::default()
        };
        let words = [image.as_ptr() as usize, image.len(), how.arguments.as_ptr() as usize, how.arguments.len(), ptr::from_mut(&mut order) as usize];
        let started = unsafe { Handle::ask(abi::OS_SYS_SPAWN, words) };
        started.map(|handle| (Process(handle), order.process)).map_err(|why| (why, word(&order.missing).into()))
    }
    /// Взять обратно программу, запущенную раньше: так перезапущенная служба находит свои. Нужны право `spawn` и то, что ты — служба.
    pub fn take(number: u32) -> Result<Process> {
        unsafe { Handle::ask(abi::OS_SYS_TAKE, [number as usize, 0, 0, 0, 0]) }.map(Process)
    }
    pub fn id(&self) -> ProcessId {
        ProcessId(self.0.number())
    }
    pub fn wait(&self, time: Duration) -> Result<Exit> {
        let mut exit = abi::os_exit::default();
        unsafe { ask(abi::OS_SYS_WAIT, [self.0.number(), ptr::from_mut(&mut exit) as usize, milliseconds(time), 0, 0]) }?;
        Ok(exit.into())
    }
    pub fn kill(&self) -> Result {
        unsafe { ask(abi::OS_SYS_KILL, [self.0.number(), 0, 0, 0, 0]) }.map(drop)
    }
}

impl From<abi::os_exit> for Exit {
    fn from(exit: abi::os_exit) -> Exit {
        match exit.reason {
            abi::OS_EXIT_NORMAL => Exit::Code(exit.code),
            abi::OS_EXIT_FAULT => Exit::Fault { cause: exit.code, address: exit.address, pc: exit.pc },
            abi::OS_EXIT_HUNG => Exit::Hung,
            _ => Exit::Killed,
        }
    }
}

/// Дождаться конца любой из своих программ. Пока её `Process` жив, она будет первой и в следующий раз.
pub fn wait_any(time: Duration) -> Result<(ProcessId, abi::os_exit)> {
    let mut exit = abi::os_exit::default();
    let handle = unsafe { ask(abi::OS_SYS_WAIT, [0, ptr::from_mut(&mut exit) as usize, milliseconds(time), 0, 0]) }?;
    Ok((ProcessId(handle as usize), exit))
}

/// Программа, которая сейчас работает: из тех, что запущены через `spawn`.
pub struct Program {
    pub info: abi::os_program_info,
    /// Место, названное при запуске; пусто — это не приложение с диска.
    pub place: String,
}
impl Program {
    pub fn name(&self) -> &str {
        word(&self.info.name)
    }
}
/// Следующая работающая программа после той, у которой этот номер; 0 — первая. Нужно право `spawn`.
pub fn next_program(after: u32) -> Option<Program> {
    let (mut info, mut place) = (abi::os_program_info::default(), alloc::vec![0; abi::OS_PLACE_SIZE as usize]);
    let words = [after as usize, ptr::from_mut(&mut info) as usize, place.as_mut_ptr() as usize, place.len(), 0];
    let size = unsafe { ask(abi::OS_SYS_PROGRAM, words) }.ok()? as usize;
    place.truncate(size);
    Some(Program { info, place: String::from_utf8(place).unwrap_or_default() })
}

/// Параметры, с которыми запустили эту программу.
pub fn arguments() -> Result<Vec<u8>> {
    let size = unsafe { ask(abi::OS_SYS_ARGUMENTS, [0; 5]) }? as usize;
    let mut buffer = alloc::vec![0; size];
    unsafe { ask(abi::OS_SYS_ARGUMENTS, [buffer.as_mut_ptr() as usize, size, 0, 0, 0]) }?;
    Ok(buffer)
}

/// Сведения о модуле с этим номером; `None` — модули кончились.
pub fn module(index: u32) -> Option<abi::os_module_info> {
    let mut info = abi::os_module_info::default();
    unsafe { ask(abi::OS_SYS_MODULE, [index as usize, ptr::from_mut(&mut info) as usize, 0, 0, 0]) }.ok().map(|_| info)
}
impl abi::os_module_info {
    pub fn name(&self) -> &str {
        word(&self.name)
    }
}

/// Кто сколько времени занимал процессор, строка с этим номером; `None` — строки кончились. Первые две — простой и само ядро. Отвечают
/// только модулям ОС.
pub fn load(index: u32) -> Option<abi::os_load> {
    let mut row = abi::os_load::default();
    unsafe { ask(abi::OS_SYS_LOAD, [index as usize, ptr::from_mut(&mut row) as usize, 0, 0, 0]) }.ok().map(|_| row)
}
impl abi::os_load {
    pub fn name(&self) -> &str {
        word(&self.name)
    }
}

/// Сколько памяти свободно.
pub fn memory() -> Result<abi::os_memory_info> {
    let mut info = abi::os_memory_info::default();
    unsafe { ask(abi::OS_SYS_MEMORY, [ptr::from_mut(&mut info) as usize, 0, 0, 0, 0]) }.map(|_| info)
}
