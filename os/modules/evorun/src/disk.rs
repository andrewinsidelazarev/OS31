//! Дискета TR-DOS: образы TRD и SCL.
//!
//! ВИРТУАЛЬНЫЙ ДИСКОВОД. У TS-Conf есть режим VDOS: TR-DOS обращается к контроллеру дисковода, а плата вместо него зовёт программу в странице
//! `#FF`. Эта программа и «модуль 2» в странице `#FE` — из плагина WC «TR-DOS Mounter» (автор KOSHI), без изменений. Модуль 2 по дорожке и
//! сектору находит данные, а где их искать, написано в его таблице: по байту на дисковод —
//!   1, 2 — диск Nemo, 3 — первая карта SD, 8 — вторая: номера секторов файла лежат в странице `#FC`, по 4 байта на каждые 512 байтов образа;
//!   5 — память Evo: вся дискета лежит в страницах `#C0`…`#E7`.
//! Первое лучше: игра пишет прямо в файл. Но дисков SMUC модуль 2 не знает, а до флешки и карты Tang Evo сама не доберётся — такие образы
//! и все SCL живут в памяти.
//!
//! TRD — дискета как есть: дорожка за дорожкой, по 16 секторов в 256 байтов. На дорожке 0 — каталог (128 записей по 16 байтов) и сведения о диске.
//! SCL — та же дискета без пустых мест: «SINCLAIR», число файлов, их записи по 14 байтов (без места на диске), потом данные подряд.
use crate::plan::{LAST, Look, Plan, Routine, Step, title};
use crate::text::to_866;
use os::{
    abi::*,
    alloc::{vec, vec::Vec},
};

static EMULATOR: &[u8] = include_bytes!("../blobs/emu.bin");
static MODULE: &[u8] = include_bytes!("../blobs/mod.bin");
/// Загрузчик QC: показывает, что на дискете, и запускает.
static LOADER: &[u8] = include_bytes!("../blobs/qc.bin");
/// Последний шаг. Выбор пользователя в нём — на смещениях 2…5 (evo/z80/fin_img.asm).
static CODE: &[u8] = include_bytes!("../blobs/img.bin");

const EMULATOR_PAGE: u8 = 0xFF;
const MODULE_PAGE: u8 = 0xFE;
const TABLE_PAGE: u8 = 0xFC;
const LOADER_PAGE: u8 = 7;
const MEMORY_PAGE: u8 = 0xC0;
/// Таблица секторов дисковода A: 2048 номеров, 1 МБ образа. Дальше её не бывает: за ней — таблица дисковода B.
const TABLE: usize = 0x2000;
/// Дискета в памяти: 160 дорожек.
const MEMORY: usize = 160 * TRACK;
const TRACK: usize = 16 * SECTOR;
const SECTOR: usize = 256;
/// Сведения о диске — девятый сектор.
const INFO: usize = 8 * SECTOR;
pub const HEAD: usize = 9 * SECTOR;
const SIGN: &[u8] = b"SINCLAIR";
/// Запись каталога: столько из неё есть в SCL, остальное — первый сектор и дорожка.
const ENTRY: usize = 14;
const FILES: usize = 128;

/// Образ, который игра сможет читать и писать прямо на диске Evo.
pub struct Direct {
    /// Как модуль 2 называет этот диск.
    pub drive: u8,
    /// Карта SD понимает номера секторов, а не байтов. Для дисков IDE не важно.
    pub by_blocks: bool,
    /// Сектора файла на диске по порядку: первый и сколько подряд.
    pub pieces: Vec<(u32, u32)>,
}
/// Как модуль 2 называет диск `EVO_SD` и другие.
pub fn drive(device: u32) -> Option<u8> {
    match device {
        EVO_SD => Some(3),
        EVO_NEMO_MASTER => Some(1),
        EVO_NEMO_SLAVE => Some(2),
        EVO_SD2 => Some(8),
        _ => None,
    }
}

/// SCL с именем `.trd` и наоборот встречаются: решает содержимое.
pub fn look(head: &[u8], size: u64) -> Look {
    if head.starts_with(SIGN) {
        let files = head.get(8).map_or(0, |&files| usize::from(files));
        // Длины файлов в секторах стоят в каталоге. Данных меньше, чем обещано, — архив обрезан: игра получила бы вместо конца файла то, что лежало в
        // памяти Evo раньше. Больше, чем бывает на дискете, — так игры иногда раздают нарочно, и лишнее в хвосте им не мешает.
        let names = head.get(9..9 + ENTRY * files).unwrap_or_default();
        let sectors: usize = names.chunks_exact(ENTRY).map(|entry| usize::from(entry[13])).sum();
        let whole = (9 + ENTRY * files + sectors * 256) as u64;
        let problem = if (1..=FILES).contains(&files) && !names.is_empty() && sectors > 0 && size >= whole { 0 } else { EVORUN_E_BROKEN };
        return Look { kind: EVORUN_SCL, problem, ..Look::default() };
    }
    if head.len() < HEAD {
        return Look::bad(EVORUN_TRD, EVORUN_E_KIND);
    }
    let info = &head[INFO..HEAD];
    // Отметка TR-DOS или вид диска (80 или 40 дорожек, одна сторона или две): хоть что-то должно сойтись, иначе это не дискета.
    let disk = info[0xE7] == 0x10 || (0x16..=0x19).contains(&info[0xE3]);
    Look { kind: EVORUN_TRD, problem: if disk { 0 } else { EVORUN_E_KIND }, title: title(&info[0xF5..0xFD]), clock: 0 }
}

