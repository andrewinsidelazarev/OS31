//! Документ: абзацы, оформление, правки и отмена.
//!
//! КАК ХРАНИТСЯ. Документ — массив АБЗАЦЕВ. У абзаца есть:
//! - текст (UTF-8, без знака конца строки);
//! - КУСКИ оформления: «первые 5 байтов — стиль 3, следующие 12 — стиль 7». Сам стиль (шрифт, размер, жирный, цвет)
//!   лежит в общей таблице документа, а кусок помнит только его номер: одинаковых стилей в документе тысячи, разных —
//!   десяток;
//! - стиль ЗНАКА АБЗАЦА `mark` — невидимого знака в конце. Им пишется текст, который набирают в пустом абзаце;
//! - свойства самого абзаца (выравнивание, отступы) — тоже номером в таблице.
//!
//! ПАМЯТЬ. Открытый файл лежит в памяти одним куском (`block`), и абзац просто показывает, где в нём его текст.
//! Свою строку абзац получает, только когда его правят. Если весь абзац написан стилем своего знака абзаца (а в
//! простом тексте так у всех), список кусков пуст и памяти не занимает. Поэтому файл в сто тысяч строк стоит по
//! 40 байтов на строку сверх самого текста.
//!
//! МЕСТА. Не весь текст идёт подряд: есть ячейки таблиц, колонтитулы, сноски, надписи. Каждый абзац помнит своё МЕСТО
//! (`home`): 0 — основной текст, иначе номер в `Doc::homes`. Сами абзацы при этом лежат в одном массиве: сначала основной
//! текст, и ячейки таблицы — в нём, на своих местах, ряд за рядом; за ним — всё, что стоит отдельно. Поэтому стили, шрифты,
//! списки, правка и отмена у всех общие. Правило одно: граница места не стирается. Backspace в начале ячейки не склеит её с
//! соседней. Устройство таблиц — в `table.rs`.
//!
//! ПРАВКИ. Всё сводится к двум действиям: ВСТАВИТЬ ФРАГМЕНТ и УДАЛИТЬ ОТРЕЗОК. Фрагмент (`Piece`) — это кусок
//! документа: текст с оформлением, возможно из нескольких абзацев. Удаление возвращает ровно тот фрагмент, вставка
//! которого на то же место вернёт документ в прежний вид. На этом стоит ОТМЕНА: каждая правка записывает, что она
//! сделала, а отмена выполняет обратное действие.
//!
//! Как в Word, конец абзаца хранит его свойства. Если стереть границу двух абзацев, склеенный абзац получает свойства
//! второго — того, чей знак абзаца уцелел.

use crate::mesh::Mesh;
use crate::table::{Edge, Grid};
use alloc::{boxed::Box, collections::BTreeMap, format, string::String, sync::Arc, vec, vec::Vec};

/// Признаки начертания в `CharStyle::marks`.
pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const UNDERLINE: u8 = 4;
pub const STRIKE: u8 = 8;
/// Верхний индекс: x².
pub const SUPER: u8 = 16;
/// Нижний индекс: H₂O.
pub const SUB: u8 = 32;
/// Цвет «как у листа»: чёрный на светлом, светлый на тёмном. И «маркера нет» — для цвета фона.
pub const AUTO: u32 = 0xFF00_0000;

/// Оформление знаков.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct CharStyle {
    /// Номер шрифта в `Doc::fonts`.
    pub font: u16,
    /// Размер букв в ПОЛУПУНКТАХ: 24 — это 12 пунктов. Так записано и в RTF, и в DOCX.
    pub size: u16,
    /// `BOLD`, `ITALIC` и другие, сложенные вместе.
    pub marks: u8,
    /// Цвет букв 0xRRGGBB или `AUTO`.
    pub color: u32,
    /// Цвет маркера (фона букв) или `AUTO` — без маркера.
    pub back: u32,
    /// Ссылка: номер в `Doc::links` плюс один; 0 — не ссылка.
    pub link: u16,
    /// Примечания к этим словам: номер набора в `Doc::talks` плюс один; 0 — их нет.
    pub talk: u16,
}
impl CharStyle {
    pub const PLAIN: CharStyle = CharStyle { font: 0, size: 24, marks: 0, color: AUTO, back: AUTO, link: 0, talk: 0 };
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
    /// По ширине: оба края ровные.
    Justify,
}
/// Чем нумеруется уровень списка.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Count {
    /// Не номер, а знак: •
    Bullet,
    /// 1, 2, 3
    Decimal,
    /// a, b, c и A, B, C
    Letter,
    Capital,
    /// i, ii, iii и I, II, III
    Roman,
    RomanCapital,
    /// а, б, в и А, Б, В
    Russian,
    RussianCapital,
    /// Ничего: абзац в списке, но без номера.
    Nothing,
}
/// Один уровень списка.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Level {
    pub count: Count,
    /// Как написать: у маркера — сам знак, у номера — образец, где `%1` — номер первого уровня, `%2` — второго: «%1.», «%1.%2)».
    pub text: String,
    /// С какого числа считать.
    pub start: u32,
}
/// Список: девять уровней вложенности, как в Word и LibreOffice.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct List {
    pub levels: Vec<Level>,
}
impl List {
    pub const LEVELS: usize = 9;
    /// Список с маркерами: •, ◦, ▪ — и так по кругу.
    pub fn bullets() -> List {
        List { levels: (0..List::LEVELS).map(|level| Level { count: Count::Bullet, text: ["•", "◦", "▪"][level % 3].into(), start: 1 }).collect() }
    }
    /// Список с номерами: 1. → a. → i. — и так по кругу.
    pub fn numbers() -> List {
        let kinds = [Count::Decimal, Count::Letter, Count::Roman];
        List { levels: (0..List::LEVELS).map(|level| Level { count: kinds[level % 3], text: format!("%{}.", level + 1), start: 1 }).collect() }
    }
}
/// Число этим способом: 4 → «4», «d», «iv», «г».
pub fn numeral(count: Count, value: u32) -> String {
    let letters = |all: &[char]| {
        // После последней буквы они удваиваются: z, aa, bb — так считает Word.
        let at = value.saturating_sub(1) as usize;
        core::iter::repeat_n(all[at % all.len()], (at / all.len() + 1).min(8)).collect::<String>()
    };
    match count {
        Count::Bullet | Count::Nothing => String::new(),
        Count::Decimal => format!("{value}"),
        Count::Letter => letters(&('a'..='z').collect::<Vec<char>>()),
        Count::Capital => letters(&('A'..='Z').collect::<Vec<char>>()),
        // Без «ё», «й», «ъ», «ы», «ь»: в перечислениях их не пишут, пропускает их и Word.
        Count::Russian => letters(&('а'..='я').filter(|sign| !"йъыь".contains(*sign)).collect::<Vec<char>>()),
        Count::RussianCapital => letters(&('А'..='Я').filter(|sign| !"ЙЪЫЬ".contains(*sign)).collect::<Vec<char>>()),
        Count::Roman | Count::RomanCapital => {
            const SIGNS: [(u32, &str); 13] =
                [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
            let (mut rest, mut out) = (value.min(3999), String::new());
            for (worth, sign) in SIGNS {
                while rest >= worth {
                    out.push_str(sign);
                    rest -= worth;
                }
            }
            if count == Count::RomanCapital { out.to_uppercase() } else { out }
        }
    }
}
/// Свойства абзаца. Расстояния — в ТВИПАХ: 1440 на дюйм, 567 на сантиметр, 20 на пункт.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct ParaStyle {
    pub align: Align,
    /// Отступ слева и справа от полей страницы.
    pub left: i32,
    pub right: i32,
    /// Отступ первой строки относительно левого отступа; меньше нуля — «выступ» (так делают списки).
    pub first: i32,
    /// Интервал до абзаца и после него.
    pub before: i32,
    pub after: i32,
    /// Межстрочный интервал: больше нуля — в сотых долях высоты строки шрифта (100 — одинарный, 115, 150, 200);
    /// меньше нуля — ровно столько твипов, со знаком минус.
    pub line: i32,
    /// Список: номер в `Doc::lists` плюс один; 0 — абзац не в списке.
    pub list: u16,
    /// Уровень списка, с нуля.
    pub level: u8,
    /// Имя стиля: `NORMAL`, `HEADING1` и другие.
    pub named: u8,
    /// Не отрывать от следующего абзаца (заголовок не остаётся внизу страницы один).
    pub keep_next: bool,
    /// Начинать с новой страницы.
    pub page_before: bool,
}
impl ParaStyle {
    pub const PLAIN: ParaStyle =
        ParaStyle { align: Align::Left, left: 0, right: 0, first: 0, before: 0, after: 0, line: 100, list: 0, level: 0, named: NORMAL, keep_next: false, page_before: false };
}
/// Имена стилей абзаца.
pub const NORMAL: u8 = 0;
pub const HEADING1: u8 = 1;
pub const HEADING2: u8 = 2;
pub const HEADING3: u8 = 3;
pub const TITLE: u8 = 4;
pub const QUOTE: u8 = 5;
pub const CODE: u8 = 6;

