//! Как выглядит окно. Размеры и краски дал дизайнер: `design/DESIGN.md`, раздел «Просмотр», и `design/export/os_viewer.h`.
//!
//! Рисунок делится на части, как слои: нижние — раньше. На экран уходят только те части, что изменились, и всё, что лежит выше
//! них. Сама картинка — миллион точек — в части не входит: её кладёт `ground`, и только когда она сменилась.
use crate::{
    Act, CODES, Content, Find, Viewer,
    doc::{self, Doc},
    work::name,
};
use core::ops::Range;
use os::{
    Error, Result,
    alloc::{format, string::String, vec::Vec},
    icons::{self, Icon},
    picture::Picture,
    screen::*,
    ui::{self, Field},
};

/// До какого размера уменьшить картинку, чтобы она поместилась целиком. Маленькая остаётся как есть.
fn fit(picture: &Picture, room: Rect) -> (i32, i32) {
    let (wide, high) = (i64::from(picture.width), i64::from(picture.height));
    if picture.width <= room.w && picture.height <= room.h {
        return (picture.width, picture.height);
    }
    // Во сколько раз уменьшать, решает та сторона, которой теснее.
    let (width, height) = (i64::from(room.w), i64::from(room.h));
    let (width, height) = if wide * height > high * width { (width, high * width / wide) } else { (wide * height / high, height) };
    (width.max(1) as i32, height.max(1) as i32)
}
/// Уменьшенная картинка. Целиком в памяти её нет: строки считаются тогда, когда их рисуют. Точка результата — среднее тех точек исходной,
/// что в неё попали; у экрана всего 32 уровня красного и синего и 64 зелёного, поэтому дробную часть среднего передаёт мелкий узор (дизеринг) —
/// иначе плавные переходы цвета пошли бы полосами.
struct Smaller<'a> {
    from: &'a Picture,
    /// Какие исходные точки складываются в каждую точку результата по каждой стороне: от какой и до какой.
    across: Vec<(usize, usize)>,
    down: Vec<(usize, usize)>,
}
impl Smaller<'_> {
    fn new(from: &Picture, width: i32, height: i32) -> Smaller<'_> {
        let spans = |count: usize, all: usize| -> Vec<(usize, usize)> {
            (0..count).map(|at| (at * all / count, ((at + 1) * all).div_ceil(count).clamp(at * all / count + 1, all))).collect()
        };
        Smaller { from, across: spans(width as usize, from.width as usize), down: spans(height as usize, from.height as usize) }
    }
    /// Точки этих строк, каждая строка дополнена до четырёх байтов.
    fn rows(&self, rows: Range<usize>, out: &mut Vec<u8>) {
        const PATTERN: [[u32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
        let (line, line_from) = ((self.across.len() * 2).next_multiple_of(4), self.from.stride());
        out.clear();
        out.resize(line * rows.len(), 0);
        for (y, out) in rows.zip(out.chunks_exact_mut(line)) {
            let (top, bottom) = self.down[y];
            for (x, (&(left, right), out)) in self.across.iter().zip(out.chunks_exact_mut(2)).enumerate() {
                let (mut red, mut green, mut blue) = (0, 0, 0);
                for row in self.from.pixels[top * line_from..bottom * line_from].chunks_exact(line_from) {
                    for dot in row[left * 2..right * 2].chunks_exact(2) {
                        let dot = u32::from(u16::from_le_bytes([dot[0], dot[1]]));
                        (red, green, blue) = (red + (dot >> 11), green + (dot >> 5 & 63), blue + (dot & 31));
                    }
                }
                let count = ((right - left) * (bottom - top)) as u32;
                let pattern = PATTERN[y & 3][x & 3] * 16 + 8;
                let level = |sum: u32, most: u32| (((sum << 8) / count + pattern) >> 8).min(most);
                let dot = (level(red, 31) << 11 | level(green, 63) << 5 | level(blue, 31)) as u16;
                out.copy_from_slice(&dot.to_le_bytes());
            }
        }
    }
}

pub type Canvas<'a> = ui::Canvas<'a, Act>;
pub struct Drawn {
    pub steps: Steps,
    pub zones: Vec<ui::Zone<Act>>,
}

/// Меньше этого окно не делаем.
pub const MIN: (i32, i32) = (520, 320);
/// На столько точек стрелки сдвигают текст вбок, когда перенос выключен.
pub const SIDE_STEP: i32 = 48;
const PAD: i32 = 16;
const GAP: i32 = 10;
const BUTTON: i32 = 40;
/// Кнопка из одного значка.
const CELL: i32 = 44;
const FOOT: i32 = 44;
const SEARCH: i32 = 60;
/// Уже этого окно считается узким: на кнопках остаются одни значки.
const COMPACT: i32 = 840;

impl Viewer {
    // ---- Размеры ----

    /// Какой из трёх масштабов экрана: 100, 95 или 90 %.
    fn scale(&self) -> usize {
        match self.state.map_or(1280, |state| state.width) {
            1280.. => 0,
            1216.. => 1,
            _ => 2,
        }
    }
    fn bar_height(&self) -> i32 {
        [72, 68, 64][self.scale()]
    }
    fn head_height(&self) -> i32 {
        [64, 62, 60][self.scale()]
    }
    fn compact(&self) -> bool {
        self.size.0 < COMPACT
    }
    /// Место под картинку: в окне — всё над полосой управления, на весь экран — весь экран.
    pub fn picture_room(&self) -> Rect {
        let (width, height) = if self.window == 0 { (1120, 600) } else { self.size };
        Rect::new(0, 0, width, if self.full { height } else { height - self.bar_height() })
    }
    /// Полоса управления картинкой. На весь экран она лежит поверх картинки, у нижнего края.
    fn bar_place(&self) -> Rect {
        let (width, height) = self.size;
        if self.full {
            let wide = [1120, 1056, 992][self.scale()].min(width - 2 * PAD);
            Rect::new((width - wide) / 2, height - 20 - self.bar_height(), wide, self.bar_height())
        } else {
            Rect::new(0, height - self.bar_height(), width, self.bar_height())
        }
    }
    /// Видна ли полоса сейчас. В окне — всегда; на весь экран — пока шевелят мышь, пока указатель на ней и пока на её кнопке
    /// стоит выбор клавишей.
    pub fn bar_visible(&self) -> bool {
        if !matches!(self.content, Content::Picture(_)) {
            return false;
        }
        let under = self.over.is_some_and(|(x, y)| self.bar_place().has(x, y));
        !self.full || os::clock_us() < self.bar_until || under || self.focus.is_some()
    }
    pub fn font(&self) -> u32 {
        if self.large { TITLE } else { LABEL }
    }
    /// Расстояние между рядами текста.
    fn step(&self) -> i32 {
        if self.large { 36 } else { 28 }
    }
    fn body_top(&self) -> i32 {
        self.head_height() + if self.find.is_some() { SEARCH } else { 0 }
    }
    /// Ширина колонки с номерами строк: по самому длинному номеру.
    fn gutter(&self, lines: usize) -> i32 {
        (self.screen.width(BODY, &format!("{lines}")) + 28).max(56)
    }
    /// Место под текст: от колонки номеров до правого поля, от верхних полос до подвала.
    pub fn text_area(&self, lines: usize) -> Rect {
        let (gutter, top) = (self.gutter(lines), self.body_top());
        Rect::new(gutter + 20, top, self.size.0 - 30 - (gutter + 20), self.size.1 - FOOT - top)
    }
    /// Нужна ли дорожка прокрутки вбок: перенос выключен, и самая длинная строка не помещается.
    fn sideways(&self, widest: i32, lines: usize) -> bool {
        !self.wrap && widest > self.text_area(lines).w
    }
    /// Высота, которая остаётся рядам текста.
    fn rows_height(&self, widest: i32, lines: usize) -> i32 {
        self.text_area(lines).h - if self.sideways(widest, lines) { 20 } else { 0 }
    }
    /// Сколько целых рядов помещается в окне.
    pub fn rows_fit(&self, widest: i32) -> usize {
        let lines = if let Content::Text(doc) = &self.content { doc.lines.len() } else { 1 };
        ((self.rows_height(widest, lines) - 24) / self.step()).max(0) as usize
    }
    /// Дорожка прокрутки вниз: где она, длина бегунка, его сдвиг и на сколько рядов текст длиннее окна. Всё помещается — её нет.
    fn track(&self) -> Option<(Rect, i32, i32, usize)> {
        let Content::Text(doc) = &self.content else { return None };
        let (seen, all) = (self.rows_fit(doc.widest), doc.rows.len());
        if all <= seen || seen == 0 {
            return None;
        }
        let area = self.text_area(doc.lines.len());
        let long = self.rows_height(doc.widest, doc.lines.len()) - 20;
        let track = Rect::new(self.size.0 - 12, area.y + 10, 4, long);
        let grip = (long as i64 * seen as i64 / all as i64).clamp(28, long as i64) as i32;
        let free = (all - seen) as i64;
        Some((track, grip, ((long - grip) as i64 * self.top.min(all - seen) as i64 / free) as i32, all - seen))
    }
    /// Бегунок: за него тащат.
    pub fn grip(&self) -> Option<Rect> {
        self.track().map(|(track, grip, at, _)| Rect::new(track.x - 8, track.y + at, 20, grip))
    }
    /// Бегунок перетащили так, что его верх на высоте `y`: какой ряд теперь верхний.
    pub fn dragged(&self, y: i32) -> Option<usize> {
        let (track, grip, _, rows) = self.track()?;
        let free = (track.h - grip).max(1);
        Some(((y - track.y).clamp(0, free) as i64 * rows as i64 / free as i64) as usize)
    }

    // ---- Слова ----

    /// Имя файла, которое помещается в `width`: если тесно, от имени остаётся начало с многоточием и расширение.
    fn short_name(&self, font: u32, width: i32) -> String {
        let whole = name(&self.path);
        if self.screen.width(font, whole) <= width {
            return whole.into();
        }
        match whole.rsplit_once('.').filter(|(stem, tail)| !stem.is_empty() && tail.chars().count() <= 8) {
            Some((stem, tail)) => {
                let tail = format!(".{tail}");
                format!("{}{tail}", self.screen.fit(font, stem, (width - self.screen.width(font, &tail)).max(20)))
            }
            None => self.screen.fit(font, whole, width),
        }
    }
    /// Что написать в подсказке у кнопки: ключ слов и клавиши. Подсказка нужна кнопке, на которой слов нет.
    pub fn hint(&self, act: Act) -> Option<(&'static str, &'static str)> {
        let tight = self.compact();
        Some(match act {
            Act::Prev => ("prev", "←"),
            Act::Next => ("next", "→"),
            Act::Full if self.full => ("window", "F11"),
            Act::Full => ("full", "F11"),
            Act::FindClose => ("find.close", "Esc"),
            Act::Wall => ("wall", "F9"),
            Act::Wrap if tight => ("wrap", ""),
            Act::Large if tight => ("large", ""),
            Act::Find if tight => ("find", "Ctrl+F"),
            Act::FindBack if tight => ("find.back", "Shift+Enter"),
            Act::FindNext if tight => ("find.next", "Enter"),
            _ => return None,
        })
    }

    // ---- Рисунок ----

    /// Фон и сама картинка. `whole` — всё окно; иначе — только место, где лежала полоса поверх картинки: полоса ушла, и под
    /// ней надо вернуть точки. Картинка — это почти два мегабайта, и второй раз в памяти ей лежать незачем: она уходит на экран полосами,
    /// каждая сразу. Последняя остаётся в `steps` — вместе с ней появится то, что лежит поверх картинки.
    pub fn ground(&self, steps: &mut Steps, whole: bool) -> Result {
        let (width, height) = self.size;
        let area = if whole { Rect::new(0, 0, width, height) } else { Rect::new(0, (self.bar_place().y - 12).max(0), width, height) };
        let area = Rect::new(area.x, area.y, area.w, (height - area.y).max(0));
        steps.fill(area, self.look.bg);
        let Content::Picture(picture) = &self.content else { return Ok(()) };
        let room = self.picture_room();
        let (wide, high) = fit(picture, room);
        let smaller = ((wide, high) != (picture.width, picture.height)).then(|| Smaller::new(picture, wide, high));
        let (x, y) = (room.x + (room.w - wide) / 2, room.y + (room.h - high) / 2);
        let line = (wide as usize * 2).next_multiple_of(4);
        // По целым строкам: один шаг рисунка — не длиннее 64 КБ.
        let rows = (60000 / line.max(1)).max(1) as i32;
        let (first, last) = ((area.y - y).max(0), (area.bottom() - y).min(high));
        let (mut row, mut band) = (first, Vec::new());
        while row < last {
            let now = rows.min(last - row);
            if row > first {
                self.screen.draw(self.window, steps)?;
                steps.clear();
            }
            let part = row as usize..(row + now) as usize;
            let pixels = match &smaller {
                Some(smaller) => {
                    smaller.rows(part, &mut band);
                    &band[..]
                }
                None => &picture.pixels[part.start * line..part.end * line],
            };
            steps.pixels(Rect::new(x, y + row, wide, now), pixels);
            row += now;
        }
        Ok(())
    }
    /// Части рисунка, нижние — первыми. `hot` — какое место этой части сейчас под указателем.
    pub fn parts(&self, hot: &dyn Fn(usize) -> Option<usize>) -> Vec<Drawn> {
        let mut all: Vec<Drawn> = Vec::new();
        let mut part = |draw: &dyn Fn(&mut Canvas)| {
            let mut canvas = Canvas::new(&self.screen, self.look, &self.words, hot(all.len()));
            draw(&mut canvas);
            all.push(Drawn { steps: canvas.steps, zones: canvas.zones });
        };
        match &self.content {
            Content::Picture(picture) => {
                // Вся картинка — место для двойного щелчка «на весь экран».
                part(&|c| {
                    c.zone(self.picture_room(), Act::Picture);
                });
                if self.bar_visible() {
                    part(&|c| self.picture_bar(c, picture));
                }
            }
            Content::Text(doc) => {
                part(&|c| self.body(c, doc));
                part(&|c| self.head(c, doc));
                if let Some(find) = &self.find {
                    part(&|c| self.search_bar(c, find));
                }
                part(&|c| self.foot(c, doc));
            }
            Content::Nothing if self.loading.is_some() => part(&|c| self.reading(c)),
            // Запустили без файла — из списка программ. Пустое окно ничего не объясняет: скажем, как сюда попадают файлы.
            Content::Nothing if self.path.is_empty() => part(&|c| {
                self.notice(c, &icons::PICTURE, self.look.accent, "nothing", 0);
                let (width, height) = self.size;
                let across = Rect::new((width - 640).max(2 * PAD) / 2, height / 2 + 52 - 15, 640.min(width - 2 * PAD), 30);
                c.center(LABEL, across, c.say("nothing.how"), c.look.soft);
            }),
            Content::Nothing => {}
            Content::Empty => part(&|c| self.notice(c, &icons::TEXT, self.look.blue, "empty", 0)),
            Content::Failed(why) => part(&|c| self.failure(c, *why)),
        }
        all
    }
    /// Кнопка: значок и, если дали, слово. `on` — режим включён: у него черта снизу. `plain` — в покое без подложки.
    /// `able: false` — сейчас нажимать нечего: кнопка бледная и не нажимается.
    #[allow(clippy::too_many_arguments)]
    fn tool(&self, c: &mut Canvas, at: Rect, icon: Icon, text: &str, act: Act, on: bool, plain: bool, able: bool) {
        let look = c.look;
        let hot = able && c.zone(at, act);
        let ink = if !able {
            look.muted
        } else if on {
            look.accent
        } else {
            look.ink
        };
        if !able {
            c.steps.round(at, look.field, 9);
        } else if hot {
            c.steps.round(at, look.hover, 9);
            c.steps.border(at, look.edge, 9);
        } else if on || !plain {
            c.steps.round(at, look.lift, 9);
        }
        // Значок, зазор и слово стоят посередине кнопки вместе.
        let wide = if text.is_empty() { 22 } else { 30 + c.screen.width(BODY, text) };
        let x = at.x + (at.w - wide) / 2;
        c.icon(icon, x, at.y + (at.h - 22) / 2, 22, Some(ink));
        if !text.is_empty() {
            c.text(BODY, x + 30, at.y, at.h, text, ink);
        }
        if on {
            c.steps.fill(Rect::new(at.x + (at.w - 24) / 2, at.bottom() - 4, 24, 2), look.accent);
        }
        if able && self.focus == Some(act) {
            // Выбранное клавишей обведено снаружи.
            c.steps.border(at.inside(-3), look.accent, 11);
            c.steps.border(at.inside(-4), look.accent, 12);
        }
    }
    /// Полоса под картинкой: имя и размер, листание, «сделать обоями», «на весь экран».
    fn picture_bar(&self, c: &mut Canvas, picture: &Picture) {
        let (look, at, tight) = (c.look, self.bar_place(), self.compact());
        if self.full {
            // Поверх картинки полоса плавает: тень, почти непрозрачная подложка, рамка.
            c.steps.shape(at.moved(0, 8), 0x90 << 24 | look.shadow, 16, 0, 60);
            c.steps.shape(at, 0xF5 << 24 | look.pop, 16, 0, 0);
            c.steps.border(at, look.edge, 16);
        } else {
            c.steps.fill(at, look.head);
            c.line(at.x, at.y, at.w);
        }
        let top = at.y + (at.h - BUTTON) / 2;
        // Справа: на весь экран и обои.
        let wide = if tight { CELL } else { 84 };
        let full = Rect::new(at.right() - PAD - wide, top, wide, BUTTON);
        self.tool(c, full, if self.full { &icons::WINDOW } else { &icons::FULLSCREEN }, if tight { "" } else { "F11" }, Act::Full, false, false, true);
        let wide = if tight { CELL } else { 188 };
        let wall = Rect::new(full.x - GAP - wide, top, wide, BUTTON);
        self.tool(c, wall, &icons::DESKTOP, if tight { "" } else { c.say("wall") }, Act::Wall, false, false, true);
        // Посередине: листание и «3 из 12».
        let here = self.folder.iter().position(|(one, _)| one == name(&self.path));
        let count = here.map(|at| format!("{} {} {}", at + 1, c.say("of"), self.folder.len())).unwrap_or_default();
        let middle = (c.screen.width(LABEL, &count) + 24).max(104);
        let group = CELL + middle + CELL;
        let x = (at.x + (at.w - group) / 2).min(wall.x - PAD - group).max(at.x + PAD);
        self.tool(c, Rect::new(x, top, CELL, BUTTON), &icons::PREV, "", Act::Prev, false, false, here.is_some_and(|at| at > 0));
        c.center(LABEL, Rect::new(x + CELL, at.y, middle, at.h), &count, look.ink);
        self.tool(
            c,
            Rect::new(x + CELL + middle, top, CELL, BUTTON),
            &icons::NEXT,
            "",
            Act::Next,
            false,
            false,
            here.is_some_and(|at| at + 1 < self.folder.len()),
        );
        // Слева: значок, имя, размер в точках и вес.
        let room = x - PAD - (at.x + 56);
        if room > 40 {
            let middle = at.y + at.h / 2;
            let (icon, tint) = if picture.torn { (&icons::WARNING, Some(look.yellow)) } else { (&icons::PICTURE, None) };
            c.icon(icon, at.x + PAD, middle - 14, 28, tint);
            c.text(LABEL, at.x + 56, middle - 23, 22, &self.short_name(LABEL, room), look.ink);
            let size = picture.source;
            // Вес файла знает список папки; пока его читают, показан один размер.
            let weight = here.map(|at| format!("   ·   {}", self.words.size(self.folder[at].1))).unwrap_or_default();
            let about = format!("{} × {}{weight}", size.0, size.1);
            // Без этих слов серую половину приняли бы за саму картинку.
            let about = if picture.torn { format!("{}   ·   {about}", c.say("torn")) } else { about };
            c.short(BODY, Rect::new(at.x + 56, middle + 2, room, 20), &about, look.soft);
        }
    }
    /// Кнопки верхней полосы текста, справа налево: весь экран, поиск, кодировка, крупные буквы, перенос.
    fn head_buttons(&self) -> [Rect; 5] {
        let (tight, top) = (self.compact(), (self.head_height() - BUTTON) / 2);
        let mut right = self.size.0 - PAD;
        [if tight { CELL } else { 84 }, if tight { CELL } else { 110 }, 152, if tight { CELL } else { 118 }, if tight { CELL } else { 124 }].map(|wide| {
            right -= wide;
            let at = Rect::new(right, top, wide, BUTTON);
            right -= GAP;
            at
        })
    }
    fn head(&self, c: &mut Canvas, doc: &Doc) {
        let (look, tight, high) = (c.look, self.compact(), self.head_height());
        c.steps.fill(Rect::new(0, 0, self.size.0, high), look.head);
        c.line(0, high - 1, self.size.0);
        let [full, find, code, large, wrap] = self.head_buttons();
        let word = |key: &'static str| if tight { "" } else { self.words.say(key) };
        // Та же кнопка, что под картинкой: весь экран и обратно.
        self.tool(c, full, if self.full { &icons::WINDOW } else { &icons::FULLSCREEN }, if tight { "" } else { "F11" }, Act::Full, false, true, true);
        self.tool(c, wrap, &icons::WRAP, word("wrap"), Act::Wrap, self.wrap, true, true);
        self.tool(c, large, &icons::LETTERS, word("large"), Act::Large, self.large, true, true);
        self.tool(c, find, &icons::SEARCH, word("find"), Act::Find, self.find.is_some(), true, true);
        // Кодировка: подложка видна всегда, справа стрелка «есть список».
        let name = CODES.iter().find(|(number, _)| *number == doc.encoding).map_or("?", |(_, name)| name);
        let hot = c.zone(code, Act::Codes);
        c.steps.round(code, if hot { look.hover } else { look.lift }, 9);
        if hot || self.codes {
            c.steps.border(code, if self.codes { look.accent } else { look.edge }, 9);
        }
        c.icon(&icons::ENCODING, code.x + 12, code.y + 9, 22, Some(look.ink));
        c.text(BODY, code.x + 42, code.y, code.h, name, look.ink);
        c.icon(&icons::DOWN, code.right() - 28, code.y + 11, 18, Some(look.soft));
        if self.focus == Some(Act::Codes) {
            c.steps.border(code.inside(-3), look.accent, 11);
            c.steps.border(code.inside(-4), look.accent, 12);
        }
        c.icon(&icons::TEXT, PAD, (high - 28) / 2, 28, Some(look.blue));
        let room = wrap.x - PAD - 56;
        c.text(LABEL, 56, 0, high, &self.short_name(LABEL, room.max(20)), look.ink);
    }
    /// Строка поиска под верхней полосой.
    fn search_bar(&self, c: &mut Canvas, find: &Find) {
        let (look, tight, top) = (c.look, self.compact(), self.head_height());
        let at = Rect::new(0, top, self.size.0, SEARCH);
        c.steps.fill(at, look.head);
        c.line(0, at.bottom() - 1, at.w);
        let y = top + (SEARCH - BUTTON) / 2;
        let close = Rect::new(at.w - PAD - CELL, y, CELL, BUTTON);
        let any = !find.hits.is_empty();
        let wide = if tight { CELL } else { 124 };
        let next = Rect::new(close.x - GAP - wide, y, wide, BUTTON);
        let wide = if tight { CELL } else { 110 };
        let back = Rect::new(next.x - GAP - wide, y, wide, BUTTON);
        self.tool(c, close, &icons::CLOSE, "", Act::FindClose, false, true, true);
        self.tool(c, next, &icons::DOWN, if tight { "" } else { c.say("find.next") }, Act::FindNext, false, false, any);
        self.tool(c, back, &icons::UP, if tight { "" } else { c.say("find.back") }, Act::FindBack, false, false, any);
        // Счётчик: «2 из 4» или «Ничего не найдено»; пока ничего не набрано — пусто.
        let (count, color) = match (find.line.text.is_empty(), any) {
            (true, _) => (String::new(), look.soft),
            (_, false) => (c.say("find.none").into(), look.soft),
            _ => (format!("{} {} {}{}", find.now + 1, c.say("of"), find.hits.len(), if find.hits.len() == doc::MOST { "+" } else { "" }), look.accent),
        };
        let wide = (c.screen.width(BODY, &count) + 10).max(if tight { 90 } else { 182 });
        let counter = Rect::new(back.x - GAP - wide, top, wide, SEARCH);
        c.center(BODY, counter, &count, color);
        let field = Rect::new(PAD, top + (SEARCH - 44) / 2, (counter.x - PAD - PAD).max(80), 44);
        c.zone(field, Act::Field);
        let hint = c.say(if tight { "find" } else { "find.hint" });
        c.field(Field { hint, ..find_field(field, find) });
    }
    /// Сам текст: колонка номеров, ряды, найденное, дорожки прокрутки.
    fn body(&self, c: &mut Canvas, doc: &Doc) {
        let look = c.look;
        let area = self.text_area(doc.lines.len());
        let gutter = area.x - 20;
        c.steps.fill(Rect::new(0, area.y, self.size.0, area.h), look.panel);
        c.steps.fill(Rect::new(0, area.y, gutter - 1, area.h), look.head);
        c.steps.fill(Rect::new(gutter - 1, area.y, 1, area.h), look.line);
        let (font, step, high) = (self.font(), self.step(), self.rows_height(doc.widest, doc.lines.len()));
        let seen = self.rows_fit(doc.widest);
        let first = area.y + (high - seen as i32 * step) / 2;
        let mut widths = self.widths.borrow_mut();
        // Краски найденного: подложка и черта у всех совпадений; у выбранного — заливка главным цветом.
        let (found, mark) = if look.light { (0xDCF5EF, look.green) } else { (0x203839, look.green) };
        let hits = self.find.as_ref().map_or(&[][..], |find| &find.hits[..]);
        let chosen = self.find.as_ref().and_then(|find| find.hits.get(find.now));
        let glyph = c.screen.line(font);
        for (place, row) in doc.rows.iter().enumerate().skip(self.top).take(seen) {
            let y = first + (place - self.top) as i32 * step;
            if row.from == 0 {
                c.right(BODY, gutter - 14, y, step, &format!("{}", row.line + 1), look.dim);
            }
            let line = &doc.lines[row.line];
            // Когда перенос выключен, текст сдвинут влево на `left` точек: показываем только целые знаки, которые попали в окно.
            let (mut from, mut x) = (row.from, area.x - self.left);
            for (at, sign) in line[row.from..row.to].char_indices() {
                if x >= area.x {
                    break;
                }
                x += widths.of(c.screen, font, sign);
                from = row.from + at + sign.len_utf8();
            }
            let (mut to, mut right) = (from, x);
            for (at, sign) in line[from..row.to].char_indices() {
                let wide = widths.of(c.screen, font, sign);
                if right + wide > area.right() {
                    break;
                }
                right += wide;
                to = from + at + sign.len_utf8();
            }
            // Найденное в этом ряду: подложка под буквами. Слово, разрезанное переносом, выделено в обоих рядах.
            let mut over: Vec<(i32, &str)> = Vec::new();
            for hit in hits.iter().filter(|hit| hit.line == row.line && hit.from < to && hit.to > from) {
                let (a, b) = (hit.from.max(from), hit.to.min(to));
                let left = x + widths.text(c.screen, font, &line[from..a]);
                let wide = widths.text(c.screen, font, &line[a..b]);
                let spot = Rect::new(left - 2, y + (step - glyph) / 2, wide + 4, glyph);
                if chosen == Some(hit) {
                    c.steps.round(spot, look.accent, 4);
                    over.push((left, &line[a..b]));
                } else {
                    c.steps.round(spot, found, 4);
                    c.steps.fill(Rect::new(spot.x, spot.bottom() - 2, spot.w, 2), mark);
                }
            }
            c.text(font, x, y, step, &line[from..to], look.ink);
            for (left, text) in over {
                c.text(font, left, y, step, text, look.deep); // буквы выбранного совпадения — поверх его заливки
            }
        }
        drop(widths);
        // Дорожка вниз.
        if let Some((track, grip, at, _)) = self.track() {
            let rail = if look.light { 0xE6EBF4 } else { 0x272E40 };
            let hot = c.zone(Rect::new(track.x - 8, track.y, 20, track.h), Act::Track);
            c.steps.round(track, rail, 2);
            let wide = if hot { 8 } else { 4 };
            c.steps.round(Rect::new(track.x + 2 - wide / 2, track.y + at, wide, grip), if hot { look.accent } else { look.muted }, wide / 2);
        }
        // Дорожка вбок: только показывает, где мы; двигают стрелками.
        if self.sideways(doc.widest, doc.lines.len()) {
            let rail = if look.light { 0xE6EBF4 } else { 0x272E40 };
            let track = Rect::new(area.x, area.bottom() - 12, area.w, 4);
            c.steps.round(track, rail, 2);
            let grip = (track.w as i64 * area.w as i64 / doc.widest.max(1) as i64).clamp(28, track.w as i64) as i32;
            let free = (doc.widest - area.w).max(1) as i64;
            c.steps.round(Rect::new(track.x + ((track.w - grip) as i64 * self.left as i64 / free) as i32, track.y, grip, 4), look.muted, 2);
        }
    }
    /// Подвал текста: номер строки и клавиши. Клавиши зависят от того, что сейчас открыто.
    fn foot(&self, c: &mut Canvas, doc: &Doc) {
        let look = c.look;
        let at = Rect::new(0, self.size.1 - FOOT, self.size.0, FOOT);
        c.steps.fill(at, look.head);
        c.line(0, at.y, at.w);
        // Номер строки файла, которой принадлежит верхний видимый ряд. А когда ищут — той, где найденное: на неё человек и смотрит.
        let hit = self.find.as_ref().and_then(|find| find.hits.get(find.now)).map(|hit| hit.line);
        let line = hit.or_else(|| doc.rows.get(self.top).map(|row| row.line)).map_or(1, |line| line + 1);
        let read = if doc.more && !self.compact() { format!(" {}", c.say("read")) } else { String::new() };
        let place = format!("{} {line} {} {}{read}", c.say("line"), c.say("of"), doc.lines.len());
        c.text(LABEL, PAD, at.y, at.h, &place, look.ink);
        let left = PAD + c.screen.width(LABEL, &place) + 24;
        if doc.more {
            // Файл показан не весь: вместо клавиш — предупреждение.
            let text = c.say("partial");
            let x = (at.w - PAD - c.screen.width(BODY, text)).max(left + 28);
            c.icon(&icons::WARNING, x - 28, at.y + 12, 20, Some(look.yellow));
            c.short(BODY, Rect::new(x, at.y, at.w - PAD - x, at.h), text, look.soft);
            return;
        }
        let found = self.find.as_ref().is_some_and(|find| !find.hits.is_empty());
        let keys: &[(&str, &str)] = if self.codes {
            &[("↑ ↓", "key.code"), ("Enter", "key.choose"), ("Esc", "key.cancel")]
        } else if self.find.is_some() && found {
            &[("Shift+Enter", "find.back"), ("Enter", "find.next"), ("Esc", "find.close")]
        } else if self.find.is_some() {
            &[("Esc", "find.close")]
        } else {
            &[("F11", if self.full { "window" } else { "full" }), ("↑ ↓", "key.line"), ("PgUp  PgDn", "key.page"), ("Ctrl+F", "find")]
        };
        // Пары стоят у правого края; если тесно, слева убираются целые пары.
        let wide = |(key, word): &(&str, &str)| c.screen.width(SMALL, key) + 14 + 8 + c.screen.width(SMALL, self.words.say(word));
        let mut x = at.w - PAD;
        let mut placed: Vec<(i32, &(&str, &str))> = Vec::new();
        for pair in keys.iter().rev() {
            let start = x - wide(pair);
            if start < left {
                break;
            }
            placed.push((start, pair));
            x = start - 18;
        }
        for (start, (key, word)) in placed {
            c.key(start, at.y + (FOOT - 24) / 2, key, self.words.say(word));
        }
    }
    /// Кнопка, под которой открывается список кодировок.
    pub fn codes_button(&self) -> Rect {
        self.head_buttons()[2]
    }
    fn notice(&self, c: &mut Canvas, icon: Icon, tint: u32, key: &str, lift: i32) {
        let (width, height) = self.size;
        c.steps.fill(Rect::new(0, 0, width, height), c.look.bg);
        let middle = height / 2 - lift;
        c.icon(icon, (width - 56) / 2, middle - 44 - 28, 56, Some(tint));
        let across = Rect::new((width - 640).max(2 * PAD) / 2, 0, 640.min(width - 2 * PAD), 30);
        c.center(TITLE, across.moved(0, middle + 16 - 15), c.say(key), c.look.ink);
        c.center(LABEL, across.moved(0, middle + 52 - 15), &self.short_name(LABEL, across.w), c.look.soft);
    }
    /// Файл читается. Сколько уже прочитано, видно по полосе и процентам — таким же, как при копировании в «Файлах». Прочитан весь, а картинки
    /// ещё нет — модуль её разбирает, и об этом сказано словами: полная полоса, которая стоит на месте, только обманет.
    fn reading(&self, c: &mut Canvas) {
        let making = self.coming.is_some_and(|(_, making)| making);
        self.notice(c, &icons::CLOCK, self.look.accent, if making { "making" } else { "loading" }, 0);
        let Some((percent, false)) = self.coming else { return };
        let (width, middle) = (self.size.0, self.size.1 / 2);
        let wide = 320.min(width - 2 * PAD);
        let bar = Rect::new((width - wide) / 2, middle + 86, wide, 10);
        c.steps.round(bar, c.look.edge, 5);
        c.steps.round(Rect { w: (wide * percent as i32 / 100).max(10), ..bar }, c.look.accent, 5);
        c.center(BODY, Rect::new(bar.x, middle + 118 - 15, wide, 30), &c.say("percent").replace('#', &format!("{percent}")), c.look.soft);
    }
    /// Файл не прочитался: почему, что проверить и кнопка «Повторить».
    fn failure(&self, c: &mut Canvas, why: Error) {
        // Диск отказал — это одно; «такой файл открыть нечем» — другое: повторять тут незачем.
        let unknown = matches!(why, Error::NOT_FOUND | Error::BAD_VALUE | Error::ABSENT | Error::BAD_MODULE);
        // И третье: файл цел, но памяти сейчас не хватило. Её могли занять другие программы.
        let (what, advice) = match why {
            _ if unknown => ("unknown", ""),
            Error::NO_MEMORY | Error::TOO_BIG => ("memory", "memory.check"),
            _ => ("failed", "failed.check"),
        };
        self.notice(c, &icons::WARNING, c.look.red, what, 48);
        if unknown {
            return;
        }
        let (width, middle, look) = (self.size.0, self.size.1 / 2, c.look);
        c.center(LABEL, Rect::new(PAD, middle + 38 - 15, width - 2 * PAD, 30), c.say(advice), look.soft);
        let button = Rect::new((width - 164) / 2, middle + 100 - 20, 164, BUTTON);
        let hot = c.zone(button, Act::Retry);
        c.steps.round(button, look.accent, 9);
        if hot {
            c.steps.border(button.inside(3), look.deep, 6);
        }
        let wide = 30 + c.screen.width(BODY, c.say("retry"));
        let x = button.x + (button.w - wide) / 2;
        c.icon(&icons::RESTART, x, button.y + 9, 22, Some(look.deep));
        c.text(BODY, x + 30, button.y, button.h, c.say("retry"), look.deep);
    }
}
/// Поле поиска. Одно и то же и рисуем, и спрашиваем, к какой букве нажали.
pub fn find_field(at: Rect, find: &crate::Find) -> Field<'_> {
    Field { search: true, ..find.line.field(at, find.typing) }
}
