//! Как выглядит окно. Размеры и краски дал дизайнер: `design/DESIGN.md`, раздел «Музыка», и `design/export/os_music.h`.
//!
//! ЧАСТИ. Рисунок разделён на части: обложка, подписи, время, строки списка. У каждой — своё место в окне. На экран уходят только те, что
//! изменились, и те, что лежат поверх них: секунда сменилась — рисуются четыре цифры, а не всё окно.
//!
//! ФОН ПЕСНИ — мягкое свечение вокруг обложки. Он посчитан один раз и лежит готовыми точками (`Ground`). Прежде чем рисовать на нём новые
//! буквы, часть возвращает под собой его точки, иначе новые буквы легли бы поверх старых.
//!
//! СВЕТЛАЯ ТЕМА рисуется слоями: тени, кромки, углубления (`depth.rs`). Тёмная — как была: одна краска на каждую часть.
//!
//! МЕНЮ И ТЕНИ. Тень прозрачная: нарисуешь её дважды — станет темнее. Поэтому меню рисуется с тенью только вместе со всем, что под ним, а
//! когда меняется лишь его строка — без тени.
//!
//! СТОЛБИКИ СПЕКТРА меняются 25 раз в секунду, и у них свой путь (`animate`): уходят только те полоски столбиков, цвет которых стал другим.
use crate::{Act, Cards, Drag, FRAME, Listed, Mood, Music, Popup, SECTIONS, depth, queue::Repeat};
use os::{
    abi::*,
    alloc::{borrow::ToOwned, format, string::String, vec, vec::Vec},
    icons::{self, Icon},
    library::Row,
    music::Phase,
    names::{name, parent},
    playlist,
    screen::*,
    shell::Shell,
    ui::{self, Field},
};

pub type Canvas<'a> = ui::Canvas<'a, Act>;

/// Меньше этого окно не делаем; с такой ширины список встаёт рядом с песней.
pub const MIN: (i32, i32) = (520, 460);
pub const SPLIT: i32 = 960;
/// Сторона миниатюры в строке библиотеки.
pub const THUMB: i32 = 38;
const PAD: i32 = 16;
const GAP: i32 = 10;
/// На сколько углубление под столбиками шире их самих с каждой стороны.
const WELL_AIR: i32 = 8;
/// Рамка вокруг обложки.
const RIM: i32 = 3;
/// Высота плашки «ИГРАЕТ»: её верх — вровень с верхом рамки обложки.
const BADGE: i32 = 28;
/// Кнопка из одного значка.
const CELL: i32 = 44;
const BUTTON: i32 = 40;
/// Полосы: с клавишами внизу, с выходом и громкостью над ней, с вкладками, поиском и разделом, с кнопками списка в узком окне.
const FOOT: i32 = 44;
const BAR: i32 = 68;
const TABS: i32 = 64;
const SEARCH: i32 = 54;
const TOOLS: i32 = 60;
/// Шаг строк списка и высота самой строки.
const STEP: i32 = 52;
const ROW: i32 = 48;
/// Поле внутри строки: слева до номера песни, справа — после её длины.
const ROW_END: i32 = 16;
/// Полоса времени и громкости: высота места для нажатия и поперечник ручки.
const HIT: i32 = 36;
const GRIP: i32 = 18;
/// Место под время слева над полоской: в него входит «1:23:45».
const CLOCK: i32 = 96;
/// Меню: ширина, шаг строк, высота заголовка, поля.
/// На столько точек тень выходит за меню.
const SHADOW: i32 = 60;
/// Столбиков спектра.
const BANDS: usize = 32;

/// Краски самой песни.
pub struct Paint {
    stage: u32,
    glow: u32,
    ink: u32,
    caption: u32,
    signal: u32,
    wait: u32,
    error: u32,
    meter: u32,
    groove: u32,
    disc: u32,
    sleeve: u32,
    rim: u32,
    /// Что видно за скруглёнными углами обложки.
    pub corner: u32,
    /// Отметка пика над столбиком и дно под столбиками; `None` — под ними фон песни.
    peak: u32,
    floor: Option<u32>,
    /// Плашка «читаю файл» и та её часть, что уже прочитана.
    wait_bg: u32,
    wait_done: u32,
    error_bg: u32,
    /// Знак на кнопке пуска; подложка играющей строки; дорожка прокрутки.
    play: u32,
    current: u32,
    rail: u32,
}
static NIGHT: Paint = Paint {
    stage: 0x0A1019,
    glow: 0x0F1F2A,
    ink: 0xE9F1F3,
    caption: 0x92A8B5,
    signal: 0x5CE2C6,
    wait: 0xFFC465,
    error: 0xFF7875,
    meter: 0x338F8A,
    groove: 0x305365,
    disc: 0x172F40,
    sleeve: 0x102230,
    rim: 0x050C13,
    corner: 0x050C13,
    peak: 0x5CE2C6,
    floor: None,
    wait_bg: 0x30291F,
    wait_done: 0x645030,
    error_bg: 0x301D23,
    play: 0x101B20,
    current: 0x203839,
    rail: 0x272E40,
};
static DAY: Paint = Paint {
    stage: 0xF4F7FE,
    glow: 0xACCFDA,
    ink: 0x181E34,
    caption: 0x54647C,
    signal: 0x007964,
    wait: 0xAC6007,
    error: 0xB73047,
    meter: 0x249C90,
    groove: 0xA0C2CC,
    disc: 0x111F36,
    sleeve: 0xEFF5FA,
    rim: 0xB4C6D6,
    corner: 0xFFFFFF,
    peak: 0x006B5D,
    floor: Some(depth::WELL_FLOOR),
    wait_bg: 0xFFF4DD,
    wait_done: 0xFFE1AD,
    error_bg: 0xFFEBEF,
    play: 0xFFFFFF,
    current: 0xD0F2EC,
    rail: 0xE6EBF4,
};
pub fn paint(look: &Look) -> &'static Paint {
    if look.light { &DAY } else { &NIGHT }
}

/// Краски кнопки режима: лицо, край и знак в покое; то же у недоступной; лицо под указателем и нажатой; лицо и знак включённой, её лицо под
/// указателем и нажатой.
struct Mode {
    rest: (u32, u32, u32),
    off: (u32, u32, u32),
    hot: u32,
    down: u32,
    on: (u32, u32),
    hot_on: u32,
    down_on: u32,
}
static MODES: [Mode; 2] = [
    Mode {
        rest: (0x30384E, 0x505B75, 0xF3F5FF),
        off: (0x282E40, 0x3A435A, 0x78859F),
        hot: 0x424C67,
        down: 0x252B40,
        on: (0xB5ACFF, 0x191735),
        hot_on: 0xCEC8FF,
        down_on: 0x9A90EB,
    },
    Mode {
        rest: (0xF9FAFF, 0xA9B9D0, 0x181E34),
        off: (0xE9EFF7, 0xC0CCDF, 0x6E7C96),
        hot: 0xFFFFFF,
        down: 0xD6DCF0,
        on: (0x5544C5, 0xFFFFFF),
        hot_on: 0x6756D9,
        down_on: 0x4334AA,
    },
];

/// Фон песни. Точек его мы не храним: вся сцена заняла бы 700 КБ, а нужна она полосками — под столбиками спектра и там, где что-то закрывали. Цвет
/// точки складывается из двух чисел — от её столбца и от её строки; они здесь и лежат, а сами точки считаются, когда их рисуют.
#[derive(Default)]
pub struct Ground {
    /// Для чего посчитан: размер, середина свечения, тема. Он же — примета для окна: сменилась — фон рисуется заново.
    made: (i32, i32, i32, i32, bool),
    across: Vec<u32>,
    down: Vec<u32>,
    /// Тёмная тема: цвет для каждой из 257 долей свечения и каждого из 16 мест узора.
    colors: Vec<u16>,
    /// Светлая: корень из суммы и цвета строки у середины свечения и у края.
    day: depth::Stage,
}
impl Ground {
    /// Свечение слабеет от середины обложки к краям. У экрана мало уровней цвета, и плавный переход лёг бы ступенями; узор в клетке 4 × 4
    /// подмешивает соседний уровень тем чаще, чем он ближе, — глаз видит середину между ними.
    fn make(&mut self, wide: i32, high: i32, x: i32, y: i32, look: &Look) {
        use depth::PATTERN;
        let made = (wide, high, x, y, look.light);
        if self.made == made {
            return;
        }
        *self = Ground { made, ..Ground::default() };
        if look.light {
            (self.across, self.down, self.day) = depth::stage(wide, high);
            return;
        }
        let paint = paint(look);
        let part = |color: u32, shift: u32| (color >> shift & 255) as i32;
        self.colors = vec![0u16; 257 * 16];
        for (at, color) in self.colors.iter_mut().enumerate() {
            let (glow, pattern) = ((at / 16) as i32, PATTERN[at / 4 % 4][at % 4]);
            let level = |shift: u32, most: i32| {
                let own = part(paint.stage, shift) * 256 + (part(paint.glow, shift) - part(paint.stage, shift)) * glow;
                ((own * most / 255 + pattern * 16) >> 8) as u16
            };
            *color = level(16, 31) << 11 | level(8, 63) << 5 | level(0, 31);
        }
        // Доля свечения: 1 − (dx / 410)² − (dy / 315)², здесь — в 1/65536.
        let far = |from: i32, count: i32, radius: i64| -> Vec<u32> {
            (0..count).map(|at| (i64::from(at - from).pow(2) * 65536 / (radius * radius)).min(65536) as u32).collect()
        };
        (self.across, self.down) = (far(x, wide, 410), far(y, high, 315));
    }
    /// Точки одной строки фона, от столбца `left`, сколько их поместится в `to`.
    fn row(&self, y: usize, left: usize, right: usize, to: &mut Vec<u8>) {
        let down = self.down[y];
        if self.made.4 {
            return self.day.row(y, left, &self.across[left..right], down, to);
        }
        for (x, across) in (left..).zip(&self.across[left..right]) {
            let glow = (65536u32.saturating_sub(across + down) >> 8) as usize;
            to.extend_from_slice(&self.colors[glow * 16 + y % 4 * 4 + x % 4].to_le_bytes());
        }
    }
    /// Вернуть точки фона на это место окна. Место побольше уйдёт на экран по частям.
    fn put(&self, paper: &mut Paper, area: Rect) {
        let (wide, high) = (self.made.0, self.made.1);
        let (left, top, right, bottom) = (area.x.max(0), area.y.max(0), area.right().min(wide), area.bottom().min(high));
        if right <= left || bottom <= top {
            return;
        }
        // Один шаг рисунка — не длиннее 64 КБ, а хватит и половины: больше памяти рисунку не понадобится.
        let line = ((right - left) * 2) as usize;
        let rows = (32000 / line.next_multiple_of(4)) as i32;
        let mut y = top;
        while y < bottom {
            let now = rows.min(bottom - y);
            let strip = Rect::new(left, y, right - left, now);
            paper.room(Steps::dots(strip));
            paper.make_rows(strip, |row, to| self.row((y + row) as usize, left as usize, right as usize, to));
            y += now;
        }
    }
}

/// Сколько точек дорожки шириной `w` пройдено. По её краям место на половину ручки.
fn passed(w: i32, part: f32) -> i32 {
    ((w - GRIP) as f32 * part + 0.5) as i32
}
/// Полоска времени в `area` была с приметой `old`, стала с `new` ([`View::rail_mark`]). Сдвинулась только ручка — какое место рисовать
/// заново. Место всегда из целых клеток: запись окна в службе экрана забывает прежний кусочек, когда новый закрывает его полностью, а
/// кусочки, сдвинутые на точку, оставляли бы в ней по полоске.
fn slid(old: u32, new: u32, area: Rect) -> Option<Rect> {
    /// Дальше этого от середины ручки нет ни ореола, ни тени.
    const REACH: i32 = 16;
    const CELL: i32 = 32;
    let (from, to) = ((old & 0xFFFF) as i32, (new & 0xFFFF) as i32);
    if old >> 16 != new >> 16 || from == 0 || to == 0 {
        return None;
    }
    // Место полоски шире самой полоски на пять точек с каждой стороны, а дорожка начинается ещё на половину ручки правее.
    let at = |long: i32| 5 + GRIP / 2 + long - 1;
    let left = (at(from.min(to)) - REACH).max(0) / CELL * CELL;
    let right = ((at(from.max(to)) + REACH) as u32).next_multiple_of(CELL as u32) as i32;
    Some(Rect::new(area.x + left, area.y, right.min(area.w) - left, area.h))
}

/// Имена частей, нижние — первыми.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Name {
    Ground,
    Cover,
    Mood,
    Tags,
    /// Подпись над столбиками или, на их месте, «читаю файл» и ошибка.
    Label,
    /// Углубление под столбиками: только в светлой теме.
    Well,
    Bands,
    /// Сколько прошло и сколько длится песня: первое меняется каждую секунду, второе — нет.
    Time,
    Length,
    Rail,
    Controls,
    Bar,
    Tabs,
    Search,
    Rows,
    Tools,
    Hints,
    Popup,
    Tip,
}
pub struct Part {
    pub name: Name,
    pub area: Rect,
    pub zones: Vec<ui::Zone<Act>>,
    steps: Steps,
    /// Тень и затемнение под меню.
    shade: Steps,
    /// Само меню, без тени: под ним ничего не видно. У остальных частей места нет.
    body: Rect,
    /// Сначала вернуть под собой фон песни.
    bed: bool,
    /// Примета того, чего нет в `steps`: какая обложка, сколько столбиков.
    key: u32,
}

