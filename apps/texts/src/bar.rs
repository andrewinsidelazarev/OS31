//! Столбец команд слева и плашка сведений справа внизу.
//!
//! Размеры и краски см. в `design/export/office_texts.h`. Расчёт, почему
//! столбец сбоку, а не строка сверху, — `docs/INTERFACE.md`.
//!
//! СЕТКА. Пять ячеек в ряду, каждая 30 точек, просвет 2. Ряды идут группами; между рядами группы 6 точек, перед группой —
//! её название между двумя чёрточками. Высота ячейки подобрана так, что 12 рядов занимают весь экран точно.
//!
//! ЧАСТИ. Столбец рисуется по частям: шапка, названия, каждая кнопка. Часть помнит, какими шагами её нарисовали в
//! прошлый раз; изменилась — рисуется заново она одна. Поэтому загоревшаяся кнопка «Жирный» стоит сотен байтов, а не
//! всего столбца.
//!
//! ПОВЕРХ ТЕКСТА. При крупном масштабе лист занимает всё окно, и столбцу некуда встать, кроме как на строки. Тогда он
//! полупрозрачный: видно, что под ним текст, а не пустое место. Подложка — один прямоугольник, который экран смешивает с уже
//! нарисованным листом. Отсюда правило: положить её на одно место дважды нельзя, она стала бы вдвое темнее. Поэтому перед каждой
//! переменой сюда сначала возвращаются точки листа (`changed` говорит — куда), а потом `lay` рисует столбец заново, но
//! только внутри этого места.
use crate::icons as own;
use os::{
    alloc::{format, string::String, vec::Vec},
    icons::{self, Icon},
    screen::*,
    words::Words,
};

pub const WIDE: i32 = 176;
const PAD: i32 = 9;
const STEP: i32 = 32;
const HEAD: i32 = 62;
/// Место круглой кнопки: когда столбец спрятан, под ней стол.
const CORNER: Rect = Rect::new(8, 8, 38, 38);
/// Круглая кнопка программы: середина, радиус и размер значка.
const ROUND: (i32, i32, i32, i32) = (27, 27, 18, 22);
/// То же у простого текста, пока столбец спрятан: кнопка меньше, чтобы уместиться в поле слева от строк.
const LOW_CORNER: Rect = Rect::new(0, 2, 24, 24);
const LOW_ROUND: (i32, i32, i32, i32) = (12, 14, 11, 14);

/// Что делает кнопка.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Pin,
    Close,
    New,
    Open,
    Save,
    SaveAs,
    Page,
    Undo,
    Redo,
    Find,
    Keys,
    Style,
    Font,
    Size,
    Bold,
    Italic,
    Underline,
    Strike,
    Clear,
    Super,
    Sub,
    Ink,
    Marker,
    Left,
    Center,
    Right,
    Justify,
    Para,
    Bullets,
    Numbers,
    Outdent,
    Indent,
    Spacing,
    Picture,
    Table,
    Break,
    Link,
    Sign,
    Smaller,
    Zoom,
    Bigger,
    Gaps,
    Ruler,
    Marks,
    Theme,
    Window,
    /// Простой текст: перенос строк, их номера, ширина табуляции, кодировка файла, концы его строк.
    Wrap,
    Lines,
    Tabs,
    Codec,
    Ends,
}
use Act::*;

