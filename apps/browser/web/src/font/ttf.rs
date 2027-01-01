//! Шрифт TrueType (.ttf): какой знак как выглядит и сколько места занимает.
//!
//! КАК УСТРОЕН ФАЙЛ. В начале — оглавление: список ТАБЛИЦ, у каждой имя из четырёх букв, место в файле и длина.
//! Нам нужны такие:
//!
//! | Таблица | Что в ней |
//! |---|---|
//! | `head`, `hhea`, `maxp`, `OS/2`, `post` | общие размеры: сколько единиц в кегле, высота строки, где подчёркивание |
//! | `name` | название гарнитуры («Liberation Sans») и начертания («Bold Italic») |
//! | `cmap` | по коду буквы — номер её рисунка (ГЛИФА) |
//! | `hmtx` | на сколько перо уходит вправо после каждого глифа |
//! | `loca` | где в таблице `glyf` лежит каждый глиф |
//! | `glyf` | сами рисунки: контуры из отрезков и дуг |
//! | `kern` | поправки расстояния для пар букв («AV», «Го») — есть не у всех |
//!
//! Все числа в файле записаны старшим байтом вперёд. Размеры — в ЕДИНИЦАХ ШРИФТА: обычно в кегле их 2048 или 1000
//! (`Face::units`), и чтобы получить точки экрана, их умножают на «кегль в точках / единиц в кегле».
//!
//! ПАМЯТЬ. Самая большая таблица — `glyf`: в ней две трети файла. Её мы в память НЕ читаем: когда нужен рисунок буквы,
//! читаем из файла только его (сотня-другая байтов). Готовые буквы всё равно хранит запас нарисованного (`cache`), так
//! что к диску за каждой буквой ходят один раз. Остальное (`cmap`, `hmtx`, `loca`) — десятки килобайтов на шрифт.
//!
//! ЧЕГО НЕТ. Шрифтов .otf с контурами PostScript (таблица `CFF `): у них другой язык описания контуров. Такие файлы
//! узнаём и отказываемся от них словом `Error::Postscript`. Подгонку контуров под сетку точек (хинтинг — программы на
//! особом языке внутри шрифта) не исполняем: на экране 1280×720 буквы и без неё читаются, а исполнитель этих программ
//! был бы больше всего остального кода.

use alloc::{boxed::Box, string::String, vec, vec::Vec};
use core::cell::{OnceCell, RefCell};

/// Откуда берутся байты файла шрифта. На плате это файл на диске, в проверках — кусок памяти.
pub trait Source {
    /// Прочитать ровно `to.len()` байтов с места `at`. `false` — не вышло: файл короче или диск отказал.
    fn read(&mut self, at: u32, to: &mut [u8]) -> bool;
}
/// Файл, который целиком лежит в памяти.
impl Source for Vec<u8> {
    fn read(&mut self, at: u32, to: &mut [u8]) -> bool {
        let at = at as usize;
        match self.get(at..at + to.len()) {
            Some(bytes) => {
                to.copy_from_slice(bytes);
                true
            }
            None => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Диск не отдал байты.
    Io,
    /// Это не шрифт TrueType.
    NotFont,
    /// Шрифт настоящий, но контуры в нём записаны языком PostScript (.otf): такие не читаем.
    Postscript,
    /// Шрифт испорчен: числа в нём показывают за край файла или не сходятся друг с другом.
    Broken,
}

/// Числа из куска файла. Всё проверяется: испорченный шрифт не должен уронить программу, поэтому за краем — `None`.
#[derive(Clone, Copy)]
struct View<'a>(&'a [u8]);
impl View<'_> {
    fn u8(&self, at: usize) -> Option<u8> {
        self.0.get(at).copied()
    }
    fn u16(&self, at: usize) -> Option<u16> {
        Some(u16::from_be_bytes([*self.0.get(at)?, *self.0.get(at + 1)?]))
    }
    fn i16(&self, at: usize) -> Option<i16> {
        self.u16(at).map(|value| value as i16)
    }
    fn u32(&self, at: usize) -> Option<u32> {
        Some(u32::from_be_bytes([*self.0.get(at)?, *self.0.get(at + 1)?, *self.0.get(at + 2)?, *self.0.get(at + 3)?]))
    }
}