/// На сколько подвинуть влево значок со словом за ним, чтобы пара стояла посередине кнопки. Рисунок бывает уже своей клетки
/// («играть»): пустое место слева от него видно как поле кнопки, а справа — нет, там всё равно промежуток. Возвращаем половину.
fn lead(icon: Icon, size: i32) -> i32 {
    let mut left = 24 * 64;
    for part in icon {
        // Ход и его точки: у хода в `SCREEN_BEZIER` их три, в `SCREEN_CURVE` две, у остальных одна. Нужна та, где перо остановилось.
        let mut at = 0;
        while at < part.numbers.len() {
            let points = match part.numbers[at] as u32 {
                SCREEN_BEZIER => 3,
                SCREEN_CURVE => 2,
                _ => 1,
            };
            left = left.min(i32::from(part.numbers[at + 2 * points - 1]));
            at += 2 * points + 1;
        }
    }
    left * size / (24 * 64) / 2
}

/// Где что стоит. Правила — у дизайнера, «Как разложить окно».
pub struct Layout {
    /// Ширина списка, высота места песни и его ширина.
    side: i32,
    deck: i32,
    player: i32,
    /// Поле слева и справа от песни, зазор после обложки, её сторона.
    pad: i32,
    gap: i32,
    pub art: i32,
    /// Блок подписей: высота и верх.
    high: i32,
    top: i32,
}
/// Куда ведёт строка меню «Куда играть».
#[derive(Clone, PartialEq, Eq)]
pub enum Goal {
    /// Выход звука ОС; `None` — как во всей ОС.
    Output(Option<String>),
    /// Звуковые карты Evo — все сразу: какой из них отдать песню, решает её формат.
    Cards,
}
pub struct Route {
    pub goal: Goal,
    pub label: String,
    /// Приписка мелко: какая именно карта играет или почему не играет.
    pub note: String,
    /// Имя значка: `icons::named`.
    pub icon: &'static str,
    /// Выбрана человеком: у этой строки галочка, и она одна.
    pub chosen: bool,
}
/// Имя карты по музыке, которую она играет: у платы, которая умеет больше, оно своё.
fn card_name(plays: u32) -> &'static str {
    const NAMES: [(u32, &str); 8] = [
        (EVO_CARD_FM, "TurboSound FM"),
        (EVO_CARD_TURBO, "TurboSound"),
        (EVO_CARD_AY, "AY"),
        (EVO_CARD_SAA, "SAA1099"),
        (EVO_CARD_MIDI, "MIDI SAM2695"),
        (EVO_CARD_OPL4, "MoonSound"),
        (EVO_CARD_OPL3, "OPL3"),
        (EVO_CARD_GS, "General Sound"),
    ];
    NAMES.iter().find(|(kind, _)| plays & kind != 0).map_or("", |(_, name)| name)
}
/// Какая строка списка верхняя, чтобы строка `at` была видна.
pub fn shown(top: usize, at: usize, rows: usize, total: usize) -> usize {
    let rows = rows.max(1);
    let top = if at < top { at } else { top.max((at + 1).saturating_sub(rows)) };
    top.min(total.saturating_sub(rows))
}
/// «1:23», а если дольше часа — «1:04:03».
fn clock(ms: u32) -> String {
    let (hours, minutes, seconds) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}
/// Что меню закрывает само, без тени: в светлой теме его рамка лежит на точку снаружи.
fn solid(day: bool, at: Rect) -> Rect {
    if day { at.inside(-1) } else { at }
}
fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
}

/// Кнопка: значок и, если помещается, слово.
struct Tool<'a> {
    icon: Icon,
    text: &'a str,
    act: Act,
    /// В покое без подложки.
    plain: bool,
    /// Сейчас нажимать нечего: кнопка бледная.
    able: bool,
    size: i32,
}
impl Tool<'_> {
    fn new(icon: Icon, act: Act) -> Tool<'static> {
        Tool { icon, text: "", act, plain: false, able: true, size: 22 }
    }
}

impl Music {
    // ---- Размеры ----

    pub fn layout(&self) -> Layout {
        let (wide, high) = self.size;
        let side = if self.split() {
            (120 + wide / 4).min(424)
        } else if self.list {
            wide
        } else {
            0
        };
        let deck = high - FOOT - BAR;
        let player = if self.split() { wide - side } else { wide };
        let block = player.min(864);
        let tight = block < 600;
        let pad = (player - block) / 2 + if tight { 20 } else { 32 };
        // В самом узком окне подписям остаётся 268 точек: тогда обложка — во всю высоту блока подписей.
        let (gap, reserve) = if tight { (20, 268) } else { (28, 300) };
        let art = (272 - (488 - deck) * 2 / 3).clamp(192, 272).min(player - 2 * pad - gap - reserve) / 2 * 2;
        let block = art.max(192);
        Layout { side, deck, player, pad, gap, art, high: block, top: (deck - 136 - block) / 2 }
    }
    /// Место обложки. Вокруг неё рамка, и поле слева считаем от рамки. Справа до края ближе всего в тёмной теме подписи, а в светлой — углубление
    /// под столбиками: оно на восемь точек шире их. От этого обложка в двух темах стоит чуть по-разному, а поля слева и справа одинаковые.
    fn sleeve(&self, l: &Layout) -> Rect {
        Rect::new(l.pad + RIM - if self.look.light { WELL_AIR } else { 0 }, l.top + (l.high - l.art) / 2, l.art, l.art)
    }
    /// Место строк открытого списка.
    fn list_area(&self, browse: bool) -> Rect {
        let l = self.layout();
        let top = TABS + if browse { 2 * SEARCH } else { 0 };
        let end = if self.split() { l.deck } else { l.deck - TOOLS };
        Rect::new(self.size.0 - l.side, top, l.side, end - top)
    }
    /// Сколько целых строк помещается.
    pub fn rows(&self, browse: bool) -> usize {
        (self.list_area(browse).h / STEP).max(1) as usize
    }
    fn list_top(&self) -> usize {
        if self.browse { self.shelf.top } else { self.top }
    }
    /// Верх первой видимой строки: лишнюю высоту делим сверху и снизу.
    fn first_row(&self) -> i32 {
        let area = self.list_area(self.browse);
        let seen = self.rows(self.browse).min(self.total());
        let spare = (area.h - seen as i32 * STEP) / 2;
        area.y + if seen < self.total() { spare } else { spare.min(6) }
    }
    /// Перед какой строкой встанет запись, если отпустить её на этой высоте.
    pub fn gap_at(&self, y: i32) -> usize {
        let step = ((y - self.first_row() + STEP / 2).div_euclid(STEP)).clamp(0, self.rows(false) as i32);
        (self.list_top() + step as usize).min(self.total())
    }
    /// Дорожка прокрутки: где она, длина бегунка, его сдвиг и на сколько строк список длиннее окна. Всё помещается — её нет.
    fn track(&self) -> Option<(Rect, i32, i32, usize)> {
        let (seen, all) = (self.rows(self.browse), self.total());
        if !self.list || all <= seen {
            return None;
        }
        let area = self.list_area(self.browse);
        // Полоса — посередине поля справа от строк.
        let track = Rect::new(area.right() - PAD / 2 - 2, area.y + 10, 4, area.h - 20);
        let grip = (i64::from(track.h) * seen as i64 / all as i64).clamp(28.min(i64::from(track.h)), i64::from(track.h)) as i32;
        let free = all - seen;
        Some((track, grip, (i64::from(track.h - grip) * self.list_top().min(free) as i64 / free as i64) as i32, free))
    }
    /// Бегунок: за него тащат.
    pub fn grip(&self) -> Option<Rect> {
        self.track().map(|(track, grip, at, _)| Rect::new(track.x + 2 - PAD / 2, track.y + at, PAD, grip))
    }
    /// Бегунок перетащили так, что его верх на высоте `y`: какая строка теперь верхняя.
    pub fn dragged(&self, y: i32) -> Option<usize> {
        let (track, grip, _, rows) = self.track()?;
        let free = (track.h - grip).max(1);
        Some(((y - track.y).clamp(0, free) as i64 * rows as i64 / free as i64) as usize)
    }
    /// На какой доле полосы времени или громкости стоит указатель.
    pub fn along(&self, act: Act, x: i32) -> f32 {
        let zone = self.drawn.iter().flat_map(|part| &part.zones).find(|zone| zone.act == act);
        zone.map_or(0.0, |zone| ((x - zone.at.x - GRIP / 2) as f32 / (zone.at.w - GRIP).max(1) as f32).clamp(0.0, 1.0))
    }

    // ---- Слова ----