/// Как выглядит кнопка сейчас.
#[derive(Clone, Copy, PartialEq)]
pub enum Face {
    Plain,
    /// Включена: курсор в жирном тексте — горит «Жирный».
    On,
    /// Из неё выпал список.
    Open,
    /// Не работает; ключ слов, которые объясняют почему.
    Off(&'static str),
}

/// Кнопка: действие, значок, слова подсказки, клавиши.
struct Button {
    act: Act,
    icon: Icon,
    tip: &'static str,
    keys: &'static str,
}
const fn button(act: Act, icon: Icon, tip: &'static str, keys: &'static str) -> Button {
    Button { act, icon, tip, keys }
}
/// Ряд. `head` — название группы, которая с него начинается.
struct Row {
    head: Option<&'static str>,
    cells: &'static [Button],
    /// Ряд — список во всю ширину (стиль, шрифт, размер), масштаб (кнопка, поле в три ячейки, кнопка), галочка со словами
    /// или две кнопки со словами.
    kind: Kind,
}
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Cells,
    Field,
    Zoom,
    Check,
    Half,
}
static ROWS: [Row; 12] = [
    Row {
        head: None,
        kind: Kind::Cells,
        cells: &[
            button(New, icons::FILE, "tip.new", "Ctrl+N"),
            button(Open, icons::FOLDER, "tip.open", "Ctrl+O"),
            button(Save, icons::FLOPPY, "tip.save", "Ctrl+S"),
            button(SaveAs, icons::RENAME, "tip.saveas", "Ctrl+Shift+S"),
            button(Page, icons::GEAR, "tip.page", "Alt+P"),
        ],
    },
    Row {
        head: None,
        kind: Kind::Cells,
        cells: &[
            button(Undo, own::UNDO, "tip.undo", "Ctrl+Z"),
            button(Redo, own::REDO, "tip.redo", "Ctrl+Y"),
            button(Find, icons::SEARCH, "tip.find", "Ctrl+F"),
            button(Keys, icons::KEYBOARD, "tip.keys", "F1"),
        ],
    },
    Row { head: Some("head.text"), kind: Kind::Field, cells: &[button(Style, icons::DOWN, "tip.style", "Ctrl+Shift+A")] },
    Row { head: None, kind: Kind::Field, cells: &[button(Font, icons::DOWN, "tip.font", "Ctrl+Shift+F")] },
    Row { head: None, kind: Kind::Field, cells: &[button(Size, icons::DOWN, "tip.size", "Ctrl+Shift+P")] },
    Row {
        head: None,
        kind: Kind::Cells,
        cells: &[
            button(Bold, own::BOLD, "tip.bold", "Ctrl+B"),
            button(Italic, own::ITALIC, "tip.italic", "Ctrl+I"),
            button(Underline, own::UNDERLINE, "tip.underline", "Ctrl+U"),
            button(Strike, own::STRIKE, "tip.strike", "Ctrl+Shift+X"),
            button(Clear, own::CLEAR_FORMAT, "tip.clear", "Ctrl+M"),
        ],
    },
    Row {
        head: None,
        kind: Kind::Cells,
        cells: &[
            button(Super, own::SUPERSCRIPT, "tip.super", "Ctrl+."),
            button(Sub, own::SUBSCRIPT, "tip.sub", "Ctrl+,"),
            button(Ink, own::INK_COLOR, "tip.ink", "Ctrl+Shift+C"),
            button(Marker, own::MARKER, "tip.marker", "Ctrl+Shift+M"),
        ],
    },
    Row {
        head: Some("head.para"),
        kind: Kind::Cells,
        cells: &[
            button(Left, own::ALIGN_LEFT, "tip.left", "Ctrl+L"),
            button(Center, own::ALIGN_CENTER, "tip.center", "Ctrl+E"),
            button(Right, own::ALIGN_RIGHT, "tip.right", "Ctrl+R"),
            button(Justify, own::ALIGN_JUSTIFY, "tip.justify", "Ctrl+J"),
            button(Para, icons::TUNE, "tip.para", "Alt+A"),
        ],
    },
    Row {
        head: None,
        kind: Kind::Cells,
        cells: &[
            button(Bullets, icons::LIST, "tip.bullets", "Ctrl+Shift+7"),
            button(Numbers, own::NUMBERED, "tip.numbers", "Ctrl+Shift+9"),
            button(Outdent, own::OUTDENT, "tip.outdent", "Ctrl+["),
            button(Indent, own::INDENT, "tip.indent", "Ctrl+]"),
            button(Spacing, own::SPACING, "tip.spacing", "Ctrl+Shift+D"),
        ],
    },
    Row {
        head: Some("head.insert"),
        kind: Kind::Cells,
        cells: &[
            button(Picture, icons::PICTURE, "tip.picture", "Alt+I"),
            button(Table, own::TABLE, "tip.table", "Alt+T"),
            button(Break, own::PAGE_BREAK, "tip.break", "Ctrl+Enter"),
            button(Link, own::LINK, "tip.link", "Ctrl+K"),
            button(Sign, own::SYMBOL, "tip.sign", "Alt+S"),
        ],
    },
    Row {
        head: Some("head.view"),
        kind: Kind::Zoom,
        cells: &[
            // Минуса и плюса среди значков нет: они рисуются полосками.
            button(Smaller, &[], "tip.smaller", "Ctrl+−"),
            button(Zoom, icons::DOWN, "tip.zoom", "Alt+Z"),
            button(Bigger, &[], "tip.bigger", "Ctrl++"),
        ],
    },
    Row {
        head: None,
        kind: Kind::Cells,
        cells: &[
            button(Gaps, own::PAGE_GAP, "tip.gaps", "Alt+G"),
            button(Ruler, own::RULER, "tip.ruler", "Alt+R"),
            button(Marks, own::PILCROW, "tip.marks", "Ctrl+Shift+8"),
            button(Theme, own::THEME, "tip.theme", "Alt+D"),
            button(Window, icons::WINDOW, "tip.window", "F11"),
        ],
    },
];
/// Столбец простого текста: оформления нет, зато есть то, как смотреть на строки и как записан файл.
static PLAIN: [Row; 10] = [
    Row {
        head: None,
        kind: Kind::Cells,
        cells: &[
            button(New, icons::FILE, "tip.new", "Ctrl+N"),
            button(Open, icons::FOLDER, "tip.open", "Ctrl+O"),
            button(Save, icons::FLOPPY, "tip.save", "Ctrl+S"),
            button(SaveAs, icons::RENAME, "tip.saveas", "Ctrl+Shift+S"),
        ],
    },
    Row {
        head: None,
        kind: Kind::Cells,
        cells: &[
            button(Undo, own::UNDO, "tip.undo", "Ctrl+Z"),
            button(Redo, own::REDO, "tip.redo", "Ctrl+Y"),
            button(Find, icons::SEARCH, "tip.find", "Ctrl+F"),
            button(Keys, icons::KEYBOARD, "tip.keys", "F1"),
        ],
    },
    Row {
        head: Some("head.cell"),
        kind: Kind::Zoom,
        cells: &[
            button(Smaller, &[], "tip.smaller", "Ctrl+−"),
            button(Zoom, icons::DOWN, "tip.cell", "Alt+Z"),
            button(Bigger, &[], "tip.bigger", "Ctrl++"),
        ],
    },
    Row { head: None, kind: Kind::Field, cells: &[button(Font, icons::DOWN, "tip.font", "Ctrl+Shift+F")] },
    Row { head: Some("head.view"), kind: Kind::Check, cells: &[button(Wrap, &[], "tip.wrap", "Alt+W")] },
    Row { head: None, kind: Kind::Check, cells: &[button(Lines, &[], "tip.lines", "Alt+N")] },
    Row { head: None, kind: Kind::Field, cells: &[button(Tabs, icons::DOWN, "tip.tabs", "Alt+T")] },
    Row {
        head: None,
        kind: Kind::Half,
        cells: &[button(Theme, own::THEME, "tip.theme", "Alt+D"), button(Window, icons::WINDOW, "tip.window", "F11")],
    },
    Row { head: Some("head.file"), kind: Kind::Field, cells: &[button(Codec, icons::DOWN, "tip.codec.open", "Alt+E")] },
    Row { head: None, kind: Kind::Field, cells: &[button(Ends, icons::DOWN, "tip.ends", "Alt+L")] },
];
fn rows(plain: bool) -> &'static [Row] {
    if plain { &PLAIN } else { &ROWS }
}

