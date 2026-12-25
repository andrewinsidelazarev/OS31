//! Микросхема часов Evo: ячейки с двумя цифрами, десятки — в старших четырёх разрядах, единицы — в младших: 37 хранится как 0x37.
use core::time::Duration;
use os::{
    abi::*,
    evo::{Evo, Refusal},
    time::Date,
};

/// Ячейки секунд, минут, часов, числа, месяца, года и режима.
const CELLS: [u8; 7] = [0x00, 0x02, 0x04, 0x07, 0x08, 0x09, 0x0B];
const MODE: u8 = CELLS[6];
/// Разряд режима: числа двоичные, а не по цифрам.
const BINARY: u8 = 0x04;
/// Режимы: идёт правка — часы замерли; часы идут. Оба — 24 часа, по цифрам.
const EDIT: u8 = 0x82;
const RUN: u8 = 0x02;

fn digits(value: u8) -> Option<u32> {
    let (tens, ones) = (value >> 4, value & 15);
    (tens <= 9 && ones <= 9).then(|| u32::from(tens * 10 + ones))
}
const NOT_SET: Refusal = Refusal(EVO_E_CLOCK);

/// Что показывают часы — секунды с 1970 года, как если бы они шли по Гринвичу. `EVO_E_CLOCK` — в часах не время: батарейка села.
pub fn read(evo: &Evo) -> Result<u32, Refusal> {
    // Секунды — первыми и последними. Разные — посреди чтения сменилась секунда, а с ней могли смениться и минута, и сутки: прочитать
    // снова.
    let mut order = [0; 8];
    order[..7].copy_from_slice(&CELLS);
    for _ in 0..3 {
        let mut cells = [0; 8];
        evo.order(EVO_ORDER_CELLS_GET, 0, &order, &mut cells)?;
        if cells[0] != cells[7] {
            continue;
        }
        let value = |i: usize| if cells[6] & BINARY != 0 { Some(cells[i].into()) } else { digits(cells[i]) };
        let date = || Some(Date { second: value(0)?, minute: value(1)?, hour: value(2)?, day: value(3)?, month: value(4)?, year: 2000 + value(5)? });
        return date().filter(|date| date.year <= 2099 && date.second <= 59).and_then(Date::seconds).ok_or(NOT_SET);
    }
    Err(NOT_SET) // секунды меняются при каждом чтении: это не часы
}

/// Поставить часы и сверить, что поставилось.
pub fn set(evo: &Evo, seconds: u32) -> Result<(), Refusal> {
    let Date { year, month, day, hour, minute, second } = Date::of(seconds);
    if !(2000..=2099).contains(&year) {
        return Err(Refusal(EVO_E_PARAM));
    }
    let mut order = [MODE, EDIT, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, MODE, RUN];
    for (pair, (cell, value)) in order[2..14].chunks_exact_mut(2).zip(CELLS.iter().zip([second, minute, hour, day, month, year - 2000]).rev()) {
        pair.copy_from_slice(&[*cell, (value / 10 << 4 | value % 10) as u8]);
    }
    evo.order(EVO_ORDER_CELLS_SET, 0, &order, &mut [])?;
    if read(evo)?.wrapping_sub(seconds) <= 2 { Ok(()) } else { Err(Refusal(EVO_E_VERIFY)) }
}
/// Дождаться начала следующей секунды: часы Evo знают только целые.
pub fn wait_second(microseconds: u32) {
    os::sleep(Duration::from_micros(u64::from(1_000_000 - microseconds)));
}