    /// «1 песня», «2 песни», «5 песен». В языках, где форм две, хватает первой и последней.
    fn count(&self, what: &str, count: u32) -> String {
        let form = match (count % 10, count % 100) {
            _ if self.words.mark() != "ru" => {
                if count == 1 {
                    1
                } else {
                    5
                }
            }
            (_, 11..=14) => 5,
            (1, _) => 1,
            (2..=4, _) => 2,
            _ => 5,
        };
        format!("{count} {}", self.words.say(&format!("{what}.{form}")))
    }
    /// «MP3 · 320 кбит/с · 44,1 кГц · стерео»: только то, что сказано в самой песне.
    fn format_line(&self) -> String {
        let Some(about) = &self.sound.about else { return String::new() };
        let mut all = vec![about.format.to_uppercase()];
        if !about.chip.is_empty() {
            all.push(about.chip.clone());
        }
        if about.voices > 0 {
            all.push(self.count("channel", about.voices));
            if about.instruments > 0 {
                all.push(self.count("instrument", about.instruments));
            }
        } else {
            if about.bits > 0 {
                all.push(self.count("bit", about.bits));
            } else if about.bitrate > 0 {
                all.push(format!("{} {}", about.bitrate, self.words.say("kbps")));
            }
            let tenths = (about.rate + 50) / 100;
            let rest = if tenths % 10 > 0 { format!("{}{}", self.words.say("point"), tenths % 10) } else { String::new() };
            all.push(format!("{}{rest} {}", tenths / 10, self.words.say("khz")));
            all.push(match about.channels {
                1 => self.words.say("mono").into(),
                0 | 2 => self.words.say("stereo").into(),
                more => self.count("channel", more),
            });
        }
        all.retain(|one| !one.is_empty());
        all.join(" · ")
    }
    /// Выходы, между которыми можно выбирать.
    pub fn routes(&self) -> Vec<Route> {
        let label = |output: &os::sound::Output| match output.kind {
            AUDIO_DAC => self.words.say("output.dac").to_owned(),
            _ => format!("{} · Bluetooth", output.name),
        };
        // Выбранных наушников сейчас нет — играем вместе со всей ОС, и отмечено это.
        let own = self.route.as_ref().filter(|name| self.outputs.iter().any(|output| output.name == **name));
        let now = self
            .outputs
            .iter()
            .find(|output| output.current)
            .map(|output| format!(" ({})", if output.kind == AUDIO_DAC { label(output) } else { output.name.clone() }));
        let cards = self.on_cards();
        let system = Route {
            goal: Goal::Output(None),
            label: format!("{}{}", self.words.say("output.system"), now.unwrap_or_default()),
            note: String::new(),
            icon: "computer",
            chosen: !cards && own.is_none(),
        };
        let each = self.outputs.iter().map(|output| Route {
            goal: Goal::Output(Some(output.name.clone())),
            label: label(output),
            note: String::new(),
            icon: match output.kind {
                AUDIO_DAC => "dac",
                AUDIO_SPEAKER => "sound",
                _ => "headphones",
            },
            chosen: !cards && own == Some(&output.name),
        });
        let mut all: Vec<Route> = core::iter::once(system).chain(each).collect();
        if self.cards_here() {
            all.push(Route { goal: Goal::Cards, label: self.words.say("cards").into(), note: self.about_cards(), icon: "evo_card", chosen: cards });
        }
        all
    }
    /// Звуковые карты Evo по одной: имя и какую музыку играет. TurboSound FM — это и TurboSound, и AY, но карта она одна. Есть карты, которых ОС
    /// не видит, — их показываем, только когда играет их музыка или человек уже сказал, что такая у него стоит.
    /// Карту, которой в очереди нечего играть, не показываем вовсе. Пуста сама очередь — показываем все.
    pub fn devices(&self) -> Vec<(&'static str, u32)> {
        const FAMILIES: [u32; 5] = [EVO_CARD_AY | EVO_CARD_TURBO | EVO_CARD_FM, EVO_CARD_SAA, EVO_CARD_MIDI, EVO_CARD_OPL3 | EVO_CARD_OPL4, EVO_CARD_GS];
        let Cards::Found(cards) = self.cards else { return Vec::new() };
        let found = cards.found | cards.blind & (self.kind() | self.trusted);
        let wanted = if self.idle() { u32::MAX } else { self.kind() | self.queue.cards() };
        FAMILIES.iter().map(|family| family & found).filter(|plays| plays & wanted != 0).map(|plays| (card_name(plays), plays)).collect()
    }
    /// Есть ли звуковым картам Evo что играть. Нечего — нет и строки в меню: какой смысл предлагать General Sound песне MP3.
    fn cards_here(&self) -> bool {
        let wanted = self.kind() | self.queue.cards();
        // Играть ещё нечего — показываем всё, что есть: выбор помнится и с пустой очередью.
        if self.idle() {
            return match self.cards {
                Cards::Absent => false,
                Cards::Looking => self.chosen,
                Cards::Found(cards) => (cards.found | cards.old | self.trusted) != 0,
            };
        }
        match self.cards {
            Cards::Absent => false,
            Cards::Looking => wanted != 0,
            Cards::Found(cards) => (cards.found | cards.old | cards.blind & (self.kind() | self.trusted)) & wanted != 0,
        }
    }
    /// Песни нет, и очередь пуста.
    fn idle(&self) -> bool {
        self.path.is_empty() && self.queue.items.is_empty()
    }
    /// Играют ли сейчас карты: их выбрали, и музыка для них в очереди есть. Очередь без такой музыки звучит на обычном выходе.
    pub fn on_cards(&self) -> bool {
        self.chosen && self.cards_here()
    }
    /// Вторая строка пункта «Звуковые карты Evo»: какая из них играет нынешнюю песню, а если никакая — почему.
    fn about_cards(&self) -> String {
        let Cards::Found(cards) = self.cards else { return self.words.say("cards.looking").into() };
        let (kind, devices) = (self.kind(), self.devices());
        let dac = || format!("{} {}", self.words.say("cards.other"), self.words.say("output.dac"));
        // Карта стоит, но Evo до сброса работает с прежней OS.SPG, а та с этой картой говорить не умеет.
        if cards.old & kind != 0 || devices.is_empty() {
            return self.words.say("cards.old").into();
        }
        if let Some((name, plays)) = devices.iter().find(|(_, plays)| plays & kind != 0) {
            // SAA1099 и синтезатор MIDI только слушают: стоит ли такая карта, знает лишь человек.
            if (cards.found | self.trusted) & plays & kind == 0 {
                return format!("{name} {}", self.words.say("cards.blind"));
            }
            // Карта эту песню сыграла бы, но её заняла другая программа.
            let busy = self.on_cards() && self.card == 0 && self.sound.phase == Phase::Playing;
            return if busy { dac() } else { (*name).into() };
        }
        // Музыка почти та, но карта слабовата: сказать, чего не хватает.
        const AYS: u32 = EVO_CARD_AY | EVO_CARD_TURBO | EVO_CARD_FM;
        const OPLS: u32 = EVO_CARD_OPL3 | EVO_CARD_OPL4;
        if [AYS, OPLS].iter().any(|family| kind & family != 0 && devices.iter().any(|(_, plays)| plays & family != 0)) {
            return format!("{} {}", self.words.say("cards.needs"), card_name(kind));
        }
        if self.on_cards() && !self.idle() { dac() } else { devices.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ") }
    }
    /// Кнопка выхода: значок, полная подпись и короткая — одно имя устройства.
    pub fn route_now(&self) -> (Icon, String, String) {
        // Песня сейчас не открыта или не заиграла — на кнопке карта, которая её сыграет.
        let waits = matches!(self.sound.phase, Phase::Nothing | Phase::Failed(_)) || self.resting && self.sound.about.is_none();
        let card = if waits { self.given() & self.kind() } else { self.card };
        if card != 0 {
            let name = card_name(self.devices().iter().find(|(_, plays)| plays & card != 0).map_or(card, |(_, plays)| *plays));
            return (icons::EVO_CARD, format!("{name} · Evo"), name.into());
        }
        // Карты выбраны, но какая из них сыграет, ещё не известно: песни нет или карты только ищут.
        if waits && self.on_cards() && (self.idle() || self.cards == Cards::Looking) {
            return (icons::EVO_CARD, self.words.say("cards").into(), self.words.say("cards").into());
        }
        // Карты выбраны, но эту песню они не умеют: её играет ЦАП.
        if self.on_cards() {
            return (icons::DAC, self.words.say("output.dac").into(), self.words.say("output.dac").into());
        }
        if let Some(own) = self.routes().into_iter().skip(1).find(|route| route.chosen) {
            let short = match own.goal {
                Goal::Output(Some(name)) if own.icon != "dac" => name,
                _ => own.label.clone(),
            };
            return (icons::named(own.icon).unwrap_or(icons::SOUND), own.label, short);
        }
        match self.outputs.iter().find(|output| output.current) {
            Some(output) => {
                let dac = output.kind == AUDIO_DAC;
                let name = if dac { self.words.say("output.dac").to_owned() } else { output.name.clone() };
                (if dac { icons::DAC } else { icons::HEADPHONES }, format!("{name} · {}", self.words.say("output.system.short")), name)
            }
            None => (icons::SOUND, self.words.say("output.none").into(), self.words.say("output.none").into()),
        }
    }
    /// Что сказать у места под указателем: слова и клавиши, которые делают то же.
    fn hint(&self) -> Option<(String, &'static str)> {
        if self.drag.is_some() || self.popup.is_some() || !self.hints {
            return None;
        }
        let act = self.hover?;
        let (key, keys) = match act {
            Act::Prev => ("do.prev", "PgUp"),
            Act::Next => ("do.next", "PgDn"),
            Act::Play => (self.play_word("do"), self.words.say("key.space")),
            Act::PartBack => ("do.part.prev", "["),
            Act::PartNext => ("do.part.next", "]"),
            Act::Shuffle => (if self.queue.shuffle { "do.shuffle.off" } else { "do.shuffle" }, "S"),
            Act::Repeat => (["do.repeat.all", "do.repeat.one", "do.repeat.off"][self.queue.repeat as usize], "R"),
            Act::Even => (if self.even { "even.on" } else { "even.off" }, "N"),
            Act::Mute => (if self.muted { "do.unmute" } else { "do.mute" }, "M"),
            Act::List => (if self.list { "do.hide" } else { "do.list" }, "L"),
            Act::Output => return Some((format!("{}: {}", self.words.say("output"), self.route_now().1), "O")),
            Act::Retry => ("again", self.words.say("key.space")),
            Act::RowPlay(_) => ("do.play", "Enter"),
            Act::RowAdd(_) => ("add", ""),
            Act::Wipe => ("search.clear", "Esc"),
            Act::Mix => ("do.mix", ""),
            _ => return self.cut.borrow().iter().find(|(one, _)| *one == act).map(|(_, text)| (text.clone(), "")),
        };
        Some((self.words.say(key).into(), keys))
    }
    /// Песню можно поставить на паузу или пустить дальше. Пока файл открывается — тоже: человек мог и передумать.
    fn heeds(&self) -> bool {
        match self.mood() {
            Mood::Loading => self.sound.phase == Phase::Opening,
            Mood::Broken(_) => false,
            _ => true,
        }
    }
    /// Что сделает большая кнопка: `do.pause` в подсказке и `k.pause` в нижней строке.
    fn play_word(&self, set: &str) -> &'static str {
        match (self.mood(), set) {
            (_, "do") if self.runs() => "do.pause",
            _ if self.runs() => "k.pause",
            (Mood::Ended, "do") => "do.first",
            (Mood::Ended, _) => "k.first",
            (_, "do") => "do.play",
            _ => "k.play",
        }
    }

    // ---- Что рисовать заново ----

    pub fn render(&mut self) {
        if !self.dirty || self.window == 0 {
            return;
        }
        self.dirty = false;
        let l = self.layout();
        if self.list {
            self.scroll(0); // список мог стать короче
            if self.browse && self.shelf.count() > 0 {
                // Нужные строки должны быть под рукой раньше, чем начнём рисовать.
                let last = (self.shelf.top + self.rows(true)).min(self.shelf.count()) - 1;
                let _ = (self.shelf.row(self.shelf.top), self.shelf.row(last));
            }
            self.dirty = false;
        }
        if !self.covers() {
            self.ground.make(l.player, l.deck, self.sleeve(&l).x + l.art / 2, l.top + l.high / 2, self.look);
        }
        self.meter.set(self.bands());
        self.painted = Some(self.mood());
        let fresh = self.parts(&l);
        let mut paper = Paper::new(&self.screen, self.window);
        let client = Rect::new(0, 0, self.size.0, self.size.1);
        let old = if core::mem::take(&mut self.repaint) { Vec::new() } else { core::mem::take(&mut self.drawn) };
        // Места, где надо нарисовать всё заново: там стояла часть, которой больше нет или которая переехала.
        let mut dirt: Vec<Rect> = if old.is_empty() { vec![client] } else { Vec::new() };
        dirt.extend(old.iter().filter(|old| !fresh.iter().any(|part| part.name == old.name && part.area == old.area)).map(|old| old.area));
        let before = |part: &Part| old.iter().find(|old| old.name == part.name && old.area == part.area);
        let changed: Vec<bool> = fresh.iter().map(|part| before(part).is_none_or(|old| old.steps != part.steps || old.key != part.key)).collect();
        // Меню уже открыто, а музыка под ним идёт: время и его полоску рисуем вокруг меню. Сменилось что-то ещё — рисуем заново всё, что под
        // меню и его тенью, и его самого.
        let menu = fresh.iter().position(|part| part.name == Name::Popup && before(part).is_some());
        if let Some(menu) = menu {
            let area = fresh[menu].area;
            let moves = |part: &Part| matches!(part.name, Name::Time | Name::Length | Name::Rail) && before(part).is_some();
            dirt.extend((0..menu).filter(|at| changed[*at] && fresh[*at].area.touches(&area) && !moves(&fresh[*at])).map(|_| area));
            dirt.dedup();
        }
        // Ярлык времени остался на месте, а число в нём другое: у ярлыка тень, и второй раз поверх себя она легла бы темнее.
        if let Some(at) = fresh.iter().position(|part| part.name == Name::Tip)
            && changed[at]
            && !fresh[at].shade.0.is_empty()
        {
            dirt.push(fresh[at].area);
        }
        let mut done = dirt.clone();
        for (part, changed) in fresh.iter().zip(&changed) {
            let stirred = done.iter().any(|area| area.touches(&part.area));
            if !changed && !stirred {
                continue;
            }
            if let Some(menu) = menu.map(|at| &fresh[at]).filter(|menu| !stirred && part.name != Name::Popup && part.area.touches(&menu.area)) {
                // Меню и тень от этого не меняются: рисуем только то, что видно, и той же тенью накрываем.
                let place = if part.name == Name::Rail { before(part).and_then(|old| slid(old.key, part.key, part.area)) } else { None };
                for piece in place.unwrap_or(part.area).around(&menu.body) {
                    paper.room(Steps::dots(piece) + part.steps.size() + menu.shade.size() + 128);
                    self.ground.put(&mut paper, piece);
                    paper.clip(Some(piece));
                    paper.add(&part.steps);
                    if let Some(dark) = piece.cut(&menu.area) {
                        paper.clip(Some(dark));
                        paper.add(&menu.shade);
                    }
                    paper.clip(None);
                }
                continue;
            }
            // Обложка та же, но её край задели — тенью ярлыка времени, например. Возвращаем только этот край: вся обложка — сто с лишним
            // килобайтов точек, и человек видел бы, как она рисуется.
            if part.name == Name::Cover && !changed {
                for piece in done.iter().filter_map(|area| area.cut(&part.area)) {
                    paper.room(2 * Steps::dots(piece) + 1024);
                    self.ground.put(&mut paper, piece);
                    self.art(&mut paper, part.area, piece);
                    paper.clip(None);
                }
                continue;
            }
            // Часть появляется вместе со своим фоном: иначе полоска времени гасла бы при каждом шаге ручки.
            let bed = if part.bed { Steps::dots(part.area) + 64 } else { 0 };
            paper.room(bed + part.shade.size() + part.steps.size());
            match part.name {
                Name::Ground => {
                    if *changed {
                        done.push(part.area);
                        self.ground.put(&mut paper, part.area);
                    } else {
                        dirt.iter().for_each(|area| self.ground.put(&mut paper, *area));
                    }
                    continue;
                }
                Name::Popup if !stirred && before(part).is_some() => {}
                _ => paper.add(&part.shade),
            }
            // У полоски времени сдвинулась только ручка: рисуем кусочек вокруг прежнего и нового её места. Полоска целиком — это почти
            // сорок тысяч байтов фона четыре раза в секунду, а сдвигается она на точку-другую.
            if part.name == Name::Rail
                && !stirred
                && let Some(place) = before(part).and_then(|old| slid(old.key, part.key, part.area))
            {
                paper.room(Steps::dots(place) + 64 + part.steps.size());
                self.ground.put(&mut paper, place);
                paper.clip(Some(place));
                paper.add(&part.steps);
                paper.clip(None);
                done.push(place);
                continue;
            }
            if part.bed {
                self.ground.put(&mut paper, part.area);
            }
            paper.add(&part.steps);
            match part.name {
                Name::Cover => self.art(&mut paper, part.area, part.area),
                Name::Bands => {
                    self.meter.shown.clear();
                    Self::columns(&mut self.meter, &self.ground, &mut paper, part.area, paint(self.look), None);
                }
                _ => {}
            }
            done.push(part.area);
        }
        let sent = paper.finish();
        self.drawn = fresh;
        if sent.is_err() {
            self.lost();
            return;
        }
        // Под указателем могло оказаться другое место: тогда подсветка устарела — нарисуем ещё раз.
        let hover = self.over.and_then(|(x, y)| self.under(x, y));
        if hover != self.hover {
            (self.hover, self.dirty) = (hover, true);
        }
        self.tell();
    }
    /// Подсказка и вид указателя: рисуют их другие, мы только говорим какие.
    fn tell(&mut self) {
        let hint = self.hint();
        if hint != self.hinted {
            let (text, keys) = hint.as_ref().map_or(("", ""), |(text, keys)| (text.as_str(), *keys));
            let _ = Shell::open().and_then(|shell| shell.hint(self.window, text, keys));
            self.hinted = hint;
        }
        let hand = self
            .hover
            .is_some_and(|act| !matches!(act, Act::Stage | Act::Text(_) | Act::Field | Act::Row(_) | Act::Paper | Act::Scroll | Act::Away | Act::Plate));
        if hand != self.hand && self.screen.pointer(self.window, if hand { SCREEN_HAND } else { SCREEN_ARROW }).is_ok() {
            self.hand = hand;
        }
    }

    // ---- Части ----