/// Таблица без повторов: одинаковые записи получают один номер.
pub struct Table<T> {
    list: Vec<T>,
    find: BTreeMap<T, u16>,
}
impl<T: Ord + Copy> Table<T> {
    fn new(first: T) -> Table<T> {
        let mut table = Table { list: Vec::new(), find: BTreeMap::new() };
        table.id(first);
        table
    }
    /// Номер записи; новой записи номер выдаётся. Если номера кончились (их 65 536), отдаём нулевую запись: документ
    /// с таким числом разных оформлений — испорченный файл, а не текст.
    pub fn id(&mut self, value: T) -> u16 {
        if let Some(&id) = self.find.get(&value) {
            return id;
        }
        let Ok(id) = u16::try_from(self.list.len()) else { return 0 };
        self.list.push(value);
        self.find.insert(value, id);
        id
    }
    pub fn get(&self, id: u16) -> T {
        self.list[usize::from(id).min(self.list.len() - 1)]
    }
    /// Сменить нулевую запись — ту, что служит обычной.
    fn set_first(&mut self, value: T) {
        self.find.remove(&self.list[0]);
        self.list[0] = value;
        self.find.insert(value, 0);
    }
    pub fn len(&self) -> usize {
        self.list.len()
    }
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

/// Кусок текста с одним оформлением.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Run {
    /// Длина в байтах.
    pub len: u32,
    /// Номер в `Doc::chars`.
    pub style: u16,
    /// Вложение: номер в `Doc::objects` плюс один; 0 — обычный текст. Такой кусок — один знак-заглушка U+FFFC.
    pub object: u16,
}

/// Знак-заглушка: на его месте в тексте стоит картинка или другое вложение.
pub const OBJECT: char = '\u{FFFC}';
/// Знак-якорь: к этому месту текста привязано то, что стоит поверх листа, — надпись или картинка. Ширины у него нет, и
/// курсор его не замечает.
pub const ANCHOR: char = '\u{FFFB}';
/// Не буквы ли это: заглушка или якорь.
pub fn stub(sign: char) -> bool {
    matches!(sign, OBJECT | ANCHOR)
}

/// То, что стоит в тексте, но не буква.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Object {
    /// Картинка: байты файла, как они были (PNG, JPEG…), и размер на листе в твипах. `float` — она не в строке, а поверх листа.
    Picture { data: Arc<Vec<u8>>, width: u32, height: u32, float: Option<Box<Float>> },
    /// Надпись: рамка со своим текстом.
    Frame(Box<Frame>),
    /// Ссылка на сноску. В тексте вместо неё — номер, маленькой цифрой. `end` — сноска в конце документа, а не страницы;
    /// `mute` — номера нет: сразу за ссылкой в тексте стоит свой знак, звёздочка.
    Note { home: u32, end: bool, mute: bool },
    /// Номер сноски в начале её собственного текста.
    Number { home: u32 },
    /// Номер страницы и сколько их всего.
    Page,
    Pages,
}
impl Object {
    /// Стоит ли это поверх листа, а не в строке.
    pub fn float(&self) -> Option<&Float> {
        match self {
            Object::Picture { float, .. } => float.as_deref(),
            Object::Frame(frame) => frame.float.as_ref(),
            _ => None,
        }
    }
}
/// От чего отсчитано место того, что стоит поверх листа.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Base {
    /// От колонки текста, а по высоте — от своего абзаца.
    Text,
    /// От полей листа.
    Margin,
    /// От края бумаги.
    Page,
}
/// Место поверх листа по одному направлению: сдвиг в твипах или, если назван край, прижать к нему.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hold {
    pub base: Base,
    pub shift: i32,
    /// Прижать: −1 — к левому (верхнему) краю, 0 — посередине, 1 — к правому (нижнему).
    pub side: Option<i8>,
}
/// Как текст обходит то, что стоит поверх листа.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wrap {
    /// Никак: оно лежит на тексте или под ним.
    Over,
    Under,
    /// Сбоку.
    Around,
    /// Только сверху и снизу.
    Between,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Float {
    pub across: Hold,
    pub down: Hold,
    pub wrap: Wrap,
    /// Просвет до текста: сверху, слева, снизу, справа.
    pub gaps: [i32; 4],
}
/// Надпись: рамка на листе, внутри которой свой текст.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Frame {
    /// Место её абзацев.
    pub home: u32,
    pub width: u32,
    pub height: u32,
    /// Высота — по тексту: растёт и сжимается вместе с ним, а `height` ничего не значит.
    pub grows: bool,
    /// Поля внутри: сверху, слева, снизу, справа.
    pub pad: [i32; 4],
    pub fill: u32,
    pub edge: Edge,
    pub float: Option<Float>,
    /// Сколько высоты занимает текст вместе с полями: это знает раскладка. Ноль — ещё не посчитано.
    pub tall: u32,
}
impl Frame {
    pub fn high(&self) -> u32 {
        if self.grows && self.tall > 0 { self.tall } else { self.height }
    }
}
/// Чем занято место: ячейка таблицы, колонтитул, сноска или надпись.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Home {
    /// Ячейка: номер таблицы в `Doc::grids`.
    Cell(u32),
    Head,
    Note,
    Frame,
}
/// Колонтитулы. Мест шесть: сначала верхние — обычный, первой страницы, чётных страниц, — потом такие же нижние; 0 — его нет.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Heads {
    pub homes: [u32; 6],
    /// У первой страницы — свой; у чётных — свой.
    pub first: bool,
    pub even: bool,
}
impl Heads {
    /// Какой колонтитул у этой страницы. `page` — которая она по счёту, с нуля, `number` — какой номер на ней написан.
    pub fn of(&self, page: usize, number: u32, foot: bool) -> u32 {
        let kind = if self.first && page == 0 { 1 } else if self.even && number.is_multiple_of(2) { 2 } else { 0 };
        self.homes[usize::from(foot) * 3 + kind]
    }
    pub fn any(&self) -> bool {
        self.homes.iter().any(|home| *home != 0)
    }
}
/// Примечание к словам текста.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Remark {
    pub author: String,
    /// Когда написано: `2026-12-30T20:15:00Z`, как в DOCX.
    pub date: String,
    /// Абзацы разделены `\n`.
    pub text: String,
}

/// Где хранится текст абзаца.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Text {
    /// В общем куске открытого файла: с какого байта и сколько.
    Shared { from: u32, len: u32 },
    Own(String),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Para {
    pub(crate) text: Text,
    /// Куски оформления. Пусто — весь текст написан стилем знака абзаца `mark`.
    pub(crate) runs: Vec<Run>,
    /// Стиль знака абзаца: номер в `Doc::chars`.
    pub mark: u16,
    /// Свойства абзаца: номер в `Doc::shapes`.
    pub shape: u16,
    /// Высота абзаца после раскладки, твипы; 0 — ещё не раскладывали или абзац изменился.
    pub tall: u32,
    /// Место: 0 — основной текст, иначе номер в `Doc::homes` плюс один.
    pub home: u32,
}

impl Para {
    /// Взять текст и вид у части фрагмента.
    pub(crate) fn set(&mut self, part: &Part) {
        (self.text, self.mark, self.shape) = (Text::Own(part.text.clone()), part.mark, part.shape);
        let bare = part.runs.len() == 1 && part.runs[0].style == part.mark && part.runs[0].object == 0;
        self.runs = if bare { Vec::new() } else { part.runs.clone() };
    }
    pub(crate) fn runs_mut(&mut self) -> &mut [Run] {
        &mut self.runs
    }
}

/// Место в документе: абзац и байт в его тексте (всегда на границе знака).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Pos {
    pub para: usize,
    pub at: usize,
}

/// Часть фрагмента: текст с кусками оформления. У всех частей, кроме последней, есть ещё конец абзаца: `mark` и `shape`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Part {
    pub text: String,
    pub runs: Vec<Run>,
    pub mark: u16,
    pub shape: u16,
    /// Место абзаца; 0 — то же, что у абзаца, куда фрагмент вставляют.
    pub home: u32,
}
/// Фрагмент документа: то, что вставляют, удаляют и носят через буфер обмена. Частей всегда не меньше одной.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Piece {
    pub parts: Vec<Part>,
    /// Таблицы, ячейки которых есть среди частей: при вставке каждой заводится копия. У фрагментов отмены список пуст — там
    /// возвращаются прежние места.
    pub grids: Vec<Grid>,
}
impl Piece {
    /// Где кончится фрагмент, если вставить его в `at`.
    fn end(&self, at: Pos) -> Pos {
        let last = self.parts.len() - 1;
        if last == 0 { Pos { para: at.para, at: at.at + self.parts[0].text.len() } } else { Pos { para: at.para + last, at: self.parts[last].text.len() } }
    }
    fn size(&self) -> usize {
        self.parts.iter().map(|part| part.text.len() + part.runs.len() * 8 + 32).sum()
    }
    /// Текст фрагмента: абзацы разделены `\n`.
    pub fn plain(&self) -> String {
        let mut out = String::new();
        // Соседние ячейки ряда разделяет табуляция: так их понимают и другие программы.
        let row = |home: u32| self.grids.iter().enumerate().find_map(|(number, grid)| Some((number, grid.find(home)?.0)));
        for (i, part) in self.parts.iter().enumerate() {
            if i > 0 {
                let before = &self.parts[i - 1];
                let beside = part.home != before.home && part.home != 0 && row(part.home) == row(before.home);
                out.push(if beside { '\t' } else { '\n' });
            }
            out.push_str(&part.text);
        }
        out
    }
}