/// Кому отдают контур глифа. Координаты — в единицах шрифта, ось Y смотрит ВВЕРХ (как в файле).
/// Каждый контур начинается с `start` и замыкается сам: последняя точка соединяется с первой.
pub trait Pen {
    fn start(&mut self, x: f32, y: f32);
    fn line(&mut self, x: f32, y: f32);
    /// Дуга (квадратичная кривая Безье): от текущей точки к `x, y`, а `cx, cy` тянет её к себе.
    fn curve(&mut self, cx: f32, cy: f32, x: f32, y: f32);
}

/// Точки глифа, как они лежат в файле: координаты, лежит ли точка на контуре, и где кончается каждый контур.
#[derive(Default)]
struct Points {
    at: Vec<(f32, f32)>,
    on: Vec<bool>,
    /// Номер последней точки каждого контура.
    ends: Vec<usize>,
}

/// Какой записью лежит в файле таблица «код буквы → глиф». Видов много; живых — четыре.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Map {
    /// Формат 0: 256 байтов, по одному на код. Старые шрифты Mac.
    Bytes,
    /// Формат 4: отрезки кодов до U+FFFF. Самый частый.
    Segments,
    /// Формат 6: один сплошной кусок кодов.
    Trimmed,
    /// Формат 12: отрезки кодов всего Unicode, с эмодзи и редкими иероглифами.
    Groups,
}

/// Открытый шрифт: одно начертание одной гарнитуры (например, Liberation Sans Bold).
pub struct Face {
    /// Файл: из него по требованию читаются рисунки глифов.
    source: RefCell<Box<dyn Source>>,
    /// Где в файле таблица `glyf` и какой она длины.
    glyf: (u32, u32),
    /// Большие таблицы читаются, когда понадобятся: шрифтов открыто с десяток, а странице обычно хватает двух-трёх, и таблицы
    /// остальных лежали бы в памяти зря.
    places: Places,
    sizes: OnceCell<Sizes>,
    signs: OnceCell<Signs>,
    /// Пары кернинга: левый глиф, правый глиф, поправка — по шесть байтов, по порядку.
    kern: OnceCell<Vec<u8>>,
    /// В `loca` числа по четыре байта, а не по два.
    long: bool,
    /// У скольких первых глифов в `hmtx` своя ширина; у остальных — как у последнего из них.
    widths: u16,
    /// Сколько глифов в шрифте.
    pub glyphs: u16,
    /// Единиц шрифта в кегле.
    pub units: u16,
    /// От базовой линии вверх до верха строки, единиц.
    pub ascent: i16,
    /// От базовой линии вниз до низа строки, единиц (число положительное).
    pub descent: i16,
    /// Добавка между строками, единиц.
    pub gap: i16,
    /// Высота строчной буквы «x».
    pub x_height: i16,
    /// Подчёркивание: где его верх относительно базовой линии (вверх — плюс) и толщина.
    pub underline: (i16, i16),
    /// Зачёркивание: то же.
    pub strike: (i16, i16),
    /// Гарнитура: «Liberation Sans».
    pub family: String,
    /// Начертание: «Regular», «Bold Italic».
    pub style: String,
    pub bold: bool,
    pub italic: bool,
    /// Все знаки одной ширины.
    pub mono: bool,
}

/// Где в файле стоят таблицы, которые читаются позже.
struct Places {
    loca: Table,
    hmtx: Table,
    cmap: Table,
    kern: Table,
}
/// Где лежит рисунок каждого глифа и какой он ширины.
#[derive(Default)]
struct Sizes {
    loca: Vec<u8>,
    hmtx: Vec<u8>,
}
/// Какой глиф у какой буквы.
struct Signs {
    cmap: Vec<u8>,
    map: Map,
    /// Шрифт значков (Symbol, Wingdings): его знаки лежат по кодам U+F020…U+F0FF.
    symbol: bool,
}

/// Найденная в оглавлении таблица.
#[derive(Clone, Copy, Default)]
struct Table {
    at: u32,
    size: u32,
}