    fn parts(&self, l: &Layout) -> Vec<Part> {
        self.cut.borrow_mut().clear();
        let mut all: Vec<Part> = Vec::new();
        let mut part = |name: Name, area: Rect, key: u32, draw: &dyn Fn(&mut Canvas)| {
            let mut canvas = Canvas::new(&self.screen, self.look, &self.words, None);
            draw(&mut canvas);
            let bed =
                matches!(name, Name::Cover | Name::Mood | Name::Tags | Name::Label | Name::Well | Name::Time | Name::Length | Name::Rail | Name::Controls);
            let bed = bed || name == Name::Bands && !self.look.light;
            all.push(Part { name, area, zones: canvas.zones, steps: canvas.steps, shade: Steps::new(), body: Rect::default(), bed, key });
        };
        let (wide, high) = self.size;
        let mood = self.mood();
        let day = self.look.light;
        if !self.covers() {
            let (x, bottom) = (l.pad + l.art + l.gap, l.top + l.high);
            let room = l.player - l.pad - x;
            let deck = Rect::new(0, 0, l.player, l.deck);
            // Примета фона — тема и размер: их перемены и так рисуют всё окно.
            part(Name::Ground, deck, 0, &|c| {
                c.zone(deck, Act::Stage);
            });
            // В светлой теме у каждой части место больше: на нём и её тени.
            let art = self.sleeve(l);
            let (side, above, below) = depth::COVER_REACH;
            let place = if day { Rect::new(art.x - side, art.y - above, art.w + 2 * side, art.h + above + below) } else { art.inside(-RIM) };
            // Пластинку видно, только пока своей обложки у песни нет.
            part(Name::Cover, place, self.cover.number * 2 + u32::from(self.cover.picture.is_none() && self.record.is_some()), &|_| {});
            // Плашка состояния: в тесном окне название песни ближе, и плашка ниже. Под ней ещё точка света.
            let tag = BADGE;
            let place = if day { Rect::new(x - 8, l.top + 11 - tag / 2, room + 8, tag + 1) } else { Rect::new(x, l.top, room, 24) };
            part(Name::Mood, place, 0, &|c| self.mood_line(c, x, l.top + 12, room, tag));
            // Пока песни нет, здесь и кнопка «Библиотека»: она ниже подписей. Место должно закрывать всё нарисованное, иначе потом сотрётся
            // не всё.
            let tall = if mood == Mood::Empty {
                l.high - 24
            } else if l.high < 230 {
                102
            } else {
                128
            };
            let skip = if day { 12 + tag / 2 } else { 24 };
            let place = Rect::new(x, l.top + skip, room, tall + 24 - skip);
            // Вокруг кнопки пустого окна — рамка, ей нужно место и слева.
            let place = if day && mood == Mood::Empty { Rect::new(x - 5, place.y, room + 5, place.h) } else { place };
            part(Name::Tags, place, 0, &|c| self.tags(c, l, x, room));
            let tall = if l.high < 230 { 40 } else { 52 };
            match mood {
                Mood::Empty => {}
                Mood::Loading | Mood::Broken(_) => {
                    part(Name::Label, Rect::new(x, bottom - 54, room, if day { 55 } else { 54 }), 0, &|c| self.notice(c, Rect::new(x, bottom - 54, room, 54)))
                }
                _ => {
                    part(Name::Label, Rect::new(x, bottom - tall - 26, room, 20), 0, &|c| self.meter_label(c, Rect::new(x, bottom - tall - 26, room, 20)));
                    if day {
                        // Над столбиками и под ними поровну, а низ — вровень с низом конверта обложки.
                        let well = Rect::new(x - WELL_AIR, bottom - tall - 4, room + 2 * WELL_AIR, tall + 8);
                        part(Name::Well, Rect::new(well.x, well.y, well.w, well.h + 1), 0, &|c| depth::stack(&mut c.steps, well, &depth::WELL));
                    }
                    part(Name::Bands, Rect::new(x, bottom - tall, room, tall + 1), self.bands() as u32, &|c| match paint(c.look).floor {
                        Some(floor) => c.steps.fill(Rect::new(x, bottom - tall, room, tall), floor),
                        None => c.line(x, bottom, room),
                    });
                }
            }
            let controls = l.deck - if l.deck < 400 { 42 } else { 52 };
            let rail = (bottom + controls - 24 + 26) / 2;
            let span = l.player - 2 * l.pad;
            // В низком окне тень обложки доходит почти до цифр: место под ними берём впритык, чтобы её не срезать.
            let time = if day { Rect::new(l.pad, rail - 35, span, 21) } else { Rect::new(l.pad, rail - 38, span, 24) };
            let (passed, left) = (Rect::new(time.x, time.y, CLOCK, time.h), Rect::new(time.x + CLOCK, time.y, time.w - CLOCK, time.h));
            part(Name::Time, passed, 0, &|c| self.time_passed(c, l, rail - 26));
            part(Name::Length, left, 0, &|c| self.time_whole(c, l, rail - 26));
            // Ручка у края дорожки вместе с ореолом выходит за неё на четыре точки, а под ней ещё и тень.
            part(Name::Rail, Rect::new(l.pad - 5, rail - 13, span + 10, if day { 29 } else { 26 }), self.rail_mark(span), &|c| {
                self.time_rail(c, l.pad, rail, span)
            });
            let group = Rect::new(l.player / 2 - 152, controls - 24, 304, 48);
            let group = if day { Rect::new(group.x - 4, group.y, group.w + 8, group.h + depth::CAP_REACH) } else { group };
            part(Name::Controls, group, 0, &|c| self.controls(c, l.player / 2, controls));
        }
        let bar = Rect::new(0, l.deck, l.player, BAR);
        part(Name::Bar, bar, 0, &|c| self.bar(c, bar));
        if self.list {
            let left = wide - l.side;
            let tabs = Rect::new(left, 0, l.side, TABS);
            part(Name::Tabs, tabs, 0, &|c| self.tabs(c, tabs));
            if self.browse {
                let search = Rect::new(left, TABS, l.side, 2 * SEARCH);
                part(Name::Search, search, 0, &|c| self.search(c, search));
            }
            let area = self.list_area(self.browse);
            part(Name::Rows, area, 0, &|c| self.list_rows(c, area));
            let tools = if self.split() { Rect::new(left, l.deck, l.side, BAR) } else { Rect::new(0, l.deck - TOOLS, wide, TOOLS) };
            part(Name::Tools, tools, 0, &|c| self.list_tools(c, tools));
        }
        let foot = Rect::new(0, high - FOOT, wide, FOOT);
        part(Name::Hints, foot, 0, &|c| self.foot(c, foot));
        match &self.popup {
            Some(Popup::Keys) => all.push(self.keys_plate()),
            None => {}
        }
        if let (Some(Drag::Seek(at)), Some(rail)) = (&self.drag, all.iter().find(|part| part.name == Name::Rail).map(|part| part.area)) {
            all.push(self.tip(rail, *at));
        }
        all
    }

    /// Текст, середина строки которого на высоте `cy`.
    fn put(&self, c: &mut Canvas, font: u32, x: i32, cy: i32, text: &str, color: u32) {
        c.text(font, x, cy - 20, 40, text, color);
    }
    /// То же, но не шире `width`. Не поместилось — целиком скажет подсказка у места `act`; `file` — это имя файла, у него сокращают середину.
    #[allow(clippy::too_many_arguments)]
    fn label(&self, c: &mut Canvas, font: u32, x: i32, cy: i32, width: i32, text: &str, color: u32, act: Act, file: bool) {
        let short = if file { self.screen.fit_file(font, text, width) } else { self.screen.fit(font, text, width) };
        self.put(c, font, x, cy, &short, color);
        if short != text {
            if let Act::Text(_) = act {
                c.zone(Rect::new(x, cy - 12, width, 24), act);
            }
            self.cut.borrow_mut().push((act, text.into()));
        }
    }
    /// Место, на которое можно нажать. Ответ — указатель на нём.
    fn zone(&self, c: &mut Canvas, at: Rect, act: Act) -> bool {
        c.zone(at, act);
        self.hover == Some(act) && self.drag.is_none()
    }
    fn tool(&self, c: &mut Canvas, at: Rect, tool: Tool) {
        let look = c.look;
        let hot = tool.able && self.zone(c, at, tool.act);
        let press = hot && self.held == Some(tool.act);
        let ink = if !tool.able {
            look.muted
        } else if press && !look.light {
            look.deep
        } else {
            look.ink
        };
        if look.light {
            let state = match () {
                () if !tool.able => depth::State::Off,
                () if press => depth::State::Down,
                () if hot => depth::State::Hot,
                () => depth::State::Rest,
            };
            // Кнопка без подложки поднимается, только когда на неё указали. У недоступной кнопки со словом подложки нет.
            let bare = match state {
                depth::State::Rest => tool.plain,
                depth::State::Off => tool.plain || !tool.text.is_empty(),
                _ => false,
            };
            if !bare {
                depth::cap(&mut c.steps, at, 8, depth::Kind::Key, state);
            }
        } else if press {
            c.steps.round(at, look.accent, 9);
        } else if hot {
            c.steps.round(at, look.hover, 9);
            c.steps.border(at, look.edge, 9);
        } else if !tool.plain {
            c.steps.round(at, if tool.able { look.lift } else { look.field }, 9);
        }
        // Слово не помещается — остаётся значок, а слово скажет подсказка.
        let words = c.screen.width(BODY, tool.text);
        let fits = words > 0 && tool.size + 8 + words <= at.w - 12;
        if words > 0 && !fits {
            self.cut.borrow_mut().push((tool.act, tool.text.into()));
        }
        let all = tool.size + if fits { 8 + words } else { 0 };
        let x = at.x + (at.w - all) / 2 - if fits { lead(tool.icon, tool.size) } else { 0 };
        c.icon(tool.icon, x, at.y + (at.h - tool.size) / 2, tool.size, Some(ink));
        if fits {
            c.text(BODY, x + tool.size + 8, at.y, at.h, tool.text, ink);
        }
    }
    /// Кнопка режима: включён — залита вся. `x` — её левый край, `cy` — середина по высоте.
    fn mode(&self, c: &mut Canvas, x: i32, cy: i32, icon: Icon, act: Act, on: bool, able: bool) {
        let (at, own) = (Rect::new(x, cy - BUTTON / 2, CELL, BUTTON), &MODES[usize::from(c.look.light)]);
        let hot = able && self.zone(c, at, act);
        let press = hot && self.held == Some(act);
        let (face, edge, ink) = match () {
            () if !able => own.off,
            () if on => (
                if press {
                    own.down_on
                } else if hot {
                    own.hot_on
                } else {
                    own.on.0
                },
                0,
                own.on.1,
            ),
            () if hot => (if press { own.down } else { own.hot }, c.look.accent, own.rest.2),
            () => own.rest,
        };
        c.steps.round(at, face, 9);
        if !(able && on) {
            c.steps.border(at, edge, 9);
        }
        // Рисунок динамика стоит на точку правее середины своей клетки.
        let aside = i32::from(core::ptr::eq(icon, icons::SOUND));
        c.icon(icon, x + (CELL - 22) / 2 - aside, cy - 11, 22, Some(ink));
    }
    /// Дорожка с ручкой. `part` — доля; `None` — ручки нет.
    fn rail(&self, c: &mut Canvas, x: i32, cy: i32, w: i32, part: Option<f32>, color: u32, day: &depth::Track, hot: bool, press: bool) {
        let track = w - GRIP;
        if c.look.light {
            return depth::rail(&mut c.steps, x + GRIP / 2, cy, track, part.map(|part| passed(w, part)), day, hot, press);
        }
        c.steps.round(Rect::new(x + GRIP / 2, cy - 3, track, 6), c.look.lift, 3);
        let Some(part) = part else { return };
        let long = passed(w, part);
        if long > 0 {
            c.steps.round(Rect::new(x + GRIP / 2, cy - 3, long, 6), color, long.min(6) / 2);
        }
        let dot = |c: &mut Canvas, size: i32, color: u32| c.steps.round(Rect::new(x + GRIP / 2 + long - size / 2, cy - size / 2, size, size), color, size / 2);
        if hot || press {
            dot(c, GRIP + 8, c.look.hover);
        }
        dot(c, GRIP, color);
        if press {
            dot(c, 8, paint(c.look).play);
        }
    }

    // ---- Песня ----

