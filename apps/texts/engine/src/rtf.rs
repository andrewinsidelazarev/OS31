//! RTF: чтение и запись.
//!
//! КАК УСТРОЕН RTF. Это обычный текст, в котором команды начинаются с обратной черты: `\b` — дальше жирно, `\fs24` — размер
//! 24 полупункта, `\par` — конец абзаца. Фигурные скобки — ГРУППЫ: всё, что изменили внутри, за закрывающей скобкой
//! забывается. Поэтому читатель держит СОСТОЯНИЕ (каким шрифтом пишем, какой у абзаца отступ) и стопку таких состояний:
//! открылась скобка — положили копию, закрылась — достали прежнее.
//!
//! НАЗНАЧЕНИЕ ГРУППЫ. Не всякая группа — текст документа: в одной лежит таблица шрифтов, в другой картинка, в третьей имя
//! автора. Куда идут буквы, говорит поле `to`. Команда `\*` в начале группы значит: «не знаешь следующую команду —
//! пропусти всю группу»; так новые программы не мешают старым.
//!
//! БУКВЫ. Русская буква записана одним из двух способов: `\'cf` — байт в кодировке шрифта (у каждого шрифта она своя,
//! `\fcharset`), или `\u1055?` — номер Unicode, а за ним запасной знак для программ, которые Unicode не знают. Сколько
//! запасных знаков пропустить, говорит `\uc`.
//!
//! ГДЕ ЧТО ЛЕЖИТ. Здесь — абзацы и буквы, в `rtf/table.rs` — таблицы, в `rtf/aside.rs` — колонтитулы, сноски и примечания, в
//! `rtf/shape.rs` — рисунки поверх листа и надписи, в `rtf/write.rs` — запись.
//!
//! Файл мог прийти откуда угодно, поэтому читатель не верит ничему: любое число ограничено, обрыв в любом месте не страшен.
use crate::codepages;
use crate::doc::{self, AUTO, Align, Builder, CharStyle, Count, Doc, Level, List, Object, ParaStyle};
use crate::rich::{self, Kind, Lost, Opened, Signs, Trouble};
use alloc::{format, string::String, vec, vec::Vec};

mod aside;
mod shape;
mod table;
mod write;
pub use write::write;

/// Глубже этого скобки не бывают ни в одном настоящем файле.
const DEEPEST: usize = 1000;
/// Больше отступа Word не разрешает: 22 дюйма.
const FAR: i32 = 31_680;

/// Куда идёт содержимое группы.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum To {
    Body,
    Skip,
    /// Фигура: команды называют её место, а имя и значение каждого свойства лежат в своих группах.
    Shape,
    PropName,
    PropValue,
    /// Примечание: его буквы, автор, номер, время и края слов, к которым оно относится.
    Remark,
    Author,
    RemarkOf,
    RemarkDate,
    RemarkStart,
    RemarkEnd,
    Fonts,
    Colors,
    Styles,
    Picture,
    /// Команда поля: `HYPERLINK "…"`.
    Field,
    /// Таблица списков → список → уровень → образец номера.
    Lists,
    List,
    Level,
    LevelText,
    /// Таблица «номер списка в тексте → список».
    Overrides,
    /// Список старого вида, прямо у абзаца; знак до номера и после.
    Pn,
    PnBefore,
    PnAfter,
}
/// Всё, что возвращается к прежнему за закрывающей скобкой.
#[derive(Clone, Copy)]
struct State {
    to: To,
    /// Куда шёл бы текст, если бы не пропуск: нужно паре «старый вариант — вариант Unicode» (`\upr`).
    under: To,
    look: CharStyle,
    shape: ParaStyle,
    /// Межстрочный интервал, как он записан: число и «это множитель».
    line: (i32, bool),
    /// Сколько запасных знаков идёт за `\u`.
    spare: u32,
    /// Кодировка байтов и, если шрифт — значки, какие.
    page: u16,
    signs: Option<Signs>,
    /// Скрытый или вычеркнутый текст.
    hidden: bool,
    link: u16,
    /// Номер списка из `\ls`.
    list: i32,
    /// Буква поднята (больше нуля) или опущена на столько полупунктов.
    lift: i32,
    /// В таблице ли абзац: 0 — нет, 1 — в таблице, 2 — в таблице, которая стоит в ячейке.
    nest: u8,
    /// Внутри `\nesttableprops`: описания рядов здесь — вложенной таблицы.
    props: bool,
    /// Идёт записанный в файле номер страницы: его пропускаем, свой ставит программа.
    counted: bool,
    /// Сколько фигур открыто.
    shp: u8,
}
struct Font {
    number: i32,
    name: String,
    page: Option<u16>,
    signs: Option<Signs>,
}
#[derive(Default)]
struct Picture {
    data: Vec<u8>,
    /// Первая половина байта, если вторая ещё не пришла.
    half: Option<u8>,
    dots: (i64, i64),
    goal: (i64, i64),
    scale: (i64, i64),
    metafile: bool,
}
/// Стиль абзаца: имя, вид букв и кодировка его шрифта.
struct Style {
    number: i32,
    named: u8,
    look: CharStyle,
    page: u16,
    signs: Option<Signs>,
}
/// Список из таблицы: его номер в файле и сам список.
struct Known {
    id: i32,
    list: List,
}
/// Строка второй таблицы: `\ls` в тексте → номер списка. `own` — счёт у него свой, `starts` — с каких чисел.
#[derive(Default)]
struct Override {
    ls: i32,
    id: i32,
    own: bool,
    starts: Vec<(usize, u32)>,
}
#[derive(Default)]
struct Pn {
    count: Option<Count>,
    before: String,
    after: String,
    start: u32,
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    build: Builder,
    now: State,
    stack: Vec<State>,
    /// Кодировка файла, если у шрифта своей нет.
    page: u16,
    fonts: Vec<Font>,
    first_font: i32,
    colors: Vec<u32>,
    color: Option<u32>,
    styles: Vec<Style>,
    /// Номер стиля, имя которого сейчас читается.
    style: i32,
    known: Vec<Known>,
    overrides: Vec<Override>,
    /// Списки, которые в тексте встретились: `\ls` → номер в документе плюс один.
    used: Vec<(i32, u16)>,
    pn: Pn,
    /// Буквы имени шрифта, стиля, команды поля, образца номера — смотря что читаем.
    name: String,
    picture: Picture,
    /// Буквы абзаца, ещё не отданные строителю, и их общее оформление.
    text: String,
    text_look: CharStyle,
    /// Следующий абзац начинает новый лист.
    break_page: bool,
    /// В этом абзаце был разрыв страницы, и после него ничего ещё не встретилось.
    torn: bool,
    /// Сколько отдельных текстов — сносок, надписей — открыто друг в друге. И место, в котором стоит нынешний.
    deep: u32,
    base: u32,
    /// Таблицы, которые сейчас читаются, от внешней к внутренней; описания их рядов; о какой линии идёт речь.
    tables: Vec<table::Table>,
    plans: Vec<table::Plan>,
    side: table::Side,
    shapes: Vec<shape::Shp>,
    /// Имя свойства фигуры: значение придёт следом.
    prop: String,
    /// Номер страницы, который ещё не поставлен: вид ему даст записанный в файле.
    counting: Option<Object>,
    /// Место сноски, которая читается, и вид её знака в тексте: он стоит перед самой сноской.
    note_home: u32,
    mark: Option<CharStyle>,
    /// Колонтитулы, которые уже есть: их буквы. И сколько разделов кончилось.
    heads: [Option<Vec<u8>>; 6],
    sections: u32,
    /// Примечания: номер в файле → номер в документе; какие открыты и набор из них; каким слова уже достались; какое ждёт слов.
    refs: Vec<(i32, u16)>,
    talks: Vec<u16>,
    talk: u16,
    had: Vec<u16>,
    lone: Option<u16>,
    /// Буквы примечания, его автор, номер и время.
    words: String,
    author: String,
    remark_of: (Option<i32>, String),
    /// Была команда `\*`.
    starred: bool,
    /// Сколько запасных знаков ещё пропустить.
    skip: u32,
    /// Первая половина знака, который не помещается в 16 битов.
    high: Option<u16>,
    lost: Lost,
}