/// Одно действие, которое можно отменить.
#[derive(Clone, Debug)]
pub(crate) enum Op {
    /// В `at` вставлен фрагмент.
    Insert { at: Pos, piece: Piece },
    /// В `at` удалён фрагмент.
    Delete { at: Pos, piece: Piece },
    /// У абзаца были другие куски оформления и другой знак абзаца.
    Chars { para: usize, runs: Vec<Run>, mark: u16 },
    /// У абзаца были другие свойства.
    Shape { para: usize, shape: u16 },
    /// Начиная с абзаца `at` стояли абзацы `old`, а теперь на их месте `count` других.
    Paras { at: usize, old: Vec<Para>, count: usize },
    /// Таблица, колонтитулы, примечание или вложение были другими.
    Grid { number: usize, old: Box<Grid> },
    Heads(Heads),
    Remark { number: usize, old: Box<Remark> },
    Object { number: usize, old: Box<Object> },
}
/// Шаг отмены: одно действие человека. Курсор до и после — чтобы вернуть его на место.
pub(crate) struct Step {
    pub(crate) ops: Vec<Op>,
    before: Pos,
    after: Pos,
    size: usize,
    /// Каким документ был до этой правки и каким стал после неё — номера, как у `Doc::state`.
    was: u64,
    now: u64,
}

/// Что выделено между двумя местами документа.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Chosen {
    /// Текст подряд. Концы выровнены: таблица, которую выделение задело, берётся целыми рядами.
    Text(Pos, Pos),
    /// Прямоугольник из ячеек одной таблицы: их места, ряды и столбцы — первые и последние.
    Cells { grid: usize, cells: Vec<u32>, rows: (usize, usize), columns: (usize, usize) },
}

/// Размеры листа, твипы.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Page {
    pub width: u32,
    pub height: u32,
    pub left: u32,
    pub right: u32,
    pub top: u32,
    pub bottom: u32,
    /// Сколько от края бумаги до верхнего и нижнего колонтитула.
    pub head: u32,
    pub foot: u32,
}
impl Page {
    /// A4, поля по 2,5 см.
    pub const A4: Page = Page { width: 11906, height: 16838, left: 1417, right: 1417, top: 1417, bottom: 1417, head: 708, foot: 708 };
}

/// Запись о том, что число абзацев изменилось: начиная с абзаца `at` убрано `removed` и на их место встало `added`.
/// По этим записям раскладка (`flow`) узнаёт, какие её строки к какому абзацу теперь относятся.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shift {
    pub at: usize,
    pub removed: usize,
    pub added: usize,
}

/// Больше этого шаги отмены не занимают: самые старые забываются.
const UNDO_LIMIT: usize = 1 << 20;

pub struct Doc {
    /// Текст открытого файла одним куском.
    block: String,
    pub paras: Vec<Para>,
    pub chars: Table<CharStyle>,
    pub shapes: Table<ParaStyle>,
    /// Названия шрифтов: «Liberation Serif».
    pub fonts: Vec<String>,
    pub links: Vec<String>,
    pub objects: Vec<Object>,
    pub lists: Vec<List>,
    pub page: Page,
    /// Простой текст: вместо листа — сетка (`mesh`). Лист тогда бесконечной высоты и такой ширины, сколько клеток в окне.
    pub mesh: Option<Mesh>,
    /// Места: ячейки таблиц, колонтитулы, сноски, надписи; номер места — номер в этом списке плюс один. Из списков мест и таблиц
    /// ничего не уходит, даже когда саму таблицу стёрли: её может вернуть отмена.
    pub homes: Vec<Home>,
    pub grids: Vec<Grid>,
    pub heads: Heads,
    /// Какой номер у первой страницы.
    pub first_page: u32,
    /// Примечания и наборы их номеров: на одни и те же слова их бывает несколько.
    pub remarks: Vec<Remark>,
    pub talks: Vec<Vec<u16>>,
    /// Сколько абзацев в основном тексте; дальше идут те, что стоят отдельно.
    body: usize,
    /// Как писать номера сносок: тех, что внизу страницы, и тех, что в конце документа.
    pub note_counts: [Count; 2],
    /// Номер каждой сноски, по номерам вложений. Считает раскладка.
    pub counts: Vec<u32>,
    /// Изменилось то, что абзацам не принадлежит: ширина столбца, рамка, колонтитул. Раскладке пора расставить всё заново.
    pub moved: bool,
    pub(crate) undo: Vec<Step>,
    redo: Vec<Step>,
    /// Сколько раз документ меняли: растёт и от правки, и от её отмены. По нему видно, что посчитанное о документе устарело.
    pub changes: u64,
    /// Каков документ сейчас: у каждой правки номер свой, а отмена возвращает прежний. Номер тот же, что при записи, — значит, в
    /// файле ровно то, что на экране, и спрашивать о сохранении незачем.
    pub state: u64,
    /// Где менялось число абзацев с тех пор, как раскладка в последний раз это учла.
    pub shifts: Vec<Shift>,
}

fn split(runs: Vec<Run>, at: usize) -> (Vec<Run>, Vec<Run>) {
    let (mut head, mut tail, mut seen) = (Vec::new(), Vec::new(), 0usize);
    for run in runs {
        let len = run.len as usize;
        if seen + len <= at {
            head.push(run);
        } else if seen >= at {
            tail.push(run);
        } else {
            let left = (at - seen) as u32;
            head.push(Run { len: left, ..run });
            tail.push(Run { len: run.len - left, ..run });
        }
        seen += len;
    }
    (head, tail)
}

