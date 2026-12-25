//! Код hobeta — файл TR-DOS с заголовком в 17 байтов: имя (8), вид (1), адрес загрузки (2), длина (2), ноль, секторов (1), сумма (2).
//!
//! Правила — как у Wild Commander (pentevo, RUNNERS.ASM, `HOBAT`): длина меньше `#A000`, адрес не ниже `#6000`; загружается весь файл, а не
//! столько, сколько сказано в заголовке; что ушло за `#FFFF`, пропадает. Адрес загрузки — он же и адрес запуска.
use crate::plan::{LAST, Look, Plan, SHADOW2, Step, half, title};
use os::{abi::*, alloc::vec};

/// Последний шаг. Адрес запуска в нём — на смещении 2 (evo/z80/fin_hob.asm).
static CODE: &[u8] = include_bytes!("../blobs/hob.bin");
const HEADER: usize = 17;

pub fn look(head: &[u8]) -> Look {
    let problem = match head {
        _ if head.len() <= HEADER => EVORUN_E_KIND,
        _ if half(head, 11) >= 0xA000 => EVORUN_E_TOO_LONG,
        _ if half(head, 9) < 0x6000 => EVORUN_E_TOO_LOW,
        _ => 0,
    };
    Look { kind: EVORUN_HOBETA, problem, title: head.get(..8).map(title).unwrap_or_default(), clock: 0 }
}

pub fn plan(head: &[u8], size: u64) -> Plan {
    let start = usize::from(half(head, 9));
    let mut code = CODE.to_vec();
    code[2..4].copy_from_slice(&head[9..11]);
    let mut steps = vec![Step::put(LAST, 0, code), Step::clean(SHADOW2)];
    let end = (start as u64 + size - HEADER as u64).min(0x10000) as usize;
    // Окно #4000 — страница 5, #8000 — 2 (через тень), #C000 — 0.
    for (window, page) in [(0x4000, 5), (0x8000, SHADOW2), (0xC000, 0)] {
        let (first, last) = (start.max(window), end.min(window + 0x4000));
        if first < last {
            steps.push(Step::File { from: (HEADER + first - start) as u64, size: last - first, page, offset: first - window });
        }
    }
    Plan { steps, last: (LAST, 0), variables: true }
}
