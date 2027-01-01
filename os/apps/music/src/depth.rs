//! Глубина светлой темы: тени, кромки и углубления. Все числа — у дизайнера: `design/export/os_music.h`, группа «Глубина в светлой
//! теме», и `design/DESIGN.md`. В тёмной теме ничего этого нет: там глубину дают сами краски.
//!
//! ОТКУДА ОБЪЁМ. Экран умеет скруглённый прямоугольник одного цвета, прозрачный или размытый. Выпуклая кнопка — это четыре таких друг
//! на друге: размытая тень внизу, борт, полоска света у верхнего края и чуть меньшее лицо. Углубление — то же наоборот: свет снизу,
//! тёмный край сверху, дно.
//!
//! ТЕНЬ ПРОЗРАЧНАЯ, и дважды по одному месту её не рисуют: станет темнее. Поэтому всякая часть окна сначала возвращает под собой фон.
use os::{
    Result,
    alloc::vec::Vec,
    float::{sin, sqrt},
    picture::Picture,
    screen::*,
};

/// Слой: на сколько он сдвинут от места элемента и больше его; скругление, размытие, цвет с непрозрачностью.
pub struct Layer {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    radius: i32,
    blur: i32,
    argb: u32,
}
const fn layer(x: i32, y: i32, w: i32, h: i32, radius: i32, blur: i32, argb: u32) -> Layer {
    Layer { x, y, w, h, radius, blur, argb }
}
/// Слои снизу вверх на месте `at`.
///
/// РАЗМЫТИЕ. У дизайнера тень кончается ровно в `blur` точках от края фигуры, а на самом краю от неё остаётся четверть. У ускорителя
/// экрана на краю фигуры — половина, и мягкая полоса лежит по обе стороны от него. Чтобы вышло как на рисунке, фигуру уменьшаем на
/// 0,41 размытия с каждой стороны, а полосу берём шириной 3,07 размытия: тогда обе кривые расходятся меньше чем на сотую.
pub fn stack(steps: &mut Steps, at: Rect, layers: &[Layer]) {
    for one in layers {
        let place = Rect::new(at.x + one.x, at.y + one.y, at.w + one.w, at.h + one.h);
        let less = (one.blur * 53 + 64) / 128;
        steps.shape(place.inside(less), one.argb, (one.radius - less).max(0), 0, (one.blur * 49 + 8) / 16);
    }
}

// ---- Обложка ----

/// Конверт под обложкой: далёкая тень, тень у самого края, торец, кромка и свет.
pub const COVER: [Layer; 5] = [
    layer(-3, 7, 6, 3, 11, 16, 0x611D_385A),
    layer(-3, 1, 6, 6, 11, 5, 0x5E18_2B48),
    layer(-3, -2, 6, 6, 11, 0, 0xFF00_0000 | COVER_SIDE),
    layer(-3, -3, 6, 5, 11, 0, 0xFFB4_C6D6),
    layer(-2, -2, 4, 3, 10, 0, 0xFFFF_FFFF),
];
/// Торец конверта: полоска под его нижним краем.
pub const COVER_SIDE: u32 = 0x5C748E;
/// Докуда достаёт конверт с тенями: слева и справа, сверху, снизу.
pub const COVER_REACH: (i32, i32, i32) = (18, 7, 26);

// ---- Готовые точки ----