/// Больше этого служебные таблицы не бывают: у шрифта на 65 тысяч глифов `loca` — 256 КБ. Запас — на случай чудес.
const TABLE_LIMIT: u32 = 4 << 20;
/// Составной глиф может состоять из составных; глубже этого — зацикленный файл.
const DEPTH: u32 = 8;

impl Face {
    /// Открыть шрифт. `index` — который по счёту в сборнике (.ttc); у обычного файла — 0.
    pub fn open(mut source: Box<dyn Source>, index: u32) -> Result<Face, Error> {
        let mut head = [0u8; 12];
        if !source.read(0, &mut head) {
            return Err(Error::NotFont);
        }
        let mut start = 0u32;
        // Сборник шрифтов: «ttcf», версия, число шрифтов и их места.
        if &head[..4] == b"ttcf" {
            let count = u32::from_be_bytes([head[8], head[9], head[10], head[11]]);
            if index >= count {
                return Err(Error::NotFont);
            }
            let mut place = [0u8; 4];
            if !source.read(12 + index * 4, &mut place) {
                return Err(Error::Broken);
            }
            start = u32::from_be_bytes(place);
            if !source.read(start, &mut head) {
                return Err(Error::Broken);
            }
        } else if index != 0 {
            return Err(Error::NotFont);
        }
        match &head[..4] {
            [0, 1, 0, 0] | b"true" => {}
            b"OTTO" => return Err(Error::Postscript),
            _ => return Err(Error::NotFont),
        }
        let count = u16::from_be_bytes([head[4], head[5]]) as usize;
        if count == 0 || count > 256 {
            return Err(Error::Broken);
        }
        let mut list = vec![0u8; count * 16];
        if !source.read(start + 12, &mut list) {
            return Err(Error::Broken);
        }
        let find = |tag: &[u8; 4]| -> Option<Table> {
            list.chunks_exact(16).find(|row| &row[..4] == tag).map(|row| Table {
                at: u32::from_be_bytes([row[8], row[9], row[10], row[11]]),
                size: u32::from_be_bytes([row[12], row[13], row[14], row[15]]),
            })
        };
        if find(b"glyf").is_none() && find(b"CFF ").is_some() {
            return Err(Error::Postscript);
        }
        // Прочитать таблицу целиком. Обязательной нет — шрифт негодный.
        let mut load = |tag: &[u8; 4], must: bool| -> Result<Vec<u8>, Error> {
            let Some(table) = find(tag) else { return if must { Err(Error::Broken) } else { Ok(Vec::new()) } };
            if table.size > TABLE_LIMIT {
                return Err(Error::Broken);
            }
            let mut bytes = vec![0u8; table.size as usize];
            if source.read(table.at, &mut bytes) { Ok(bytes) } else { Err(Error::Io) }
        };
        let (head, hhea, maxp) = (load(b"head", true)?, load(b"hhea", true)?, load(b"maxp", true)?);
        let (os2, post, name) = (load(b"OS/2", false)?, load(b"post", false)?, load(b"name", false)?);
        let place = |tag: &[u8; 4]| find(tag).filter(|table| table.size <= TABLE_LIMIT).ok_or(Error::Broken);
        let places = Places { loca: place(b"loca")?, hmtx: place(b"hmtx")?, cmap: place(b"cmap")?, kern: place(b"kern").unwrap_or_default() };
        let glyf = find(b"glyf").ok_or(Error::Broken)?;

        let broken = Error::Broken;
        let (head, hhea, maxp, os2, post) = (View(&head), View(&hhea), View(&maxp), View(&os2), View(&post));
        let units = head.u16(18).filter(|units| (16..=16384).contains(units)).ok_or(broken)?;
        let long = head.i16(50).ok_or(broken)? != 0;
        let glyphs = maxp.u16(4).filter(|count| *count > 0).ok_or(broken)?;
        let widths = hhea.u16(34).filter(|count| *count > 0 && *count <= glyphs).ok_or(broken)?;
        if places.hmtx.size < u32::from(widths) * 4 || places.loca.size < (u32::from(glyphs) + 1) * if long { 4 } else { 2 } {
            return Err(broken);
        }
        // Высота строки. Windows и Word берут её из OS/2 (usWinAscent, usWinDescent), и документ, свёрстанный там,
        // должен разбиться на страницы так же. В старых шрифтах этих чисел нет — тогда из hhea.
        let (mut ascent, mut descent) = (hhea.i16(4).ok_or(broken)?, -hhea.i16(6).ok_or(broken)?);
        let line_gap = hhea.i16(8).unwrap_or(0);
        let mut gap = line_gap.max(0);
        if let (Some(up), Some(down)) = (os2.u16(74), os2.u16(76))
            && up > 0
        {
            // Добавку между строками Windows считает так: что обещает hhea сверх высоты из OS/2.
            let (win, own) = (i32::from(up) + i32::from(down), i32::from(ascent) + i32::from(descent) + i32::from(line_gap));
            (ascent, descent, gap) = (up.min(32767) as i16, down.min(32767) as i16, (own - win).clamp(0, 32767) as i16);
        }
        let x_height = os2.i16(86).filter(|high| *high > 0 && os2.u16(0).is_some_and(|version| version >= 2)).unwrap_or(ascent / 2);
        let underline = match (post.i16(8), post.i16(10)) {
            (Some(at), Some(thick)) if thick > 0 => (at, thick),
            _ => (-(units as i16) / 10, units as i16 / 20),
        };
        let strike = match (os2.i16(28), os2.i16(26)) {
            (Some(at), Some(thick)) if thick > 0 => (at, thick),
            _ => (x_height / 2 + units as i16 / 40, units as i16 / 20),
        };
        // Жирный и курсив: в OS/2 (fsSelection) или, если её нет, в head (macStyle).
        let (bold, italic) = match os2.u16(62) {
            Some(marks) => (marks & 0x20 != 0, marks & 0x01 != 0),
            None => head.u16(44).map_or((false, false), |marks| (marks & 1 != 0, marks & 2 != 0)),
        };
        let mono = post.u32(12).is_some_and(|fixed| fixed != 0);
        let (family, style) = names(&name);
        Ok(Face {
            source: RefCell::new(source),
            glyf: (glyf.at, glyf.size),
            places,
            sizes: OnceCell::new(),
            signs: OnceCell::new(),
            kern: OnceCell::new(),
            long,
            widths,
            glyphs,
            units,
            ascent,
            descent,
            gap,
            x_height,
            underline,
            strike,
            family,
            style,
            bold,
            italic,
            mono,
        })
    }

