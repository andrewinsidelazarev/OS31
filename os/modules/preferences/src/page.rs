//! Страница настроек: из каких строк она состоит и как они выглядят.
//!
//! Вкладка только перечисляет строки: что настраивается, что сейчас выбрано и что сделать по нажатию. Как это нарисовать, знает этот файл,
//! поэтому все вкладки одинаковые.
//!
//! ```text
//! ╭──────────────────────────────────────────────╮  строки одной части страницы лежат на общей карточке
//! │ Частота  Вернуть обычное    [ 60 Гц │ 50 Гц ] │  название — слева, управление — справа
//! │ Сколько раз в секунду…                       │  под названием — пояснение
//! ╰──────────────────────────────────────────────╯
//! ```
use crate::{facts::Facts, work::Job};
use os::{
    alloc::{
        boxed::Box,
        collections::BTreeMap,
        string::{String, ToString},
        vec::Vec,
    },
    icons::{self, Icon},
    net::Access,
    screen::*,
    ui::{Canvas, Line},
    words::Words,
};

/// Что сделать, когда нажали.
#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    Tab(usize),
    /// Найденное поиском: вкладка и строка на ней.
    Go(usize, &'static str),
    Search,
    /// Настройка: ключ и значение; `None` — убрать её, то есть вернуть обычное.
    Set(&'static str, Option<String>),
    /// Несколько настроек разом, по порядку: место для погоды — это и название, и координаты, и страна.
    Sets(Vec<(&'static str, Option<String>)>),
    /// То же, но без ответа человека за 15 секунд всё вернётся.
    Risky(&'static str, Option<String>),
    /// То же, но сразу несколько настроек: они имеют смысл только вместе.
    Risks(Vec<crate::trial::Change>),
    /// Долгое дело — в своём потоке.
    Do(Job),
    /// Писать в этом поле.
    Edit(&'static str),
    Slide(Slide),
    Dialog(Dialog),
    /// Раскрыть или свернуть часть страницы.
    Unfold(&'static str),
    /// Место, где пробуют двойной щелчок.
    Twice,
    Bar,
    /// Кнопка без слов: ключ слов для подсказки и само дело. Подсказку рисует оболочка, когда на кнопке стоит указатель.
    Named(&'static str, Box<Act>),
    /// Кого пускать в сеть: открыть список и то, что в нём выбрали.
    Access(String),
    Give(String, Access),
    // Плита поверх окна.
    Yes,
    No,
    Field(usize),
}
/// Какую плиту открыть.
#[derive(Clone, PartialEq, Debug)]
pub enum Dialog {
    City,
    /// Место для погоды: его ищут по названию в интернете.
    Place,
    Languages,
    /// Выбрать файл или папку. Второе — с какой папки начать.
    Files(Files, String),
    Join(String),
    Hidden,
    Share(usize),
    Address,
    Time,
    Server,
    /// Сертификат из файла: он сам, кому выдан и может ли подписывать другие.
    Certificate(Vec<u8>, String, bool),
    /// Своё сочетание клавиш.
    Keys,
    /// Кэш переезжает на этот диск: брать ли с собой готовые копии.
    Cache(String),
    /// Вопрос: ключ слов, о чём речь и что сделать, если «да».
    Ask(&'static str, String, Job),
}
/// Зачем выбирают файл.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Files {
    Wall,
    Garden,
    Desk,
    Layout,
    Certificate,
    Release,
    Save,
    Restore,
}
/// Что двигает ползунок.
#[derive(Clone, PartialEq, Debug)]
pub enum Slide {
    Setting(&'static str),
    Volume(u32),
    Program(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Style {
    Plain,
    /// Это выбрано сейчас.
    On,
    /// Добавить ещё одно: стоит у заголовка раздела, слева плюс, буквы сиреневые. У кнопок в строках буквы как у всех, белые:
    /// сиреневые рядом с ними похожи на кнопку, которую нажать нельзя.
    Add,
    /// Главный ответ на плите.
    Strong,
    Danger,
}
#[derive(Clone)]
pub struct Chip {
    pub text: String,
    /// Значок вместо слов.
    pub icon: Option<Icon>,
    pub act: Act,
    pub style: Style,
}
impl Chip {
    pub fn new(text: &str, act: Act) -> Chip {
        Chip { text: text.into(), icon: None, act, style: Style::Plain }
    }
    /// Кнопка-значок. Слов на ней нет, поэтому она обязана назвать подсказку: `hint` — ключ слов.
    pub fn icon(icon: Icon, hint: &'static str, act: Act) -> Chip {
        Chip { text: String::new(), icon: Some(icon), act: Act::Named(hint, Box::new(act)), style: Style::Plain }
    }
    pub fn add(text: &str, act: Act) -> Chip {
        Chip { style: Style::Add, ..Chip::new(text, act) }
    }
    pub fn strong(text: &str, act: Act) -> Chip {
        Chip { style: Style::Strong, ..Chip::new(text, act) }
    }
    pub fn danger(text: &str, act: Act) -> Chip {
        Chip { style: Style::Danger, ..Chip::new(text, act) }
    }
    pub fn on(mut self, on: bool) -> Chip {
        if on {
            self.style = Style::On;
        }
        self
    }
}
pub enum Control {
    None,
    /// Нажимается вся строка.
    Whole(Act),
    /// Одно из нескольких: кнопки в общей рамке.
    Choice(Vec<Chip>),
    Chips(Vec<Chip>),
    Switch(bool, Act),
    /// Кнопка со списком: что выбрано сейчас. Список общий с другими программами, его рисует оболочка.
    Access(String, Access),
    /// Просто слова: выбирать нечего.
    Word(&'static str),
    Slide {
        what: Slide,
        value: i32,
        low: i32,
        high: i32,
        step: i32,
        text: String,
    },
    /// Поле: настройка, что в нём сейчас, что написать в пустом. Тайное показывается точками.
    Field {
        key: &'static str,
        value: String,
        hint: String,
        secret: bool,
    },
}
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Название части страницы.
    Head,
    Line,
    /// Строка списка: сеть, устройство, диск.
    Item,
}
pub struct Row {
    /// По нему строку находят поиск и другие программы. У строк списков пусто.
    pub id: &'static str,
    pub kind: Kind,
    pub title: String,
    pub about: String,
    pub icon: Option<Icon>,
    /// Две буквы вместо значка: язык.
    pub code: Option<String>,
    pub control: Control,
    /// Кнопка слева от выключателя.
    pub also: Option<Chip>,
    /// Значение не обычное: так вернуть обычное.
    pub usual: Option<Act>,
    /// Пояснение — о беде. Или о том, что всё хорошо.
    pub trouble: bool,
    pub good: bool,
}
impl Row {
    pub fn new(id: &'static str, kind: Kind, title: &str, about: &str, control: Control) -> Row {
        Row { id, kind, title: title.into(), about: about.into(), icon: None, code: None, control, also: None, usual: None, trouble: false, good: false }
    }
}

pub struct Page<'a> {
    pub words: &'a Words,
    pub facts: &'a Facts,
    pub rows: Vec<Row>,
}
impl<'a> Page<'a> {
    pub fn new(words: &'a Words, facts: &'a Facts) -> Page<'a> {
        Page { words, facts, rows: Vec::new() }
    }
    pub fn say(&self, key: &str) -> &'static str {
        self.words.say(key)
    }
    fn add(&mut self, id: &'static str, kind: Kind, control: Control) -> &mut Row {
        let about = self.words.maybe(&(String::from(id) + "?")).unwrap_or("");
        self.rows.push(Row::new(id, kind, self.say(id), about, control));
        self.rows.last_mut().unwrap()
    }
    pub fn head(&mut self, id: &'static str) {
        self.add(id, Kind::Head, Control::None);
    }
    /// Название части и справа от него — кнопки: добавить, обновить.
    pub fn head_with(&mut self, id: &'static str, chips: Vec<Chip>) {
        self.add(id, Kind::Head, Control::Chips(chips));
    }
    /// Одно из нескольких.
    pub fn segments(&mut self, id: &'static str, chips: Vec<Chip>) -> &mut Row {
        self.add(id, Kind::Line, Control::Choice(chips))
    }
    /// Строка с кнопками.
    pub fn chips(&mut self, id: &'static str, chips: Vec<Chip>) -> &mut Row {
        self.add(id, Kind::Line, Control::Chips(chips))
    }
    /// Строка без управления: сведения.
    pub fn note(&mut self, id: &'static str, about: String) -> &mut Row {
        let row = self.add(id, Kind::Line, Control::None);
        row.about = about;
        row
    }
    pub fn now(&self, key: &str, usual: &str) -> String {
        Some(self.facts.get(key)).filter(|value| !value.is_empty()).unwrap_or(usual).into()
    }
    /// Настройка, у которой несколько готовых значений: слова и само значение. `usual` — значение, пока ничего не выбрано.
    pub fn choice(&mut self, id: &'static str, key: &'static str, usual: &str, options: &[(&str, &str)]) -> &mut Row {
        self.choose(id, key, usual, options, Act::Set)
    }
    pub fn choose(
        &mut self,
        id: &'static str,
        key: &'static str,
        usual: &str,
        options: &[(&str, &str)],
        act: fn(&'static str, Option<String>) -> Act,
    ) -> &mut Row {
        let now = self.now(key, usual);
        let chips =
            options.iter().map(|(word, value)| Chip::new(self.words.maybe(word).unwrap_or(word), act(key, Some((*value).into()))).on(*value == now)).collect();
        let row = self.segments(id, chips);
        row.usual = (now != usual).then(|| act(key, None));
        row
    }
    /// Настройка «да или нет».
    pub fn yes(&mut self, id: &'static str, key: &'static str, usual: bool) -> &mut Row {
        let on = match self.facts.get(key) {
            "yes" => true,
            "no" => false,
            _ => usual,
        };
        self.add(id, Kind::Line, Control::Switch(on, Act::Set(key, Some(if on { "no" } else { "yes" }.into()))))
    }
    pub fn switch(&mut self, id: &'static str, on: bool, act: Act) -> &mut Row {
        self.add(id, Kind::Line, Control::Switch(on, act))
    }
    /// Настройка-число. `text` получает его и пишет рядом с ползунком.
    pub fn number(&mut self, id: &'static str, key: &'static str, usual: i32, (low, high, step): (i32, i32, i32), text: impl Fn(i32) -> String) -> &mut Row {
        let value = self.facts.get(key).parse().unwrap_or(usual).clamp(low, high);
        let row = self.add(id, Kind::Line, Control::Slide { what: Slide::Setting(key), value, low, high, step, text: text(value) });
        row.usual = (value != usual).then_some(Act::Set(key, None));
        row
    }
    pub fn slide(&mut self, id: &'static str, what: Slide, value: i32) -> &mut Row {
        self.add(id, Kind::Line, Control::Slide { what, value, low: 0, high: 100, step: 5, text: value.to_string() + " %" })
    }
    pub fn field(&mut self, id: &'static str, key: &'static str, hint: &str) -> &mut Row {
        let value: String = self.facts.get(key).into();
        // Записано то же, что и так подразумевается, — возвращать нечего.
        let usual = (self.facts.has(key) && value != hint).then_some(Act::Set(key, None));
        let row = self.add(id, Kind::Line, Control::Field { key, value, hint: hint.into(), secret: false });
        row.usual = usual;
        row
    }
    pub fn item(&mut self, icon: Icon, title: &str, about: String, chips: Vec<Chip>) -> &mut Row {
        let control = if chips.is_empty() { Control::None } else { Control::Chips(chips) };
        self.rows.push(Row { icon: Some(icon), ..Row::new("", Kind::Item, title, &about, control) });
        self.rows.last_mut().unwrap()
    }
}

/// Размеры и вид строк придумал Codex: `../design/export/os_settings.h`.
pub const LINE: i32 = 20;
const TITLE_LINE: i32 = 22;
/// Поле внутри карточки — слева и справа.
const PAD: i32 = 18;
const HEAD: i32 = 44;
const FIELD: i32 = 40;

/// Слова, разложенные по строкам: одни и те же пояснения рисуются снова и снова.
#[derive(Default)]
pub struct Wrapped(BTreeMap<(u32, i32, String), Vec<String>>);
impl Wrapped {
    pub fn lines(&mut self, screen: &Screen, font: u32, text: &str, width: i32) -> Vec<String> {
        if text.is_empty() {
            return Vec::new();
        }
        let key = (font, width, String::from(text));
        if let Some(lines) = self.0.get(&key) {
            return lines.clone();
        }
        let space = screen.width(font, " ").max(4);
        let mut lines = Vec::new();
        for paragraph in text.split('\n') {
            let (mut line, mut used) = (String::new(), 0);
            for word in paragraph.split(' ') {
                let wide = screen.width(font, word);
                if !line.is_empty() && used + space + wide > width {
                    lines.push(core::mem::take(&mut line));
                    used = 0;
                }
                if !line.is_empty() {
                    line.push(' ');
                    used += space;
                }
                line.push_str(word);
                used += wide;
            }
            lines.push(line);
        }
        if self.0.len() > 200 {
            self.0.clear();
        }
        self.0.insert(key, lines.clone());
        lines
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// Правка поля: какого и что в нём.
pub struct Edit {
    pub key: &'static str,
    pub line: Line,
}

pub struct Drawing<'a> {
    pub wrapped: &'a mut Wrapped,
    pub edit: Option<&'a Edit>,
    /// Строка, к которой привёл поиск.
    pub found: Option<&'a str>,
    /// У какой программы открыт список доступа.
    pub open: Option<&'a str>,
}

// ---- Размеры строки ----

/// Сколько места управлению в строке такой ширины.
fn wide(inner: i32) -> i32 {
    (inner * 46 / 100).clamp(318, 364)
}
/// Сколько места на кнопке занимает плюс вместе с промежутком до слов.
const PLUS: i32 = 24;
/// Кнопки ряд за рядом: не помещается — на следующий ряд. Ответ — места и сколько они заняли.
fn flow(screen: &Screen, chips: &[Chip], width: i32, high: i32) -> (Vec<Rect>, (i32, i32)) {
    let (mut x, mut y, mut used, mut places) = (0, 0, 0, Vec::new());
    for chip in chips {
        let plus = if chip.style == Style::Add { PLUS } else { 0 };
        let wide = if chip.icon.is_some() { high } else { (screen.width(BODY, &chip.text) + 32 + plus).max(high).min(width) };
        if x > 0 && x + wide > width {
            (x, y) = (0, y + high + 8);
        }
        places.push(Rect::new(x, y, wide, high));
        used = used.max(x + wide);
        x += wide + 8;
    }
    (places, (used, y + high))
}
/// Переключатель «одно из»: все части в общей рамке, а не помещаются в ряд — по две в ряду.
fn parts(screen: &Screen, chips: &[Chip], inner: i32) -> (Vec<Rect>, (i32, i32)) {
    let count = chips.len() as i32;
    let texts: Vec<i32> = chips.iter().map(|chip| screen.width(BODY, &chip.text) + 24).collect();
    let (apart, most) = (6 + 2 * (count - 1), wide(inner) + 84);
    let widest = texts.iter().copied().max().unwrap_or(0);
    let even = count * widest + apart;
    let usual = if count < 3 { 264 } else { wide(inner) };
    let (total, sizes) = if even <= most {
        let total = even.max(usual);
        (total, texts.iter().map(|_| (total - apart) / count).collect())
    } else {
        let total: i32 = texts.iter().sum::<i32>() + apart;
        (total, texts)
    };
    if total > most {
        let total = (2 * widest + 8).clamp(wide(inner), most);
        let (size, pitch) = ((total - 8) / 2, FIELD - 4);
        let places = (0..count).map(|number| Rect::new(3 + number % 2 * (size + 2), 3 + number / 2 * pitch, size, FIELD - 6)).collect();
        return (places, (total, (count + 1) / 2 * pitch + 4));
    }
    let mut x = 3;
    let places = sizes.into_iter().map(|size: i32| {
        x += size + 2;
        Rect::new(x - size - 2, 3, size, FIELD - 6)
    });
    (places.collect(), (total, FIELD))
}
/// Сколько места занимает управление.
fn control(screen: &Screen, words: &Words, row: &Row, inner: i32) -> (i32, i32) {
    match &row.control {
        Control::None | Control::Whole(_) => (0, 0),
        Control::Switch(..) => (52 + row.also.as_ref().map_or(0, |chip| flow(screen, core::slice::from_ref(chip), inner, 34).1.0 + 18), 34),
        // Все такие кнопки одной ширины: по самому длинному ответу.
        Control::Access(..) => (Access::ALL.map(|access| screen.width(BODY, words.say(access.word()))).into_iter().max().unwrap_or(0) + 70, 34),
        Control::Word(text) => (screen.width(BODY, text), LINE),
        Control::Slide { .. } => (wide(inner), 36),
        Control::Field { .. } => (wide(inner), FIELD),
        Control::Choice(chips) => parts(screen, chips, inner).1,
        Control::Chips(chips) => flow(screen, chips, wide(inner) + 84, if row.kind == Kind::Item { 34 } else { 38 }).1,
    }
}
fn indent(row: &Row) -> i32 {
    if row.code.is_some() {
        56
    } else if row.icon.is_some() {
        38
    } else {
        0
    }
}
/// Ширина под название и пояснение.
fn words_width(screen: &Screen, words: &Words, row: &Row, inner: i32) -> i32 {
    let taken = control(screen, words, row, inner).0;
    inner - indent(row) - if taken > 0 { taken + 16 } else { 0 }
}
/// «Вернуть обычное» — рядом с названием, если помещается, а нет — под пояснением.
fn beside(screen: &Screen, words: &Words, row: &Row, width: i32) -> bool {
    screen.width(LABEL, &row.title) + 16 + screen.width(SMALL, words.say("usual")) <= width
}
fn text_height(screen: &Screen, words: &Words, d: &mut Drawing, row: &Row, inner: i32) -> i32 {
    let width = words_width(screen, words, row, inner);
    let lines = d.wrapped.lines(screen, BODY, &row.about, width).len() as i32;
    TITLE_LINE + lines * LINE + if row.usual.is_some() && !beside(screen, words, row, width) { LINE } else { 0 }
}
/// Где стоит строка: отступ от начала страницы, высота, первая ли она и последняя ли в своей карточке.
#[derive(Clone, Copy)]
pub struct Place {
    pub top: i32,
    pub high: i32,
    pub first: bool,
    pub last: bool,
}
pub fn layout(screen: &Screen, words: &Words, d: &mut Drawing, rows: &[Row], width: i32) -> (Vec<Place>, i32) {
    let (mut at, mut places) = (0, Vec::new());
    for (number, row) in rows.iter().enumerate() {
        let high = match row.kind {
            Kind::Head => HEAD + d.wrapped.lines(screen, BODY, &row.about, width - 8).len() as i32 * LINE + if row.about.is_empty() { 0 } else { 4 },
            kind => {
                let (text, control) = (text_height(screen, words, d, row, width - 2 * PAD), control(screen, words, row, width - 2 * PAD).1);
                (text + if kind == Kind::Item { 18 } else { 24 }).max(control + 20).max(if kind == Kind::Item { 56 } else { 60 })
            }
        };
        let edge = |near: Option<&Row>| row.kind != Kind::Head && near.is_none_or(|near| near.kind == Kind::Head);
        let (first, last) = (edge(number.checked_sub(1).map(|before| &rows[before])), edge(rows.get(number + 1)));
        places.push(Place { top: at, high, first, last });
        at += high;
    }
    (places, at)
}

// ---- Рисунок строки ----

/// Карточка: подложка нескольких строк подряд.
pub fn card(c: &mut Canvas<Act>, at: Rect) {
    c.steps.round(at, c.look.panel, 16);
    c.steps.border(at, c.look.line, 16);
}
/// `at` — место строки от края до края карточки.
pub fn draw(c: &mut Canvas<Act>, d: &mut Drawing, row: &Row, at: Rect, first: bool) {
    let look = c.look;
    let ink = if row.trouble {
        look.yellow
    } else if row.good {
        look.green
    } else {
        look.dim
    };
    if row.kind == Kind::Head {
        let mut width = at.w - 8;
        if let Control::Chips(chips) = &row.control {
            let (places, (used, _)) = flow(c.screen, chips, at.w, 34);
            for (chip, place) in chips.iter().zip(places) {
                button(c, place.moved(at.right() - used, at.y + 5), chip);
            }
            width -= used + 16;
        }
        c.short(LABEL, Rect::new(at.x + 4, at.y, width, HEAD), &row.title, look.accent);
        for (number, line) in d.wrapped.lines(c.screen, BODY, &row.about, at.w - 8).iter().enumerate() {
            c.text(BODY, at.x + 4, at.y + HEAD - 6 + number as i32 * LINE, LINE, line, ink);
        }
        return;
    }
    let inner = Rect::new(at.x + PAD, at.y, at.w - 2 * PAD, at.h);
    if !first {
        c.line(inner.x, at.y, inner.w);
    }
    let hot = match &row.control {
        Control::Whole(act) => c.zone(Rect::new(at.x + 6, at.y + 4, at.w - 12, at.h - 8), act.clone()),
        _ => false,
    };
    if hot || (!row.id.is_empty() && d.found == Some(row.id)) {
        c.steps.round(Rect::new(at.x + 6, at.y + 4, at.w - 12, at.h - 8), look.hover, 10);
    }

    // Слева: значок, название, пояснение.
    let (x, width) = (inner.x + indent(row), words_width(c.screen, c.words, row, inner.w));
    if let Some(code) = &row.code {
        let place = Rect::new(inner.x, at.y + (at.h - 30) / 2, 42, 30);
        c.steps.round(place, look.head, 7);
        c.steps.border(place, look.line, 7);
        c.center(BODY, place, code, look.soft);
    } else if let Some(icon) = row.icon {
        c.icon(icon, inner.x, at.y + (at.h - 24) / 2, 24, None);
    }
    let mut y = at.y + (at.h - text_height(c.screen, c.words, d, row, inner.w)) / 2;
    c.short(LABEL, Rect::new(x, y, width, TITLE_LINE), &row.title, look.ink);
    let usual = row.usual.as_ref().map(|act| (act.clone(), beside(c.screen, c.words, row, width)));
    if let Some((act, true)) = &usual {
        usual_button(c, x + c.screen.width(LABEL, &row.title) + 16, y + 1, act);
    }
    y += TITLE_LINE;
    for line in d.wrapped.lines(c.screen, BODY, &row.about, width) {
        c.text(BODY, x, y, LINE, &line, ink);
        y += LINE;
    }
    if let Some((act, false)) = &usual {
        usual_button(c, x, y, act);
    }

    // Справа: управление.
    let (wide, high) = control(c.screen, c.words, row, inner.w);
    let place = Rect::new(inner.right() - wide, at.y + (at.h - high) / 2, wide, high);
    match &row.control {
        Control::None | Control::Whole(_) => {}
        Control::Choice(chips) => choice(c, place, chips, &parts(c.screen, chips, inner.w).0),
        Control::Chips(chips) => buttons(c, place, chips, if row.kind == Kind::Item { 34 } else { 38 }),
        Control::Switch(on, act) => {
            if let Some(chip) = &row.also {
                buttons(c, Rect { w: wide - 70, ..place }, core::slice::from_ref(chip), 34);
            }
            switch(c, Rect::new(inner.right() - 52, at.y + (at.h - 28) / 2, 52, 28), *on, act);
        }
        Control::Access(program, now) => access(c, place, program, *now, d.open == Some(program)),
        Control::Word(text) => c.text(BODY, place.x, place.y, place.h, text, look.dim),
        Control::Slide { what, value, low, high, text, .. } => slider(c, place, what, (value - low) * 1000 / (high - low).max(1), text),
        Control::Field { key, value, hint, secret } => field(c, d.edit, place, key, value, hint, *secret),
    }
}
fn usual_button(c: &mut Canvas<Act>, x: i32, y: i32, act: &Act) {
    let text = c.say("usual");
    let place = Rect::new(x, y, c.screen.width(SMALL, text), LINE);
    let hot = c.zone(place, act.clone());
    c.text(SMALL, place.x, place.y, LINE, text, if hot { c.look.ink } else { c.look.accent });
}
fn buttons(c: &mut Canvas<Act>, at: Rect, chips: &[Chip], high: i32) {
    for (chip, place) in chips.iter().zip(flow(c.screen, chips, at.w, high).0) {
        button(c, place.moved(at.x, at.y), chip);
    }
}
/// «Одно из»: выбранное поднято и подчёркнуто.
fn choice(c: &mut Canvas<Act>, at: Rect, chips: &[Chip], places: &[Rect]) {
    let look = c.look;
    c.steps.round(at, look.field, 10);
    c.steps.border(at, look.line, 10);
    for (chip, place) in chips.iter().zip(places) {
        let (place, on) = (place.moved(at.x, at.y), chip.style == Style::On);
        let hot = c.zone(place, chip.act.clone());
        if on || hot {
            c.steps.round(place, if on { look.lift } else { look.hover }, 8);
        }
        if on {
            c.steps.round(Rect::new(place.x + place.w / 2 - 12, place.bottom() - 3, 24, 2), look.accent, 1);
        }
        c.center(BODY, place.inside(4), &chip.text, if on || hot { look.ink } else { look.dim });
    }
}
pub fn button(c: &mut Canvas<Act>, at: Rect, chip: &Chip) {
    let look = c.look;
    let hot = c.zone(at, chip.act.clone());
    let (body, ink) = match chip.style {
        Style::Strong => (look.accent, look.deep),
        Style::Danger if hot => (look.red, look.deep),
        Style::Danger => (look.lift, look.red),
        Style::Add => (if hot { look.hover } else { look.lift }, look.accent),
        Style::On => (look.lift, look.ink),
        Style::Plain => (if hot { look.hover } else { look.lift }, look.ink),
    };
    c.steps.round(at, body, 9);
    if chip.style == Style::On {
        c.steps.border(at, look.accent, 9);
    } else if hot {
        c.steps.border(at, if chip.style == Style::Strong { look.ink } else { look.edge }, 9);
    }
    match chip.icon {
        Some(icon) => c.icon(icon, at.x + (at.w - 20) / 2, at.y + (at.h - 20) / 2, 20, Some(ink)),
        None if chip.style == Style::Add => {
            // Плюс 14 × 14 из двух полосок и слова — вместе посередине кнопки.
            let left = at.x + (at.w - c.screen.width(BODY, &chip.text) - PLUS) / 2;
            let middle = at.y + at.h / 2;
            c.steps.fill(Rect::new(left, middle - 1, 14, 2), ink);
            c.steps.fill(Rect::new(left + 6, middle - 7, 2, 14), ink);
            c.short(BODY, Rect::new(left + PLUS, at.y, at.right() - 4 - left - PLUS, at.h), &chip.text, ink);
        }
        None => c.center(BODY, at.inside(4), &chip.text, ink),
    }
}
/// Кнопка со стрелкой: под ней открывается список.
fn access(c: &mut Canvas<Act>, at: Rect, program: &str, now: Access, open: bool) {
    let look = c.look;
    let hot = c.zone(at, Act::Access(program.into()));
    c.steps.round(at, if hot && !open { look.hover } else { look.lift }, 9);
    if hot || open {
        c.steps.border(at, if open { look.accent } else { look.edge }, 9);
    }
    c.text(BODY, at.x + 16, at.y, at.h, c.say(now.word()), if now == Access::Nowhere { look.dim } else { look.ink });
    c.icon(&icons::DOWN, at.right() - 28, at.y + (at.h - 18) / 2, 18, Some(look.ink));
}
fn switch(c: &mut Canvas<Act>, at: Rect, on: bool, act: &Act) {
    let look = c.look;
    let hot = c.zone(at, act.clone());
    c.steps.round(at, if on { look.green } else { look.lift }, 14);
    if hot {
        c.steps.border(at, if on { look.ink } else { look.muted }, 14);
    }
    let knob = Rect::new(if on { at.right() - 25 } else { at.x + 3 }, at.y + 3, 22, 22);
    c.steps.round(knob, if on { if look.light { look.deep } else { look.bg } } else { look.dim }, 11);
}
/// `part` — где стоит, в тысячных долях.
fn slider(c: &mut Canvas<Act>, at: Rect, what: &Slide, part: i32, text: &str) {
    let look = c.look;
    let zone = Rect { w: at.w - 102, ..at }; // справа от дорожки — число
    let hot = c.zone(zone, Act::Slide(what.clone()));
    let (track, middle) = (track_of(zone), at.y + at.h / 2);
    let x = track.x + track.w * part / 1000;
    c.steps.round(Rect::new(track.x, middle - 3, track.w, 6), look.lift, 3);
    c.steps.round(Rect::new(track.x, middle - 3, (x - track.x).max(6), 6), look.accent, 3);
    let size = if hot { 22 } else { 18 };
    c.steps.round(Rect::new(x - size / 2, middle - size / 2, size, size), look.accent, size / 2);
    c.right(LABEL, at.right(), at.y, at.h, text, look.ink);
}
/// Дорожка ползунка по месту, которое в нём нажимают.
pub fn track_of(zone: Rect) -> Rect {
    Rect::new(zone.x + 9, zone.y, zone.w - 18, zone.h)
}
fn field(c: &mut Canvas<Act>, edit: Option<&Edit>, at: Rect, key: &'static str, value: &str, hint: &str, secret: bool) {
    let look = c.look;
    let hot = c.zone(at, Act::Edit(key));
    if let Some(edit) = edit.filter(|edit| edit.key == key) {
        shown(&edit.line, secret).draw(c, at, true);
        return;
    }
    c.steps.round(at, look.field, 9);
    c.steps.border(at, if hot { look.dim } else { look.edge }, 9);
    let (text, ink) = if value.is_empty() { (hint, look.muted) } else { (value, look.ink) };
    c.short(LABEL, Rect::new(at.x + 12, at.y, at.w - 24, at.h), text, ink);
}
/// Нажали в поле: курсор — к ближайшей букве. Пароль показан точками, и букву ищем по их числу.
pub fn put(screen: &os::screen::Screen, line: &mut Line, at: Rect, x: i32) {
    let shown = shown(line, line.secret);
    let before = shown.text[..shown.field(at, true).place(screen, x)].chars().count();
    line.put(line.text.char_indices().nth(before).map_or(line.text.len(), |(at, _)| at));
}
/// Пароль на экране — точки, и курсор между ними там же, где в самом пароле.
pub fn shown(line: &Line, secret: bool) -> Line {
    if !secret {
        return line.clone();
    }
    let dots = |text: &str| "•".repeat(text.chars().count());
    let before = dots(&line.text[..line.at]);
    Line { at: before.len(), mark: line.mark.map(|mark| dots(&line.text[..mark]).len()), text: before + &dots(&line.text[line.at..]), secret: true }
}