/// Узор, которым подмешивают соседний уровень цвета: у экрана их мало, и плавный переход пошёл бы полосами.
pub const PATTERN: [[i32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
type Color = [f32; 3];
const fn color(rgb: u32) -> Color {
    [(rgb >> 16 & 255) as f32, (rgb >> 8 & 255) as f32, (rgb & 255) as f32]
}
/// Между двумя цветами: 0 — первый, 1 — второй.
fn mix(a: Color, b: Color, part: f32) -> Color {
    [a[0] + (b[0] - a[0]) * part, a[1] + (b[1] - a[1]) * part, a[2] + (b[2] - a[2]) * part]
}
fn unit(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

/// Фон песни: светится место вокруг обложки, вправо светлее, книзу спокойнее, а по верхнему краю — полоска света. Середина
/// свечения и его размеры заданы для сцены 720×488 и растягиваются вместе с окном.
/// Ответ — числа столбцов, числа строк и всё, что нужно, чтобы получить из них точки: [`Stage::row`].
pub fn stage(wide: i32, high: i32) -> (Vec<u32>, Vec<u32>, Stage) {
    const GLOW: Color = color(0xACCFDA);
    const SIDE: Color = color(0xF4F7FE);
    const FLOOR: Color = color(0xDCE3F2);
    const WHITE: Color = color(0xFFFFFF);
    // Квадрат расстояния до середины свечения складывается из двух частей: от столбца и от строки. Корень из суммы берём из таблицы.
    let far = |count: i32, size: f32, middle: f32, radius: f32| -> Vec<u32> {
        let part = |at: i32| (at as f32 * size / count as f32 - middle) / radius;
        (0..count).map(|at| ((part(at) * part(at)).min(1.0) * 4096.0) as u32).collect()
    };
    let root = (0..=4096).map(|at| (sqrt(at as f32 / 4096.0) * 1024.0 + 0.5) as u16).collect();
    // Цвет у середины свечения и у его края в каждой строке; между ними — прямая. Всё в 1/4096 уровня цвета.
    let ends = |y: i32| {
        let low = unit((y as f32 * 488.0 / high as f32 - 158.0) / 330.0);
        [GLOW, SIDE].map(|own| {
            let own = mix(own, FLOOR, low * low);
            let own = if y == 0 { mix(own, WHITE, 217.0 / 255.0) } else { own };
            [(own[0] * 31.0 / 255.0 * 4096.0) as i32, (own[1] * 63.0 / 255.0 * 4096.0) as i32, (own[2] * 31.0 / 255.0 * 4096.0) as i32]
        })
    };
    (far(wide, 720.0, 140.0, 630.0), far(high, 488.0, 156.0, 390.0), Stage { root, ends: (0..high).map(ends).collect() })
}
#[derive(Default)]
pub struct Stage {
    root: Vec<u16>,
    ends: Vec<[[i32; 3]; 2]>,
}
impl Stage {
    /// Точки строки `y`, начиная со столбца `left`: `across` — числа столбцов, `down` — число этой строки.
    pub fn row(&self, y: usize, left: usize, across: &[u32], down: u32, to: &mut Vec<u8>) {
        let (ends, pattern) = (&self.ends[y], &PATTERN[y % 4]);
        for (x, across) in (left..).zip(across) {
            let part = i32::from(self.root[(across + down).min(4096) as usize]);
            let level = |at: usize| ((ends[0][at] + ((ends[1][at] - ends[0][at]) * part >> 10) + pattern[x % 4] * 256) >> 12) as u16;
            to.extend_from_slice(&(level(0) << 11 | level(1) << 5 | level(2)).to_le_bytes());
        }
    }
}

/// Пластинка в конверте — для песни без обложки. Блики считаются для каждой точки, поэтому делает её рабочий поток, один раз на размер.
/// Дизайнер рисовал её стороной 272: все радиусы — в его точках.
pub fn record(side: i32, corner: u32) -> Result<Picture> {
    const SLEEVE: [Color; 2] = [color(0xEFF5FA), color(0xC3D3E2)];
    const DISC: [Color; 2] = [color(0x111F36), color(0x8497AD)];
    const SHADE: Color = color(0x142444);
    const EDGE: Color = color(0x101D31);
    /// Круги в середине, снизу вверх: радиус, сдвиг вниз, цвет.
    const RINGS: [(f32, f32, Color); 7] = [
        (38.0, 0.0, color(0x091426)),
        (37.0, 0.0, color(0x52667D)),
        (36.0, 0.0, color(0x192A3E)),
        (27.0, 0.0, color(0x4AB7AE)),
        (27.0, 1.0, color(0x007967)),
        (9.0, 0.0, color(0x0D2937)),
        (8.0, 2.0, color(0xD7E3EF)),
    ];
    // Косинус и синус 2,05: туда повёрнут блик.
    const TURN: (f32, f32) = (-0.461_073, 0.887_362);
    let mut picture = Picture::empty(side, side, false, (0, 0))?;
    let line = picture.stride();
    let far = |x: f32, y: f32| sqrt(x * x + y * y);
    let scale = 272.0 / side as f32;
    for (row, dots) in picture.pixels.chunks_exact_mut(line).enumerate() {
        let y = (row as f32 + 0.5) * scale - 136.0;
        let paper = mix(SLEEVE[0], SLEEVE[1], row as f32 / side as f32);
        for (column, dot) in dots.chunks_exact_mut(2).take(side as usize).enumerate() {
            let x = (column as f32 + 0.5) * scale - 136.0;
            let from = far(x, y);
            let mut now = paper;
            if from <= 111.0 {
                // Блик — два луча от середины. Их сила зависит только от направления: это косинус угла, поднятый в степень.
                let s = if from > 0.0 { ((x * TURN.0 - y * TURN.1) / from).abs() } else { 0.0 };
                let s2 = s * s;
                let s4 = s2 * s2;
                let s8 = s4 * s4;
                let s16 = s8 * s8;
                let s64 = s16 * s16 * s16 * s16;
                // Два синуса — бороздки: частые и редкие.
                let mut shine = 0.10 + 0.48 * s8 * s + 0.18 * s64 * s8 * s2 * s + 0.07 * sin(3.0 * from) + 0.04 * sin(0.8 * from);
                if from < 51.0 {
                    shine *= 0.5;
                } else if from > 109.0 {
                    shine = 0.2 + 0.6 * unit(-y / 111.0);
                }
                now = mix(DISC[0], DISC[1], unit(shine));
                if from < 42.0 {
                    for (radius, down, own) in RINGS {
                        now = mix(now, own, unit(radius + 0.5 - far(x, y - down)));
                    }
                }
            } else if from < 128.0 {
                let shade = unit(0.5 - (far(x, y - 6.0) - 111.0) / 16.0);
                now = mix(now, SHADE, shade * shade * (0x9E as f32 / 255.0));
                now = mix(now, EDGE, unit(111.5 - far(x, y - 2.0)));
            }
            let pattern = PATTERN[row % 4][column % 4] as f32 / 16.0;
            let level = |at: usize, most: f32| (now[at] * most / 255.0 + pattern) as u16;
            dot.copy_from_slice(&(level(0, 31.0) << 11 | level(1, 63.0) << 5 | level(2, 31.0)).to_le_bytes());
        }
    }
    picture.round(8, corner);
    Ok(picture)
}

// ---- Поле столбиков ----

/// Гнездо вокруг столбиков: место `at` — вместе с полями.
pub const WELL: [Layer; 4] = [
    layer(0, 1, 0, 0, 8, 0, 0xD9FF_FFFF),
    layer(0, 0, 0, 0, 8, 0, 0xFF98_B0BF),
    layer(1, 1, -2, -2, 7, 0, 0xFFB8_CDDA),
    layer(1, 3, -2, -4, 7, 0, 0xFFD2_E4EB),
];
/// Его дно под столбиками: этим их стирают. Зелёного на ступень меньше, чем в слое: сплошной кусок экран округляет вниз, а слой с
/// углами — к ближайшему уровню, и без поправки на дне был бы виден прямоугольник.
pub const WELL_FLOOR: u32 = 0xD2E0EB;

// ---- Кнопки ----

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Обычная; пуск; главная кнопка пустого окна.
    Key,
    Play,
    Main,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Rest,
    Hot,
    Down,
    On,
    Off,
}
/// Кнопка: тень, борт, свет у верхнего края, лицо. У пуска сверху ещё и отблеск.
pub fn cap(steps: &mut Steps, at: Rect, radius: i32, kind: Kind, state: State) {
    // Недоступная — плоская, нажатая — вдавлена: ни тени, ни света.
    if state == State::Off {
        return stack(steps, at, &[layer(0, 0, 0, 0, radius, 0, 0xFFC0_CCDF), layer(1, 1, -2, -2, radius - 1, 0, 0xFFE9_EFF7)]);
    }
    if state == State::Down {
        let (edge, well, face) = match kind {
            Kind::Play => (0xFF00_4438, 0xFF00_6053, 0xFF00_6E5E),
            _ => (0xFF7D_8CA9, 0xFFB8_C6DC, 0xFFD9_E1EF),
        };
        return stack(steps, at, &[layer(0, 0, 0, 0, radius, 0, edge), layer(1, 2, -2, -3, radius - 1, 0, well), layer(1, 4, -2, -5, radius - 1, 0, face)]);
    }
    let hot = state == State::Hot;
    let (shade, edge, light, face) = match kind {
        Kind::Play if hot => (0x7A24_3761, 0xFF00_594C, 0xFFFF_FFFF, 0xFF00_9380),
        Kind::Play => (0x7A24_3761, 0xFF00_5448, 0xFF66_CABB, 0xFF00_8674),
        Kind::Main => (0, 0xFF35_2A98, 0xFF81_76E2, 0xFF54_48C5),
        _ if state == State::On => (0x4D24_3761, 0xFF84_85BE, 0xFFFF_FFFF, 0xFFDE_DFFB),
        _ if hot => (0x7A24_3761, 0xFF72_6AC2, 0xFFFF_FFFF, 0xFFFF_FFFF),
        Kind::Key => (0x4D24_3761, 0xFF9D_AEC6, 0xFFFF_FFFF, 0xFFF5_F8FF),
    };
    if shade != 0 {
        stack(steps, at, &[layer(1, 3, -2, -1, radius, 4, shade)]);
    }
    stack(steps, at, &[layer(0, 0, 0, 0, radius, 0, edge), layer(1, 1, -2, -3, radius - 1, 0, light), layer(1, 2, -2, -5, radius - 1, 0, face)]);
    if kind == Kind::Play {
        let gleam = if hot { 0x12FF_FFFF } else { 0x0EFF_FFFF };
        steps.shape(Rect::new(at.x + 3, at.y + 3, at.w - 6, at.h / 2), gleam, 10, 0, 0);
        if !hot {
            steps.shape(Rect::new(at.x + 7, at.y + 2, at.w - 14, 2), 0x24FF_FFFF, 1, 0, 0);
        }
    }
}
/// Рамка клавиатуры вокруг кнопки: белый зазор и две точки цвета.
pub fn focus(steps: &mut Steps, at: Rect, radius: i32) {
    let around = at.inside(-4);
    steps.shape(around, 0xFFFF_FFFF, radius + 4, 0, 0);
    steps.shape(around, 0xFF51_44C9, radius + 4, 2, 0);
}
/// На столько точек тень кнопки выходит вниз за её место.
pub const CAP_REACH: i32 = 6;

// ---- Дорожки времени и громкости ----

/// Краски одной дорожки: край и лицо полосы, ореол под указателем, лицо ручки под указателем, край и лицо ручки, которую тащат.
pub struct Track {
    edge: u32,
    face: u32,
    halo: u32,
    hot: u32,
    drag: (u32, u32),
}
pub static TIME: Track = Track { edge: 0xFF00_594C, face: 0xFF00_8573, halo: 0x3300_7967, hot: 0xFF00_9884, drag: (0xFF00_463E, 0xFF00_6254) };
pub const VOLUME: Track = Track { edge: 0xFF35_2A98, face: 0xFF54_48C5, halo: 0x3354_48C5, hot: 0xFF64_54DC, drag: (0xFF38_2E86, 0xFF48_3AA7) };

/// Звук выключен: полоса бледная.
pub static SILENT: Track = Track { edge: 0xFF54_647C, face: 0xFF6E_7C96, ..VOLUME };

/// Дорожка от `x` длиной `w`, середина на высоте `cy`. `long` — сколько пройдено; `None` — ручки нет, одно гнездо.
pub fn rail(steps: &mut Steps, x: i32, cy: i32, w: i32, long: Option<i32>, track: &Track, hot: bool, press: bool) {
    let mut bar =
        |x: i32, y: i32, w: i32, h: i32, radius: i32, blur: i32, argb: u32| stack(steps, Rect::new(x, y, w, h), &[layer(0, 0, 0, 0, radius, blur, argb)]);
    bar(x - 1, cy - 4, w + 2, 9, 4, 0, 0xFFFF_FFFF);
    bar(x - 1, cy - 4, w + 2, 8, 4, 0, 0xFF9C_AEC6);
    bar(x, cy - 2, w, 5, 2, 0, 0xFFBD_CBE0);
    let Some(long) = long else { return };
    if long > 0 {
        bar(x, cy - 3, long, 6, long.min(6) / 2, 0, track.edge);
        bar(x, cy - 2, long, 5, (long / 2).min(2), 0, track.face);
    }
    let x = x + long;
    if press {
        bar(x - 9, cy - 9, 18, 18, 9, 0, track.drag.0);
        bar(x - 8, cy - 7, 16, 15, 7, 0, 0xFFE7_EBF7);
        return bar(x - 6, cy - 5, 12, 12, 6, 0, track.drag.1);
    }
    let mut dot = |radius: i32, down: i32, blur: i32, argb: u32| bar(x - radius, cy - radius + down, 2 * radius, 2 * radius, radius, blur, argb);
    if hot {
        dot(13, 0, 0, track.halo);
    }
    dot(9, 3, 3, 0x6E14_244D);
    dot(9, 0, 0, track.edge);
    dot(8, 0, 0, 0xFFFF_FFFF);
    dot(6, 0, 0, if hot { track.hot } else { track.face });
    bar(x - 3, cy - 4, 6, 2, 1, 0, 0x54FF_FFFF);
}

// ---- Полосы, вкладки, список, меню ----

/// Полоса «Куда играть», её линии, свет под верхней и граница со списком; полоса клавиш; шапка вкладок и её линия.
pub const BAR: u32 = 0xE3E9F5;
pub const BAR_LINE: u32 = 0xB1BDD2;
pub const BAR_SPLIT: u32 = 0xB5C1D6;
pub const FOOT: u32 = 0xF7F7FF;
pub const TABS: u32 = 0xE6EAF5;
pub const TABS_LINE: u32 = 0xB5C2D8;
/// Тень шапки на списке: три точки.
pub const TABS_SHADE: u32 = 0x0E20_3254;
/// Желоб переключателя «Очередь / Библиотека».
pub const SWITCH: [Layer; 4] = [
    layer(0, 1, 0, 0, 10, 0, 0xFFFF_FFFF),
    layer(0, 0, 0, 0, 10, 0, 0xFFAA_B8CF),
    layer(1, 1, -2, -2, 9, 0, 0xFFC3_CDE0),
    layer(1, 3, -2, -4, 8, 0, 0xFFD4_DDEC),
];
/// Клавиша в подсказках.
pub const KEY: [Layer; 2] = [layer(0, 0, 0, 0, 5, 0, 0xFF93_A7C3), layer(1, 1, -2, -3, 4, 0, 0xFFFF_FFFF)];

/// Строка списка: под указателем, выбранная, играющая.
const fn line(edge: u32, face: u32) -> [Layer; 2] {
    [layer(0, 0, 0, 0, 8, 0, edge), layer(1, 1, -2, -2, 7, 0, face)]
}
pub const ROW_HOT: [Layer; 2] = line(0xFFD4_E0EF, 0xFFEF_F4FC);
pub const ROW_PICK: [Layer; 2] = line(0xFF9E_A0D4, 0xFFE4_E4FB);
pub const ROW_NOW: [Layer; 2] = line(0xFF91_CFC2, 0xFFD0_F2EC);
/// Черта между строками очереди и библиотеки.
pub const RULE: u32 = 0xE7ECF6;
pub const SHELF_RULE: u32 = 0xE9EDF6;

/// Меню: тени — отдельно, их рисуют один раз. Скругление меню `radius` у каждого своё.
pub fn menu_shade(steps: &mut Steps, at: Rect, radius: i32) {
    stack(steps, at, &[layer(0, 8, 0, 0, radius, 15, 0x871C_2A52), layer(0, 2, 0, 0, radius, 4, 0x4D1C_2A52)]);
}
pub fn menu(steps: &mut Steps, at: Rect, radius: i32) {
    stack(steps, at, &[layer(-1, -1, 2, 2, radius + 1, 0, 0xFF99_A9C5), layer(0, 0, 0, 0, radius, 0, 0xFFFF_FFFF)]);
}
/// Место меню вместе с тенями.
pub fn menu_place(at: Rect) -> Rect {
    Rect::new(at.x - 16, at.y - 8, at.w + 32, at.h + 8 + 24)
}

// ---- Метки и сообщения ----

#[derive(Clone, Copy)]
pub enum Tone {
    Live,
    Wait,
    Error,
    Idle,
}
/// Подложка метки «ИГРАЕТ» и плашки сообщения.
pub fn badge(steps: &mut Steps, at: Rect, radius: i32, tone: Tone) {
    let (edge, face) = match tone {
        Tone::Live => (0xFF93_BDBF, 0xFFE5_F9F5),
        Tone::Wait => (0xFFD9_B478, 0xFFFF_F4DD),
        Tone::Error => (0xFFE6_A8B7, 0xFFFF_EBEF),
        Tone::Idle => (0xFF9C_AEC6, 0xFFEC_F1FA),
    };
    stack(steps, at, &[layer(0, 1, 0, 0, radius, 0, 0xD9FF_FFFF), layer(0, 0, 0, 0, radius, 0, edge), layer(1, 1, -2, -2, radius - 1, 0, face)]);
}
/// Полоска слева у плашки: ждём, ошибка.
pub const NOTICE_MARK: [u32; 2] = [0xB76B00, 0xCA274A];