    /// Обложка или, если её нет, пластинка: круги — это квадраты, скруглённые до конца.
    /// Обложка на месте `area`, но рисовать только внутри `seen`.
    fn art(&self, paper: &mut Paper, area: Rect, seen: Rect) {
        let (paint, day) = (paint(self.look), self.look.light);
        let whole = seen == area;
        paper.clip(Some(seen).filter(|_| !whole));
        let at = if day {
            let (side, above, below) = depth::COVER_REACH;
            Rect::new(area.x + side, area.y + above, area.w - 2 * side, area.h - above - below)
        } else {
            area.inside(3)
        };
        if day {
            depth::stack(paper, at, &depth::COVER)
        } else {
            paper.round(area, paint.rim, 11)
        }
        let own = self.cover.picture.as_ref();
        if let Some(picture) = own.or(self.record.as_ref().filter(|_| day)).filter(|picture| picture.width == at.w && picture.height == at.h) {
            let line = picture.stride();
            // На готовые точки край `seen` не действует: берём из картинки только нужные.
            if let Some(seen) = at.cut(&seen) {
                let (left, wide) = ((seen.x - at.x) as usize * 2, seen.w as usize * 2);
                let rows = (32000 / line) as i32;
                for top in (seen.y..seen.bottom()).step_by(rows as usize) {
                    let strip = Rect::new(seen.x, top, seen.w, rows.min(seen.bottom() - top));
                    paper.room(Steps::dots(strip));
                    paper.rows(strip, (top..strip.bottom()).map(|y| &picture.pixels[(y - at.y) as usize * line + left..][..wide]));
                }
            }
            if !whole {
                paper.clip(Some(seen)); // точки могли уйти на экран раньше, а место действует только до конца вызова
            }
            if day {
                // Углы картинки непрозрачные и закрыли край конверта: внизу — точку торца, а по всем углам — кромку. Возвращаем их.
                for x in [at.x, at.right() - 1] {
                    paper.fill(Rect::new(x, at.bottom() - 1, 1, 1), depth::COVER_SIDE);
                }
                paper.border(Rect::new(at.x - 3, at.y - 3, at.w + 6, at.h + 5), paint.rim, 11);
            }
            if own.is_none() {
                self.sleeve_mark(paper, at, paint);
            }
            return;
        }
        paper.round(at, paint.sleeve, 8);
        if day {
            return; // пластинка ещё считается: пока один конверт
        }
        let (x, y, side) = (at.x + at.w / 2, at.y + at.h / 2, at.w);
        let circle = |radius: i32| Rect::new(x - radius, y - radius, 2 * radius, 2 * radius);
        let edge = side * 41 / 100;
        paper.round(circle(edge), paint.disc, edge);
        for ring in 0..=12 {
            let radius = edge - ring * side / 54;
            paper.border(circle(radius), paint.groove, radius);
        }
        paper.border(circle(side / 7), paint.groove, side / 7);
        paper.round(circle(side / 10), paint.signal, side / 10);
        paper.round(circle(side / 30), paint.disc, side / 30);
        self.sleeve_mark(paper, at, paint);
    }
    /// Формат песни в углу конверта.
    fn sleeve_mark(&self, paper: &mut Paper, at: Rect, paint: &Paint) {
        if let Some(about) = &self.sound.about {
            paper.text(SMALL, at.x + 12, at.y + 6, &about.format.to_uppercase(), paint.caption);
        }
    }
    /// «ИГРАЕТ» и «3 из 12». `tag` — высота плашки вокруг первого.
    fn mood_line(&self, c: &mut Canvas, x: i32, cy: i32, room: i32, tag: i32) {
        let paint = paint(c.look);
        let (key, icon, color) = match self.mood() {
            Mood::Playing => ("mood.playing", icons::BARS, paint.signal),
            Mood::Paused => ("mood.paused", icons::PAUSE, paint.wait),
            Mood::Loading if self.on_air() => ("mood.tuning", icons::CLOCK, paint.wait),
            Mood::Loading if self.from_net() => ("mood.fetching", icons::CLOCK, paint.wait),
            Mood::Loading => (if self.preparing() { "mood.making" } else { "mood.loading" }, icons::CLOCK, paint.wait),
            Mood::Broken(_) => ("mood.error", icons::WARNING, paint.error),
            Mood::Empty => ("mood.empty", icons::MUSIC, paint.caption),
            Mood::Ended => ("mood.ended", icons::TICK, paint.caption),
        };
        let word = self.words.say(key);
        // В плашке до знака и после слова места поровну, и считаем его от самого рисунка: у знаков поля разные. Без плашки знак стоит
        // вровень с подписями под ним.
        const AIR: i32 = 12;
        let (from, to) = os::screen::reach_of(icon, 20);
        let (sign, text) = if c.look.light { (x - 8 + AIR - from, x - 8 + AIR + to - from + 8) } else { (x, x + 28) };
        if c.look.light {
            let tone = match self.mood() {
                Mood::Playing => depth::Tone::Live,
                Mood::Paused | Mood::Loading => depth::Tone::Wait,
                Mood::Broken(_) => depth::Tone::Error,
                Mood::Empty | Mood::Ended => depth::Tone::Idle,
            };
            let wide = text + c.screen.width(SMALL, word) + AIR - (x - 8);
            depth::badge(&mut c.steps, Rect::new(x - 8, cy - 1 - tag / 2, wide, tag), tag / 2, tone);
        }
        // Слово из одних прописных букв, и середина у него на точку выше середины строки. По ней и плашка, и знак.
        c.icon(icon, sign, cy - 11, 20, Some(color));
        self.put(c, SMALL, text, cy, word, color);
        // Какая она в очереди. Играет то, чего в очереди уже нет, — так и скажем: иначе непонятно, почему ни одна строка не подсвечена.
        let count = match self.queue.here() {
            Some(here) => format!("{} {} {}", here + 1, self.words.say("of"), self.queue.items.len()),
            None if !self.path.is_empty() && !self.queue.items.is_empty() => self.words.say("out").into(),
            None => String::new(),
        };
        if !count.is_empty() {
            if text - x + c.screen.width(SMALL, word) + AIR + GAP + c.screen.width(SMALL, &count) <= room {
                c.right(SMALL, x + room, cy - 20, 40, &count, paint.caption);
            }
        }
    }
    fn tags(&self, c: &mut Canvas, l: &Layout, x: i32, room: i32) {
        let paint = paint(c.look);
        let y = |tall: i32, small: i32| l.top + if l.high < 230 { small } else { tall };
        let (title, artist, album, format) = (y(46, 39), y(76, 63), y(100, 84), y(134, 109));
        if self.mood() == Mood::Empty {
            self.put(c, TITLE, x, title, self.words.say("empty.title"), paint.ink);
            self.label(c, BODY, x, artist + 4, room, self.words.say("empty.files"), paint.caption, Act::Text(0), false);
            self.label(c, BODY, x, album + 6, room, self.words.say("empty.paste"), paint.caption, Act::Text(1), false);
            let at = Rect::new(x, l.top + l.high - 44, 202, BUTTON);
            let hot = self.zone(c, at, Act::Browse);
            if c.look.light {
                if hot {
                    depth::focus(&mut c.steps, at, 8);
                }
                depth::cap(&mut c.steps, at, 8, depth::Kind::Main, depth::State::Rest);
            } else {
                c.steps.round(at, c.look.accent, 9);
                if hot {
                    c.steps.shape(at.inside(3), 0xFF00_0000 | c.look.deep, 6, 2, 0);
                }
            }
            let text = self.words.say("library");
            let from = at.x + (at.w - 30 - c.screen.width(BODY, text)) / 2 - lead(icons::LIST, 22);
            c.icon(icons::LIST, from, at.y + 9, 22, Some(c.look.deep));
            c.text(BODY, from + 30, at.y, at.h, text, c.look.deep);
            return;
        }
        let about = self.sound.about.as_deref();
        let (head, who) = self.names();
        // Нет названия — имя файла.
        let (head, file) = if head.is_empty() { (playlist::called(&self.path).to_owned(), true) } else { (head, false) };
        self.label(c, TITLE, x, title, room, &head, paint.ink, Act::Text(0), file);
        self.label(c, LABEL, x, artist, room, &who, paint.signal, Act::Text(1), false);
        let Some(about) = about else { return };
        let station = self.station();
        let more: Vec<&str> =
            [if about.live { station.as_str() } else { about.album.as_str() }, about.year.as_str()].into_iter().filter(|one| !one.is_empty()).collect();
        self.label(c, BODY, x, album, room, &more.join("  /  "), paint.caption, Act::Text(2), false);
        if about.songs < 2 {
            return self.label(c, BODY, x, format, room, &self.format_line(), paint.ink, Act::Text(3), false);
        }
        // В одном файле несколько песен: которая и кнопки к соседним.
        let mut right = x + room;
        for (icon, act, able) in [(icons::RIGHT, Act::PartNext, about.song + 1 < about.songs), (icons::LEFT, Act::PartBack, about.song > 0)] {
            right -= 34;
            self.tool(c, Rect::new(right, format - 16, 34, 32), Tool { able, size: 18, ..Tool::new(icon, act) });
            right -= 8;
        }
        let (part, format_name) = (format!("{} {} {}", about.song + 1, self.words.say("of"), about.songs), about.format.to_uppercase());
        let long = format!("{format_name} · {} {part}", self.words.say("part"));
        let short = format!("{format_name} · {}/{}", about.song + 1, about.songs);
        let text = if c.screen.width(BODY, &long) <= right - x { long } else { short };
        self.put(c, BODY, x, format, &c.screen.fit(BODY, &text, right - x), paint.ink);
    }
    /// Название и исполнитель. Подписи — из самой песни; пока она не открылась — те, что известны очереди. Нет их — пусто.
    pub fn names(&self) -> (String, String) {
        let known = self.queue.here().and_then(|at| self.queue.items[at].tags.as_ref());
        let about = self.sound.about.as_deref();
        if self.on_air() {
            // Станция ещё не сказала, что играет, — вместо песни она сама.
            let song = about.filter(|about| !about.title.is_empty());
            return song.map_or_else(|| (self.station_name(), String::new()), |about| (about.title.clone(), about.artist.clone()));
        }
        let own = |about: Option<&String>, known: Option<&String>| about.filter(|word| !word.is_empty()).or(known).cloned().unwrap_or_default();
        (own(about.map(|about| &about.title), known.map(|tags| &tags.title)), own(about.map(|about| &about.artist), known.map(|tags| &tags.artist)))
    }
    /// Как называется станция: имя из списка, а если его там нет — то, как она назвалась сама.
    fn station_name(&self) -> String {
        let known = self.queue.here().and_then(|at| self.queue.items[at].tags.as_ref()).map(|tags| tags.title.as_str()).filter(|title| !title.is_empty());
        known.or(self.sound.about.as_ref().map(|about| about.album.as_str())).unwrap_or("").into()
    }
    /// То же для строки под песней: её название занято станцией — второй раз не пишем.
    pub fn station(&self) -> String {
        if self.on_air() && self.sound.about.as_ref().is_some_and(|about| !about.title.is_empty()) { self.station_name() } else { String::new() }
    }
    /// Файл прочитан, но звук ещё набирается: музыку двух SID считать долго, а General Sound ждёт песню целиком.
    fn preparing(&self) -> bool {
        self.sound.about.is_some() || self.making
    }
    /// Плашка на месте спектра: файл ещё читается или не играет.
    fn notice(&self, c: &mut Canvas, at: Rect) {
        let paint = paint(c.look);
        let (back, color, text, broken) = match self.mood() {
            Mood::Broken(why) => (paint.error_bg, paint.error, self.words.maybe(why).unwrap_or(""), true),
            _ => {
                let word = if self.on_air() {
                    self.words.say("tuning")
                } else if self.from_net() {
                    self.words.say("fetching")
                } else if self.preparing() {
                    self.words.say("making")
                } else {
                    self.words.say("reading")
                };
                (paint.wait_bg, paint.wait, word, false)
            }
        };
        let mark = if c.look.light {
            depth::badge(&mut c.steps, at, 9, if broken { depth::Tone::Error } else { depth::Tone::Wait });
            depth::NOTICE_MARK[usize::from(broken)]
        } else {
            c.steps.round(at, back, 9);
            color
        };
        // Сколько файла прочитано, видно по самой плашке: слева направо её заливает другой цвет. Это та же плашка со скруглёнными углами,
        // только видна она до этого места. В светлой теме у плашки есть кромка в одну точку — её не закрываем.
        let share = if self.making { 0.0 } else { self.share }; // сколько ещё считать, никто не знает: замершая полоса только обманет
        let done = (at.w as f32 * share.clamp(0.0, 1.0)) as i32;
        if done > 0 && !broken {
            let edge = i32::from(c.look.light);
            c.steps.clip(Some(Rect::new(at.x, at.y, done, at.h)));
            c.steps.round(Rect::new(at.x + edge, at.y + edge, at.w - 2 * edge, at.h - 2 * edge), paint.wait_done, 9 - edge);
            c.steps.clip(None);
        }
        c.steps.round(Rect::new(at.x, at.y + 11, 3, 32), mark, 1);
        let room = at.w - 32 - CELL;
        let font = if c.screen.width(BODY, text) <= room { BODY } else { SMALL };
        self.label(c, font, at.x + 16, at.y + 27, room, text, color, Act::Text(4), false);
        if broken {
            // В светлой теме кнопка выпуклая и на четыре точки уже: иначе её борт подошёл бы к борту плашки.
            let trim = if c.look.light { 2 } else { 0 };
            let place = Rect::new(at.right() - CELL - 6 + trim, at.y + 7, CELL - 2 * trim, BUTTON);
            self.tool(c, place, Tool { plain: !c.look.light, ..Tool::new(icons::RESTART, Act::Retry) });
        }
    }
    /// Сколько столбиков: у музыки микросхем и трекеров — по одному на канал.
    fn bands(&self) -> usize {
        match self.sound.about.as_ref().map_or(0, |about| about.voices as usize) {
            voices @ 3..=32 => voices,
            _ => BANDS,
        }
    }
    fn meter_label(&self, c: &mut Canvas, at: Rect) {
        let paint = paint(c.look);
        let voices = self.sound.about.as_ref().map_or(0, |about| about.voices);
        let (text, note) = if (3..=32).contains(&voices) { ("levels", format!("{voices}")) } else { ("spectrum", self.words.say("spectrum.range").into()) };
        let from = c.right(SMALL, at.right(), at.y, at.h, &note, paint.caption);
        c.short(SMALL, Rect::new(at.x, at.y, from - GAP - at.x, at.h), self.words.say(text), paint.caption);
    }
    fn time_passed(&self, c: &mut Canvas, l: &Layout, cy: i32) {
        let mood = self.mood();
        if matches!(mood, Mood::Empty | Mood::Loading | Mood::Broken(_)) {
            return;
        }
        let length = self.known_length();
        let at = if mood == Mood::Ended && length > 0 { length } else { self.at() };
        self.put(c, LABEL, l.pad, cy, &clock(at), paint(c.look).ink);
    }
    fn time_whole(&self, c: &mut Canvas, l: &Layout, cy: i32) {
        let paint = paint(c.look);
        if matches!(self.mood(), Mood::Empty | Mood::Loading | Mood::Broken(_)) {
            return;
        }
        let length = self.known_length();
        if length > 0 {
            c.right(LABEL, l.player - l.pad, cy - 20, 40, &clock(length), paint.caption);
        } else if self.on_air() {
            c.right(LABEL, l.player - l.pad, cy - 20, 40, self.words.say("live"), paint.caption);
        }
    }
    /// Длина песни; пока она не открылась — та, что известна очереди.
    pub fn known_length(&self) -> u32 {
        let tags = || self.queue.here().and_then(|at| self.queue.items[at].tags.as_ref()).map_or(0, |tags| tags.length * 1000);
        if self.sound.about.is_some() { self.length() } else { tags() }
    }
    /// Какая доля песни прошла; `None` — неизвестно, ручки у полоски нет.
    fn played(&self) -> Option<f32> {
        let length = self.known_length();
        match self.mood() {
            Mood::Empty | Mood::Loading | Mood::Broken(_) => None,
            _ if length == 0 => None,
            Mood::Ended => Some(1.0),
            _ => Some((self.at() as f32 / length as f32).min(1.0)),
        }
    }
    /// Примета полоски шириной `w`: в младшей половине — где ручка, начиная с единицы, 0 — её нет; выше — всё, от чего меняется её вид.
    fn rail_mark(&self, w: i32) -> u32 {
        let state = u32::from(self.hover == Some(Act::Seek)) | u32::from(self.drag.is_some()) << 1 | u32::from(self.can_seek()) << 2;
        state << 16 | self.played().map_or(0, |part| passed(w, part) as u32 + 1)
    }
    fn time_rail(&self, c: &mut Canvas, x: i32, cy: i32, w: i32) {
        let part = self.played();
        let hot = self.can_seek() && self.zone(c, Rect::new(x, cy - HIT / 2, w, HIT), Act::Seek);
        self.rail(c, x, cy, w, part, paint(c.look).signal, &depth::TIME, hot, matches!(self.drag, Some(Drag::Seek(_))));
    }
    fn controls(&self, c: &mut Canvas, x: i32, cy: i32) {
        let mood = self.mood();
        let able = match mood {
            Mood::Empty => self.queue.first().is_some(),
            _ => self.heeds(),
        };
        let cell = |dx: i32| Rect::new(x + dx - CELL / 2, cy - BUTTON / 2, CELL, BUTTON);
        for (dx, icon, act, back) in [(-64, icons::PREV, Act::Prev, true), (64, icons::NEXT, Act::Next, false)] {
            self.tool(c, cell(dx), Tool { able: self.queue.step(back, false).is_some(), size: 24, ..Tool::new(icon, act) });
        }
        // Порядок и повтор — о всей очереди: ими можно заняться, и пока песня читается или не открылась. Клавиши R и S умеют то же.
        let some = able || !self.queue.items.is_empty();
        self.mode(c, x - 130 - CELL / 2, cy, icons::SHUFFLE, Act::Shuffle, self.queue.shuffle, some);
        let repeat = if self.queue.repeat == Repeat::One { icons::REPEAT_ONE } else { icons::REPEAT };
        self.mode(c, x + 130 - CELL / 2, cy, repeat, Act::Repeat, self.queue.repeat != Repeat::No, some);
        let (at, paint) = (Rect::new(x - 32, cy - 24, 64, 48), paint(c.look));
        let hot = able && self.zone(c, at, Act::Play);
        if c.look.light {
            let state = match () {
                () if !able => depth::State::Off,
                () if hot && self.held == Some(Act::Play) => depth::State::Down,
                () if hot => depth::State::Hot,
                () => depth::State::Rest,
            };
            depth::cap(&mut c.steps, at, 12, depth::Kind::Play, state);
        } else {
            c.steps.round(at, if able { paint.signal } else { c.look.field }, 12);
            if hot {
                c.steps.shape(at.inside(3), 0xFF00_0000 | paint.play, 9, 2, 0);
            }
        }
        let icon = if self.runs() { icons::PAUSE } else { icons::PLAY };
        c.icon(icon, x - 14, cy - 14, 28, Some(if able { paint.play } else { c.look.muted }));
    }