    /// Таблица из файла. Не прочиталась — пустая: буквы такого шрифта станут пустыми квадратиками.
    fn table(&self, place: Table) -> Vec<u8> {
        let mut bytes = vec![0u8; place.size as usize];
        if place.size == 0 || self.source.borrow_mut().read(place.at, &mut bytes) { bytes } else { Vec::new() }
    }
    fn sizes(&self) -> &Sizes {
        self.sizes.get_or_init(|| Sizes { loca: self.table(self.places.loca), hmtx: self.table(self.places.hmtx) })
    }
    fn signs(&self) -> &Signs {
        self.signs.get_or_init(|| {
            let (cmap, map, symbol) = choose_map(&self.table(self.places.cmap)).unwrap_or((Vec::new(), Map::Bytes, false));
            Signs { cmap, map, symbol }
        })
    }
    fn pairs(&self) -> &[u8] {
        self.kern.get_or_init(|| kern_pairs(&self.table(self.places.kern)))
    }

    /// Номер глифа для знака. 0 — такого знака в шрифте нет (глиф 0 — «пустой квадратик»).
    pub fn glyph(&self, sign: char) -> u16 {
        let code = sign as u32;
        let found = self.lookup(code);
        if found == 0 && self.signs().symbol && code < 0x100 {
            return self.lookup(0xF000 + code);
        }
        found
    }
    fn lookup(&self, code: u32) -> u16 {
        let signs = self.signs();
        let map = View(&signs.cmap);
        let found = match signs.map {
            Map::Bytes => (code < 256).then(|| map.u8(6 + code as usize).map(u16::from)).flatten(),
            Map::Trimmed => {
                let (first, count) = (map.u16(6).unwrap_or(0) as u32, map.u16(8).unwrap_or(0) as u32);
                (code >= first && code < first + count).then(|| map.u16(10 + (code - first) as usize * 2)).flatten()
            }
            Map::Segments => self.segment(map, code),
            Map::Groups => {
                // Отрезки по 12 байтов: первый код, последний код, глиф первого кода. Отсортированы — ищем делением пополам.
                let count = map.u32(12).unwrap_or(0) as usize;
                let (mut low, mut high) = (0, count);
                while low < high {
                    let middle = (low + high) / 2;
                    if map.u32(16 + middle * 12 + 4).unwrap_or(u32::MAX) < code { low = middle + 1 } else { high = middle }
                }
                let row = 16 + low * 12;
                match (map.u32(row), map.u32(row + 8)) {
                    (Some(first), Some(glyph)) if low < count && first <= code => u16::try_from(glyph + (code - first)).ok(),
                    _ => None,
                }
            }
        };
        found.filter(|glyph| *glyph < self.glyphs).unwrap_or(0)
    }
    /// Формат 4. Коды разбиты на отрезки; у отрезка — последний код, первый код, «сдвиг» и «смещение».
    /// Глиф — либо код плюс сдвиг, либо число из отдельного списка, на который показывает смещение.
    fn segment(&self, map: View, code: u32) -> Option<u16> {
        if code > 0xFFFF {
            return None;
        }
        let double = map.u16(6)? as usize; // число отрезков, умноженное на два: так оно лежит в файле
        let (ends, starts, deltas, offsets) = (14, 16 + double, 16 + double * 2, 16 + double * 3);
        let (mut low, mut high) = (0, double / 2);
        while low < high {
            let middle = (low + high) / 2;
            if u32::from(map.u16(ends + middle * 2)?) < code { low = middle + 1 } else { high = middle }
        }
        if low >= double / 2 {
            return None;
        }
        let first = u32::from(map.u16(starts + low * 2)?);
        if first > code {
            return None;
        }
        let delta = map.u16(deltas + low * 2)?;
        match map.u16(offsets + low * 2)? {
            0 => Some((code as u16).wrapping_add(delta)),
            // Смещение считается от места, где оно само записано: так придумали авторы формата.
            offset => match map.u16(offsets + low * 2 + offset as usize + (code - first) as usize * 2)? {
                0 => None,
                glyph => Some(glyph.wrapping_add(delta)),
            },
        }
    }