/// Краски столбца сверх общих цветов темы.
struct Paint {
    back: u32,
    face: u32,
    on: u32,
    off: u32,
    round: u32,
    ring: u32,
    desk: u32,
    /// Столбец поверх текста: насколько плотна его подложка и насколько темна тень у края, 0–255.
    veil: u32,
    shadow: i32,
}
static NIGHT: Paint = Paint { back: 0x202536, face: 0x2C3346, on: 0x433E70, off: 0x1A1F2F, round: 0x464F6E, ring: 0x938DC5, desk: 0x10131E, veil: 230, shadow: 112 };
static DAY: Paint = Paint { back: 0xF6F7FC, face: 0xE9EDF7, on: 0xDDDBFF, off: 0xEEF1F9, round: 0xD6D5F9, ring: 0x8075D3, desk: 0xDCE2EF, veil: 224, shadow: 52 };
/// Ширина тени у края столбца, который лежит поверх текста, — и вся ширина вместе с ней.
const SHADE: i32 = 10;
pub const SPAN: i32 = WIDE + SHADE;
fn paint(look: &Look) -> &'static Paint {
    if look.light { &DAY } else { &NIGHT }
}
/// Смесь двух цветов: `part` из 255 — доля верхнего.
fn mix(under: u32, over: u32, part: u32) -> u32 {
    let one = |shift: u32| ((under >> shift & 255) * (255 - part) + (over >> shift & 255) * part) / 255 << shift;
    one(16) | one(8) | one(0)
}

/// Что столбец показывает: всё, от чего зависит его вид.
pub struct Facts<'a> {
    pub name: &'a str,
    pub changed: bool,
    pub style: &'a str,
    pub font: &'a str,
    pub size: String,
    pub zoom: u32,
    pub ink: u32,
    pub marker: u32,
    /// Вид каждой кнопки.
    pub faces: Vec<(Act, Face)>,
    /// Простой текст: точек на знак, шаг табуляции, кодировка и концы строк.
    pub cell: u32,
    pub tab: u32,
    pub codec: &'a str,
    pub ends: &'a str,
    /// Программа на весь экран: кнопка вернёт её в окно.
    pub full: bool,
}
impl Facts<'_> {
    fn face(&self, act: Act) -> Face {
        self.faces.iter().find(|(one, _)| *one == act).map_or(Face::Plain, |(_, face)| *face)
    }
}
/// Все кнопки столбца.
/// Команда для меню правой кнопки: имя значка, ключ слов и клавиши — те же, что у кнопки.
pub fn of(act: Act) -> (&'static str, &'static str, &'static str) {
    let icon = match act {
        Save => "floppy",
        Undo => "undo",
        Redo => "redo",
        Bold => "bold",
        Italic => "italic",
        Underline => "underline",
        Strike => "strike",
        Super => "superscript",
        Sub => "subscript",
        Clear => "clear_format",
        Font => "letters",
        Size => "level",
        Left => "align_left",
        Center => "align_center",
        Right => "align_right",
        Justify => "align_justify",
        Outdent => "outdent",
        Indent => "indent",
        Break => "page_break",
        Table => "table",
        Wrap => "align_left",
        Lines => "numbered",
        _ => "more",
    };
    ROWS.iter().chain(&PLAIN).flat_map(|row| row.cells).find(|one| one.act == act).map_or((icon, "", ""), |one| (icon, one.tip, one.keys))
}
/// Какая кнопка нажимается клавишами Alt и этой буквой.
pub fn by_letter(plain: bool, letter: char) -> Option<Act> {
    let keys = |one: &&Button| one.keys.strip_prefix("Alt+").is_some_and(|rest| rest.chars().eq([letter]));
    rows(plain).iter().flat_map(|row| row.cells).find(keys).map(|one| one.act)
}
pub fn acts(plain: bool) -> impl Iterator<Item = Act> {
    rows(plain).iter().flat_map(|row| row.cells).map(|one| one.act)
}

