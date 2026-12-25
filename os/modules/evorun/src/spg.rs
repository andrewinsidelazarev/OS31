//! Программа SPG 1.0.
//!
//! ФОРМАТ (pentevo/docs/Formats/SPGv1_0.txt). Заголовок — 1024 байта:
//!   `#00` описание, 32 знака; `#20` «SpectrumProg»; `#2C` версия, `#10` — это 1.0; `#30` адрес запуска, `#32` стек, `#34` страница окна
//!   `#C000`; `#35` частота (разряды 0–1) и прерывания (разряд 2); `#38` куда положить последние 15 байтов загрузчика;
//!   `#100` таблица блоков, по 3 байта: место в странице кусками по 512 (разряд 7 — блок последний); размер в таких же кусках минус один и
//!   упаковка в разрядах 6–7 (0 — нет, 1 — MegaLZ, 2 — Hrust); страница.
//! За заголовком — данные блоков, подряд.
//!
//! ПОРЯДОК — как у Wild Commander, а последний шаг — тот же код, которым SPG запускают загрузчик ОС и коммандер (evo/z80/fin_spg.asm). Он сам
//! читает заголовок, поэтому заголовок лежит с ним в одной странице.
//!
//! СТРАНИЦЫ. По описанию формата программе отданы `#00`…`#DF`, но большие игры берут и выше: WC их не ограничивает. Поэтому годятся любые, лишь
//! бы рядом поместился загрузчик. Блок для страницы, где живёт OS.SPG, ждёт в свободной, и на место его переносит `Spread` из fin_spg.asm.
use crate::plan::{AGENT, HEAD, LAST, Look, PACKED, Plan, Room, Routine, SHADOW2, SHADOW5, Step, half, title};
use os::{
    abi::*,
    alloc::{vec, vec::Vec},
};

/// Последний шаг, перенос страниц и оба распаковщика — на своих местах в странице.
static CODE: &[u8] = include_bytes!("../blobs/spg.bin");
const HEADER: usize = 1024;
const HEADER_AT: usize = 0x1000;
/// Перенос страниц: где в последнем шаге стоят номера теней 2 и 5; число страниц и пары «откуда, куда»; сам код.
const SPOTS: usize = 0x0C00;
const MOVES: usize = SPOTS + 4;
const SPREAD: u16 = MOVES as u16 + 1 + 2 * 8;
const MEGALZ: u16 = 0x0D00;
const HRUST: u16 = 0x0E00;
/// Начало окна `#4000`: там стоит страница с упакованным блоком.
const FROM: u16 = 0x4000;
const SECTOR: usize = 512;

struct Block {
    offset: usize,
    size: usize,
    pack: u8,
    page: u8,
}
/// Блоки по таблице заголовка. Последний отмечен; без отметки их 256.
fn blocks(head: &[u8]) -> impl Iterator<Item = Block> {
    let mut over = false;
    head[0x100..0x400].as_chunks::<3>().0.iter().map_while(move |&[place, size, page]| {
        let last = core::mem::replace(&mut over, place & 0x80 != 0);
        (!last).then_some(Block { offset: usize::from(place & 0x1F) * SECTOR, size: (usize::from(size & 0x1F) + 1) * SECTOR, pack: size >> 6, page })
    })
}

pub fn look(head: &[u8], size: u64) -> Look {
    let bad = |problem| Look::bad(EVORUN_SPG, problem);
    if head.len() < HEADER || &head[0x20..0x2C] != b"SpectrumProg" {
        return bad(EVORUN_E_KIND);
    }
    match head[0x2C] {
        0..3 => return bad(EVORUN_E_OLD_SPG),
        0x10 => {}
        _ => return bad(EVORUN_E_NEW_SPG),
    }
    // Блок без упаковки не должен вылезать из своей страницы.
    let broken = |block: Block| block.pack == 3 || block.pack == 0 && block.offset + block.size > 0x4000;
    let whole = HEADER + blocks(head).map(|block| block.size).sum::<usize>();
    if blocks(head).any(broken) || size.next_multiple_of(SECTOR as u64) < whole as u64 {
        return bad(EVORUN_E_BROKEN);
    }
    // Последний шаг, две тени, место для упакованного блока — и по тени на каждую страницу, занятую OS.SPG.
    if room(head).count() < 4 + agents(head).count() {
        return bad(EVORUN_E_TOO_LONG);
    }
    Look { kind: EVORUN_SPG, problem: 0, title: title(&head[..0x20]), clock: u32::from(head[0x35] & 3).min(EVORUN_14) }
}

fn room(head: &[u8]) -> Room {
    Room::new(blocks(head).map(|block| block.page))
}
/// Страницы программы, где сейчас живёт OS.SPG.
fn agents(head: &[u8]) -> impl Iterator<Item = u8> {
    AGENT.filter(|&page| blocks(head).any(|block| block.page == page))
}

pub fn plan(head: &[u8], size: u64) -> Plan {
    const { assert!(HEADER <= HEAD) };
    let mut room = room(head);
    let [last, shadow5, shadow2, packed] = [LAST, SHADOW5, SHADOW2, PACKED].map(|page| room.take(page));
    let moves: Vec<[u8; 2]> = agents(head).map(|page| [room.take(page), page]).collect();
    let mut code = CODE.to_vec();
    for (at, page) in [(SPOTS, shadow2), (SPOTS + 2, shadow5)] {
        let spot = usize::from(half(CODE, at));
        code[spot] = page;
    }
    code[MOVES] = moves.len() as u8;
    code[MOVES + 1..][..2 * moves.len()].copy_from_slice(moves.as_flattened());
    // Экран программы начинается с нулей (так и у WC); страница 2 — тоже: иначе там осталось бы чужое.
    let mut steps = vec![Step::put(last, 0, code), Step::put(last, HEADER_AT, head[..HEADER].to_vec()), Step::clean(shadow5), Step::clean(shadow2)];
    let mut from = HEADER as u64;
    for block in blocks(head) {
        let page = match block.page {
            2 => shadow2,
            5 => shadow5,
            page => moves.iter().find(|&&[_, to]| to == page).map_or(page, |&[from, _]| from),
        };
        let bytes = size.saturating_sub(from).min(block.size as u64) as usize; // последний сектор файла бывает неполным
        let to = 0xC000 + block.offset as u16;
        if block.pack == 0 {
            steps.push(Step::File { from, size: bytes, page, offset: block.offset });
        } else {
            steps.push(Step::File { from, size: bytes, page: packed, offset: 0 });
            let (address, hl, ix) = if block.pack == 1 { (MEGALZ, FROM, 0) } else { (HRUST, 0, FROM) };
            steps.push(Step::Call(Routine { pages: [last, packed, page], address, hl, de: to, ix }));
        }
        from += block.size as u64;
    }
    Plan { steps, last: (last, SPREAD), variables: false }
}