    /// На сколько единиц шрифта перо уходит вправо после этого глифа.
    pub fn advance(&self, glyph: u16) -> u16 {
        let row = usize::from(glyph.min(self.widths - 1)) * 4;
        View(&self.sizes().hmtx).u16(row).unwrap_or(0)
    }
    /// Поправка расстояния между двумя глифами, единиц шрифта: у «AV» она меньше нуля — буквы сдвигаются.
    pub fn kern(&self, left: u16, right: u16) -> i16 {
        let wanted = u32::from(left) << 16 | u32::from(right);
        let bytes = self.pairs();
        let pairs = View(bytes);
        let (mut low, mut high) = (0, bytes.len() / 6);
        while low < high {
            let middle = (low + high) / 2;
            match pairs.u32(middle * 6) {
                Some(pair) if pair < wanted => low = middle + 1,
                Some(pair) if pair == wanted => return pairs.i16(middle * 6 + 4).unwrap_or(0),
                _ => high = middle,
            }
        }
        0
    }
    /// Есть ли в шрифте таблица пар.
    pub fn has_kerning(&self) -> bool {
        !self.pairs().is_empty()
    }

    /// Байты одного глифа из файла. Пусто — у глифа нет рисунка (пробел).
    fn glyph_bytes(&self, glyph: u16) -> Option<Vec<u8>> {
        let loca = View(&self.sizes().loca);
        let at = usize::from(glyph);
        let (from, to) = if self.long { (loca.u32(at * 4)?, loca.u32(at * 4 + 4)?) } else { (u32::from(loca.u16(at * 2)?) * 2, u32::from(loca.u16(at * 2 + 2)?) * 2) };
        if to <= from || to > self.glyf.1 || to - from > 1 << 18 {
            return (to == from).then(Vec::new);
        }
        let mut bytes = vec![0u8; (to - from) as usize];
        self.source.borrow_mut().read(self.glyf.0 + from, &mut bytes).then_some(bytes)
    }