/// Строит документ по порядку — этим пользуются чтение RTF и DOCX. Весь текст ложится в один общий кусок памяти, как у
/// простого текста; абзац своей строки не заводит, пока его не начнут править.
pub struct Builder {
    /// Таблицы документа: шрифты, ссылки, картинки, списки, лист. Абзацев в нём нет, пока не позвали `finish`.
    pub doc: Doc,
    /// С какого байта общего куска начался нынешний абзац и из чего он состоит.
    from: usize,
    runs: Vec<Run>,
    /// Место, в которое идут абзацы.
    home: u32,
    /// Отложенное: посреди абзаца встретилась сноска или надпись, и сначала строится её текст.
    later: Vec<Later>,
    /// Готовые тексты, которые стоят отдельно: они лягут за основным.
    aside: Vec<Para>,
}
struct Later {
    home: u32,
    text: String,
    runs: Vec<Run>,
    paras: Vec<Para>,
}
impl Default for Builder {
    fn default() -> Builder {
        Builder::new()
    }
}
impl Builder {
    pub fn new() -> Builder {
        let mut doc = Doc::new();
        doc.paras.clear();
        doc.fonts.clear();
        Builder { doc, from: 0, runs: Vec::new(), home: 0, later: Vec::new(), aside: Vec::new() }
    }
    /// Завести новое место. Ответ — его номер.
    pub fn place(&mut self, kind: Home) -> u32 {
        self.doc.homes.push(kind);
        self.doc.homes.len() as u32
    }
    /// Дальше абзацы идут в это место; ответ — куда шли раньше. Нынешний абзац к этому времени должен быть закончен.
    pub fn turn(&mut self, home: u32) -> u32 {
        core::mem::replace(&mut self.home, home)
    }
    pub fn home(&self) -> u32 {
        self.home
    }
    /// Начать отдельный текст: колонтитул, сноску, надпись. Недописанный абзац подождёт.
    pub fn enter(&mut self, home: u32) {
        let text = self.doc.block.split_off(self.from);
        self.later.push(Later { home: self.home, text, runs: core::mem::take(&mut self.runs), paras: core::mem::take(&mut self.doc.paras) });
        self.home = home;
    }
    /// Отдельный текст кончился: вернуться к тому, что ждало.
    pub fn leave(&mut self) {
        let Some(later) = self.later.pop() else { return };
        self.seal();
        self.aside.extend(core::mem::replace(&mut self.doc.paras, later.paras));
        (self.home, self.runs, self.from) = (later.home, later.runs, self.doc.block.len());
        self.doc.block.push_str(&later.text);
    }
    /// Место кончилось: последним в нём обязан быть абзац, а не таблица, иначе за неё не поставить курсор.
    pub fn seal(&mut self) {
        if !self.runs.is_empty() || self.doc.paras.last().is_none_or(|para| para.home != self.home) {
            self.end(CharStyle::PLAIN, ParaStyle::PLAIN);
        }
    }
    /// Ничего ли нет в нынешнем абзаце.
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }
    /// Пометить примечанием последнее слово абзаца. Ответ — было ли что помечать.
    pub fn mark_last(&mut self, remark: u16) -> bool {
        let Some(last) = self.runs.last().copied().filter(|run| run.object == 0) else { return false };
        let text = &self.doc.block[self.doc.block.len() - last.len as usize..];
        let before = text.trim_end().char_indices().rev().find(|(_, sign)| sign.is_whitespace()).map_or(0, |(at, sign)| at + sign.len_utf8());
        let look = self.doc.chars.get(last.style);
        let mut set = self.doc.talk(look.talk).to_vec();
        set.push(remark);
        let talk = self.doc.talks_id(set);
        let style = self.doc.chars.id(CharStyle { talk, ..look });
        if before > 0 {
            if let Some(run) = self.runs.last_mut() {
                run.len = before as u32;
            }
            self.runs.push(Run { len: last.len - before as u32, style, object: 0 });
        } else if let Some(run) = self.runs.last_mut() {
            run.style = style;
        }
        true
    }
    /// Нет ли в этом месте ничего, кроме пустых абзацев.
    pub fn is_blank(&self, home: u32) -> bool {
        let paras = self.doc.paras.iter().rev().skip_while(|para| !self.doc.within(para.home, home)).take_while(|para| self.doc.within(para.home, home));
        paras.into_iter().all(|para| para.home == home && matches!(para.text, Text::Shared { len: 0, .. }))
    }
    /// Убрать абзацы этих мест: ячейки оказались продолжением тех, что стоят выше.
    pub fn forget(&mut self, homes: &[u32]) {
        if !homes.is_empty() {
            self.doc.paras.retain(|para| !homes.contains(&para.home));
        }
    }
    /// Отдать абзацы одного места другому, соседнему: две ячейки объединены.
    pub fn join(&mut self, from: u32, to: u32) {
        if self.is_blank(from) {
            return self.forget(&[from]);
        }
        self.doc.paras.iter_mut().rev().filter(|para| para.home == from).for_each(|para| para.home = to);
        self.doc.grids.iter_mut().filter(|grid| grid.home == from).for_each(|grid| grid.home = to);
    }
    /// Отдельный текст — один пустой абзац или вовсе ничего: убрать его. Ответ — убрали ли.
    pub fn drop_blank(&mut self, home: u32) -> bool {
        // Несколько пустых абзацев — уже не «пусто»: ими отодвигают текст от края.
        let mut own = self.aside.iter().filter(|para| self.doc.within(para.home, home));
        let blank = own.next().is_none_or(|para| para.home == home && matches!(para.text, Text::Shared { len: 0, .. })) && own.next().is_none();
        if blank {
            self.aside.retain(|para| para.home != home);
        }
        blank
    }
    /// Сколько абзацев уже готово.
    pub fn ready(&self) -> usize {
        self.doc.paras.len()
    }
    fn add(&mut self, len: usize, style: CharStyle, object: u16) {
        let style = self.doc.chars.id(style);
        match self.runs.last_mut() {
            Some(last) if last.style == style && last.object == 0 && object == 0 => last.len += len as u32,
            _ => self.runs.push(Run { len: len as u32, style, object }),
        }
    }
    /// Дописать к абзацу. Концов строк и знаков-заглушек в тексте быть не должно: они станут пробелами.
    pub fn text(&mut self, text: &str, style: CharStyle) {
        if text.is_empty() {
            return;
        }
        let from = self.doc.block.len();
        if text.contains(['\n', '\r', OBJECT, ANCHOR]) {
            self.doc.block.extend(text.chars().map(|sign| if matches!(sign, '\n' | '\r' | OBJECT | ANCHOR) { ' ' } else { sign }));
        } else {
            self.doc.block.push_str(text);
        }
        self.add(self.doc.block.len() - from, style, 0);
    }
    pub fn object(&mut self, object: Object, style: CharStyle) {
        // Номера вложений кончились (их 65 тысяч): такого в настоящем документе не бывает.
        let Ok(number) = u16::try_from(self.doc.objects.len() + 1) else { return };
        let sign = if object.float().is_some() { ANCHOR } else { OBJECT };
        self.doc.objects.push(object);
        self.doc.block.push(sign);
        self.add(sign.len_utf8(), style, number);
    }
    /// Абзац кончился.
    pub fn end(&mut self, mark: CharStyle, shape: ParaStyle) {
        let (mark, shape) = (self.doc.chars.id(mark), self.doc.shapes.id(shape));
        let len = (self.doc.block.len() - self.from) as u32;
        let mut runs = core::mem::take(&mut self.runs);
        if runs.len() == 1 && runs[0].style == mark && runs[0].object == 0 {
            runs.clear();
        }
        runs.shrink_to_fit();
        self.doc.paras.push(Para { text: Text::Shared { from: self.from as u32, len }, runs, mark, shape, tall: 0, home: self.home });
        self.from = self.doc.block.len();
    }
    /// Последний абзац и его место: нужно тем, кто решает, склеивать ли просветы.
    pub fn last_home(&self) -> Option<u32> {
        self.doc.paras.last().map(|para| para.home)
    }
    /// Поправить вид абзаца, который только что кончился: иногда он зависит от следующего.
    pub fn last_shape(&mut self, change: impl FnOnce(ParaStyle) -> ParaStyle) {
        if let Some(para) = self.doc.paras.last_mut() {
            para.shape = self.doc.shapes.id(change(self.doc.shapes.get(para.shape)));
        }
    }
    /// Документ готов. Недописанного абзаца здесь быть не должно; а пустой документ — это один пустой абзац.
    pub fn finish(mut self, spare: &str) -> Doc {
        if self.doc.fonts.is_empty() {
            self.doc.fonts.push(spare.into());
        }
        while !self.later.is_empty() {
            self.leave();
        }
        self.home = 0;
        self.seal();
        self.doc.body = self.doc.paras.len();
        self.doc.paras.append(&mut self.aside);
        self.doc.block.shrink_to_fit();
        self.doc
    }
}

impl Default for Doc {
    fn default() -> Doc {
        Doc::new()
    }
}