#[derive(Clone, Copy, PartialEq)]
pub enum State {
    Hidden,
    Shown,
    Pinned,
}
/// Нарисованная часть: место и шаги.
struct Part {
    at: Rect,
    steps: Steps,
}
pub struct Bar {
    pub state: State,
    /// Открыт простой текст: ряды у столбца другие.
    pub plain: bool,
    /// Столбец лежит поверх текста: он полупрозрачный и не закрепляется.
    pub over: bool,
    /// Под круглой кнопкой — бумага, а не стол.
    pub inked: bool,
    /// Под круглой кнопкой курсор: пока он там, кнопки нет — она закрыла бы место, где пишут.
    pub away: bool,
    /// Окно на весь экран: в рамке ячейки ниже.
    pub high: i32,
    drawn: Vec<Part>,
    shown_tip: Option<Part>,
    pub hover: Option<Act>,
    /// Кнопка, до которой дошли клавишами.
    pub focus: Option<Act>,
    /// Подсказка: у какой кнопки она показана.
    pub tip: Option<Act>,
}

impl Bar {
    pub fn new() -> Bar {
        Bar { state: State::Shown, plain: false, over: false, inked: false, away: false, high: 720, drawn: Vec::new(), shown_tip: None, hover: None, focus: None, tip: None }
    }
    pub fn visible(&self) -> bool {
        self.state != State::Hidden
    }
    /// Сквозь столбец — или сквозь круглую кнопку, когда он спрятан, — виден лист.
    pub fn sheer(&self) -> bool {
        if self.visible() { self.over } else { self.inked }
    }
    /// Место, где под столбцом нужен лист: сам столбец с тенью или одна круглая кнопка.
    pub fn area(&self) -> Rect {
        if self.visible() { Rect::new(0, 0, SPAN, self.high) } else { self.corner() }
    }
    /// Место круглой кнопки, когда столбец спрятан.
    pub fn corner(&self) -> Rect {
        if self.plain { LOW_CORNER } else { CORNER }
    }
    fn round(&self) -> (i32, i32, i32, i32) {
        if self.plain && !self.visible() { LOW_ROUND } else { ROUND }
    }
    /// Закрепить нельзя: столбец закрыл бы начало каждой строки. Простой текст от закреплённого столбца отодвигается сам.
    pub fn loose(&self) -> bool {
        self.over && !self.plain
    }
    /// Нарисованное пропало или закрыто: в следующий раз рисовать всё.
    pub fn forget(&mut self) {
        self.drawn.clear();
        self.shown_tip = None;
    }
    /// Высота ячейки и названия группы. Ряды и названия вместе занимают всю высоту окна.
    fn cell(&self) -> (i32, i32) {
        let cell = match self.high {
            720.. => 38,
            684.. => 36,
            648.. => 34,
            628.. => 30,
            592.. => 28,
            _ => 26,
        };
        let rows = rows(self.plain);
        let (count, heads) = (rows.len() as i32, rows.iter().filter(|row| row.head.is_some()).count() as i32);
        // Между рядами 6 точек, кроме тех мест, где стоит название: там промежуток — оно само.
        (cell, (self.high - HEAD - count * cell - (count - 1 - heads) * 6 - 8) / heads)
    }
    /// Место каждой кнопки и названия группы.
    fn places(&self) -> (Vec<(&'static Button, Rect, Kind)>, Vec<(&'static str, Rect)>) {
        let (cell, title) = self.cell();
        let (mut buttons, mut heads, mut y) = (Vec::new(), Vec::new(), HEAD);
        for (number, row) in rows(self.plain).iter().enumerate() {
            if let Some(head) = row.head {
                heads.push((head, Rect::new(PAD, y, 5 * STEP - 2, title)));
                y += title;
            } else if number > 0 {
                y += 6;
            }
            for (at, one) in row.cells.iter().enumerate() {
                let (from, count) = match row.kind {
                    Kind::Cells => (at as i32, 1),
                    Kind::Field | Kind::Check | Kind::Half => (0, 5),
                    Kind::Zoom => ([0, 1, 4][at], if at == 1 { 3 } else { 1 }),
                };
                let mut place = Rect::new(PAD + from * STEP, y, count * STEP - 2, cell);
                if row.kind == Kind::Half {
                    let wide = (place.w - 2) / 2;
                    place = Rect::new(place.x + at as i32 * (wide + 2), y, wide, cell);
                }
                buttons.push((one, place, row.kind));
            }
            y += cell;
        }
        (buttons, heads)
    }
    /// Где стоит эта кнопка: рядом с ней открывается её список.
    pub fn place(&self, act: Act) -> Rect {
        self.places().0.into_iter().find(|(one, ..)| one.act == act).map_or(Rect::new(0, 0, WIDE, 0), |(_, at, _)| at)
    }
    /// На что указывает мышь.
    pub fn under(&self, x: i32, y: i32) -> Option<Act> {
        let round = self.round();
        let (dx, dy) = (x - round.0, y - round.1);
        if dx * dx + dy * dy <= round.2 * round.2 && (self.visible() || !self.away) {
            return Some(Pin);
        }
        if !self.visible() || x >= WIDE {
            return None;
        }
        if CLOSE.has(x, y) {
            return Some(Close);
        }
        self.places().0.into_iter().find(|(_, at, _)| at.has(x, y)).map(|(one, ..)| one.act)
    }
    /// Соседняя кнопка в эту сторону: стрелками ходят по рядам, как по клеткам.
    pub fn beside(&self, from: Option<Act>, dx: i32, dy: i32) -> Option<Act> {
        let all = self.places().0;
        let Some((_, here, _)) = all.iter().find(|(one, ..)| Some(one.act) == from) else { return all.first().map(|(one, ..)| one.act) };
        let middle = |at: &Rect| (at.x + at.w / 2, at.y + at.h / 2);
        let (x, y) = middle(here);
        all.iter()
            .filter(|(_, at, _)| if dy == 0 { at.y == here.y && (at.x - here.x) * dx > 0 } else { (at.y - here.y) * dy > 0 })
            .min_by_key(|(_, at, _)| {
                let (to_x, to_y) = middle(at);
                (to_y - y).abs() * 1000 + (to_x - x).abs()
            })
            .map(|(one, ..)| one.act)
    }