    /// Отдать контур глифа перу. `false` — глиф не прочитался или испорчен; пустой глиф (пробел) — это `true` без единого вызова.
    pub fn outline(&self, glyph: u16, pen: &mut dyn Pen) -> bool {
        if glyph >= self.glyphs {
            return false;
        }
        let Some(points) = self.points(glyph, 0) else { return false };
        emit(&points, pen);
        true
    }
    /// Все точки глифа. Составной собирается из своих частей.
    fn points(&self, glyph: u16, depth: u32) -> Option<Points> {
        let bytes = self.glyph_bytes(glyph)?;
        if bytes.is_empty() {
            return Some(Points::default());
        }
        let data = View(&bytes);
        let contours = data.i16(0)?;
        if contours >= 0 { simple(data, contours as usize) } else { self.composite(data, depth) }
    }
    /// Составной глиф: «й» = «и» + «кратка». В файле — список частей: какой глиф взять, как его растянуть и куда поставить.
    /// Место части задают одним из двух способов: сдвигом (два числа) или парой точек — «точка такая-то новой части
    /// должна совпасть с такой-то точкой уже собранного». Вторым способом ставят акценты в Times New Roman и Arial.
    fn composite(&self, data: View, depth: u32) -> Option<Points> {
        if depth >= DEPTH {
            return None;
        }
        let mut whole = Points::default();
        let mut at = 10;
        loop {
            let (marks, part) = (data.u16(at)?, data.u16(at + 2)?);
            at += 4;
            // Два числа: слова или байты; сдвиг — со знаком, номера точек — без.
            let (first, second) = if marks & 1 != 0 {
                at += 4;
                (i32::from(data.u16(at - 4)?), i32::from(data.u16(at - 2)?))
            } else {
                at += 2;
                (i32::from(data.u8(at - 2)?), i32::from(data.u8(at - 1)?))
            };
            let signed = |value: i32| if marks & 1 != 0 { value as u16 as i16 as f32 } else { value as u8 as i8 as f32 };
            // Растяжение и поворот части: x' = a·x + c·y, y' = b·x + d·y. Числа — с 14 битами после запятой.
            let part_of = |at: usize| data.i16(at).map(|value| f32::from(value) / 16384.0);
            let (mut a, mut b, mut c, mut d) = (1.0, 0.0, 0.0, 1.0);
            if marks & 0x08 != 0 {
                a = part_of(at)?;
                d = a;
                at += 2;
            } else if marks & 0x40 != 0 {
                (a, d) = (part_of(at)?, part_of(at + 2)?);
                at += 4;
            } else if marks & 0x80 != 0 {
                (a, b, c, d) = (part_of(at)?, part_of(at + 2)?, part_of(at + 4)?, part_of(at + 6)?);
                at += 8;
            }
            if part < self.glyphs {
                let mut piece = self.points(part, depth + 1)?;
                piece.at.iter_mut().for_each(|point| *point = (a * point.0 + c * point.1, b * point.0 + d * point.1));
                let (dx, dy) = if marks & 2 != 0 {
                    (signed(first), signed(second))
                } else {
                    match (whole.at.get(first as usize), piece.at.get(second as usize)) {
                        (Some(base), Some(own)) => (base.0 - own.0, base.1 - own.1),
                        _ => (0.0, 0.0),
                    }
                };
                let before = whole.at.len();
                whole.at.extend(piece.at.iter().map(|point| (point.0 + dx, point.1 + dy)));
                whole.on.extend_from_slice(&piece.on);
                whole.ends.extend(piece.ends.iter().map(|end| end + before));
            }
            if marks & 0x20 == 0 {
                return Some(whole);
            }
        }
    }
}