impl Doc {
    /// Пустой документ: один пустой абзац.
    pub fn new() -> Doc {
        Doc::from_plain(String::new())
    }
    /// Документ из простого текста: строки, разделённые `\n`, становятся абзацами. Текст не копируется.
    /// Файл кончается переводом строки — последним будет пустой абзац: так `to_plain` вернёт ровно то, что было.
    pub fn from_plain(text: String) -> Doc {
        let mut paras = Vec::new();
        let mut from = 0usize;
        for line in text.split('\n') {
            paras.push(Para { text: Text::Shared { from: from as u32, len: line.len() as u32 }, runs: Vec::new(), mark: 0, shape: 0, tall: 0, home: 0 });
            from += line.len() + 1;
        }
        Doc {
            block: text,
            body: paras.len(),
            homes: Vec::new(),
            grids: Vec::new(),
            heads: Heads::default(),
            first_page: 1,
            remarks: Vec::new(),
            talks: Vec::new(),
            note_counts: [Count::Decimal, Count::Roman],
            counts: Vec::new(),
            moved: false,
            paras,
            chars: Table::new(CharStyle::PLAIN),
            shapes: Table::new(ParaStyle::PLAIN),
            fonts: vec![String::from("Liberation Serif")],
            links: Vec::new(),
            objects: Vec::new(),
            lists: Vec::new(),
            page: Page::A4,
            mesh: None,
            undo: Vec::new(),
            redo: Vec::new(),
            changes: 0,
            state: 0,
            shifts: Vec::new(),
        }
    }
    /// Разложить как простой текст: сеткой, без страниц. `dots` — ширина места под строки, точки экрана.
    pub fn lay_plain(&mut self, mesh: Mesh, dots: u32) {
        self.mesh = Some(mesh);
        self.page = Page { width: mesh.width(dots), height: 1 << 30, left: 0, right: 0, top: 0, bottom: 0, head: 0, foot: 0 };
    }
    /// Простой текст становится документом на листе A4. Буквы остаются такими, какими их видели: столбцы и рамки, набранные
    /// знаками, в шрифте с разной шириной букв развалились бы. Меняется само «обычное» оформление, под нулевым номером, а не
    /// каждый абзац: тогда и то, что вернёт отмена, будет в том же шрифте. Ответ — сетка, которая была.
    pub fn leave_mesh(&mut self) -> Option<Mesh> {
        let mesh = self.mesh.take()?;
        let font = self.font(mesh.family());
        self.chars.set_first(CharStyle { font, size: if mesh.mono { 20 } else { 22 }, ..CharStyle::PLAIN });
        self.page = Page::A4;
        Some(mesh)
    }
    /// Назад к простому тексту: документ не записался, и всё остаётся как было. Ширину сетки посчитает тот, кто её рисует.
    pub fn back_to_mesh(&mut self, mesh: Mesh) {
        self.chars.set_first(CharStyle::PLAIN);
        self.mesh = Some(mesh);
    }
    /// Номер гарнитуры в списке документа; новая — прибавляется. Имя остаётся таким, как его написали.
    pub fn font(&mut self, family: &str) -> u16 {
        let wanted = family.to_lowercase();
        let found = self.fonts.iter().position(|one| one.to_lowercase() == wanted);
        found.unwrap_or_else(|| {
            self.fonts.push(family.into());
            self.fonts.len() - 1
        }) as u16
    }
    /// Номер адреса ссылки в списке документа, плюс один: так он лежит в оформлении знаков. Пустой адрес — не ссылка.
    pub fn link(&mut self, address: &str) -> u16 {
        if address.is_empty() || self.links.len() >= 65_000 {
            return 0;
        }
        let found = self.links.iter().position(|one| one == address).unwrap_or_else(|| {
            self.links.push(address.into());
            self.links.len() - 1
        });
        found as u16 + 1
    }
    /// Номера и маркеры всех абзацев: чей абзац и что перед ним написано. Абзацев без номера в ответе нет.
    ///
    /// Счёт у каждого списка свой, и у каждого его уровня — тоже. Следующий абзац уровня прибавляет единицу; уровни глубже
    /// при этом начинаются заново: после «1, 2, 2.1, 2.2, 3» первый вложенный снова 3.1. Обычный абзац между пунктами счёт
    /// не сбивает: номер принадлежит списку, а не соседству.
    pub fn labels(&self) -> Vec<(usize, String)> {
        let mut out = Vec::new();
        if self.lists.is_empty() {
            return out;
        }
        let mut counts: Vec<[Option<u32>; List::LEVELS]> = vec![[None; List::LEVELS]; self.lists.len()];
        for (para, one) in self.paras.iter().enumerate() {
            let shape = self.shapes.get(one.shape);
            let Some(number) = usize::from(shape.list).checked_sub(1).filter(|number| *number < self.lists.len()) else { continue };
            let level = usize::from(shape.level).min(List::LEVELS - 1);
            let list = &self.lists[number];
            let Some(now) = list.levels.get(level) else { continue };
            let count = &mut counts[number];
            count[level] = Some(count[level].map_or(now.start, |value| value.saturating_add(1)));
            count[level + 1..].fill(None);
            if now.count == Count::Bullet {
                out.push((para, now.text.clone()));
                continue;
            }
            if now.count == Count::Nothing {
                continue;
            }
            let (mut label, mut signs) = (String::new(), now.text.chars().peekable());
            while let Some(sign) = signs.next() {
                match signs.peek().and_then(|next| next.to_digit(10)).filter(|digit| sign == '%' && (1..=9).contains(digit)) {
                    Some(digit) => {
                        signs.next();
                        let at = digit as usize - 1;
                        if let Some(level) = list.levels.get(at) {
                            // Уровня выше ещё не было — он стоит на своём первом номере.
                            label.push_str(&numeral(level.count, count[at].unwrap_or(level.start)));
                        }
                    }
                    None => label.push(sign),
                }
            }
            out.push((para, label));
        }
        out
    }
    /// Какими гарнитурами текст написан на самом деле: в списке документа остаются и те, от которых отказались.
    pub fn used_fonts(&self) -> Vec<String> {
        let mut used = alloc::vec![false; self.fonts.len()];
        for para in &self.paras {
            // У пустого абзаца букв нет, но шрифт выбран: им начнут писать.
            let empty = para.runs.is_empty().then_some(para.mark);
            for style in para.runs.iter().map(|run| run.style).chain(empty) {
                if let Some(one) = used.get_mut(usize::from(self.chars.get(style).font)) {
                    *one = true;
                }
            }
        }
        self.fonts.iter().zip(used).filter(|(_, used)| *used).map(|(name, _)| name.clone()).collect()
    }
    /// Разложить по строкам всё заново: прибавился шрифт, и буквы стали другой ширины.
    pub fn stale(&mut self) {
        self.paras.iter_mut().for_each(|para| para.tall = 0);
    }
    /// Есть ли в документе то, чего не бывает в простом тексте: оформление букв и абзацев, списки, картинки.
    pub fn dressed(&self) -> bool {
        let look = |style: u16| self.chars.get(style) != CharStyle::PLAIN;
        // Пустой документ, в котором уже выбрали шрифт, ещё ничего не потеряет: букв в нём нет.
        let plain = |para: &Para| self.shapes.get(para.shape) == ParaStyle::PLAIN && para.home == 0;
        self.heads.any() || self.paras.iter().any(|para| !plain(para) || self.len_of(para) > 0 && (look(para.mark) || para.runs.iter().any(|run| look(run.style) || run.object != 0)))
    }
    /// Что из документа не войдёт в простой текст — ключи слов. Сноски, надписи и слова из ячеек входят: см. `to_plain`.
    pub fn loses(&self) -> Vec<&'static str> {
        let runs = || self.paras.iter().flat_map(|para| &para.runs);
        let picture = |run: &Run| usize::from(run.object).checked_sub(1).is_some_and(|at| matches!(self.objects.get(at), Some(Object::Picture { .. })));
        let all = [
            ("dress.look", self.dressed()),
            ("dress.pictures", runs().any(picture)),
            ("dress.tables", self.paras.iter().any(|para| self.seat(para.home).is_some())),
            ("dress.heads", self.heads.any()),
            ("dress.remarks", runs().any(|run| self.chars.get(run.style).talk != 0)),
        ];
        all.into_iter().filter(|(_, lost)| *lost).map(|(key, _)| key).collect()
    }
    /// Весь текст: абзацы разделены `\n`, картинки пропущены, номера и маркеры списков записаны знаками. Ячейки ряда разделяет
    /// табуляция; надпись идёт за абзацем, к которому привязана; от сноски в тексте остаётся номер, а сама она — в конце.
    pub fn to_plain(&self) -> String {
        let mut out = String::with_capacity(self.paras.iter().map(|para| self.len_of(para) + 1).sum());
        let (labels, numbers) = (self.labels(), self.numbers());
        let mut row = None;
        for para in 0..self.body {
            let home = self.paras[para].home;
            let now = self.seat(home).map(|(grid, row, _)| (grid, row));
            if para > 0 {
                out.push(if home != self.paras[para - 1].home && now.is_some() && now == row { '\t' } else { '\n' });
            }
            row = now;
            self.plain_para(&mut out, para, &labels, &numbers, 0);
        }
        let notes: Vec<u32> = self.notes_in(0, self.body).into_iter().map(|(home, _)| home).collect();
        if !notes.is_empty() {
            out.push('\n');
        }
        for home in notes {
            let Some((first, last)) = self.paras_of(home) else { continue };
            for para in first..=last {
                out.push('\n');
                self.plain_para(&mut out, para, &labels, &numbers, 0);
            }
        }
        out
    }
    fn plain_para(&self, out: &mut String, para: usize, labels: &[(usize, String)], numbers: &[u32], deep: u32) {
        if let Ok(at) = labels.binary_search_by_key(&para, |(owner, _)| *owner) {
            out.push_str(&labels[at].1);
            out.push(' ');
        }
        let (text, mut from, mut frames) = (self.text(para), 0usize, Vec::new());
        for run in self.runs(para) {
            let to = from + run.len as usize;
            match usize::from(run.object).checked_sub(1).and_then(|at| Some((at, self.objects.get(at)?))) {
                None => out.push_str(&text[from..to]),
                Some((at, Object::Note { mute: false, .. } | Object::Number { .. })) => out.push_str(&format!("[{}]", self.note_sign(at, numbers))),
                Some((_, Object::Frame(frame))) => frames.push(frame.home),
                Some(_) => {}
            }
            from = to;
        }
        // Надпись в надписи бывает, двадцать подряд — нет.
        for (first, last) in frames.into_iter().filter(|_| deep < 20).filter_map(|home| self.paras_of(home)) {
            for para in first..=last {
                out.push('\n');
                self.plain_para(out, para, labels, numbers, deep + 1);
            }
        }
    }
    /// Сноски, на которые ссылаются эти абзацы, по порядку: место сноски и «она в конце документа».
    pub fn notes_in(&self, from: usize, to: usize) -> Vec<(u32, bool)> {
        let notes = |para: &Para| para.runs.iter().filter_map(|run| match self.objects.get(usize::from(run.object).checked_sub(1)?)? {
            Object::Note { home, end, .. } => Some((*home, *end)),
            _ => None,
        }).collect::<Vec<_>>();
        self.paras[from..to].iter().flat_map(notes).collect()
    }
    /// Номера сносок по номерам вложений: у самой ссылки и у знака в начале сноски. У тех, что внизу страницы, и у тех, что в
    /// конце документа, счёт свой.
    pub fn numbers(&self) -> Vec<u32> {
        if !self.objects.iter().any(|object| matches!(object, Object::Note { .. })) {
            return Vec::new();
        }
        let (mut count, mut out, mut known) = ([0u32; 2], vec![0; self.objects.len()], BTreeMap::new());
        for run in self.paras[..self.body].iter().flat_map(|para| &para.runs) {
            let Some(at) = usize::from(run.object).checked_sub(1) else { continue };
            if let Some(Object::Note { home, end, mute }) = self.objects.get(at) {
                if !mute {
                    count[usize::from(*end)] += 1;
                    out[at] = count[usize::from(*end)];
                }
                known.insert(*home, out[at]);
            }
        }
        for (at, object) in self.objects.iter().enumerate() {
            if let Object::Number { home } = object {
                out[at] = known.get(home).copied().unwrap_or(0);
            }
        }
        out
    }
    /// Что написано на месте этой ссылки на сноску или номера в её начале. `numbers` — ответ `numbers()`.
    pub fn note_sign(&self, object: usize, numbers: &[u32]) -> String {
        let end = match self.objects.get(object) {
            Some(Object::Note { end, .. }) => *end,
            Some(Object::Number { home }) => self.objects.iter().any(|one| matches!(one, Object::Note { home: note, end: true, .. } if note == home)),
            _ => false,
        };
        match numbers.get(object).copied().unwrap_or(0) {
            0 => String::new(),
            number => numeral(self.note_counts[usize::from(end)], number),
        }
    }
    /// Сколько абзацев в основном тексте. Дальше в `paras` лежит то, что стоит отдельно.
    pub fn body(&self) -> usize {
        self.body
    }

    /// Длина текста абзаца — и такого, который уже снят со своего места.
    pub(crate) fn long_text(&self, para: &Para) -> usize {
        self.len_of(para)
    }
    fn len_of(&self, para: &Para) -> usize {
        match &para.text {
            Text::Shared { len, .. } => *len as usize,
            Text::Own(text) => text.len(),
        }
    }
    /// Текст абзаца.
    pub fn text(&self, para: usize) -> &str {
        match &self.paras[para].text {
            Text::Shared { from, len } => &self.block[*from as usize..(*from + *len) as usize],
            Text::Own(text) => text,
        }
    }
    /// Конец основного текста.
    pub fn end(&self) -> Pos {
        let para = self.body - 1;
        Pos { para, at: self.text(para).len() }
    }
    /// Куски оформления абзаца, все до одного: и когда в памяти список пуст.
    pub fn runs(&self, para: usize) -> Vec<Run> {
        let one = &self.paras[para];
        let len = self.len_of(one) as u32;
        if one.runs.is_empty() && len > 0 { vec![Run { len, style: one.mark, object: 0 }] } else { one.runs.clone() }
    }
    /// Каким стилем наберётся буква в этом месте: как у знака перед курсором, а в пустом абзаце — как у знака абзаца.
    pub fn style_at(&self, at: Pos) -> u16 {
        let mut seen = 0usize;
        for run in self.runs(at.para) {
            seen += run.len as usize;
            if seen >= at.at && at.at > 0 {
                return run.style;
            }
        }
        self.runs(at.para).first().filter(|_| at.at == 0).map_or(self.paras[at.para].mark, |run| run.style)
    }

    /// Свой текст абзаца: если он ещё лежит в общем куске, делается копия.
    fn own(&mut self, para: usize) -> &mut String {
        if let Text::Shared { .. } = self.paras[para].text {
            let text = String::from(self.text(para));
            self.paras[para].text = Text::Own(text);
        }
        match &mut self.paras[para].text {
            Text::Own(text) => text,
            Text::Shared { .. } => unreachable!(),
        }
    }
    /// Записать куски абзаца, склеив соседние одинаковые. Абзац, целиком написанный стилем своего знака, кусков не хранит.
    fn store(&mut self, para: usize, runs: Vec<Run>) {
        let mut tidy: Vec<Run> = Vec::with_capacity(runs.len());
        for run in runs.into_iter().filter(|run| run.len > 0) {
            match tidy.last_mut() {
                Some(last) if last.style == run.style && last.object == 0 && run.object == 0 => last.len += run.len,
                _ => tidy.push(run),
            }
        }
        let one = &mut self.paras[para];
        if tidy.len() == 1 && tidy[0].style == one.mark && tidy[0].object == 0 {
            tidy.clear();
        }
        tidy.shrink_to_fit();
        one.runs = tidy;
        one.tall = 0;
    }

    // ---- Два действия, из которых состоит всё ----

    /// Вставить фрагмент. Ответ — где он кончился.
    fn raw_insert(&mut self, at: Pos, piece: &Piece) -> Pos {
        let (head, tail) = split(self.runs(at.para), at.at);
        let rest = String::from(&self.text(at.para)[at.at..]);
        let (mark, shape, home) = (self.paras[at.para].mark, self.paras[at.para].shape, self.paras[at.para].home);
        let last = piece.parts.len() - 1;
        let first = &piece.parts[0];
        let text = self.own(at.para);
        text.truncate(at.at);
        text.push_str(&first.text);
        let mut runs = head;
        runs.extend_from_slice(&first.runs);
        if last == 0 {
            self.own(at.para).push_str(&rest);
            runs.extend(tail);
            self.store(at.para, runs);
            return piece.end(at);
        }
        // Первый абзац кончается концом абзаца из первой части; хвост прежнего абзаца уходит в последний новый и
        // сохраняет прежние свойства.
        (self.paras[at.para].mark, self.paras[at.para].shape) = (first.mark, first.shape);
        self.store(at.para, runs);
        let mut fresh = Vec::with_capacity(last);
        for (i, part) in piece.parts.iter().enumerate().skip(1) {
            let ends = i < last;
            let mut text = part.text.clone();
            if !ends {
                text.push_str(&rest);
            }
            let home = if ends && part.home != 0 { part.home } else { home };
            fresh.push(Para { text: Text::Own(text), runs: Vec::new(), mark: if ends { part.mark } else { mark }, shape: if ends { part.shape } else { shape }, tall: 0, home });
        }
        if at.para < self.body {
            self.body += last;
        }
        self.paras.splice(at.para + 1..at.para + 1, fresh);
        self.shifts.push(Shift { at: at.para + 1, removed: 0, added: last });
        for (i, part) in piece.parts.iter().enumerate().skip(1) {
            let mut runs = part.runs.clone();
            if i == last {
                runs.extend(tail.iter().copied());
            }
            self.store(at.para + i, runs);
        }
        piece.end(at)
    }
    /// Удалить отрезок. Ответ — удалённое: вставка этого фрагмента в `from` вернёт всё как было. Оба конца — в одном и том же
    /// месте; таблицы между ними удаляются целиком.
    pub(crate) fn raw_delete(&mut self, from: Pos, to: Pos) -> Piece {
        if from.para == to.para {
            let (head, rest) = split(self.runs(from.para), from.at);
            let (middle, tail) = split(rest, to.at - from.at);
            let text: String = self.own(from.para).drain(from.at..to.at).collect();
            let mut runs = head;
            runs.extend(tail);
            self.store(from.para, runs);
            return Piece { parts: vec![Part { text, runs: middle, mark: 0, shape: 0, home: 0 }], grids: Vec::new() };
        }
        let mut parts = Vec::with_capacity(to.para - from.para + 1);
        let base = self.paras[from.para].home;
        let (head, cut) = split(self.runs(from.para), from.at);
        parts.push(Part { text: String::from(&self.text(from.para)[from.at..]), runs: cut, mark: self.paras[from.para].mark, shape: self.paras[from.para].shape, home: 0 });
        for para in from.para + 1..to.para {
            let one = &self.paras[para];
            parts.push(Part { text: String::from(self.text(para)), runs: self.runs(para), mark: one.mark, shape: one.shape, home: if one.home == base { 0 } else { one.home } });
        }
        let (cut, tail) = split(self.runs(to.para), to.at);
        parts.push(Part { text: String::from(&self.text(to.para)[..to.at]), runs: cut, mark: 0, shape: 0, home: 0 });
        // Склеенный абзац: начало первого, конец последнего и свойства последнего — уцелел его знак абзаца.
        let rest = String::from(&self.text(to.para)[to.at..]);
        let (mark, shape) = (self.paras[to.para].mark, self.paras[to.para].shape);
        let text = self.own(from.para);
        text.truncate(from.at);
        text.push_str(&rest);
        (self.paras[from.para].mark, self.paras[from.para].shape) = (mark, shape);
        let mut runs = head;
        runs.extend(tail);
        self.store(from.para, runs);
        self.paras.drain(from.para + 1..=to.para);
        self.shifts.push(Shift { at: from.para + 1, removed: to.para - from.para, added: 0 });
        if from.para < self.body {
            self.body -= to.para - from.para;
        }
        Piece { parts, grids: Vec::new() }
    }
    /// Заменить целые абзацы: `count` штук, начиная с `at`, — на `new`. Ответ — действие, которое вернёт прежние.
    pub(crate) fn swap_paras(&mut self, at: usize, count: usize, mut new: Vec<Para>) -> Op {
        new.iter_mut().for_each(|para| para.tall = 0);
        let added = new.len();
        if at < self.body {
            self.body = self.body - count + added;
        }
        self.shifts.push(Shift { at, removed: count, added });
        self.moved = true;
        Op::Paras { at, old: self.paras.splice(at..at + count, new).collect(), count: added }
    }
    /// Заменить описание таблицы.
    pub(crate) fn swap_grid(&mut self, number: usize, new: Grid) -> Op {
        self.moved = true;
        Op::Grid { number, old: Box::new(core::mem::replace(&mut self.grids[number], new)) }
    }
    /// Пустой абзац такого же вида, как этот.
    pub(crate) fn blank(&self, like: usize, home: u32) -> Para {
        let one = &self.paras[like];
        Para { text: Text::Own(String::new()), runs: Vec::new(), mark: one.mark, shape: one.shape, tall: 0, home }
    }

    // ---- Правки человека ----

    pub(crate) fn done(&mut self, ops: Vec<Op>, before: Pos, after: Pos) {
        let size = ops.iter().map(|op| match op {
            Op::Insert { piece, .. } | Op::Delete { piece, .. } => piece.size(),
            Op::Chars { runs, .. } => runs.len() * 8 + 32,
            Op::Shape { .. } | Op::Heads(_) => 32,
            Op::Paras { old, .. } => old.iter().map(|para| self.len_of(para) + para.runs.len() * 8 + 48).sum(),
            Op::Grid { old, .. } => old.rows.iter().map(|row| row.cells.len() * 64 + 32).sum(),
            Op::Remark { old, .. } => old.text.len() + 64,
            Op::Object { .. } => 96,
        });
        let size = size.sum();
        self.changes += 1;
        let was = core::mem::replace(&mut self.state, self.changes); // такого номера ещё не было: число правок только растёт
        self.undo.push(Step { ops, before, after, size, was, now: self.state });
        self.redo.clear();
        // Старые шаги уходят, когда записи заняли слишком много.
        let mut total: usize = self.undo.iter().map(|step| step.size).sum();
        while total > UNDO_LIMIT && self.undo.len() > 1 {
            total -= self.undo.remove(0).size;
        }
    }
    /// Кусок одного абзаца; `base` — место, которое во фрагменте считается своим.
    pub(crate) fn part(&self, para: usize, start: usize, end: usize, base: u32, ends: bool) -> Part {
        let (_, rest) = split(self.runs(para), start);
        let (runs, _) = split(rest, end - start);
        let one = &self.paras[para];
        let (home, ends) = (if one.home == base { 0 } else { one.home }, ends || one.home != base);
        Part { text: String::from(&self.text(para)[start..end]), runs, mark: if ends { one.mark } else { 0 }, shape: if ends { one.shape } else { 0 }, home }
    }
    /// Фрагмент из простого текста: каждая строка — абзац со свойствами того абзаца, куда вставляют.
    fn piece_of(&self, at: Pos, text: &str, style: u16) -> Piece {
        let (mark, shape) = (self.paras[at.para].mark, self.paras[at.para].shape);
        let parts = text.split('\n').map(|line| Part { text: line.into(), runs: if line.is_empty() { Vec::new() } else { vec![Run { len: line.len() as u32, style, object: 0 }] }, mark, shape, home: 0 });
        Piece { parts: parts.collect(), grids: Vec::new() }
    }
    /// Вставить текст стилем `style`; `\n` в нём — конец абзаца. `join` — это продолжение набора: буква прибавляется
    /// к прошлому шагу отмены, и Ctrl+Z убирает слово, а не букву. Ответ — где кончилось вставленное.
    pub fn insert(&mut self, at: Pos, text: &str, style: u16, join: bool) -> Pos {
        let piece = self.piece_of(at, text, style);
        let end = self.raw_insert(at, &piece);
        if join
            && let Some(Step { ops, after, size, now, .. }) = self.undo.last_mut()
            && let [Op::Insert { at: start, piece: typed }] = ops.as_mut_slice()
            && *after == at
            && typed.end(*start) == at
            && piece.parts.len() == 1
            && typed.parts.len() == 1
        {
            typed.parts[0].text.push_str(&piece.parts[0].text);
            typed.parts[0].runs.extend_from_slice(&piece.parts[0].runs);
            (*after, *size) = (end, *size + text.len());
            self.redo.clear();
            self.changes += 1;
            (self.state, *now) = (self.changes, self.changes);
            return end;
        }
        self.done(vec![Op::Insert { at, piece }], at, end);
        end
    }
    /// Вставить фрагмент и запомнить это среди действий шага.
    pub(crate) fn put(&mut self, ops: &mut Vec<Op>, at: Pos, piece: Piece) -> Pos {
        let end = self.raw_insert(at, &piece);
        ops.push(Op::Insert { at, piece });
        end
    }
    /// Удалить отрезок внутри одного места и запомнить это среди действий шага.
    pub(crate) fn take(&mut self, ops: &mut Vec<Op>, from: Pos, to: Pos) {
        if from < to {
            let piece = self.raw_delete(from, to);
            ops.push(Op::Delete { at: from, piece });
        }
    }
    /// Поставить в текст вложение. Ответ — место сразу за ним.
    pub(crate) fn put_object(&mut self, ops: &mut Vec<Op>, at: Pos, object: Object, style: u16) -> Pos {
        let Ok(number) = u16::try_from(self.objects.len() + 1) else { return at };
        let sign = if object.float().is_some() { ANCHOR } else { OBJECT };
        self.objects.push(object);
        let part = Part { text: sign.into(), runs: vec![Run { len: sign.len_utf8() as u32, style, object: number }], mark: 0, shape: 0, home: 0 };
        self.put(ops, at, Piece { parts: vec![part], grids: Vec::new() })
    }
    /// Новое место.
    pub(crate) fn add_home(&mut self, kind: Home) -> u32 {
        self.homes.push(kind);
        self.homes.len() as u32
    }
    /// Сменить оформление знаков на отрезке: `change` получает прежнее оформление и отдаёт новое. Знаки абзаца,
    /// попавшие в отрезок, меняются тоже.
    pub fn restyle(&mut self, from: Pos, to: Pos, change: impl Fn(CharStyle) -> CharStyle) {
        let mut ops = Vec::new();
        let whole = matches!(self.chosen(from, to), Chosen::Cells { .. });
        for (from, to) in self.parts(from, to) {
            self.dress(&mut ops, from, to, whole, &change);
        }
        if !ops.is_empty() {
            self.done(ops, to, to);
        }
    }
    /// Сменить оформление отрезка вместе со знаками его абзацев, включая последний.
    pub(crate) fn dress_all(&mut self, ops: &mut Vec<Op>, from: Pos, to: Pos, change: &impl Fn(CharStyle) -> CharStyle) {
        let whole = to.at == self.text(to.para).len();
        self.dress(ops, from, to, whole, change);
    }
    /// `whole` — отрезок кончается концом ячейки: меняется и знак её последнего абзаца.
    fn dress(&mut self, ops: &mut Vec<Op>, from: Pos, to: Pos, whole: bool, change: &impl Fn(CharStyle) -> CharStyle) {
        for para in from.para..=to.para {
            let (start, end) = (if para == from.para { from.at } else { 0 }, if para == to.para { to.at } else { self.text(para).len() });
            let old = (self.paras[para].runs.clone(), self.paras[para].mark);
            let (head, rest) = split(self.runs(para), start);
            let (middle, tail) = split(rest, end - start);
            let mut runs = head;
            for run in middle {
                let style = self.chars.id(change(self.chars.get(run.style)));
                runs.push(Run { style, ..run });
            }
            runs.extend(tail);
            if para < to.para || whole {
                self.paras[para].mark = self.chars.id(change(self.chars.get(old.1)));
            }
            self.store(para, runs);
            if (&self.paras[para].runs, self.paras[para].mark) != (&old.0, old.1) {
                ops.push(Op::Chars { para, runs: old.0, mark: old.1 });
            }
        }
    }
    /// Сменить свойства абзацев с `first` по `last`.
    pub fn reshape(&mut self, first: usize, last: usize, change: impl Fn(ParaStyle) -> ParaStyle) {
        self.reshape_all(vec![(first, last)], change);
    }
    /// То же для нескольких отрезков сразу: в таблице выделяют ячейки, а не абзацы подряд.
    pub fn reshape_all(&mut self, parts: Vec<(usize, usize)>, change: impl Fn(ParaStyle) -> ParaStyle) {
        let mut ops = Vec::new();
        let (last, most) = (parts.last().map_or(0, |(_, last)| *last), self.paras.len() - 1);
        for para in parts.into_iter().flat_map(|(first, last)| first..=last.min(most)) {
            let old = self.paras[para].shape;
            let new = self.shapes.id(change(self.shapes.get(old)));
            if new != old {
                (self.paras[para].shape, self.paras[para].tall) = (new, 0);
                ops.push(Op::Shape { para, shape: old });
            }
        }
        if !ops.is_empty() {
            let at = Pos { para: last, at: 0 };
            self.done(ops, at, at);
        }
    }

    // ---- Отмена ----

    /// Выполнить действие, обратное `op`. Ответ — действие, обратное уже ему: им шаг можно вернуть.
    fn flip(&mut self, op: Op) -> Op {
        match op {
            Op::Insert { at, piece } => {
                let piece = self.raw_delete(at, piece.end(at));
                Op::Delete { at, piece }
            }
            Op::Delete { at, piece } => {
                self.raw_insert(at, &piece);
                Op::Insert { at, piece }
            }
            Op::Chars { para, runs, mark } => {
                let one = &mut self.paras[para];
                let old = Op::Chars { para, runs: core::mem::replace(&mut one.runs, runs), mark: core::mem::replace(&mut one.mark, mark) };
                one.tall = 0;
                old
            }
            Op::Shape { para, shape } => {
                let one = &mut self.paras[para];
                let old = Op::Shape { para, shape: core::mem::replace(&mut one.shape, shape) };
                one.tall = 0;
                old
            }
            Op::Paras { at, old, count } => self.swap_paras(at, count, old),
            Op::Grid { number, old } => self.swap_grid(number, *old),
            Op::Heads(old) => {
                self.moved = true;
                Op::Heads(core::mem::replace(&mut self.heads, old))
            }
            Op::Remark { number, old } => Op::Remark { number, old: Box::new(core::mem::replace(&mut self.remarks[number], *old)) },
            Op::Object { number, old } => {
                self.moved = true;
                self.stale();
                Op::Object { number, old: Box::new(core::mem::replace(&mut self.objects[number], *old)) }
            }
        }
    }
    fn turn(&mut self, step: Step) -> Step {
        let ops: Vec<Op> = step.ops.into_iter().rev().map(|op| self.flip(op)).collect();
        self.changes += 1;
        self.state = step.was;
        Step { ops, before: step.after, after: step.before, size: step.size, was: step.now, now: step.was }
    }
    /// Отменить последнюю правку. Ответ — куда поставить курсор; `None` — отменять нечего.
    pub fn undo(&mut self) -> Option<Pos> {
        let step = self.undo.pop()?;
        let back = self.turn(step);
        let at = back.after;
        self.redo.push(back);
        Some(at)
    }
    /// Вернуть отменённое.
    pub fn redo(&mut self) -> Option<Pos> {
        let step = self.redo.pop()?;
        let forth = self.turn(step);
        let at = forth.after;
        self.undo.push(forth);
        Some(at)
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Снимок документа: по нему видно, вернулось ли всё на место.
    fn shot(doc: &Doc) -> String {
        let mut out = String::new();
        for para in 0..doc.paras.len() {
            let runs: Vec<String> = doc.runs(para).iter().map(|run| format!("{}×{}", run.len, run.style)).collect();
            out.push_str(&format!("[{}|{}|знак {}|абзац {}]", doc.text(para), runs.join(","), doc.paras[para].mark, doc.paras[para].shape));
        }
        out
    }
    fn pos(para: usize, at: usize) -> Pos {
        Pos { para, at }
    }
    fn bold(style: CharStyle) -> CharStyle {
        CharStyle { marks: style.marks | BOLD, ..style }
    }

    /// Простой текст не «оформлен», а список в TXT записывается вместе со своими номерами.
    #[test]
    fn dressed_and_plain() {
        let mut doc = Doc::from_plain("раз\nдва\nтри".into());
        assert!(!doc.dressed());
        doc.lists.push(List::numbers());
        doc.reshape(1, 2, |shape| ParaStyle { list: 1, ..shape });
        assert!(doc.dressed());
        assert_eq!(doc.to_plain(), "раз\n1. два\n2. три");
        doc.undo();
        assert!(!doc.dressed());
        doc.restyle(Pos { para: 0, at: 0 }, Pos { para: 0, at: 2 }, |look| CharStyle { marks: BOLD, ..look });
        assert!(doc.dressed());
    }
    /// Простой текст, сохранённый документом: лист, шрифт с буквами одной ширины — и он же у того, что вернёт отмена.
    #[test]
    fn plain_text_goes_to_a_sheet() {
        let mut doc = Doc::from_plain("┌─┐\nдва слова".into());
        doc.lay_plain(Mesh::default(), 900);
        doc.remove(Pos { para: 1, at: 0 }, Pos { para: 1, at: 6 });
        let mesh = doc.leave_mesh().unwrap();
        assert_eq!((doc.mesh, doc.page), (None, Page::A4));
        doc.undo();
        let look = doc.chars.get(doc.style_at(Pos { para: 1, at: 2 }));
        assert_eq!((doc.fonts[usize::from(look.font)].as_str(), look.size), ("Liberation Mono", 20));
        assert!(doc.dressed());
        // Записать не вышло — снова простой текст, и оформления в нём нет.
        doc.back_to_mesh(mesh);
        assert!(doc.mesh.is_some() && !doc.dressed());
    }
    #[test]
    fn plain_text_in_and_out() {
        let doc = Doc::from_plain("one\n\nтри\n".into());
        assert_eq!(doc.paras.len(), 4);
        assert_eq!((doc.text(0), doc.text(1), doc.text(2), doc.text(3)), ("one", "", "три", ""));
        assert_eq!(doc.to_plain(), "one\n\nтри\n");
        assert_eq!(Doc::new().paras.len(), 1);
        // Простой абзац не занимает в куче ничего: ни своей строки, ни списка кусков.
        assert!(doc.paras.iter().all(|para| matches!(para.text, Text::Shared { .. }) && para.runs.capacity() == 0));
    }
    #[test]
    fn typing_and_undo_by_words() {
        let mut doc = Doc::new();
        let mut at = Pos::default();
        for (i, sign) in "да нет".chars().enumerate() {
            at = doc.insert(at, sign.encode_utf8(&mut [0; 4]), 0, i != 3); // пробел кончил слово: «нет» — новый шаг
        }
        assert_eq!(doc.text(0), "да нет");
        assert_eq!(doc.undo(), Some(pos(0, 5)));
        assert_eq!(doc.text(0), "да ");
        assert_eq!(doc.undo(), Some(pos(0, 0)));
        assert_eq!(doc.text(0), "");
        assert_eq!(doc.undo(), None);
        doc.redo();
        doc.redo();
        assert_eq!(doc.text(0), "да нет");
        assert_eq!(doc.redo(), None);
    }
    #[test]
    fn enter_and_join() {
        let mut doc = Doc::from_plain("первый второй".into());
        let center = |shape: ParaStyle| ParaStyle { align: Align::Center, ..shape };
        doc.reshape(0, 0, center);
        let before = shot(&doc);
        let end = doc.insert(pos(0, 12), "\n", 0, false); // Enter после слова «первый»: «первый» — 12 байтов
        assert_eq!((end, doc.paras.len(), doc.text(0), doc.text(1)), (pos(1, 0), 2, "первый", " второй"));
        assert_eq!(doc.paras[0].shape, doc.paras[1].shape); // обе половины — по центру
        doc.reshape(1, 1, |shape| ParaStyle { align: Align::Right, ..shape });
        doc.remove(pos(0, 12), pos(1, 0)); // стёрли границу: склеенный абзац берёт свойства второго
        assert_eq!(doc.text(0), "первый второй");
        assert_eq!(doc.shapes.get(doc.paras[0].shape).align, Align::Right);
        doc.undo();
        doc.undo();
        doc.undo();
        assert_eq!(shot(&doc), before);
    }
    #[test]
    fn styles_split_and_merge() {
        let mut doc = Doc::from_plain("abcdef".into());
        doc.restyle(pos(0, 2), pos(0, 4), bold);
        assert_eq!(doc.runs(0).iter().map(|run| (run.len, run.style)).collect::<Vec<_>>(), [(2, 0), (2, 1), (2, 0)]);
        assert_eq!((doc.style_at(pos(0, 2)), doc.style_at(pos(0, 3)), doc.style_at(pos(0, 4)), doc.style_at(pos(0, 5))), (0, 1, 1, 0));
        doc.restyle(pos(0, 0), pos(0, 6), bold); // теперь жирное всё: куски склеились в один
        assert_eq!(doc.runs(0), [Run { len: 6, style: 1, object: 0 }]);
        doc.undo();
        doc.undo();
        assert_eq!(doc.runs(0), [Run { len: 6, style: 0, object: 0 }]);
        assert_eq!(doc.paras[0].runs.len(), 0); // снова без списка кусков
    }
    #[test]
    fn delete_across_paragraphs_and_back() {
        let mut doc = Doc::from_plain("раз два\nтри\nчетыре пять".into());
        doc.restyle(pos(0, 7), pos(2, 12), bold); // «два», весь второй абзац и «четыре» — жирные
        doc.reshape(1, 1, |shape| ParaStyle { left: 720, ..shape });
        let before = shot(&doc);
        let copied = doc.copy(pos(0, 7), pos(2, 12));
        doc.remove(pos(0, 7), pos(2, 12));
        assert_eq!((doc.paras.len(), doc.text(0)), (1, "раз  пять"));
        assert_eq!(doc.undo(), Some(pos(2, 12)));
        assert_eq!(shot(&doc), before);
        doc.redo();
        assert_eq!(doc.text(0), "раз  пять");
        // То же самое, вставленное из буфера обмена, даёт прежний документ.
        doc.paste(pos(0, 7), copied.clone());
        assert_eq!(shot(&doc), before);
        assert_eq!(copied.plain(), "два\nтри\nчетыре");
    }
    #[test]
    fn many_edits_all_undone() {
        // Случайные правки, потом отмена всех: документ обязан вернуться к началу, а потом — к концу.
        let mut doc = Doc::from_plain("Съешь же ещё\nэтих мягких\nфранцузских булок".into());
        let start = shot(&doc);
        let mut seed = 12345u32;
        let mut next = |limit: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 8) as usize % limit.max(1)
        };
        let place = |doc: &Doc, para: usize, wish: usize| {
            let text = doc.text(para);
            let mut at = wish.min(text.len());
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            Pos { para, at }
        };
        for _ in 0..300 {
            let para = next(doc.paras.len());
            let from = place(&doc, para, next(40));
            let last = (para + next(2)).min(doc.paras.len() - 1);
            let to = place(&doc, last, next(40)).max(from);
            match next(5) {
                0 => {
                    doc.insert(from, ["я", "word ", "\n", "ё\nж"][next(4)], next(2) as u16, false);
                }
                1 => {
                    doc.remove(from, to);
                }
                2 => doc.restyle(from, to, bold),
                3 => doc.reshape(para, last, |shape| ParaStyle { before: 120, ..shape }),
                _ => {
                    let piece = doc.copy(from, to);
                    doc.paste(to, piece);
                }
            }
            for para in 0..doc.paras.len() {
                assert_eq!(doc.runs(para).iter().map(|run| run.len as usize).sum::<usize>(), doc.text(para).len());
            }
        }
        let finish = shot(&doc);
        while doc.undo().is_some() {}
        assert_eq!(shot(&doc), start);
        while doc.redo().is_some() {}
        assert_eq!(shot(&doc), finish);
    }
    #[test]
    fn fonts_of_the_document() {
        let mut doc = Doc::from_plain("раз два\n\nтри".into());
        assert_eq!(doc.used_fonts(), ["Liberation Serif"]);
        let serif = doc.font("PT Serif");
        assert_eq!((doc.font("pt serif"), doc.fonts.len()), (serif, 2)); // та же гарнитура, и имя осталось каким было
        assert_eq!(doc.used_fonts(), ["Liberation Serif"]); // выбрали, но ещё ничего ею не написали
        doc.restyle(pos(0, 0), pos(0, 6), |look| CharStyle { font: serif, ..look });
        assert_eq!(doc.used_fonts(), ["Liberation Serif", "PT Serif"]);
        doc.undo();
        assert_eq!(doc.used_fonts(), ["Liberation Serif"]);
    }
}