/// `choice` — способ, частота, кэш, память; `name` — имя файла: его показывает плагин WC.
pub fn plan(kind: u32, head: &[u8], size: u64, name: &str, choice: [u8; 4], direct: Option<Direct>) -> Plan {
    let mut module = MODULE.to_vec();
    module.resize(0x2000, 0);
    module[8..12].copy_from_slice(&[5, 0xFF, 0xFF, 0xFF]); // дисковод A — в памяти, B, C и D нет
    module[12..14].fill(1);
    module[0x20..0x60].fill(0xFF);
    module[0x20..0x30].fill(b' ');
    module[0x20..0x30].iter_mut().zip(name.chars()).for_each(|(to, letter)| *to = to_866(letter));
    let mut steps = match direct {
        _ if kind == EVORUN_SCL => {
            let (catalog, data) = catalog(head);
            let bytes = (size - data as u64).min((MEMORY - TRACK) as u64) as usize;
            vec![Step::put(MEMORY_PAGE, 0, catalog), Step::File { from: data as u64, size: bytes, page: MEMORY_PAGE, offset: TRACK }]
        }
        None => vec![Step::File { from: 0, size: size.min(MEMORY as u64) as usize, page: MEMORY_PAGE, offset: 0 }],
        Some(direct) => {
            module[8] = direct.drive;
            module[12..14].fill(direct.by_blocks.into());
            vec![Step::put(TABLE_PAGE, 0, table(&direct.pieces))]
        }
    };
    steps.push(Step::put(EMULATOR_PAGE, 0, EMULATOR));
    // Начальная настройка эмулятора: его адрес 0.
    steps.push(Step::Call(Routine { pages: [EMULATOR_PAGE, 5, 0], address: 0, hl: 0, de: 0, ix: 0 }));
    steps.push(Step::put(MODULE_PAGE, 0, module));
    if u32::from(choice[0]) == EVORUN_BOOT {
        let mut loader = LOADER.to_vec();
        loader.resize(0x4000, 0);
        steps.push(Step::put(LOADER_PAGE, 0, loader));
    }
    let mut code = CODE.to_vec();
    code[2..6].copy_from_slice(&choice);
    steps.push(Step::put(LAST, 0, code));
    Plan { steps, last: (LAST, 0), variables: true }
}

/// Номера секторов образа. `#FF` — сектора нет.
fn table(pieces: &[(u32, u32)]) -> Vec<u8> {
    let sectors = pieces.iter().flat_map(|&(first, count)| (0..count).map(move |at| first + at));
    let mut table: Vec<u8> = sectors.take(TABLE / 4).flat_map(u32::to_le_bytes).collect();
    table.resize(TABLE, 0xFF);
    table
}

/// Каталог дискеты по заголовку SCL и где в файле начинаются данные. Файлы лежат друг за другом с дорожки 1. Всё — как у WC (`SCL_RAM`),
/// вплоть до мелочей: за последней записью стоит начало свободного места, а вид диска — ноль.
fn catalog(head: &[u8]) -> (Vec<u8>, usize) {
    let files = usize::from(head[8]);
    let (entries, _) = head[9..9 + ENTRY * files].as_chunks::<ENTRY>();
    let mut out = vec![0; HEAD];
    let (mut free, mut used, mut deleted) = (16, 0, 0);
    for (at, entry) in entries.iter().enumerate() {
        let to = &mut out[at * 16..at * 16 + 16];
        to[..ENTRY].copy_from_slice(entry);
        to[ENTRY..].copy_from_slice(&place(free));
        free += usize::from(entry[13]);
        used += u16::from(entry[13]);
        deleted += u8::from(entry[0] == 1);
    }
    out[files * 16 + ENTRY..files * 16 + 16].copy_from_slice(&place(free));
    let info = &mut out[INFO..];
    info[0] = 0; // при 128 файлах сюда не попадает ничего, кроме начала свободного места
    info[0xE1..0xE3].copy_from_slice(&place(free));
    info[0xE4] = head[8];
    if let Some(left) = (159u16 * 16).checked_sub(used) {
        info[0xE5..0xE7].copy_from_slice(&left.to_le_bytes());
    }
    info[0xE7] = 0x10;
    info[0xEA..0xF3].fill(b' ');
    info[0xF4] = deleted;
    (out, 9 + ENTRY * files)
}
/// Номер сектора от начала дискеты → сектор и дорожка.
fn place(sector: usize) -> [u8; 2] {
    [(sector % 16) as u8, (sector / 16) as u8]
}