/// Простой глиф: контуры из точек, записанные очень сжато.
fn simple(data: View, contours: usize) -> Option<Points> {
    if contours == 0 {
        return Some(Points::default());
    }
    let ends_at = 10;
    let count = usize::from(data.u16(ends_at + (contours - 1) * 2)?) + 1;
    let skip = usize::from(data.u16(ends_at + contours * 2)?); // программы хинтинга: пропускаем
    let mut at = ends_at + contours * 2 + 2 + skip;
    // Признаки точек. Одинаковые подряд записаны один раз со счётчиком повторов.
    let mut marks = Vec::with_capacity(count);
    while marks.len() < count {
        let mark = data.u8(at)?;
        at += 1;
        let mut times = 1;
        if mark & 8 != 0 {
            times += usize::from(data.u8(at)?);
            at += 1;
        }
        (0..times.min(count - marks.len())).for_each(|_| marks.push(mark));
    }
    // Координаты — разностями от предыдущей точки: сначала все X, потом все Y. Малая разность — один байт.
    let mut read = |short: u8, same: u8| -> Option<Vec<i32>> {
        let (mut out, mut value) = (Vec::with_capacity(count), 0i32);
        for mark in &marks {
            if mark & short != 0 {
                let step = i32::from(data.u8(at)?);
                at += 1;
                value += if mark & same != 0 { step } else { -step };
            } else if mark & same == 0 {
                value += i32::from(data.i16(at)?);
                at += 2;
            }
            out.push(value);
        }
        Some(out)
    };
    let (xs, ys) = (read(2, 16)?, read(4, 32)?);
    let mut ends = Vec::with_capacity(contours);
    for contour in 0..contours {
        let end = usize::from(data.u16(ends_at + contour * 2)?);
        if end >= count || ends.last().is_some_and(|last| end <= *last) {
            return None;
        }
        ends.push(end);
    }
    Some(Points { at: xs.iter().zip(&ys).map(|(x, y)| (*x as f32, *y as f32)).collect(), on: marks.iter().map(|mark| mark & 1 != 0).collect(), ends })
}

/// Из точек — контуры для пера. Точка либо лежит НА контуре, либо управляет дугой между соседями. Две управляющие
/// подряд значат, что между ними, ровно посередине, есть точка на контуре, которую не стали записывать.
fn emit(points: &Points, pen: &mut dyn Pen) {
    let middle = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
    let mut first = 0;
    for &last in &points.ends {
        let count = last + 1 - first;
        if count >= 2 {
            let (place, on) = (&points.at[first..=last], &points.on[first..=last]);
            // С какой точки начать: с первой на контуре; если на контуре нет ни одной — с середины между двумя управляющими.
            let begin = on.iter().position(|on| *on);
            let origin = match begin {
                Some(i) => place[i],
                None => middle(place[0], place[1]),
            };
            pen.start(origin.0, origin.1);
            let from = begin.map_or(1, |i| i + 1);
            // Управляющая точка, которая ждёт своего конца дуги.
            let mut control: Option<(f32, f32)> = None;
            for step in 0..count {
                let i = (from + step) % count;
                let here = place[i];
                match (on[i], control) {
                    (true, None) => pen.line(here.0, here.1),
                    (true, Some(pull)) => {
                        pen.curve(pull.0, pull.1, here.0, here.1);
                        control = None;
                    }
                    (false, None) => control = Some(here),
                    (false, Some(pull)) => {
                        let end = middle(pull, here);
                        pen.curve(pull.0, pull.1, end.0, end.1);
                        control = Some(here);
                    }
                }
            }
            // Контур замыкается: осталась управляющая — её дуга кончается в начале.
            if let Some(pull) = control {
                pen.curve(pull.0, pull.1, origin.0, origin.1);
            }
        }
        first = last + 1;
    }
}