    // ---- Выход и громкость ----

    /// Кнопка со стрелкой: за ней меню. Ответ — поместилась ли подпись.
    #[allow(clippy::too_many_arguments)]
    fn dropdown(&self, c: &mut Canvas, at: Rect, icon: Option<Icon>, text: &str, act: Act, open: bool) {
        let look = c.look;
        let hot = self.zone(c, at, act);
        if look.light {
            let state = if open {
                depth::State::On
            } else if hot {
                depth::State::Hot
            } else {
                depth::State::Rest
            };
            depth::cap(&mut c.steps, at, 8, depth::Kind::Key, state);
        } else {
            c.steps.round(at, if hot { look.hover } else { look.lift }, 9);
            if hot {
                c.steps.border(at, look.edge, 9);
            }
        }
        let mut x = at.x + 12;
        if let Some(icon) = icon {
            c.icon(icon, x, at.y + 9, 22, Some(if open { look.accent } else { look.ink }));
            x += 30;
        }
        // Стрелка уже своей клетки: справа от неё должно остаться столько же места, сколько слева от значка.
        c.icon(if open { icons::UP } else { icons::DOWN }, at.right() - 28, at.y + 11, 18, Some(look.ink));
        c.short(BODY, Rect::new(x, at.y, at.right() - 38 - x, at.h), text, look.ink);
        if open {
            c.steps.round(Rect::new(at.x + (at.w - 24) / 2, at.bottom() - if look.light { 5 } else { 4 }, 24, 2), look.accent, 1);
        }
    }
    /// Подложка полосы под песней и под списком: в светлой теме она темнее листа и со светом под верхней линией.
    fn shelf(&self, c: &mut Canvas, at: Rect) {
        if c.look.light {
            c.steps.fill(at, depth::BAR);
            c.steps.fill(Rect::new(at.x, at.y, at.w, 1), depth::BAR_LINE);
            c.steps.fill(Rect::new(at.x, at.y + 1, at.w, 1), 0xFFFFFF);
        } else {
            c.steps.fill(at, c.look.head);
            c.line(at.x, at.y, at.w);
        }
    }
    fn bar(&self, c: &mut Canvas, at: Rect) {
        let look = c.look;
        self.shelf(c, at);
        let cy = at.y + BAR / 2;
        let mut right = at.right() - PAD;
        self.mode(c, right - CELL, cy, icons::LIST, Act::List, self.list, true);
        right -= CELL + PAD;
        // Слева направо: выход, нормализатор, звук и его полоса. Полосе — от 96 до 160 точек, выходу — остальное, но не больше 276.
        // Играет карта Evo — нормализатора нет, и в тесном окне его место достаётся выходу. А звук и полоса стоят там же.
        let level = self.can_even();
        let room = right - PAD - 8 - CELL - 8 - 8 - 48 - if level { CELL + 8 } else { 0 };
        let wide = (room - 96).min(276);
        let rail = (room - wide).min(160);
        let (icon, long, short) = self.route_now();
        let text = if c.screen.width(BODY, &long) <= wide - 80 { long } else { short };
        // Слову тесно — остаются значок и стрелка, а имя скажет подсказка.
        let text = if wide - 80 < 48 { "" } else { &text };
        self.dropdown(c, Rect::new(PAD, cy - BUTTON / 2, wide, BUTTON), Some(icon), text, Act::Output, self.listed == Some(Listed::Outputs));
        let x = right - 48 - 8 - rail;
        let sound = x - 8 - CELL;
        if level {
            // Под кнопкой «Играть», на одной с ней оси. Тесно — посередине между выходом и звуком.
            let (axis, near) = ((at.w - CELL) / 2, PAD + wide);
            let place = if axis >= near + 2 * GAP && axis + CELL + 2 * GAP <= sound { axis } else { (near + sound - CELL) / 2 };
            self.mode(c, place, cy, icons::LEVEL, Act::Even, self.even, true);
        }
        self.mode(c, sound, cy, if self.muted { icons::MUTE } else { icons::SOUND }, Act::Mute, self.muted, true);
        let hot = self.zone(c, Rect::new(x, cy - HIT / 2, rail, HIT), Act::Volume);
        let color = if self.muted { look.muted } else { look.accent };
        self.rail(
            c,
            x,
            cy,
            rail,
            Some(self.volume as f32 / 100.0),
            color,
            if self.muted { &depth::SILENT } else { &depth::VOLUME },
            hot,
            matches!(self.drag, Some(Drag::Volume)),
        );
        c.right(BODY, right, cy - 19, 40, &format!("{} %", self.volume), if self.muted { look.dim } else { look.ink });
    }

    // ---- Список ----