    /// Собрать части и подсказку. Без фона — если фоном им служит лист.
    fn compose(&self, screen: &Screen, look: &'static Look, words: &Words, facts: &Facts) -> (Vec<Part>, Option<Part>) {
        let (shade, sheer) = (paint(look), self.sheer());
        let ground = |to: &mut Steps, at: Rect, color: u32| {
            if !sheer {
                to.fill(at, color);
            }
        };
        let mut parts: Vec<Part> = Vec::new();
        let mut add = |at: Rect, work: &dyn Fn(&mut Steps)| {
            let mut steps = Steps::new();
            work(&mut steps);
            parts.push(Part { at, steps });
        };
        // Круглая кнопка программы. Спрятан столбец — она полупрозрачна: смешиваем её краски со столом сами.
        let hidden = !self.visible();
        let part = match (hidden, self.hover == Some(Pin)) {
            (false, _) => 255,
            (true, true) => 220,
            // Над строками кнопка плотнее, чем над пустым столом: иначе буквы под ней мешали бы её узнать.
            (true, false) if sheer => 196,
            (true, false) => 112,
        };
        let under = if hidden { shade.desk } else { shade.back };
        let (place, round) = (if hidden { self.corner() } else { CORNER }, self.round());
        add(place, &|to| {
            if hidden && self.away {
                return;
            }
            ground(to, place, under);
            let circle = place.inside(1);
            if hidden && sheer {
                to.shape(circle, part << 24 | shade.round, round.2, 0, 0);
                to.border(circle, shade.ring, round.2);
                return to.icon(own::TEXTS, round.0 - round.3 / 2, round.1 - round.3 / 2, round.3, look, None);
            }
            to.round(circle, mix(under, shade.round, part), round.2);
            to.border(circle, mix(under, shade.ring, part), round.2);
            if self.state == State::Pinned {
                to.border(circle.inside(1), look.accent, round.2 - 1);
            }
            let tint = (part < 255).then(|| mix(shade.round, look.accent, part));
            to.icon(own::TEXTS, round.0 - round.3 / 2, round.1 - round.3 / 2, round.3, look, tint);
        });
        if hidden {
            return (parts, None);
        }
        // Шапка: имя документа, его состояние, крестик.
        let title = Rect::new(47, 0, WIDE - 48, HEAD);
        add(title, &|to| {
            ground(to, title, shade.back);
            let name = screen.fit_file(SMALL, facts.name, CLOSE.x - 4 - 51);
            to.text(SMALL, 51, 18 - screen.line(SMALL) / 2, &name, look.ink);
            let (key, color, icon) = if facts.changed { ("state.changed", look.yellow, icons::RENAME) } else { ("state.saved", look.green, icons::TICK) };
            to.icon(icon, 51, 42 - 8, 16, look, Some(color));
            to.text(SMALL, 51 + 20, 42 - screen.line(SMALL) / 2, words.say(key), color);
            let hot = self.hover == Some(Close);
            to.round(CLOSE, if hot { look.red } else { shade.face }, 8);
            to.icon(icons::CLOSE, CLOSE.x + 6, CLOSE.y + 5, 18, look, Some(if hot { shade.back } else { look.ink }));
        });
        let (buttons, heads) = self.places();
        for (key, at) in heads {
            add(at, &|to| {
                ground(to, at, shade.back);
                let (text, y) = (words.say(key), at.y + at.h / 2);
                let wide = screen.width(SMALL, text);
                let x = at.x + (at.w - wide) / 2;
                to.fill(Rect::new(at.x, y, x - 8 - at.x, 1), look.line);
                to.fill(Rect::new(x + wide + 8, y, at.right() - x - wide - 8, 1), look.line);
                to.text(SMALL, x, y - screen.line(SMALL) / 2, text, look.dim);
            });
        }
        for (one, at, kind) in buttons {
            let face = facts.face(one.act);
            add(at, &|to| {
                ground(to, at, shade.back);
                self.button(to, screen, look, words, facts, (one, at, kind), face);
            });
        }
        // Черта у правого края: дальше начинается стол. Поверх текста её рисует `lay`, вместе с тенью.
        let edge = Rect::new(WIDE - 1, 0, 1, self.high);
        add(edge, &|to| ground(to, edge, look.edge));
        let tip = self.tip_of(facts, words).map(|(text, keys, at)| {
            let (rows, place) = tip_place(screen, &text, &keys, at, self.high);
            let mut to = Steps::new();
            to.shape(place.moved(0, 2), 0x5C << 24 | look.shadow, 8, 0, 10);
            to.round(place, look.pop, 8);
            to.border(place, look.edge, 8);
            for (number, row) in rows.iter().enumerate() {
                let color = if number + 1 == rows.len() && !keys.is_empty() { look.accent } else { look.ink };
                let y = place.y + 9 + number as i32 * 18;
                to.text(SMALL, place.x + (place.w - screen.width(SMALL, row)) / 2, y, row, color);
            }
            Part { at: place, steps: to }
        });
        (parts, tip)
    }
    /// Нарисовать то, что изменилось. Для столбца, сквозь который виден лист, есть `changed` и `lay`.
    pub fn draw(&mut self, screen: &Screen, paper: &mut Paper, look: &'static Look, words: &Words, facts: &Facts) {
        let (parts, tip) = self.compose(screen, look, words, facts);
        let shade = paint(look);
        self.send(paper, parts, tip, if self.visible() { shade.back } else { shade.desk });
    }
    /// Места столбца, которые пора нарисовать заново: туда сначала должны вернуться точки листа. Собранное лежит в `drawn` и ждёт `lay`.
    pub fn changed(&mut self, screen: &Screen, look: &'static Look, words: &Words, facts: &Facts) -> Vec<Rect> {
        let (parts, tip) = self.compose(screen, look, words, facts);
        let mut places = Vec::new();
        if self.drawn.len() != parts.len() {
            places.push(self.area());
        } else {
            places.extend(parts.iter().zip(&self.drawn).filter(|(new, old)| new.at != old.at || new.steps.0 != old.steps.0).map(|(new, _)| new.at));
            let same = matches!((&self.shown_tip, &tip), (Some(old), Some(new)) if old.at == new.at && old.steps.0 == new.steps.0);
            if !same {
                places.extend(self.shown_tip.iter().chain(&tip).filter_map(|tip| around_tip(tip.at).cut(&self.area())));
            }
        }
        (self.drawn, self.shown_tip) = (parts, tip);
        places
    }
    /// Нарисовать столбец поверх листа внутри этих мест: лист под ними только что вернули.
    pub fn lay(&self, paper: &mut Paper, look: &'static Look, places: &[Rect]) {
        let shade = paint(look);
        // Места могут заходить друг на друга, а подложка ложится на каждую точку один раз: режем их на куски без общих точек.
        let mut pieces: Vec<Rect> = Vec::new();
        for place in places.iter().filter_map(|place| place.cut(&self.area())) {
            let mut rest = Vec::from([place]);
            for done in &pieces {
                rest = rest.iter().flat_map(|piece| piece.around(done).collect::<Vec<_>>()).collect();
            }
            pieces.extend(rest);
        }
        for piece in pieces {
            let mut steps = Steps::new();
            steps.clip(Some(piece));
            if self.visible() {
                steps.shape(Rect::new(0, 0, WIDE - 1, self.high), shade.veil << 24 | shade.back, 0, 0, 0);
                steps.fill(Rect::new(WIDE - 1, 0, 1, self.high), look.edge);
                for step in 0..SHADE {
                    let rest = SHADE - step;
                    let alpha = (shade.shadow * rest * rest + SHADE * SHADE / 2) / (SHADE * SHADE);
                    steps.shape(Rect::new(WIDE + step, 0, 1, self.high), (alpha as u32) << 24 | look.shadow, 0, 0, 0);
                }
            }
            self.drawn.iter().chain(&self.shown_tip).filter(|part| part.at.touches(&piece)).for_each(|part| steps.add(&part.steps));
            steps.clip(None);
            paper.room(steps.size());
            paper.add(&steps);
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn button(&self, to: &mut Steps, screen: &Screen, look: &'static Look, words: &Words, facts: &Facts, (one, at, kind): (&Button, Rect, Kind), face: Face) {
        let shade = paint(look);
        if matches!(kind, Kind::Check | Kind::Half) {
            return self.wordy(to, screen, look, words, facts, (one, at, kind), face == Face::On);
        }
        let off = matches!(face, Face::Off(_));
        let ink = match face {
            Face::On | Face::Open => look.accent,
            Face::Off(_) => look.muted,
            Face::Plain => look.ink,
        };
        let field = kind == Kind::Field || one.act == Zoom;
        let back = match face {
            Face::On | Face::Open => shade.on,
            Face::Off(_) => shade.off,
            Face::Plain if field => look.pop,
            Face::Plain => shade.face,
        };
        to.round(at, back, 8);
        let hot = self.hover == Some(one.act) && !off;
        if field || hot {
            to.border(at, if hot { look.accent } else { look.edge }, 8);
        }
        if self.focus == Some(one.act) || face == Face::Open {
            to.border(at, look.accent, 8);
            to.border(at.inside(1), look.accent, 7);
        }
        let (middle, y) = (at.x + at.w / 2, at.y + at.h / 2);
        // Поле со списком: значение и стрелка вместе стоят посередине.
        if field {
            let (font, gap) = match one.act {
                Zoom if !self.plain => (SMALL, 3),
                Ends => (SMALL, 5),
                _ if self.plain => (BODY, 5),
                _ => (BODY, 8),
            };
            let text = match one.act {
                Zoom if self.plain => format!("{}", facts.cell),
                Tabs => format!("{}   {}", words.say("plain.tab"), facts.tab),
                Codec => facts.codec.into(),
                Ends => format!("{}   {}", words.say("plain.ends"), facts.ends),
                Style => facts.style.into(),
                Font => facts.font.into(),
                // Число важнее слов: с длинным числом слова короче.
                Size => {
                    let room = at.w - 16 - gap - 12;
                    let row = |key: &str| format!("{}  {}", words.say(key), facts.size);
                    if screen.width(font, &row("size")) <= room { row("size") } else { row("size.short") }
                }
                _ => format!("{} %", facts.zoom),
            };
            let text = screen.fit(font, &text, at.w - 16 - gap - 12);
            let wide = screen.width(font, &text) + gap + 16;
            let x = middle - wide / 2;
            to.text(font, x, y - screen.line(font) / 2, &text, ink);
            return to.icon(one.icon, x + wide - 16, y - 8, 16, look, Some(if off { look.muted } else { look.dim }));
        }
        match one.act {
            Smaller | Bigger => {
                to.round(Rect::new(middle - 6, y - 1, 12, 2), ink, 1);
                if one.act == Bigger {
                    to.round(Rect::new(middle - 1, y - 6, 2, 12), ink, 1);
                }
            }
            // Под буквой и под маркером — полоска выбранного цвета.
            Ink | Marker => {
                let size = if at.h < 32 { 16 } else { 18 };
                to.icon(one.icon, middle - size / 2, y - size / 2 - 3, size, look, Some(ink));
                to.round(Rect::new(middle - 10, y + size / 2, 20, 3), if one.act == Ink { facts.ink } else { facts.marker }, 1);
            }
            _ => {
                let size = if at.h < 32 { 18 } else { 20 };
                // У папки и дискеты свои цвета: их не перекрашиваем, пока кнопка работает.
                let tint = (off || face == Face::On || !matches!(one.act, Open | Save)).then_some(ink);
                to.icon(one.icon, middle - size / 2, y - size / 2, size, look, tint);
            }
        }
    }
    /// Кнопка со словами: галочка — «Перенос строк» — или половина ряда — «Тема».
    #[allow(clippy::too_many_arguments)]
    fn wordy(&self, to: &mut Steps, screen: &Screen, look: &'static Look, words: &Words, facts: &Facts, (one, at, kind): (&Button, Rect, Kind), on: bool) {
        to.round(at, paint(look).face, 8);
        if self.focus == Some(one.act) {
            to.border(at, look.accent, 8);
            to.border(at.inside(1), look.accent, 7);
        } else if self.hover == Some(one.act) {
            to.border(at, look.accent, 8);
        }
        let y = at.y + at.h / 2;
        if kind == Kind::Check {
            let place = Rect::new(at.x + 9, y - 9, 18, 18);
            to.round(place, if on { look.accent } else { look.field }, 5);
            if on {
                to.icon(icons::TICK, place.x + 1, place.y + 1, 16, look, Some(look.pop));
            } else {
                to.border(place, look.edge, 5);
            }
            let text = words.say(if one.act == Wrap { "plain.wrap" } else { "plain.lines" });
            return to.text(BODY, at.x + 35, y - screen.line(BODY) / 2, &screen.fit(BODY, text, at.w - 40), look.ink);
        }
        let (icon, key) = match one.act {
            Window if facts.full => (icons::WINDOW, "plain.window"),
            Window => (icons::FULLSCREEN, "plain.full"),
            _ => (one.icon, "plain.theme"),
        };
        let text = screen.fit(SMALL, words.say(key), at.w - 18 - 5 - 6);
        let x = at.x + (at.w - 18 - 5 - screen.width(SMALL, &text)) / 2;
        to.icon(icon, x, y - 9, 18, look, Some(look.ink));
        to.text(SMALL, x + 18 + 5, y - screen.line(SMALL) / 2, &text, look.ink);
    }
    /// Слова подсказки, клавиши и кнопка, у которой ей стоять.
    fn tip_of(&self, facts: &Facts, words: &Words) -> Option<(String, String, Rect)> {
        let act = self.tip?;
        match act {
            Pin => {
                let key = if self.loose() { "pin.over" } else if self.state == State::Pinned { "tip.unpin" } else { "tip.pin" };
                Some((words.say(key).into(), String::new(), Rect::new(PAD, 9, 158, 38)))
            }
            Close => Some((words.say("tip.close").into(), "Alt+F4".into(), Rect::new(PAD, 0, 158, HEAD - 10))),
            _ => {
                let (one, at, _) = self.places().0.into_iter().find(|(one, ..)| one.act == act)?;
                let text = if let Face::Off(why) = facts.face(act) { format!("{}. {}", words.say(one.tip), words.say(why)) } else { words.say(one.tip).into() };
                Some((text, one.keys.into(), at))
            }
        }
    }
    /// Отправить на экран то, что изменилось. `tip` — подсказка: она лежит поверх кнопок, и когда появляется, уходит или
    /// под ней что-то меняется, всё это место рисуется заново — иначе её тень легла бы сама на себя.
    fn send(&mut self, paper: &mut Paper, parts: Vec<Part>, tip: Option<Part>, back: u32) {
        let fresh = self.drawn.len() != parts.len();
        let mut changed: Vec<bool> = parts.iter().enumerate().map(|(i, part)| fresh || self.drawn[i].at != part.at || self.drawn[i].steps.0 != part.steps.0).collect();
        let under = |tip: &Part| around_tip(tip.at);
        let same = match (&self.shown_tip, &tip) {
            (None, None) => true,
            (Some(old), Some(new)) => old.at == new.at && old.steps.0 == new.steps.0 && !parts.iter().zip(&changed).any(|(part, changed)| *changed && under(new).touches(&part.at)),
            _ => false,
        };
        let mut wiped = Vec::new();
        if fresh && self.visible() {
            wiped.push(Rect::new(0, 0, WIDE, self.high));
        } else if !same {
            wiped.extend(self.shown_tip.iter().chain(&tip).filter_map(|tip| under(tip).cut(&Rect::new(0, 0, WIDE, self.high))));
        }
        for place in &wiped {
            parts.iter().zip(&mut changed).for_each(|(part, changed)| *changed |= place.touches(&part.at));
        }
        // Всё это должно появиться на экране разом, одним вызовом.
        paper.room(parts.iter().chain(&tip).map(|part| part.steps.size()).sum::<usize>() + 64);
        wiped.iter().for_each(|place| paper.fill(*place, back));
        parts.iter().zip(&changed).filter(|(_, changed)| **changed).for_each(|(part, _)| paper.add(&part.steps));
        if let Some(tip) = tip.as_ref().filter(|_| !same || fresh) {
            paper.add(&tip.steps);
        }
        (self.drawn, self.shown_tip) = (parts, tip);
    }
}
const CLOSE: Rect = Rect::new(137, 4, 30, 28);
/// Подсказка вместе с тенью.
fn around_tip(at: Rect) -> Rect {
    Rect::new(at.x - 10, at.y - 8, at.w + 20, at.h + 22)
}

/// Разбить подсказку на строки по словам и найти ей место: под кнопкой, а если внизу не хватает — над ней.
fn tip_place(screen: &Screen, text: &str, keys: &str, at: Rect, high: i32) -> (Vec<String>, Rect) {
    let mut rows: Vec<String> = Vec::new();
    for word in text.split(' ') {
        match rows.last_mut() {
            Some(row) if screen.width(SMALL, row) + 5 + screen.width(SMALL, word) <= 140 => {
                row.push(' ');
                row.push_str(word);
            }
            _ => rows.push(word.into()),
        }
    }
    if !keys.is_empty() {
        rows.push(keys.into());
    }
    let tall = 18 + rows.len() as i32 * 18;
    let below = at.bottom() + 10;
    let y = if below + tall + 10 <= high { below } else { at.y - 10 - tall };
    (rows, Rect::new(PAD, y, 158, tall))
}

/// Первая подсказка: где искать команды, когда столбец спрятался. Стоит под круглой кнопкой, в поле слева от листа.
pub const FIRST: Rect = Rect::new(PAD, 56, 158, 90);
pub fn first(screen: &Screen, to: &mut Steps, look: &'static Look, words: &Words) {
    to.round(FIRST, look.pop, 9);
    to.border(FIRST, look.edge, 9);
    let (mut rows, _) = tip_place(screen, words.say("tip.first"), "", FIRST, 0);
    rows.push(words.say("tip.first.key").into());
    let top = FIRST.y + (FIRST.h - rows.len() as i32 * 18) / 2;
    for (number, row) in rows.iter().enumerate() {
        let color = if number + 1 == rows.len() { look.accent } else { look.ink };
        to.text(SMALL, FIRST.x + (FIRST.w - screen.width(SMALL, row)) / 2, top + number as i32 * 18, row, color);
    }
}