/// Похоже ли это на RTF.
pub fn is(bytes: &[u8]) -> bool {
    bytes.starts_with(b"{\\rtf")
}
pub fn read(bytes: &[u8]) -> Result<Opened, Trouble> {
    if !is(bytes) {
        return Err(Trouble::Alien);
    }
    let now = State {
        to: To::Body,
        under: To::Body,
        look: CharStyle::PLAIN,
        shape: ParaStyle::PLAIN,
        line: (0, false),
        spare: 1,
        page: 1252,
        signs: None,
        hidden: false,
        link: 0,
        list: 0,
        lift: 0,
        nest: 0,
        props: false,
        counted: false,
        shp: 0,
    };
    let mut it = Reader {
        bytes,
        at: 0,
        build: Builder::new(),
        now,
        stack: Vec::new(),
        page: 1252,
        fonts: Vec::new(),
        first_font: 0,
        colors: Vec::new(),
        color: None,
        styles: Vec::new(),
        style: 0,
        known: Vec::new(),
        overrides: Vec::new(),
        used: Vec::new(),
        pn: Pn::default(),
        name: String::new(),
        picture: Picture::default(),
        text: String::new(),
        text_look: CharStyle::PLAIN,
        break_page: false,
        torn: false,
        deep: 0,
        base: 0,
        tables: Vec::new(),
        plans: Vec::new(),
        side: table::Side::None,
        shapes: Vec::new(),
        prop: String::new(),
        counting: None,
        note_home: 0,
        mark: None,
        heads: Default::default(),
        sections: 0,
        refs: Vec::new(),
        talks: Vec::new(),
        talk: 0,
        had: Vec::new(),
        lone: None,
        words: String::new(),
        author: String::new(),
        remark_of: (None, String::new()),
        starred: false,
        skip: 0,
        high: None,
        lost: Lost::default(),
    };
    it.run()?;
    // За последним абзацем текста нет — нет и абзаца: `\par` кончает строку, а не начинает новую.
    it.story_end();
    // Примечание, которому не досталось ни слова, показать негде.
    if it.had.len() < it.build.doc.remarks.len() {
        it.lost.add(Lost::COMMENTS);
    }
    Ok(Opened { doc: it.build.finish("Times New Roman"), lost: it.lost })
}

/// Байт кодировки → знак. `None` — такой кодировки программа не знает: китайской, японской, корейской, арабской.
fn letter(page: u16, byte: u8) -> Option<char> {
    if byte < 0x80 {
        return Some(byte as char);
    }
    let table = match page {
        1250 => &codepages::CP1250,
        1251 => &codepages::CP1251,
        1252 | 0 => &codepages::CP1252,
        1253 => &codepages::CP1253,
        1254 => &codepages::CP1254,
        1257 => &codepages::CP1257,
        437 => &codepages::CP437,
        850 => &codepages::CP850,
        852 => &codepages::CP852,
        866 => &codepages::CP866,
        20866 => &codepages::KOI8R,
        10000 => &codepages::MACROMAN,
        10007 => &codepages::MACCYR,
        _ => return None,
    };
    char::from_u32(u32::from(table[usize::from(byte) - 0x80]))
}
/// Кодировка по «набору знаков» шрифта. 0 и 1 — «как у всего файла».
fn page_of(charset: i32) -> Option<u16> {
    Some(match charset {
        77 => 10000,
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        238 => 1250,
        254 => 437,
        255 => 850,
        _ => return None,
    })
}