    /// Черта слева: граница между песней и списком.
    fn border(&self, c: &mut Canvas, at: Rect) {
        if self.split() {
            let day = if at.y < self.size.1 - FOOT - BAR { depth::TABS_LINE } else { depth::BAR_SPLIT };
            c.steps.fill(Rect::new(at.x, at.y, 1, at.h), if c.look.light { day } else { c.look.line });
        }
    }
    fn tabs(&self, c: &mut Canvas, at: Rect) {
        let look = c.look;
        let day = look.light;
        c.steps.fill(at, if day { depth::TABS } else { look.head });
        c.steps.fill(Rect::new(at.x, at.bottom() - 1, at.w, 1), if day { depth::TABS_LINE } else { look.line });
        self.border(c, at);
        let line = Rect::new(at.x + PAD, 12, at.w - 2 * PAD, BUTTON);
        if day {
            depth::stack(&mut c.steps, line, &depth::SWITCH);
        } else {
            c.steps.round(line, look.field, 10);
            c.steps.border(line, look.line, 10);
        }
        let half = (line.w - 6 + 2) / 2;
        let queue = format!("{} · {}", self.words.say("queue"), self.queue.items.len());
        let fits = c.screen.width(BODY, &queue) <= half - 12;
        let titles = [if fits { queue.as_str() } else { self.words.say("queue") }, self.words.say("library")];
        for (number, title) in titles.into_iter().enumerate() {
            let (place, on) = (Rect::new(line.x + 3 + half * number as i32, line.y + 3, half - 2, line.h - 6), self.browse == (number == 1));
            let hot = self.zone(c, place, Act::Tab(number == 1));
            if on && day {
                depth::cap(&mut c.steps, place, 8, depth::Kind::Key, depth::State::Rest);
            } else if on || hot {
                c.steps.round(place, if on { look.lift } else { look.hover }, 8);
            }
            if on {
                c.steps.round(Rect::new(place.x + place.w / 2 - 12, place.bottom() - if day { 3 } else { 2 }, 24, 2), look.accent, 1);
            }
            c.center(BODY, place.inside(4), title, if on || hot { look.ink } else { look.dim });
        }
    }
    /// Лист под шапкой вкладок. В светлой теме шапка бросает на него короткую тень.
    fn sheet(&self, c: &mut Canvas, at: Rect, under: bool) {
        c.steps.fill(at, c.look.panel);
        if under && c.look.light {
            c.steps.shape(Rect::new(at.x, at.y, at.w, 3), depth::TABS_SHADE, 0, 0, 0);
        }
        self.border(c, at);
        // В светлой теме рамка окна такая же белая, как лист: без черты справа поле у строк казалось бы шире, чем слева.
        if self.split() && c.look.light {
            c.steps.fill(Rect::new(at.right() - 1, at.y, 1, at.h), depth::TABS_LINE);
        }
    }
    /// Поле поиска, выбор раздела и что сейчас делает библиотека.
    fn search(&self, c: &mut Canvas, at: Rect) {
        let look = c.look;
        self.sheet(c, at, true);
        let field = Rect::new(at.x + PAD, at.y + 5, at.w - 2 * PAD, 44);
        c.zone(field, Act::Field);
        let full = !self.shelf.search.text.is_empty();
        c.field(Field { hint: self.words.say("search"), ..search_field(field, &self.shelf) });
        if full {
            let wipe = Rect::new(field.right() - 40, field.y, 40, field.h);
            let hot = self.zone(c, wipe, Act::Wipe);
            c.icon(icons::CLOSE, wipe.x + 11, wipe.y + 13, 18, Some(if hot { look.ink } else { look.dim }));
        }
        let y = at.y + SEARCH + 7;
        let section = SECTIONS[self.shelf.section].word;
        self.dropdown(c, Rect::new(at.x + PAD, y, 160, BUTTON), None, self.words.say(section), Act::Sections, self.listed == Some(Listed::Sections));
        let count = self.shelf.count();
        let text = match self.shelf.state.doing {
            _ if self.shelf.absent => String::new(),
            LIBRARY_LOOKING => format!("{} {}", self.words.say("looking"), self.shelf.state.count),
            LIBRARY_READING => format!("{} {}", self.words.say("tags"), self.shelf.state.unread),
            _ if full => format!("{} {count}", self.words.say("found")),
            _ => format!("{count}"),
        };
        let text = c.screen.fit(SMALL, &text, at.w - 2 * PAD - 160 - 8);
        c.right(SMALL, at.right() - PAD, y, BUTTON, &text, look.dim);
    }
    fn list_rows(&self, c: &mut Canvas, at: Rect) {
        let look = c.look;
        self.sheet(c, at, !self.browse);
        c.zone(at, Act::Paper);
        let (total, top) = (self.total(), self.list_top());
        if total == 0 {
            let (x, y) = (at.x + at.w / 2, at.y + at.h / 2);
            c.icon(icons::LIST, x - 18, y - 42, 36, Some(look.muted));
            let key = match self.browse {
                false => "queue.empty",
                true if self.shelf.absent => "library.absent",
                true if self.shelf.state.doing == LIBRARY_LOOKING || self.shelf.busy() => "looking",
                true if self.shelf.playlists() => "playlists.empty",
                true => "library.empty",
            };
            return c.center(LABEL, Rect::new(at.x + GAP, y + 2, at.w - 2 * GAP, 32), self.words.say(key), look.dim);
        }
        if let Some((track, grip, shift, _)) = self.track() {
            let hot = self.zone(c, Rect::new(track.x + 2 - PAD / 2, track.y, PAD, track.h), Act::Scroll) || matches!(self.drag, Some(Drag::Scroll(_)));
            c.steps.round(track, paint(look).rail, 2);
            let wide = if hot { 8 } else { 4 };
            c.steps.round(Rect::new(track.x + 2 - wide / 2, track.y + shift, wide, grip), if hot { look.accent } else { look.muted }, wide / 2);
        }
        let first = self.first_row();
        for (line, number) in (top..total.min(top + self.rows(self.browse))).enumerate() {
            let y = first + line as i32 * STEP + (STEP - ROW) / 2;
            // Слева и справа поля одинаковые и те же, что у вкладок над строками и у кнопок под ними.
            let place = Rect::new(at.x + PAD, y, at.w - 2 * PAD, ROW);
            // В светлой теме между обычными строками тонкая черта: лист белый, и без неё они сливаются.
            if look.light && number + 1 < total.min(top + self.rows(self.browse)) && !self.lit(number) && !self.lit(number + 1) {
                let (skip, color) = if self.browse { (58, depth::SHELF_RULE) } else { (48, depth::RULE) };
                c.steps.fill(Rect::new(place.x + skip, y + ROW + 2, place.w - skip - ROW_END, 1), color);
            }
            if self.browse { self.shelf_row(c, place, number) } else { self.queue_row(c, place, number) }
        }
        // Куда встанет запись, которую тащат.
        if let Some(Drag::Row { to: Some(to), .. }) = self.drag
            && to >= top
        {
            let y = first + (to - top) as i32 * STEP;
            c.steps.fill(Rect::new(at.x + PAD, y - 1, at.w - 2 * PAD, 2), look.accent);
            c.steps.round(Rect::new(at.x + PAD - 2, y - 3, 6, 6), look.accent, 3);
        }
    }
    /// Строка чем-то выделена: указателем, клавишами или тем, что играет.
    fn lit(&self, number: usize) -> bool {
        let hot = matches!(self.hover, Some(Act::Row(on) | Act::RowPlay(on) | Act::RowAdd(on)) if on == number);
        let own = if self.browse {
            self.shelf.pick == Some(number)
        } else {
            self.queue.items.get(number).is_some_and(|item| self.queue.now == Some(item.id) || self.pick == Some(item.id))
        };
        hot || own
    }
    /// Рамка выбранной строки: снаружи, в две точки.
    fn focus(&self, c: &mut Canvas, at: Rect, radius: i32) {
        c.steps.shape(at.inside(-2), 0xFF00_0000 | c.look.accent, radius + 2, 2, 0);
    }
    fn queue_row(&self, c: &mut Canvas, at: Rect, number: usize) {
        let look = c.look;
        let item = &self.queue.items[number];
        let (now, cy) = (self.queue.now == Some(item.id), at.y + ROW / 2);
        let taken = matches!(self.drag, Some(Drag::Row { id, to: Some(_), .. }) if id == item.id);
        let hot = self.zone(c, at, Act::Row(number)) || taken;
        if look.light {
            let layers = if now {
                Some(&depth::ROW_NOW)
            } else if self.pick == Some(item.id) {
                Some(&depth::ROW_PICK)
            } else if hot {
                Some(&depth::ROW_HOT)
            } else {
                None
            };
            layers.iter().for_each(|layers| depth::stack(&mut c.steps, at, *layers));
        } else if now || hot {
            c.steps.round(at, if now { paint(look).current } else { look.hover }, 9);
        }
        if now {
            c.steps.round(Rect::new(at.x, cy - 14, 3, 28), look.green, 1);
        }
        if self.pick == Some(item.id) {
            self.focus(c, at, if look.light { 8 } else { 9 });
        }
        let bad = item.fault.is_some() && !now;
        let (ink, note) = if bad { (look.muted, look.muted) } else { (if now { look.green } else { look.ink }, look.dim) };
        let mark = match self.mood() {
            _ if bad => Some((icons::WARNING, look.muted)),
            _ if !now => None,
            Mood::Playing => Some((icons::BARS, ink)),
            Mood::Paused => Some((icons::PAUSE, ink)),
            Mood::Loading => Some((icons::CLOCK, ink)),
            Mood::Broken(_) => Some((icons::WARNING, look.red)),
            _ => Some((icons::TICK, ink)),
        };
        match mark {
            Some((icon, color)) => c.icon(icon, at.x + 14, cy - 10, 20, Some(color)),
            None => c.center(SMALL, Rect::new(at.x, at.y + 1, 48, ROW), &format!("{:02}", number + 1), note),
        }
        let time = match &item.tags {
            None => "…".into(),
            _ if item.on_air() => self.words.say("live").into(),
            Some(tags) if tags.length == 0 => "—".into(),
            Some(tags) => clock(tags.length * 1000),
        };
        let right = c.right(BODY, at.right() - ROW_END, at.y + 1, ROW, &time, if now { ink } else { note }) - GAP;
        let under = item
            .fault
            .filter(|_| !now || !self.unnamed())
            .map(|key| self.words.say(key))
            .or_else(|| item.tags.as_ref().map(|tags| tags.artist.as_str()))
            .unwrap_or("");
        let (x, room) = (at.x + 48, right - at.x - 48);
        self.label(c, BODY, x, cy - if under.is_empty() { 0 } else { 10 }, room, item.title(), ink, Act::Row(number), item.nameless());
        c.short(SMALL, Rect::new(x, cy, room, 20), under, note);
    }
    fn shelf_row(&self, c: &mut Canvas, at: Rect, number: usize) {
        let look = c.look;
        let Some(row) = self.shelf.seen(number) else { return };
        let cy = at.y + ROW / 2;
        // Кнопки строки лежат на ней самой: указатель на кнопке — строка тоже подсвечена.
        let hot = self.zone(c, at, Act::Row(number)) || matches!(self.hover, Some(Act::RowPlay(on) | Act::RowAdd(on)) if on == number && self.drag.is_none());
        let pick = self.shelf.pick == Some(number);
        if look.light {
            if pick || hot {
                depth::stack(&mut c.steps, at, if pick { &depth::ROW_PICK } else { &depth::ROW_HOT });
            }
        } else if hot {
            c.steps.round(at, look.hover, 9);
        }
        if pick {
            self.focus(c, at, if look.light { 8 } else { 9 });
        }
        // Строка не белая: углы миниатюры на ней были бы видны.
        let lit = hot || pick && look.light;
        let art = Rect::new(at.x + 24 - THUMB / 2, cy - THUMB / 2, THUMB, THUMB);
        let folder = matches!(self.shelf.what(), LIBRARY_FOLDERS | LIBRARY_TYPES);
        match self.thumbs.get(&row.path).and_then(Option::as_ref).filter(|_| !folder && !lit) {
            Some(picture) if picture.width == THUMB && picture.height == THUMB => c.steps.pixels(art, &picture.pixels),
            _ if folder => c.icon(icons::FOLDER, at.x + 10, cy - 14, 28, None),
            _ => match self.thumbs.get(&row.path).and_then(Option::as_ref) {
                // Углы миниатюры закрашены цветом листа. На подсвеченной строке кладём под неё такой же лист.
                Some(picture) if picture.width == THUMB && picture.height == THUMB => {
                    c.steps.round(art.inside(-1), look.panel, 6);
                    c.steps.pixels(art, &picture.pixels);
                }
                _ => {
                    c.steps.round(art, look.lift, 5);
                    c.icon(if self.shelf.playlists() { icons::LIST } else { icons::MUSIC }, art.x + 9, art.y + 9, 20, Some(look.dim));
                }
            },
        }
        let mut right = at.right() - 5;
        for act in [Act::RowAdd(number), Act::RowPlay(number)] {
            right -= 36;
            let cell = Rect::new(right, cy - 18, 36, 36);
            let over = self.zone(c, cell, act);
            if over && look.light {
                let press = self.held == Some(act);
                depth::cap(&mut c.steps, cell, 8, depth::Kind::Key, if press { depth::State::Down } else { depth::State::Hot });
            } else if over {
                c.steps.round(cell, look.lift, 9);
                c.steps.border(cell, look.edge, 9);
            }
            if matches!(act, Act::RowPlay(_)) { c.icon(icons::PLAY, cell.x + 9, cell.y + 9, 18, Some(look.green)) } else { self.plus(c, cell, look.accent) }
        }
        let (x, room) = (at.x + 58, right - 8 - at.x - 58);
        let under = self.shelf_note(c, row, room);
        let nameless = self.shelf.what() == LIBRARY_ITEMS && row.title == name(&row.path);
        self.label(c, BODY, x, cy - if under.is_empty() { 0 } else { 10 }, room, &row.title, look.ink, Act::Row(number), nameless);
        c.short(SMALL, Rect::new(x, cy, room, 20), &under, look.dim);
    }
    /// Вторая строка: у списка песен — папка, где он лежит, у песни — исполнитель, у альбома — исполнитель и год, у исполнителя и папки — сколько песен.
    fn shelf_note(&self, c: &Canvas, row: &Row, room: i32) -> String {
        match self.shelf.what() {
            _ if self.shelf.playlists() => c.screen.fit(SMALL, parent(&row.path), room).into(),
            LIBRARY_ALBUMS => [row.artist.as_str(), row.year.as_str()].into_iter().filter(|one| !one.is_empty()).collect::<Vec<_>>().join(" · "),
            LIBRARY_TYPES if row.kind == LIBRARY_PLAYLISTS => self.count("playlist", row.count),
            LIBRARY_ARTISTS | LIBRARY_TYPES => self.count("song", row.count),
            LIBRARY_FOLDERS => {
                // Сокращаем путь, а не число: оно в конце, и многоточие съело бы его первым.
                let count = format!(" · {}", self.count("song", row.count));
                format!("{}{count}", c.screen.fit(SMALL, parent(parent(&row.path)), room - c.screen.width(SMALL, &count)))
            }
            _ => row.artist.clone(),
        }
    }
    fn plus(&self, c: &mut Canvas, cell: Rect, ink: u32) {
        let (x, y) = (cell.x + cell.w / 2, cell.y + cell.h / 2);
        c.steps.round(Rect::new(x - 7, y - 1, 14, 2), ink, 1);
        c.steps.round(Rect::new(x - 1, y - 7, 2, 14), ink, 1);
    }
    fn list_tools(&self, c: &mut Canvas, at: Rect) {
        let look = c.look;
        self.shelf(c, at);
        self.border(c, at);
        let wide = (at.w - 2 * PAD - GAP) / 2;
        let left = Rect::new(at.x + PAD, at.y + (at.h - BUTTON) / 2, wide, BUTTON);
        let right = left.moved(wide + GAP, 0);
        let able = self.total() > 0;
        if !self.browse {
            self.tool(c, left, Tool { text: self.words.say("mix"), able, ..Tool::new(icons::SHUFFLE, Act::Mix) });
            return self.tool(c, right, Tool { text: self.words.say("clear"), able, plain: true, ..Tool::new(icons::TRASH, Act::Clear) });
        }
        self.tool(c, left, Tool { text: self.words.say("play.all"), able, ..Tool::new(icons::PLAY, Act::PlayAll) });
        // Без подложки, как «Очистить»; плюс — тот же, что в строках библиотеки: значка «плюс» в наборе нет.
        let text = self.words.say("add.all");
        let hot = able && self.zone(c, right, Act::AddAll);
        let press = hot && self.held == Some(Act::AddAll);
        if look.light {
            if hot {
                depth::cap(&mut c.steps, right, 8, depth::Kind::Key, if press { depth::State::Down } else { depth::State::Hot });
            }
        } else if press {
            c.steps.round(right, look.accent, 9);
        } else if hot {
            c.steps.round(right, look.hover, 9);
            c.steps.border(right, look.edge, 9);
        }
        let ink = if !able {
            look.muted
        } else if press && !look.light {
            look.deep
        } else {
            look.accent
        };
        let words = c.screen.width(BODY, text);
        let fits = 22 + 6 + words <= right.w - 12;
        // Плюс уже своей клетки на четыре точки с каждой стороны: половину пустого места слева возвращаем.
        let x = right.x + (right.w - 22 - if fits { 6 + words + 4 } else { 0 }) / 2;
        self.plus(c, Rect::new(x, right.y, 22, right.h), ink);
        if fits {
            c.text(BODY, x + 28, right.y, right.h, text, ink);
        } else {
            self.cut.borrow_mut().push((Act::AddAll, text.into()));
        }
    }
    /// Нижняя строка: какие клавиши полезны сейчас.
    fn foot(&self, c: &mut Canvas, at: Rect) {
        c.steps.fill(at, if c.look.light { depth::FOOT } else { c.look.head });
        c.steps.fill(Rect::new(at.x, at.y, at.w, 1), if c.look.light { depth::BAR_LINE } else { c.look.line });
        let all = Rect::new(at.right() - PAD - 144, at.y + 2, 144, BUTTON);
        self.tool(c, all, Tool { text: self.words.say("do.keys"), plain: true, ..Tool::new(icons::KEYBOARD, Act::Keys) });
        let mood = self.mood();
        // Tab открывает очередь, а если она уже открыта — библиотеку.
        let other = if self.list { "k.library" } else { "k.queue" };
        let pairs: Vec<(&str, &str)> = if self.popup.is_some() {
            vec![("Enter", "k.close"), ("Esc", "k.close")]
        } else if self.listed.is_some() {
            vec![("↑ ↓", "k.row"), ("Enter", "k.choose"), ("Esc", "k.cancel")]
        } else if self.shelf.typing {
            let esc = if self.shelf.search.text.is_empty() { "k.cancel" } else { "k.wipe" };
            vec![("Enter", "k.found"), ("Esc", esc), ("Tab", "k.queue")]
        } else if self.list && self.browse {
            let enter = if self.shelf.pick.is_some() { "k.play" } else { "k.row" };
            vec![("Ctrl+F", "k.search"), ("Tab", "k.queue"), ("Enter", enter), ("L", "k.list"), ("Esc", "k.close")]
        } else if self.list && (self.pick.is_some() || self.covers()) {
            vec![("Enter", "k.play"), ("Ctrl+↑ ↓", "k.move"), ("Delete", "k.remove"), ("Tab", "k.library"), ("L", "k.hide"), ("O", "k.output")]
        } else if mood == Mood::Empty {
            vec![("Ctrl+F", "k.find"), ("Tab", other), ("L", "k.list"), ("Esc", "k.close")]
        } else {
            let mut pairs = Vec::new();
            if self.heeds() {
                pairs.push((self.words.say("key.space"), self.play_word("k")));
            }
            if self.sound.about.as_ref().is_some_and(|about| about.songs > 1) {
                pairs.push(("[ ]", "k.part"));
            }
            if self.can_seek() {
                pairs.push(("← →", "k.seek"));
            }
            pairs.extend([("L", "k.list"), ("O", "k.output"), ("Tab", other), ("↑ ↓", "k.volume"), ("M", "k.mute")]);
            pairs
        };
        let mut x = at.x + PAD;
        for (key, word) in pairs {
            let text = self.words.say(word);
            if x + c.screen.width(SMALL, key) + 14 + 8 + c.screen.width(SMALL, text) > all.x - GAP {
                break;
            }
            x = self.chip(c, x, at.y + 10, key, text) - 2;
        }
    }
    /// Клавиша и что она делает. Ответ — где кончились слова.
    fn chip(&self, c: &mut Canvas, x: i32, y: i32, key: &str, text: &str) -> i32 {
        if !c.look.light {
            return c.key(x, y, key, text);
        }
        // Те же места, что у общей клавиши ОС, но сама она выпуклая.
        let chip = Rect::new(x, y, c.screen.width(SMALL, key) + 14, 24);
        depth::stack(&mut c.steps, chip, &depth::KEY);
        c.key_name(chip, key);
        c.text(SMALL, chip.right() + 8, y, 24, text, c.look.dim);
        chip.right() + 8 + c.screen.width(SMALL, text) + 20
    }

