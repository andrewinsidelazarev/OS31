//! Файл программы → план: что и куда положить в память Evo и чем это запустить.
//!
//! Правила у каждого вида файла свои, поэтому их разбор — в отдельных файлах: `spg`, `hobeta`, `disk`. А исполняет любой план один и тот же
//! `load`: он не знает, что загружает.
//!
//! ПАМЯТЬ EVO — 256 страниц по 16 КБ. Страница 2 и `#E8`…`#EF` заняты программой OS.SPG: что должно лечь в них, кладём в «тени» — в другие
//! страницы, а на место его переносит последний шаг: короткий код в странице `LAST`, которому OS.SPG и отдаёт управление. Номера страниц
//! те же, что у Wild Commander, а нужны они самой программе — служба берёт свободные (`Room`).
use crate::text::from_866;
use os::alloc::{borrow::Cow, string::String, vec::Vec};

/// Упакованный блок SPG, пока его не распаковали.
pub const PACKED: u8 = 0xF4;
/// Тени страниц 5 и 2.
pub const SHADOW5: u8 = 0xF5;
pub const SHADOW2: u8 = 0xF6;
/// Последний шаг. Он работает в окне `#0000`.
pub const LAST: u8 = 0xF7;
pub const PAGE: usize = 0x4000;
/// Страницы, где до запуска живёт OS.SPG, — кроме второй.
pub const AGENT: core::ops::RangeInclusive<u8> = 0xE8..=0xEF;
/// Столько первых байтов файла хватает, чтобы узнать о нём всё.
pub const HEAD: usize = 4096;

pub enum Step {
    /// Положить байты. Не помещаются в страницу — продолжить в следующей.
    Put { page: u8, offset: usize, data: Cow<'static, [u8]> },
    /// Положить кусок файла.
    File { from: u64, size: usize, page: u8, offset: usize },
    /// Вызвать подпрограмму, которая уже в памяти.
    Call(Routine),
}
impl Step {
    pub fn put(page: u8, offset: usize, data: impl Into<Cow<'static, [u8]>>) -> Step {
        Step::Put { page, offset, data: data.into() }
    }
    /// Страница, заполненная нулями.
    pub fn clean(page: u8) -> Step {
        static ZEROS: [u8; PAGE] = [0; PAGE];
        Step::put(page, 0, &ZEROS[..])
    }
    /// Сколько байтов ляжет в память.
    pub fn size(&self) -> usize {
        match self {
            Step::Put { data, .. } => data.len(),
            Step::File { size, .. } => *size,
            Step::Call(_) => 0,
        }
    }
}
/// Подпрограмма: страницы трёх окон (`#8000` занято самой OS.SPG), адрес и регистры.
pub struct Routine {
    pub pages: [u8; 3],
    pub address: u16,
    pub hl: u16,
    pub de: u16,
    pub ix: u16,
}

/// Свободные страницы: ни программе, ни OS.SPG они не нужны.
pub struct Room([bool; 256]);
impl Room {
    /// `program` — страницы, которые занимает программа. Страница 5 — это экран: её занимает любая.
    pub fn new(program: impl Iterator<Item = u8>) -> Room {
        let mut free = [true; 256];
        program.chain(AGENT).chain([2, 5]).for_each(|page| free[usize::from(page)] = false);
        Room(free)
    }
    pub fn count(&self) -> usize {
        self.0.iter().filter(|&&free| free).count()
    }
    /// Занять страницу: эту, а если она не свободна — самую верхнюю из свободных.
    pub fn take(&mut self, wish: u8) -> u8 {
        let page = if self.0[usize::from(wish)] { wish } else { self.0.iter().rposition(|&free| free).unwrap_or(0) as u8 };
        self.0[usize::from(page)] = false;
        page
    }
}

pub struct Plan {
    pub steps: Vec<Step>,
    /// Где последний шаг: страница окна `#0000` и адрес.
    pub last: (u8, u16),
    /// Вернуть ли в страницу 5 системные переменные Бейсика: их ждут программы, которым нужно ПЗУ.
    pub variables: bool,
}

/// Что известно о файле по его первым байтам.
#[derive(Default)]
pub struct Look {
    /// `EVORUN_SPG` и другие.
    pub kind: u32,
    /// 0 — можно запускать, иначе `EVORUN_E_...`.
    pub problem: u32,
    pub title: String,
    pub clock: u32,
}
impl Look {
    pub fn bad(kind: u32, problem: u32) -> Look {
        Look { kind, problem, ..Look::default() }
    }
}

/// Имя или описание из файла: пробелы и нули по краям не нужны.
pub fn title(bytes: &[u8]) -> String {
    bytes.iter().map(|&byte| from_866(byte)).collect::<String>().trim().into()
}
pub fn half(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}