/// Выбрать из таблицы `cmap` лучшую запись. В шрифте их несколько: для Windows, для Mac, на весь Unicode и на его начало.
fn choose_map(cmap: &[u8]) -> Option<(Vec<u8>, Map, bool)> {
    let table = View(cmap);
    let count = usize::from(table.u16(2)?);
    let mut best: Option<(u32, usize, Map, bool)> = None;
    for row in 0..count {
        let (platform, encoding, at) = (table.u16(4 + row * 8)?, table.u16(6 + row * 8)?, table.u32(8 + row * 8)? as usize);
        let Some(format) = table.u16(at) else { continue };
        let (map, symbol) = (
            match format {
                0 => Map::Bytes,
                4 => Map::Segments,
                6 => Map::Trimmed,
                12 => Map::Groups,
                _ => continue,
            },
            platform == 3 && encoding == 0,
        );
        // Чем полнее запись, тем больше очков: весь Unicode, его первые 65 тысяч знаков, значки, старый Mac.
        let score = match (platform, encoding, map) {
            (3, 10, Map::Groups) | (0, 4 | 6, Map::Groups) => 5,
            (3, 1, Map::Segments) => 4,
            (0, _, Map::Segments) => 3,
            (3, 0, Map::Segments) => 2,
            (1, 0, Map::Bytes | Map::Trimmed) => 1,
            _ => continue,
        };
        if best.is_none_or(|(old, ..)| score > old) {
            best = Some((score, at, map, symbol));
        }
    }
    let (_, at, map, symbol) = best?;
    let size = match map {
        Map::Groups => table.u32(at + 4)? as usize,
        _ => usize::from(table.u16(at + 2)?),
    };
    Some((cmap.get(at..at.checked_add(size)?)?.to_vec(), map, symbol))
}

/// Пары кернинга из таблицы `kern`: берём первую подтаблицу формата 0 для горизонтального письма.
fn kern_pairs(kern: &[u8]) -> Vec<u8> {
    let table = View(kern);
    let find = || -> Option<Vec<u8>> {
        if table.u16(0)? != 0 {
            return None; // новая запись Apple: её пишут редко
        }
        let mut at = 4;
        for _ in 0..table.u16(2)? {
            let (size, cover) = (usize::from(table.u16(at + 2)?), table.u16(at + 4)?);
            // Младший бит — горизонтальное письмо; старший байт — формат; биты 1 и 2 — особые таблицы, не для нас.
            if cover & 0xFF07 == 0x0001 {
                let count = usize::from(table.u16(at + 6)?);
                return kern.get(at + 14..at + 14 + count * 6).map(<[u8]>::to_vec);
            }
            at += size.max(6);
        }
        None
    };
    find().unwrap_or_default()
}

/// Название гарнитуры и начертания из таблицы `name`. Там же лежат авторы, лицензия и прочее — на многих языках.
/// Берём английские записи Windows (в UTF-16), а если их нет — записи Mac (в них латиница — один байт на букву).
fn names(name: &[u8]) -> (String, String) {
    let table = View(name);
    let read = |wanted: u16| -> Option<String> {
        let (count, strings) = (usize::from(table.u16(2)?), usize::from(table.u16(4)?));
        let mut found: Option<(u32, String)> = None;
        for row in 0..count {
            let at = 6 + row * 12;
            let (platform, language, id) = (table.u16(at)?, table.u16(at + 4)?, table.u16(at + 6)?);
            if id != wanted {
                continue;
            }
            let (size, from) = (usize::from(table.u16(at + 8)?), strings + usize::from(table.u16(at + 10)?));
            let Some(bytes) = name.get(from..from + size) else { continue };
            let (score, text) = match platform {
                0 | 3 => {
                    let units = bytes.chunks_exact(2).map(|pair| u16::from_be_bytes([pair[0], pair[1]]));
                    let text: String = char::decode_utf16(units).map(|sign| sign.unwrap_or('?')).collect();
                    (if platform == 3 && language == 0x409 { 3 } else { 2 }, text)
                }
                1 => (1, bytes.iter().map(|&byte| if byte < 128 { byte as char } else { '?' }).collect()),
                _ => continue,
            };
            if !text.is_empty() && found.as_ref().is_none_or(|(old, _)| score > *old) {
                found = Some((score, text));
            }
        }
        found.map(|(_, text)| text)
    };
    (read(1).unwrap_or_default(), read(2).unwrap_or_default())
}