    // ---- Меню и плиты ----

    /// Меню: тень отдельно, остальное — подложка и рамка. Щелчок мимо закрывает его.
    fn float(&self, at: Rect, radius: i32, dim: bool, draw: &dyn Fn(&mut Canvas)) -> Part {
        let client = Rect::new(0, 0, self.size.0, self.size.1);
        let mut c = Canvas::new(&self.screen, self.look, &self.words, None);
        c.zone(client, Act::Away);
        c.zone(at, Act::Plate);
        let day = self.look.light;
        if day {
            depth::menu(&mut c.steps, at, radius);
        } else {
            c.steps.round(at, self.look.pop, radius);
            c.steps.border(at, self.look.edge, radius);
        }
        draw(&mut c);
        let mut shade = Steps::new();
        if dim {
            shade.shape(client, 102 << 24 | self.look.shadow, 0, 0, 0);
        }
        if day {
            depth::menu_shade(&mut shade, at, radius);
        } else {
            shade.shape(at.moved(0, 8), 0x90 << 24 | self.look.shadow, radius, 0, SHADOW);
        }
        let around = if day { depth::menu_place(at) } else { at.moved(0, 8).inside(-SHADOW) };
        let (left, top) = (around.x.max(0), around.y.max(0));
        let around = Rect::new(left, top, around.right().min(client.w) - left, around.bottom().min(client.h) - top);
        Part {
            name: Name::Popup,
            area: if dim { client } else { union(around, at) },
            zones: c.zones,
            steps: c.steps,
            shade,
            body: solid(day, at),
            bed: false,
            key: 0,
        }
    }
    /// Под какой кнопкой открывается список.
    pub fn button_of(&self, listed: Listed) -> Rect {
        let l = self.layout();
        let wanted = |act: &Act| match listed {
            Listed::Outputs => matches!(act, Act::Output),
            Listed::Sections => matches!(act, Act::Sections),
        };
        let drawn = self.drawn.iter().flat_map(|part| &part.zones).find(|zone| wanted(&zone.act)).map(|zone| zone.at);
        drawn.unwrap_or(Rect::new(PAD, l.deck + (BAR - BUTTON) / 2, 200, BUTTON))
    }
    /// Все клавиши.
    fn keys_plate(&self) -> Part {
        let columns: [&[(&str, &str)]; 2] = [
            &[
                (self.words.say("key.space"), "h.play"),
                ("← →", "h.seek"),
                ("PgUp PgDn", "h.file"),
                ("[ ]", "h.part"),
                ("↑ ↓", "h.volume"),
                ("M", "h.mute"),
                ("N", "h.even"),
                ("R", "h.repeat"),
                ("S", "h.shuffle"),
                ("O", "h.output"),
            ],
            &[
                ("L", "h.list"),
                ("Tab", "h.tab"),
                ("Ctrl+F", "h.find"),
                ("↑ ↓", "h.row"),
                ("Enter", "h.start"),
                ("Delete", "h.remove"),
                ("Ctrl+↑ ↓", "h.move"),
                (self.words.say("key.right"), "h.menu"),
                ("Esc", "h.close"),
            ],
        ];
        // Играет карта Evo — нормализатора нет, и клавиши у него тоже.
        let rows = if self.can_even() { 10 } else { 9 };
        let (wide, high) = ((self.size.0 - 2 * PAD).min(560), (self.size.1 - 16).min(88 + rows * 40));
        let plate = Rect::new((self.size.0 - wide) / 2, (self.size.1 - high) / 2, wide, high);
        let step = ((high - 88) / rows).min(40);
        self.float(plate, 18, true, &|c| {
            let (x, y, right) = (plate.x + 24, plate.y, plate.right() - 24);
            c.icon(icons::KEYBOARD, x, y + 28, 24, Some(c.look.accent));
            self.put(c, TITLE, x + 38, y + 40, self.words.say("do.keys"), c.look.ink);
            let close = Rect::new(right - 32, y + 24, 32, 32);
            if self.zone(c, close, Act::Away) {
                c.steps.round(close, c.look.hover, 9);
            }
            c.icon(icons::CLOSE, close.x + 7, close.y + 7, 18, Some(c.look.dim));
            for (column, pairs) in columns.iter().enumerate() {
                for (line, (key, word)) in pairs.iter().filter(|(key, _)| *key != "N" || self.can_even()).enumerate() {
                    self.chip(c, x + (right - x) / 2 * column as i32, y + 84 + line as i32 * step - 12, key, self.words.say(word));
                }
            }
        })
    }
    /// Куда попадём, если отпустить ручку времени.
    fn tip(&self, rail: Rect, at: u32) -> Part {
        let text = clock(at);
        let mut c = Canvas::new(&self.screen, self.look, &self.words, None);
        let wide = c.screen.width(SMALL, &text) + 24;
        let x = rail.x + GRIP / 2 + ((rail.w - GRIP) as f32 * at as f32 / self.length().max(1) as f32 + 0.5) as i32;
        let area = Rect::new((x - wide / 2).clamp(PAD, (rail.right() + rail.x - PAD - wide).max(PAD)), rail.y - 4 - 32, wide, 32);
        let mut shade = Steps::new();
        if self.look.light {
            depth::menu_shade(&mut shade, area, 9);
            depth::menu(&mut c.steps, area, 9);
        } else {
            c.steps.round(area, self.look.pop, 9);
            c.steps.border(area, self.look.edge, 9);
        }
        c.center(SMALL, area, &text, self.look.ink);
        let (body, area) = (solid(self.look.light, area), if self.look.light { depth::menu_place(area) } else { area });
        Part { name: Name::Tip, area, zones: Vec::new(), steps: c.steps, shade, body, bed: false, key: 0 }
    }

    // ---- Столбики ----

    /// Следующий кадр спектра, если пора.
    pub fn animate(&mut self) {
        let now = os::clock_us();
        if !self.moves() || now < self.frame {
            return;
        }
        // Опоздали больше чем на кадр — догонять незачем.
        self.frame = if now > self.frame + FRAME { now + FRAME } else { self.frame + FRAME };
        let count = self.bands();
        self.meter.set(count);
        let mut goals = [0; BANDS];
        if self.sound.phase == Phase::Playing {
            if self.sound.about.as_ref().is_some_and(|about| about.voices as usize == count) {
                self.player.voices(&mut goals[..count]);
            } else {
                self.player.bars(&mut goals[..count]);
            }
        }
        self.meter.step(&goals[..count], now);
        let Some(area) = self.drawn.iter().find(|part| part.name == Name::Bands).map(|part| part.area) else { return };
        // Поверх столбиков лежит меню или его тень: рисуем вокруг него.
        let over = self.drawn.iter().find(|part| matches!(part.name, Name::Popup | Name::Tip) && part.area.touches(&area));
        let mut paper = Paper::new(&self.screen, self.window);
        Self::columns(&mut self.meter, &self.ground, &mut paper, area, paint(self.look), over);
        if paper.finish().is_err() {
            self.lost();
        }
    }
    /// Нарисовать столбики поверх тех, что уже на экране. Каждый столбик — точки снизу вверх, и у каждой точки один из четырёх цветов: тело,
    /// отметка пика, фон или, когда всё стихло, короткое деление внизу. Рисуем только отрезки, где цвет стал другим.
    ///
    /// `over` — меню поверх столбиков. Столбик, которого касается его тень, рисуем целиком и накрываем той же тенью: на отдельный отрезок она
    /// легла бы второй раз. Под само меню не рисуем.
    fn columns(meter: &mut crate::Meter, ground: &Ground, paper: &mut Paper, area: Rect, paint: &Paint, over: Option<&Part>) {
        #[derive(Clone, Copy, PartialEq)]
        enum Dot {
            Empty,
            Body,
            Peak,
            Rest,
        }
        let color = |(body, peak): (i32, i32), row: i32| match row {
            0 | 1 if peak == 0 => Dot::Rest,
            _ if row < body => Dot::Body,
            _ if row >= peak && row < peak + 2 && peak > 0 => Dot::Peak,
            _ => Dot::Empty,
        };
        let (high, count) = (area.h - 1, meter.count() as i32);
        let gap = if count <= 8 { 6 } else { 3 };
        let now = meter.heights(high);
        // Экран пуст — считаем, что столбиков там не было вовсе.
        let nothing = meter.shown.len() != now.len();
        for (at, &new) in now.iter().enumerate() {
            let old = if nothing { None } else { Some(meter.shown[at]) };
            if old == Some(new) {
                continue;
            }
            let left = area.x + at as i32 * (area.w + gap) / count;
            let right = area.x + (at as i32 + 1) * (area.w + gap) / count - gap;
            let place = Rect::new(left, area.y, right - left, high);
            let over = over.filter(|over| over.area.touches(&place));
            let fill = |paper: &mut Paper, strip: Rect, dot: Dot| match dot {
                Dot::Empty if paint.floor.is_some() => paper.fill(strip, paint.floor.unwrap_or_default()),
                Dot::Empty => ground.put(paper, strip),
                Dot::Body => paper.fill(strip, paint.meter),
                Dot::Peak => paper.fill(strip, paint.peak),
                Dot::Rest => paper.fill(strip, paint.groove),
            };
            if let Some(over) = over {
                for piece in place.around(&over.body) {
                    paper.room(Steps::dots(piece) + over.shade.size() + 512);
                    let mut row = 0;
                    while row < high {
                        let (from, dot) = (row, color(new, row));
                        while row < high && color(new, row) == dot {
                            row += 1;
                        }
                        if let Some(strip) = Rect::new(left, area.y + high - row, right - left, row - from).cut(&piece) {
                            fill(paper, strip, dot);
                        }
                    }
                    if let Some(dark) = piece.cut(&over.area) {
                        paper.clip(Some(dark));
                        paper.add(&over.shade);
                        paper.clip(None);
                    }
                }
                continue;
            }
            let mut row = 0;
            while row < high {
                let dot = color(new, row);
                let same = |row: i32| old.map_or(Dot::Empty, |old| color(old, row)) == dot;
                if same(row) {
                    row += 1;
                    continue;
                }
                let from = row;
                while row < high && color(new, row) == dot && !same(row) {
                    row += 1;
                }
                fill(paper, Rect::new(left, area.y + high - row, right - left, row - from), dot);
            }
        }
        meter.shown = now;
    }
}
/// Поле поиска. Одно и то же и рисуем, и спрашиваем, к какой букве нажали. Справа в нём крестик, пока есть что стирать.
pub fn search_field(at: Rect, shelf: &crate::Shelf) -> Field<'_> {
    Field { search: true, busy: if shelf.search.text.is_empty() { 0 } else { 40 }, ..shelf.search.field(at, shelf.typing) }
}