impl Reader<'_> {
    fn run(&mut self) -> Result<(), Trouble> {
        while let Some(&byte) = self.bytes.get(self.at) {
            self.at += 1;
            match byte {
                b'{' => {
                    if self.stack.len() >= DEEPEST {
                        return Err(Trouble::Broken);
                    }
                    self.skip = 0;
                    self.starred = false;
                    self.stack.push(self.now);
                }
                b'}' => {
                    if self.deep > 0 && self.stack.len() == 1 {
                        self.story_end(); // пока свойства последнего абзаца ещё помнятся
                    }
                    self.close();
                    if self.stack.is_empty() {
                        return Ok(()); // последняя скобка: дальше в файле ничего нашего нет
                    }
                }
                b'\\' => self.command(),
                b'\r' | b'\n' => {}
                _ if self.now.to == To::Picture => self.hex(byte),
                _ => self.byte(byte),
            }
        }
        self.lost.add(Lost::TAIL);
        while self.stack.len() > 1 {
            self.close();
        }
        if self.deep > 0 {
            self.story_end();
        }
        self.close();
        Ok(())
    }

    // ---- Разбор ----

    /// Обратная черта уже прочитана: дальше команда из букв с числом или один знак.
    fn command(&mut self) {
        let Some(&first) = self.bytes.get(self.at) else { return };
        if !first.is_ascii_alphabetic() {
            self.at += 1;
            return self.symbol(first);
        }
        let from = self.at;
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_alphabetic) && self.at - from < 32 {
            self.at += 1;
        }
        let name = &self.bytes[from..self.at];
        let minus = self.bytes.get(self.at) == Some(&b'-') && self.bytes.get(self.at + 1).is_some_and(u8::is_ascii_digit);
        self.at += usize::from(minus);
        let mut value: Option<i32> = None;
        while let Some(digit) = self.bytes.get(self.at).filter(|byte| byte.is_ascii_digit()) {
            value = Some(value.unwrap_or(0).saturating_mul(10).saturating_add(i32::from(digit - b'0')));
            self.at += 1;
        }
        let value = value.map(|value| if minus { -value } else { value });
        // Один пробел после команды — её конец, а не пробел текста.
        if self.bytes.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
        if name == b"bin" {
            // Дальше столько байтов без всякой записи: в них могут быть и скобки.
            let end = self.at.saturating_add(value.unwrap_or(0).max(0) as usize).min(self.bytes.len());
            if self.now.to == To::Picture {
                self.picture.data.extend_from_slice(&self.bytes[self.at..end]);
            }
            self.at = end;
            return;
        }
        if self.skip > 0 && name != b"u" {
            self.skip -= 1; // команда вместо запасного знака
            return;
        }
        let starred = core::mem::take(&mut self.starred);
        self.word(core::str::from_utf8(name).unwrap_or(""), value, starred);
    }
    fn symbol(&mut self, sign: u8) {
        if sign == b'\'' {
            let half = |at: usize| self.bytes.get(at).and_then(|byte| (*byte as char).to_digit(16));
            let byte = half(self.at).and_then(|high| Some((high << 4 | half(self.at + 1)?) as u8));
            self.at = (self.at + 2).min(self.bytes.len());
            if let Some(byte) = byte {
                self.byte(byte);
            }
            return;
        }
        if self.skip > 0 && sign != b'*' {
            self.skip -= 1;
            return;
        }
        match sign {
            b'*' => self.starred = true,
            b'\\' | b'{' | b'}' => self.sign(sign as char),
            b'~' => self.sign('\u{A0}'),
            b'-' => self.sign('\u{AD}'),
            b'_' => self.sign('\u{2011}'),
            b'\r' | b'\n' => self.word("par", None, false),
            b'\t' => self.sign('\t'),
            _ => {}
        }
    }
    /// Буква одним байтом: какая — решает кодировка.
    fn byte(&mut self, byte: u8) {
        if self.skip > 0 {
            self.skip -= 1;
            return;
        }
        // В образце номера байты меньше 32 — не знаки, а места для чисел.
        if byte < 0x20 && !matches!(self.now.to, To::LevelText) {
            if byte == b'\t' {
                self.sign('\t');
            }
            return;
        }
        if self.now.signs.is_some() {
            return self.sign(byte as char);
        }
        match letter(self.now.page, byte) {
            Some(sign) => self.sign(sign),
            None => {
                if self.now.to == To::Body {
                    self.lost.add(Lost::LETTERS);
                }
                self.sign('\u{FFFD}');
            }
        }
    }
    /// Готовый знак: в текст или в имя, смотря куда идёт группа.
    fn sign(&mut self, sign: char) {
        match self.now.to {
            To::Body => {
                if self.now.hidden {
                    return;
                }
                if self.now.counted {
                    // Первая буква записанного номера показывает, как он выглядит; сами буквы не нужны.
                    if let Some(object) = self.counting.take() {
                        self.put(object, self.now.look);
                    }
                    return;
                }
                self.settle();
                self.mark = None;
                let sign = self.now.signs.map_or(sign, |kind| rich::sign(kind, sign));
                let mut look = CharStyle { link: self.now.link, talk: self.talk, ..self.now.look };
                if self.now.lift != 0 {
                    // Поднятая буква у нас — верхний знак. Мельче он станет сам, поэтому размер берём у соседей.
                    look.marks = look.marks & !(doc::SUPER | doc::SUB) | if self.now.lift > 0 { doc::SUPER } else { doc::SUB };
                    look.size = look.size.max(self.stack.last().map_or(0, |state| state.look.size));
                }
                if look != self.text_look {
                    self.flush();
                    self.text_look = look;
                }
                self.text.push(sign);
            }
            To::Fonts => {
                if sign == ';' { self.font_ready() } else { self.name.push(sign) }
            }
            To::Styles => {
                if sign == ';' {
                    let named = rich::style(&core::mem::take(&mut self.name));
                    let State { look, page, signs, .. } = self.now;
                    self.styles.push(Style { number: self.style, named, look, page, signs });
                } else {
                    self.name.push(sign);
                }
            }
            To::Colors => {
                if sign == ';' {
                    let color = self.color.take().unwrap_or(AUTO); // пустое место — «цвет сам»
                    self.colors.push(color);
                }
            }
            To::Field | To::LevelText | To::PropName | To::PropValue | To::RemarkOf | To::RemarkDate | To::RemarkStart | To::RemarkEnd if self.name.len() < 8192 => self.name.push(sign),
            To::Remark => self.words.push(self.now.signs.map_or(sign, |kind| rich::sign(kind, sign))),
            To::Author => self.author.push(sign),
            To::PnBefore => self.pn.before.push(sign),
            To::PnAfter => self.pn.after.push(sign),
            _ => {}
        }
    }
    fn hex(&mut self, byte: u8) {
        let Some(digit) = (byte as char).to_digit(16) else { return };
        match self.picture.half.take() {
            Some(high) => self.picture.data.push(high << 4 | digit as u8),
            None => self.picture.half = Some(digit as u8),
        }
    }

    // ---- Группы ----

    /// Закрылась скобка: содержимое группы готово, состояние — прежнее.
    fn close(&mut self) {
        self.skip = 0;
        self.starred = false;
        let Some(before) = self.stack.pop() else { return };
        let ended = core::mem::replace(&mut self.now, before);
        if ended.shp > self.now.shp {
            return self.shape_ready();
        }
        if ended.to == self.now.to {
            return;
        }
        match ended.to {
            To::Picture => self.picture_ready(),
            To::Fonts => {
                self.font_ready();
                // Шрифты известны — известен и тот, которым написан текст без указаний.
                self.choose_font(self.first_font);
                let (look, page, signs) = (self.now.look, self.now.page, self.now.signs);
                self.stack.iter_mut().for_each(|state| (state.look.font, state.page, state.signs) = (look.font, page, signs));
            }
            To::PropName => self.prop = core::mem::take(&mut self.name),
            To::PropValue => self.shape_value(),
            To::Remark => self.remark_ready(),
            To::RemarkOf => self.remark_of.0 = core::mem::take(&mut self.name).trim().parse().ok(),
            To::RemarkDate => self.remark_of.1 = aside::date_of(core::mem::take(&mut self.name).trim().parse::<i64>().unwrap_or(0) as u32),
            To::RemarkStart | To::RemarkEnd => self.remark_edge(ended.to == To::RemarkStart),
            To::Field => {
                let field = core::mem::take(&mut self.name);
                if let Some(object) = rich::count(&field) {
                    if rich::odd_count(&field) {
                        self.lost.add(Lost::FIELDS);
                    }
                    self.flush();
                    self.settle();
                    (self.counting, self.now.counted) = (Some(object), true);
                    return;
                }
                let link = match rich::address(&field) {
                    Some(address) => self.build.doc.link(&address),
                    None => {
                        self.lost.add(Lost::FIELDS);
                        rich::button(&field).unwrap_or("").chars().for_each(|sign| self.sign(sign));
                        self.now.link
                    }
                };
                // Поле — две группы рядом: команда и то, что видно. Ссылка действует до конца поля.
                self.now.link = link;
            }
            To::LevelText => self.level_text(),
            To::Pn => self.pn_ready(),
            _ => {}
        }
    }
    fn font_ready(&mut self) {
        let name = core::mem::take(&mut self.name);
        let name = rich::family(&name);
        if let Some(font) = self.fonts.last_mut().filter(|font| font.name.is_empty()) {
            font.name = name.into();
            font.signs = rich::signs(name);
        }
    }
    fn choose_font(&mut self, number: i32) {
        let Some(font) = self.fonts.iter().find(|font| font.number == number) else {
            self.now.page = self.page;
            return;
        };
        (self.now.page, self.now.signs) = (font.page.unwrap_or(self.page), font.signs);
        // Шрифт-значок в документ не попадает: его знаки станут обычными знаками Unicode прежнего шрифта.
        if font.signs.is_none() && !font.name.is_empty() {
            self.now.look.font = self.build.doc.font(&font.name);
        }
    }
    fn picture_ready(&mut self) {
        let mut it = core::mem::take(&mut self.picture);
        if it.data.len() < 8 || self.now.hidden || !matches!(self.now.to, To::Body | To::Shape | To::PropValue) {
            return;
        }
        // Нужный размер назван твипами. Не назван — считаем по точкам: 96 на дюйм; у чертежей единица — сотая миллиметра.
        let dots = match it.dots {
            (1.., 1..) if !it.metafile => it.dots,
            _ if it.metafile => (it.dots.0 * 96 / 2540, it.dots.1 * 96 / 2540),
            _ => rich::dots(&it.data).map_or((96, 96), |(wide, high)| (i64::from(wide), i64::from(high))),
        };
        let scale = |goal: i64, dots: i64, scale: i64| rich::side(if goal > 0 { goal } else { dots * 15 } * if scale > 0 { scale } else { 100 } / 100);
        let (width, height) = (scale(it.goal.0, dots.0, it.scale.0), scale(it.goal.1, dots.1, it.scale.1));
        if Kind::of(&it.data) == Kind::Wmf && it.data[0] != 0xD7 {
            it.data.splice(..0, rich::wmf_head(width, height)); // в RTF чертёж лежит без заголовка, а везде, кроме RTF, он нужен
        }
        if self.now.to != To::Body {
            return self.shape_picture(it.data, width, height);
        }
        self.settle();
        self.put(Object::Picture { data: it.data.into(), width, height, float: None }, self.now.look);
    }

    // ---- Списки ----

    fn level_text(&mut self) {
        // Первый знак — длина, последний — точка с запятой; остальное — образец.
        let name = core::mem::take(&mut self.name);
        let Some(level) = self.known.last_mut().and_then(|known| known.list.levels.last_mut()) else { return };
        let mut out = String::new();
        for sign in name.strip_suffix(';').unwrap_or(&name).chars().skip(1) {
            match u32::from(sign) {
                place @ 0..=8 => out.push_str(&format!("%{}", place + 1)),
                9..=31 => {}
                _ if level.count == Count::Bullet => out.push(rich::bullet(sign)),
                _ => out.push(sign),
            }
        }
        if level.count == Count::Bullet && out.is_empty() {
            out.push('•');
        }
        level.text = out;
    }
    fn pn_ready(&mut self) {
        let pn = core::mem::take(&mut self.pn);
        let Some(count) = pn.count.filter(|_| self.now.to == To::Body) else { return };
        let text = if count == Count::Bullet {
            pn.before.chars().next().map_or('•', rich::bullet).into()
        } else {
            format!("{}%1{}", pn.before, pn.after)
        };
        let level = Level { count, text, start: pn.start.max(1) };
        // Такой же список шёл выше — это его продолжение.
        let lists = &mut self.build.doc.lists;
        let found = lists.iter().rposition(|list| list.levels.first() == Some(&level)).unwrap_or_else(|| {
            let mut list = if count == Count::Bullet { List::bullets() } else { List::numbers() };
            list.levels[0] = level;
            lists.push(list);
            lists.len() - 1
        });
        (self.now.shape.list, self.now.shape.level) = (found as u16 + 1, 0);
    }
    /// Список с этим номером `\ls`: в документ он попадает, когда встретился в тексте.
    fn list(&mut self, ls: i32) -> u16 {
        if ls <= 0 {
            return 0;
        }
        if let Some((_, list)) = self.used.iter().find(|(number, _)| *number == ls) {
            return *list;
        }
        let row = self.overrides.iter().find(|row| row.ls == ls);
        let id = row.map_or(ls, |row| row.id);
        // Два номера ведут к одному списку — счёт у них общий, если не сказано иначе.
        let shared = row.filter(|row| !row.own).and_then(|_| {
            let twin = self.overrides.iter().find(|other| other.id == id && !other.own && self.used.iter().any(|(number, _)| *number == other.ls))?;
            self.used.iter().find(|(number, _)| *number == twin.ls).map(|(_, list)| *list)
        });
        let list = shared.unwrap_or_else(|| {
            let mut list = self.known.iter().find(|known| known.id == id).map_or_else(List::bullets, |known| known.list.clone());
            for (level, start) in row.iter().flat_map(|row| &row.starts) {
                if let Some(level) = list.levels.get_mut(*level) {
                    level.start = *start;
                }
            }
            self.build.doc.lists.push(list);
            self.build.doc.lists.len().min(65_000) as u16
        });
        self.used.push((ls, list));
        list
    }

    // ---- Текст ----

    /// Отдать накопленные буквы строителю.
    fn flush(&mut self) {
        if self.text.is_empty() {
            return;
        }
        self.said();
        let mut look = self.text_look;
        if let Some(lone) = self.lone.take() {
            let mut set = self.build.doc.talk(look.talk).to_vec();
            set.push(lone);
            self.had.push(lone);
            look.talk = self.build.doc.talks_id(set);
        }
        self.build.text(&self.text, look);
        self.text.clear();
    }
    fn end_para(&mut self) {
        self.flush();
        self.settle();
        self.stand(usize::from(self.now.nest));
        let mut shape = self.now.shape;
        shape.line = match self.now.line {
            (0, _) => 100,
            (line, true) => (line * 100 + 120) / 240,
            // «Не меньше»: строка обычной высоты, пока буквы в неё помещаются. «Ровно» записано со знаком минус.
            (line @ 1.., false) => if line > 240 { (line * 100 + 120) / 240 } else { 100 },
            (line, false) => line,
        };
        if self.now.list > 0 {
            shape.list = self.list(self.now.list);
        }
        shape.page_before |= core::mem::take(&mut self.break_page);
        self.build.end(CharStyle { link: 0, ..self.now.look }, shape);
    }
    fn par(&mut self) {
        if self.now.to != To::Body {
            return;
        }
        self.flush();
        // Разрыв страницы стоял в конце абзаца. Знак абзаца остаётся на прежней странице, и пустой строки за ним нет.
        if !core::mem::take(&mut self.torn) || !self.build.is_empty() {
            self.end_para();
        }
    }
    fn word(&mut self, name: &str, value: Option<i32>, starred: bool) {
        // Пропускаемую группу читаем только ради того, что в ней может лежать.
        if self.now.to == To::Skip {
            if name == "ud" {
                self.now.to = self.now.under;
            }
            return;
        }
        let number = value.unwrap_or(0);
        let on = value != Some(0); // «\b» включает, «\b0» выключает
        let far = number.clamp(-FAR, FAR);

        // Команды, которые открывают группу со своим назначением.
        match (self.now.to, name) {
            (To::Body, "fonttbl") => return self.now.to = To::Fonts,
            (To::Body, "colortbl") => return self.now.to = To::Colors,
            (To::Body, "stylesheet") => {
                (self.now.to, self.style) = (To::Styles, 0);
                self.name.clear();
                return;
            }
            (To::Body, "listtable") => return self.now.to = To::Lists,
            (To::Body, "listoverridetable") => return self.now.to = To::Overrides,
            (To::Body | To::Shape, "pict") => {
                (self.now.to, self.picture) = (To::Picture, Picture::default());
                return;
            }
            (To::Body, "shppict") => return,
            (To::Body, "fldinst") => {
                self.now.to = To::Field;
                self.name.clear();
                return;
            }
            (To::Field, _) => {
                // Команды внутри команды поля — только оформление её букв.
                if starred {
                    self.now.to = To::Skip;
                }
                return;
            }
            (To::Body, "shp" | "shpgrp" | "do") => return self.shape_starts(name),
            (To::Shape, _) => return self.shape_word(name, number),
            (To::PropValue, "shppict") => return,
            (To::PropValue, "pict") => {
                (self.now.to, self.picture) = (To::Picture, Picture::default());
                return;
            }
            (To::PropName | To::PropValue | To::Author | To::RemarkOf | To::RemarkDate | To::RemarkStart | To::RemarkEnd, _) => {
                match name {
                    "u" => self.unicode(number),
                    "f" => self.choose_font(number),
                    _ if starred => self.now.to = To::Skip,
                    _ => {}
                }
                return;
            }
            (To::Remark, _) => {
                match name {
                    "u" => self.unicode(number),
                    "atnref" => {
                        self.name.clear();
                        self.now.to = To::RemarkOf;
                    }
                    "atndate" => {
                        self.name.clear();
                        self.now.to = To::RemarkDate;
                    }
                    "par" | "line" | "cell" => self.words.push('\n'),
                    "tab" => self.words.push(' '),
                    "pict" | "field" | "shp" | "listtext" | "pntext" => self.now.to = To::Skip,
                    _ if starred => self.now.to = To::Skip,
                    _ => {
                        let _ = self.look(name, value);
                    }
                }
                return;
            }
            (To::Body, "atrfstart" | "atrfend") => {
                self.name.clear();
                return self.now.to = if name == "atrfstart" { To::RemarkStart } else { To::RemarkEnd };
            }
            (To::Body, "atnauthor") => {
                self.author.clear();
                return self.now.to = To::Author;
            }
            (To::Body, "nesttableprops") => return self.now.props = true,
            (To::Body, "nonesttables") => return self.now.to = To::Skip,
            (To::Body, "fldrslt") if self.now.counted => return,
            (To::Body, "pn") if starred => {
                (self.now.to, self.pn) = (To::Pn, Pn::default());
                return;
            }
            (To::Body, "upr") => {
                (self.now.under, self.now.to) = (self.now.to, To::Skip);
                return;
            }
            (To::Body, "header" | "headerl" | "headerr" | "headerf" | "footer" | "footerl" | "footerr" | "footerf") => {
                let kind = match name.as_bytes()[6..] {
                    [b'f'] => 1,
                    [b'l'] => 2,
                    _ => 0,
                };
                return self.head(usize::from(name.starts_with('f')) * 3 + kind);
            }
            (To::Body, "footnote") => return self.note(),
            (To::Body, "annotation") => {
                (self.words, self.remark_of) = (String::new(), (None, String::new()));
                return self.now.to = To::Remark;
            }
            (To::Body, "object") => return self.lost.add(Lost::OBJECTS), // берём картинку, которой объект показан
            (To::Body, "nonshppict" | "listtext" | "pntext" | "info" | "xe" | "tc" | "tcn" | "rxe" | "txe" | "ftnsep" | "ftnsepc" | "ftncn" | "aftnsep" | "aftnsepc" | "aftncn") => {
                return self.now.to = To::Skip;
            }
            (To::Fonts | To::Styles | To::Lists | To::List | To::Level | To::Overrides | To::Pn | To::Picture | To::Colors, _) => {}
            _ if starred => return self.now.to = To::Skip,
            _ => {}
        }

        match self.now.to {
            To::Fonts => {
                match name {
                    "f" => {
                        self.name.clear();
                        self.fonts.push(Font { number, name: String::new(), page: None, signs: None });
                        (self.now.page, self.now.signs) = (self.page, None);
                    }
                    "fcharset" => {
                        let page = page_of(number);
                        if let Some(font) = self.fonts.last_mut() {
                            font.page = page;
                        }
                        self.now.page = page.unwrap_or(self.page); // этой же кодировкой записано и имя
                    }
                    "cpg" => {
                        if let Some(font) = self.fonts.last_mut() {
                            font.page = u16::try_from(number).ok();
                        }
                    }
                    "u" => self.unicode(number),
                    _ if starred => self.now.to = To::Skip,
                    _ => {}
                }
                return;
            }
            To::Colors => {
                let shift = match name {
                    "red" => 16,
                    "green" => 8,
                    "blue" => 0,
                    _ => return,
                };
                self.color = Some(self.color.unwrap_or(0) & !(255 << shift) | (number.clamp(0, 255) as u32) << shift);
                return;
            }
            To::Styles => {
                match name {
                    "s" => {
                        self.style = number;
                        self.name.clear();
                    }
                    "u" => self.unicode(number),
                    // LibreOffice пишет сперва «на чём основан», а потом отличия; Word — сразу всё, а основу в конце.
                    "sbasedon" => {
                        if let Some(base) = self.styles.iter().find(|style| style.number == number && self.now.look == CharStyle { font: self.now.look.font, ..CharStyle::PLAIN }) {
                            (self.now.look, self.now.page, self.now.signs) = (base.look, base.page, base.signs);
                        }
                    }
                    _ if !starred && self.look(name, value) => {}
                    _ if starred => self.now.to = To::Skip, // стили знаков и таблиц: оформление всё равно повторено в тексте
                    _ => {}
                }
                return;
            }
            To::Picture => {
                let number = i64::from(number.max(0));
                match name {
                    "picw" => self.picture.dots.0 = number,
                    "pich" => self.picture.dots.1 = number,
                    "picwgoal" => self.picture.goal.0 = number,
                    "pichgoal" => self.picture.goal.1 = number,
                    "picscalex" => self.picture.scale.0 = number.min(10_000),
                    "picscaley" => self.picture.scale.1 = number.min(10_000),
                    "wmetafile" | "emfblip" | "macpict" | "pmmetafile" => self.picture.metafile = true,
                    _ if starred => self.now.to = To::Skip,
                    _ => {}
                }
                return;
            }
            To::Lists | To::List | To::Level => {
                match (self.now.to, name) {
                    (To::Lists, "list") => {
                        self.known.push(Known { id: 0, list: List { levels: Vec::new() } });
                        self.now.to = To::List;
                    }
                    (To::List, "listid") => {
                        if let Some(known) = self.known.last_mut() {
                            known.id = number;
                        }
                    }
                    (To::List, "listlevel") => {
                        if let Some(known) = self.known.last_mut().filter(|known| known.list.levels.len() < List::LEVELS) {
                            known.list.levels.push(Level { count: Count::Decimal, text: String::new(), start: 1 });
                        }
                        self.now.to = To::Level;
                    }
                    (To::Level, "levelnfc" | "levelnfcn" | "levelstartat") => {
                        if let Some(level) = self.known.last_mut().and_then(|known| known.list.levels.last_mut()) {
                            if name == "levelstartat" { level.start = number.clamp(0, 1_000_000) as u32 } else { level.count = count_of(number) }
                        }
                    }
                    (To::Level, "leveltext") => {
                        self.now.to = To::LevelText;
                        self.name.clear();
                    }
                    (To::Level, "f") => {}
                    (_, "levelnumbers" | "listname" | "liststylename" | "listpicture") => self.now.to = To::Skip,
                    _ if starred => self.now.to = To::Skip,
                    _ => {}
                }
                return;
            }
            To::LevelText => {
                if name == "u" {
                    self.unicode(number);
                }
                return;
            }
            To::Overrides => {
                match name {
                    "listoverride" => self.overrides.push(Override::default()),
                    _ => {
                        let Some(row) = self.overrides.last_mut() else { return };
                        match name {
                            "listid" => row.id = number,
                            "ls" => row.ls = number,
                            "listoverridecount" => row.own = number > 0,
                            "lfolevel" => row.starts.push((row.starts.len(), 1)),
                            "levelstartat" => {
                                if let Some(last) = row.starts.last_mut() {
                                    last.1 = number.clamp(0, 1_000_000) as u32;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                return;
            }
            To::Pn | To::PnBefore | To::PnAfter => {
                match name {
                    "pnlvlblt" => self.pn.count = Some(Count::Bullet),
                    "pnlvlbody" | "pnlvl" | "pndec" => self.pn.count = Some(Count::Decimal),
                    "pnlcltr" => self.pn.count = Some(Count::Letter),
                    "pnucltr" => self.pn.count = Some(Count::Capital),
                    "pnlcrm" => self.pn.count = Some(Count::Roman),
                    "pnucrm" => self.pn.count = Some(Count::RomanCapital),
                    "pnstart" => self.pn.start = number.clamp(0, 1_000_000) as u32,
                    "pntxtb" => self.now.to = To::PnBefore,
                    "pntxta" => self.now.to = To::PnAfter,
                    "u" => self.unicode(number),
                    _ => {}
                }
                return;
            }
            _ => {}
        }

        // Дальше — сам документ.
        if self.look(name, value) || self.plan(name, number, on) {
            return;
        }
        let first = self.sections == 0;
        let doc = &mut self.build.doc;
        // Лист в документе один: берём первый, а о других говорим.
        let mut sheet = |to: fn(&mut doc::Page) -> &mut u32, value: u32| {
            let to = to(&mut doc.page);
            if first {
                *to = value;
            } else if *to != value {
                self.lost.add(Lost::TRIFLES);
            }
        };
        match name {
            // Файл в целом.
            "ansicpg" => (self.page, self.now.page) = (u16::try_from(number).unwrap_or(1252), u16::try_from(number).unwrap_or(1252)),
            "mac" => (self.page, self.now.page) = (10000, 10000),
            "pc" => (self.page, self.now.page) = (437, 437),
            "pca" => (self.page, self.now.page) = (850, 850),
            "deff" => self.first_font = number,
            "paperw" | "pgwsxn" => sheet(|page| &mut page.width, number.clamp(1440, FAR) as u32),
            "paperh" | "pghsxn" => sheet(|page| &mut page.height, number.clamp(1440, FAR) as u32),
            "margl" | "marglsxn" => sheet(|page| &mut page.left, number.clamp(0, FAR) as u32),
            "margr" | "margrsxn" => sheet(|page| &mut page.right, number.clamp(0, FAR) as u32),
            "margt" | "margtsxn" => sheet(|page| &mut page.top, number.unsigned_abs().min(FAR as u32)),
            "margb" | "margbsxn" => sheet(|page| &mut page.bottom, number.unsigned_abs().min(FAR as u32)),
            "headery" => sheet(|page| &mut page.head, number.clamp(0, FAR) as u32),
            "footery" => sheet(|page| &mut page.foot, number.clamp(0, FAR) as u32),
            "facingp" => doc.heads.even = on,
            "titlepg" if first => doc.heads.first = on,
            "titlepg" if doc.heads.any() && !doc.heads.first => self.lost.add(Lost::HEADERS),
            "pgnstart" | "pgnstarts" if first => doc.first_page = number.clamp(0, 1_000_000) as u32,
            "pgnrestart" if !first => self.lost.add(Lost::FIELDS), // счёт страниц начинался заново
            "pgnucrm" | "pgnlcrm" | "pgnucltr" | "pgnlcltr" => self.lost.add(Lost::FIELDS),
            _ if name.starts_with("ftnn") || name.starts_with("aftnn") || name.starts_with("sftnn") || name.starts_with("saftnn") => {
                let end = name.contains("aftn");
                let count = match name.trim_start_matches('s').trim_start_matches('a').trim_start_matches("ftnn") {
                    "ar" => Count::Decimal,
                    "alc" => Count::Letter,
                    "auc" => Count::Capital,
                    "rlc" => Count::Roman,
                    "ruc" => Count::RomanCapital,
                    _ => return,
                };
                doc.note_counts[usize::from(end)] = count;
            }
            "cols" if number > 1 => self.lost.add(Lost::COLUMNS),

            // Буквы.
            "u" => self.unicode(number),
            "uc" => self.now.spare = number.clamp(0, 16) as u32,
            "tab" => self.sign('\t'),
            "line" => self.sign('\u{2028}'),
            "emdash" => self.sign('—'),
            "endash" => self.sign('–'),
            "lquote" => self.sign('‘'),
            "rquote" => self.sign('’'),
            "ldblquote" => self.sign('“'),
            "rdblquote" => self.sign('”'),
            "bullet" => self.sign('•'),
            "emspace" => self.sign('\u{2003}'),
            "enspace" => self.sign('\u{2002}'),
            "qmspace" => self.sign('\u{2005}'),
            "zwj" => self.sign('\u{200D}'),
            "zwnj" => self.sign('\u{200C}'),
            "chpgn" => self.put(Object::Page, self.now.look),
            "chdate" | "chtime" | "sectnum" => self.lost.add(Lost::FIELDS),
            "chftn" => {
                self.flush();
                if self.note_home > 0 { self.put(Object::Number { home: self.note_home }, self.now.look) } else { self.mark = Some(self.now.look) }
            }

            // Концы абзацев.
            "par" => self.par(),
            "sect" => {
                self.sections += 1;
                self.flush();
                if !self.build.is_empty() {
                    self.par();
                }
                self.break_page = true; // раздел начинается с нового листа, пока не сказано иначе
            }
            "sbknone" => self.break_page = false,
            "page" => {
                self.flush();
                if !self.build.is_empty() {
                    self.par();
                }
                (self.break_page, self.torn) = (true, true);
            }
            "column" => self.lost.add(Lost::COLUMNS),
            "cell" => self.cell(1),
            "nestcell" => self.cell(usize::from(self.now.nest).max(2)),
            "row" => self.row(1),
            "nestrow" => self.row(usize::from(self.now.nest).max(2)),
            "intbl" => self.now.nest = self.now.nest.max(1),
            "itap" => self.now.nest = number.clamp(0, 12) as u8,

            "v" => {
                self.now.hidden = on;
                if on {
                    self.lost.add(Lost::HIDDEN);
                }
            }
            "deleted" => {
                self.now.hidden = on;
                self.lost.add(Lost::CHANGES);
            }
            "revised" => self.lost.add(Lost::CHANGES),
            "caps" | "scaps" | "outl" | "shad" | "embo" | "impr" if on => self.lost.add(Lost::TRIFLES),
            "expnd" | "expndtw" if number != 0 => self.lost.add(Lost::TRIFLES),

            // Абзац.
            "pard" => (self.now.shape, self.now.line, self.now.list, self.now.nest) = (ParaStyle::PLAIN, (0, false), 0, 0),
            "s" => {
                // Вид букв стиля действует, пока у текста не сказано иначе; свойства абзаца в файле повторены всегда.
                if let Some(style) = self.styles.iter().find(|style| style.number == number) {
                    self.now.shape.named = style.named;
                    (self.now.look, self.now.page, self.now.signs) = (style.look, style.page, style.signs);
                }
            }
            "ql" => self.now.shape.align = Align::Left,
            "qc" => self.now.shape.align = Align::Center,
            "qr" => self.now.shape.align = Align::Right,
            "qj" | "qd" | "qk" => self.now.shape.align = Align::Justify,
            "li" | "lin" => self.now.shape.left = far,
            "ri" | "rin" => self.now.shape.right = far,
            "fi" => self.now.shape.first = far,
            "sb" => self.now.shape.before = far.max(0),
            "sa" => self.now.shape.after = far.max(0),
            // «Просвет сам», как у абзацев веб-страницы: 14 пунктов.
            "sbauto" if on => self.now.shape.before = 280,
            "saauto" if on => self.now.shape.after = 280,
            "sl" => self.now.line.0 = far,
            "slmult" => self.now.line.1 = number != 0,
            "keepn" => self.now.shape.keep_next = on,
            "pagebb" => self.now.shape.page_before = on,
            "ls" => self.now.list = number,
            "ilvl" => self.now.shape.level = number.clamp(0, 8) as u8,
            "tx" | "tqr" | "tqc" | "tqdec" | "brdrt" | "brdrb" | "brdrl" | "brdrr" | "box" | "cbpat" | "shading" => self.lost.add(Lost::TRIFLES),
            _ => {}
        }
    }
    /// Команды, которые меняют вид буквы. `false` — команда не из них.
    fn look(&mut self, name: &str, value: Option<i32>) -> bool {
        let (number, on) = (value.unwrap_or(0), value != Some(0)); // «\b» включает, «\b0» выключает
        let mark = |look: &mut CharStyle, bit: u8, on: bool| look.marks = if on { look.marks | bit } else { look.marks & !bit };
        match name {
            "plain" => {
                self.now.look = CharStyle::PLAIN;
                (self.now.hidden, self.now.lift) = (false, 0);
                self.choose_font(self.first_font);
            }
            "f" => self.choose_font(number),
            "fs" => self.now.look.size = if number > 0 { number.clamp(2, 3276) as u16 } else { 24 },
            "b" => mark(&mut self.now.look, doc::BOLD, on),
            "i" => mark(&mut self.now.look, doc::ITALIC, on),
            "ul" | "uld" | "uldash" | "uldashd" | "uldashdd" | "uldb" | "ulth" | "ulthd" | "ulthdash" | "ulthdashd" | "ulthdashdd" | "ulthldash" | "ulldash" | "ulw" | "ulwave" | "ulhwave" | "ululdbwave" => {
                mark(&mut self.now.look, doc::UNDERLINE, on)
            }
            "ulnone" => mark(&mut self.now.look, doc::UNDERLINE, false),
            "strike" | "striked" => mark(&mut self.now.look, doc::STRIKE, on),
            "super" => {
                mark(&mut self.now.look, doc::SUB, false);
                mark(&mut self.now.look, doc::SUPER, on);
            }
            "sub" => {
                mark(&mut self.now.look, doc::SUPER, false);
                mark(&mut self.now.look, doc::SUB, on);
            }
            "up" => self.now.lift = value.unwrap_or(6),
            "dn" => self.now.lift = -value.unwrap_or(6),
            "nosupersub" => mark(&mut self.now.look, doc::SUPER | doc::SUB, false),
            "cf" => self.now.look.color = self.color(number),
            "highlight" | "cb" | "chcbpat" => self.now.look.back = self.color(number),
            _ => return false,
        }
        true
    }
    fn color(&self, number: i32) -> u32 {
        usize::try_from(number).ok().and_then(|number| self.colors.get(number)).copied().unwrap_or(AUTO)
    }
    /// `\u`: номер знака, 16 битов со знаком. Знаки за пределами 65 535 записаны двумя такими командами подряд.
    fn unicode(&mut self, number: i32) {
        self.skip = 0; // запасные знаки прежней команды могли и не прийти
        let code = number as u16; // −3913 → 0xF0B7
        match (self.high.take(), code) {
            (_, 0xD800..=0xDBFF) => self.high = Some(code),
            (Some(high), 0xDC00..=0xDFFF) => {
                let whole = 0x10000 + ((u32::from(high) - 0xD800) << 10 | (u32::from(code) - 0xDC00));
                self.sign(char::from_u32(whole).unwrap_or('\u{FFFD}'));
            }
            _ => self.sign(char::from_u32(u32::from(code)).unwrap_or('\u{FFFD}')),
        }
        self.skip = self.now.spare;
    }
}
/// Вид нумерации по номеру из файла (в DOCX такие же виды названы словами).
fn count_of(number: i32) -> Count {
    match number {
        1 => Count::RomanCapital,
        2 => Count::Roman,
        3 => Count::Capital,
        4 => Count::Letter,
        23 => Count::Bullet,
        58 => Count::Russian,
        59 => Count::RussianCapital,
        255 => Count::Nothing,
        _ => Count::Decimal,
    }
}
fn number_of(count: Count) -> i32 {
    match count {
        Count::Decimal => 0,
        Count::RomanCapital => 1,
        Count::Roman => 2,
        Count::Capital => 3,
        Count::Letter => 4,
        Count::Bullet => 23,
        Count::Russian => 58,
        Count::RussianCapital => 59,
        Count::Nothing => 255,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{BOLD, ITALIC, Pos, SUPER};

    fn open(text: &str) -> Opened {
        read(text.as_bytes()).expect("RTF")
    }
    /// Что стоит в месте `at` абзаца: оформление буквы.
    fn look(doc: &Doc, para: usize, word: &str) -> CharStyle {
        let at = doc.text(para).find(word).expect(word) + word.chars().next().unwrap().len_utf8();
        doc.chars.get(doc.style_at(Pos { para, at }))
    }

    #[test]
    fn letters_of_every_kind() {
        // Байты кодировки файла, байты кодировки шрифта, Unicode с запасными знаками, пара для знака за 65 535.
        let it = open(r"{\rtf1\ansi\ansicpg1251{\fonttbl{\f0\fcharset204 Arial CYR;}{\f1\fcharset161 Arial Greek;}{\f2\fnil\fcharset2 Symbol;}}\f0 \'cf\'f0\'e8\'e2\'e5\'f2, \f1\'e1\'e2\f0 \u1078?\u1078\'e6{\uc2\u20013ab\u-10179xx\u-8704yy} \f2 a\'b7\f0 \~\-\_\emdash\{\}\\\par}");
        assert_eq!(it.doc.text(0), "Привет, αβжж中😀 α•\u{A0}\u{AD}\u{2011}—{}\\");
        assert_eq!((it.doc.paras.len(), it.doc.fonts.as_slice(), it.lost.any()), (1, &["Arial".to_string()][..], false));
    }
    #[test]
    fn groups_and_looks() {
        let it = open(
            r"{\rtf1{\fonttbl{\f0 Arial;}{\f5\froman Georgia{\*\falt Times};}}{\colortbl;\red255\green0\blue16;\red0\green0\blue0;}\deff0\pard\qc\li720\fi-360\sb120\sa60\sl360\slmult1 A{\b\fs48 B{\i C}}{\b0\f5\cf1\highlight2 D}\super 2\nosupersub\ul E\ul0 F\plain G\par\pard\sl-300\slmult0 H\par}",
        );
        let doc = &it.doc;
        assert_eq!(doc.text(0), "ABCD2EFG");
        assert_eq!((look(doc, 0, "A").marks, look(doc, 0, "B").marks, look(doc, 0, "B").size, look(doc, 0, "C").marks), (0, BOLD, 48, BOLD | ITALIC));
        let red = look(doc, 0, "D");
        assert_eq!((red.color, red.back, doc.fonts[usize::from(red.font)].as_str()), (0xFF0010, 0, "Georgia"));
        assert_eq!((look(doc, 0, "2").marks, look(doc, 0, "E").marks, look(doc, 0, "F").marks), (SUPER, doc::UNDERLINE, 0));
        let shape = doc.shapes.get(doc.paras[0].shape);
        assert_eq!((shape.align, shape.left, shape.first, shape.before, shape.after, shape.line), (Align::Center, 720, -360, 120, 60, 150));
        assert_eq!(doc.shapes.get(doc.paras[1].shape), ParaStyle { line: -300, ..ParaStyle::PLAIN });
    }
    #[test]
    fn lists_links_pictures() {
        let it = open(concat!(
            r"{\rtf1\ansi\ansicpg1251{\fonttbl{\f0 Arial;}}{\*\listtable{\list{\listlevel\levelnfc0\levelstartat3{\leveltext\'02\'00.;}{\levelnumbers\'01;}}{\listlevel\levelnfc23{\leveltext\'01\u-3913 ?;}{\levelnumbers;}\f0}\listid77}}",
            r"{\*\listoverridetable{\listoverride\listid77\listoverridecount0\ls1}{\listoverride\listid77\listoverridecount0\ls2}}",
            r"\pard\ls1{\listtext 3.\tab}three\par\ls1\ilvl1 dot\par\pard\ls2 four\par\pard ",
            r#"see {\field{\*\fldinst{HYPERLINK "http://a.b/c" }}{\fldrslt{\ul here}}} now {\field{\*\fldinst PAGE}{\fldrslt 7}}\par"#,
            r"{\*\shppict{\pict\pngblip\picw2\pich1\picwgoal300\pichgoal150 89504e470d0a1a0a}}{\nonshppict{\pict\wmetafile8 0100}}\page next\par}"
        ));
        let doc = &it.doc;
        assert_eq!(doc.labels(), [(0, "3.".to_string()), (1, "•".to_string()), (2, "4.".to_string())]);
        assert_eq!(doc.text(3), "see here now \u{FFFC}");
        assert_eq!((look(doc, 3, "here").link, look(doc, 3, "now").link, doc.links.as_slice()), (1, 0, &["http://a.b/c".to_string()][..]));
        assert_eq!(doc.objects, [Object::Page, Object::Picture { data: vec![0x89, 0x50, 0x4E, 0x47, 13, 10, 26, 10].into(), width: 300, height: 150, float: None }]);
        assert_eq!((doc.text(4), doc.text(5), doc.shapes.get(doc.paras[5].shape).page_before), ("\u{FFFC}", "next", true));
        assert_eq!(it.lost, Lost::default());
    }
    #[test]
    fn says_what_is_lost() {
        let it = open(r"{\rtf1{\info{\title x}}{\header top}a{\header{\footnote note}}\chdate\par {\v secret}{\deleted old}{\*\unknown {junk}}{\shp{\*\shpinst{\sp{\sn shapeType}{\sv 3}}}{\shprslt text}}d{\*\atrfstart 1}{\*\atrfend 1}\par e\par\sect{\header other}f\par}");
        let doc = &it.doc;
        assert_eq!((0..doc.paras.len()).map(|para| doc.text(para)).collect::<Vec<_>>(), ["a", "d", "e", "f", "top"]);
        let wanted = [Lost::HEADERS, Lost::FIELDS, Lost::HIDDEN, Lost::CHANGES, Lost::SHAPES, Lost::COMMENTS];
        assert_eq!(it.lost.0, wanted.iter().map(|one| one.0).sum::<u32>());
    }
    /// Чертёж WMF в RTF лежит без заголовка, в документе — с ним, и размер листа в заголовке тот же, что в словах RTF.
    #[test]
    fn drawings() {
        let it = open(r"{\rtf1{\pict\wmetafile8\picw2540\pich1270\picwgoal1440\pichgoal720 010009000003010203}}");
        let Object::Picture { data, width, height, .. } = &it.doc.objects[0] else { panic!() };
        assert_eq!((*width, *height, data.len()), (1440, 720, rich::WMF_HEAD + 9));
        assert_eq!(data[..14], [0xD7, 0xCD, 0xC6, 0x9A, 0, 0, 0, 0, 0, 0, 0xA0, 5, 0xD0, 2]);
        assert_eq!(data[..22].chunks(2).fold(0, |sum, two| sum ^ u16::from_le_bytes([two[0], two[1]])), 0);
        let text = String::from_utf8(write(&it.doc)).unwrap();
        assert!(text.contains("\\wmetafile8\\picw2540\\pich1270\\picwgoal1440\\pichgoal720\r\n010009000003010203\r\n}"), "{text}");
        assert_eq!(open(&text).doc.objects, it.doc.objects);
    }
    /// Вид букв стиля действует, пока у текста не сказано иначе: LibreOffice в тексте его не повторяет.
    #[test]
    fn letters_of_styles() {
        let it = open(r"{\rtf1{\fonttbl{\f0 Arial;}{\f3 Georgia;}}{\stylesheet{\s0\f3\fs22 Normal;}{\s1\sbasedon0\b heading 1;}{\*\cs5\i Emphasis;}}\pard\plain\s1\sbauto1 A{\b0 B}\par\pard\plain\s0 C\par\pard\plain D\par}");
        let one = |para, word| { let it = look(&it.doc, para, word); (it.font, it.size, it.marks) };
        assert_eq!(it.doc.fonts, ["Arial", "Georgia"]);
        assert_eq!([one(0, "A"), one(0, "B"), one(1, "C"), one(2, "D")], [(1, 22, BOLD), (1, 22, 0), (1, 22, 0), (0, 24, 0)]);
        let shape = it.doc.shapes.get(it.doc.paras[0].shape);
        assert_eq!((shape.named, shape.before), (doc::HEADING1, 280));
    }
    /// Записали, прочитали — тот же документ.
    #[test]
    fn there_and_back() {
        let doc = crate::rich::tests::sample();
        let bytes = write(&doc);
        assert!(bytes.is_ascii());
        crate::rich::tests::same(&read(&bytes).expect("RTF"), &doc);
    }
    /// То же с таблицами, сносками, колонтитулами и надписями.
    #[test]
    fn everything_there_and_back() {
        use crate::rich::{tests::{alike, rich_sample}, told};
        let doc = rich_sample();
        let bytes = write(&doc);
        assert!(bytes.is_ascii());
        let it = read(&bytes).expect("RTF");
        crate::table::tests::sound(&it.doc);
        assert_eq!(it.lost, Lost::default());
        alike(&told(&it.doc), &told(&doc));
    }
    /// Где какой текст: у каждого абзаца — его место.
    fn homes(doc: &Doc) -> Vec<(u32, &str)> {
        crate::table::tests::sound(doc);
        (0..doc.paras.len()).map(|para| (doc.paras[para].home, doc.text(para))).collect()
    }
    /// Таблица, как её пишет Word: края рядов не совпадают, ячейки объединены, внутри — ещё таблица.
    #[test]
    fn tables() {
        use crate::table::{Line, Stand};
        let it = open(concat!(
            r"{\rtf1{\colortbl;\red255\green0\blue0;\red0\green0\blue0;}before\par",
            r"\trowd\trgaph100\trleft-100\trhdr\trrh-500\trbrdrt\brdrs\brdrw10\trbrdrv\brdrdot\brdrw20\clvmgf\clvertalc\clbrdrl\brdrdb\brdrw30\brdrcf1\clcbpat1\cellx1000\clcbpat1\clcfpat2\clshdng5000\clpadl20\clpadfl3\clpadt40\clpadft3\cellx2990",
            r"\pard\intbl a\par aa\cell\pard\intbl b\cell\row",
            r"\trowd\trgaph100\trleft-100\clvmrg\cellx1005\cellx2000\cellx3000\pard\intbl\cell c\cell\pard\intbl\itap2 x\nestcell y\nestcell{\*\nesttableprops\trowd\trleft10\cellx500\cellx900\nestrow}{\nonesttables\par}\pard\intbl d\cell\row",
            r"\trowd\trleft500\clmgf\cellx1000\clmrg\cellx3000\pard\intbl one\cell two\cell\row\pard after\par}",
        ));
        let doc = &it.doc;
        assert_eq!(homes(doc).iter().map(|(_, text)| *text).collect::<Vec<_>>(), ["before", "a", "aa", "b", "c", "x", "y", "d", "one", "two", "after"]);
        let grid = &doc.grids[0];
        assert_eq!((grid.left, grid.columns.as_slice(), doc.grids.len(), it.lost), (-100, &[600, 500, 1000, 990][..], 2, Lost::default()));
        assert_eq!(grid.rows.iter().map(|row| (row.skip, row.cells.iter().map(|cell| (cell.home > 0, cell.wide)).collect::<Vec<_>>())).collect::<Vec<_>>(), [
            (0, vec![(true, 2), (true, 2)]),
            (0, vec![(false, 2), (true, 1), (true, 1)]),
            (1, vec![(true, 3)]),
        ]);
        let (one, two) = (&grid.rows[0].cells[0], &grid.rows[0].cells[1]);
        assert_eq!((grid.rows[0].high, grid.rows[0].head, one.stand, one.fill, two.fill), (-500, true, Stand::Middle, 0xFF0000, 0x7F0000));
        assert_eq!((one.edges.map(|edge| edge.line), one.edges[1].wide, one.edges[1].color), ([Line::Single, Line::Double, Line::None, Line::Dotted], 12, 0xFF0000));
        assert_eq!((one.pad, two.pad), ([0, 100, 0, 100], [20, 40, 0, 100])); // «clpadl» — это верх: так у Word
        assert_eq!((doc.grids[1].left, doc.grids[1].columns.as_slice(), doc.grids[1].home), (10, &[490, 400][..], grid.rows[1].cells[2].home));
        // Ряд без \pard и \intbl, оборванный на полуслове, — тоже таблица.
        let it = open(r"{\rtf1\trowd\cellx1000\cellx2000 a\cell b\cell\row\trowd\cellx1000\cellx2000 c\cell d");
        assert_eq!((homes(&it.doc).iter().map(|(_, text)| *text).collect::<Vec<_>>(), it.doc.grids[0].rows.len()), (vec!["a", "b", "c", "d", ""], 2));
    }
    /// Колонтитулы, сноски, примечания, номера страниц, надписи.
    #[test]
    fn asides() {
        use crate::doc::{Base, Wrap};
        let it = open(concat!(
            r"{\rtf1\facingp\paperw10000\margl1000\margr1000\sectd\titlepg\pgnstarts4\headery300{\headerr \pard\qr top {\field{\*\fldinst {PAGE  \\* MERGEFORMAT}}{\fldrslt {\b 7}}}\par}{\headerl\par}{\footerf\trowd\cellx900\pard\intbl f\cell\row\pard\par}",
            r"{\*\atrfstart 9}one{\super \chftn{\footnote \pard\qc{\super \chftn} note}} two{\*\atrfend 9}{\*\atnid A}{\*\atnauthor Ann}\chatn{\*\annotation{\*\atnref 9}{\*\atndate 1743582543}\pard {\chatn}x\par y} last word{\*\atnauthor Bob}\chatn{\*\annotation z}!{\footnote\ftnalt end}\par",
            r"{\shp{\*\shpinst\shpleft6000\shptop400\shpright9000\shpbottom1600\shpbxcolumn\shpbypara\shpwr2{\sp{\sn shapeType}{\sv 202}}{\sp{\sn fillColor}{\sv 255}}{\sp{\sn lineWidth}{\sv 19050}}{\sp{\sn posh}{\sv 2}}{\sp{\sn posrelh}{\sv 1}}{\shptxt box\par two\par}}{\shprslt junk}}",
            r"{\shpgrp{\*\shpinst\shpleft100\shptop0\shpright2100\shpbottom1000\shpbxmargin\shpwr1{\sp{\sn groupLeft}{\sv 0}}{\sp{\sn groupRight}{\sv 200}}{\sp{\sn groupTop}{\sv 0}}{\sp{\sn groupBottom}{\sv 100}}{\shp{\*\shpinst{\sp{\sn relLeft}{\sv 100}}{\sp{\sn relTop}{\sv 50}}{\sp{\sn relRight}{\sv 200}}{\sp{\sn relBottom}{\sv 100}}{\sp{\sn shapeType}{\sv 75}}{\sp{\sn pib}{\sv {\pict\pngblip 89504e470d0a1a0a}}}}}}}p\par}",
        ));
        let doc = &it.doc;
        crate::table::tests::sound(doc);
        assert_eq!((doc.body(), doc.text(0), doc.text(1), it.lost), (2, "one\u{FFFC} two last word!\u{FFFC}", "\u{FFFB}\u{FFFB}p", Lost::default()));
        let story = |home: u32| doc.paras_of(home).map(|(first, last)| (first..=last).map(|para| doc.text(para)).collect::<Vec<_>>().join("|"));
        assert_eq!((doc.heads.first, doc.heads.even, doc.first_page, doc.page.head), (true, true, 4, 300));
        assert_eq!(doc.heads.homes.map(|home| story(home).filter(|_| home > 0).unwrap_or_default()), ["top \u{FFFC}", "", "", "", "f|", ""]);
        let (top, _) = doc.paras_of(doc.heads.homes[0]).unwrap();
        assert_eq!((look(doc, top, "\u{FFFC}").marks, doc.shapes.get(doc.paras[top].shape).align), (BOLD, Align::Right));
        let notes: Vec<(u32, bool)> = doc.objects.iter().filter_map(|object| if let Object::Note { home, end, .. } = object { Some((*home, *end)) } else { None }).collect();
        assert_eq!((story(notes[0].0).as_deref(), notes[0].1, story(notes[1].0).as_deref(), notes[1].1), (Some("\u{FFFC} note"), false, Some("end"), true));
        let (note, _) = doc.paras_of(notes[0].0).unwrap();
        assert_eq!((doc.shapes.get(doc.paras[note].shape).align, doc.objects.contains(&Object::Number { home: notes[0].0 })), (Align::Center, true));
        let talk = |word: &str| doc.talk(look(doc, 0, word).talk).to_vec();
        assert_eq!((talk("one"), talk("two"), talk("last"), talk("word"), talk("!")), (vec![0], vec![0], vec![], vec![1], vec![]));
        let told: Vec<_> = doc.remarks.iter().map(|remark| (remark.author.as_str(), remark.date.as_str(), remark.text.as_str())).collect();
        assert_eq!(told, [("Ann", "2026-12-30T21:15:00Z", "x\ny"), ("Bob", "", "z")]);
        assert_eq!(aside::date_to("2026-12-30T21:15:00Z") << 3, 1743582543u32 << 3); // день недели — в старших битах, он у нас свой
        let frame = doc.objects.iter().find_map(|object| if let Object::Frame(frame) = object { Some(frame) } else { None }).unwrap();
        let float = frame.float.unwrap();
        assert_eq!((story(frame.home).as_deref(), frame.width, frame.height, frame.fill, frame.edge.wide), (Some("box|two"), 3000, 1200, 0xFF0000, 12));
        assert_eq!((float.across.base, float.across.side, float.down.base, float.down.shift, float.wrap), (Base::Page, Some(0), Base::Text, 400, Wrap::Around));
        let Some(Object::Picture { width, height, float: Some(float), .. }) = doc.objects.last() else { panic!() };
        assert_eq!((*width, *height, float.across.base, float.across.shift, float.down.shift, float.wrap), (1000, 500, Base::Margin, 1100, 500, Wrap::Between));
    }
    /// Файл, оборванный в любом месте, и файл с испорченным байтом не роняют программу.
    #[test]
    fn broken_files() {
        let whole = br"{\rtf1\ansi{\fonttbl{\f0\fcharset204 Arial;}}{\colortbl;\red1\green2\blue3;}{\*\listtable{\list{\listlevel\levelnfc23{\leveltext\'01\u8226 ?;}}\listid5}}{\*\listoverridetable{\listoverride\listid5\ls1}}\pard\ls1\b \'cf\u1088?{\field{\*\fldinst HYPERLINK x}{\fldrslt y}}{\pict\pngblip\bin4 }}}}ab}\page\par{\header h\par}\trowd\clvmgf\cellx9\cellx99\pard\intbl a\cell\itap2 b\nestcell{\*\nesttableprops\trowd\cellx5\nestrow}\cell\row\pard{\footnote\chftn n}{\*\atrfstart 1}q{\*\atrfend 1}{\*\annotation{\*\atnref 1}w}{\shp{\*\shpinst{\sp{\sn pib}{\sv 1}}{\shptxt t\par}}}\par}";
        for cut in 0..whole.len() {
            let _ = read(&whole[..cut]);
            for byte in [b'{', b'}', b'\\', 0, 255, b'9'] {
                let mut bad = whole.to_vec();
                bad[cut] = byte;
                let _ = read(&bad);
            }
        }
        assert!(read(&whole[..whole.len() - 12]).unwrap().lost.has(Lost::TAIL));
        let deep = [&b"{\\rtf1"[..], &vec![b'{'; 5000]].concat();
        assert_eq!(read(&deep).err(), Some(Trouble::Broken));
        assert_eq!(read(b"hello").err(), Some(Trouble::Alien));
        let _ = read(br"{\rtf1\u99999999999999999999?\fs-99999999999\li99999999999\sl99999999999\slmult1\paperw-5 x\par}");
    }
}
