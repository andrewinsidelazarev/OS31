//! Окна о программах: первый запуск, выбор группы, новое имя группы, поиск пропавшей.
use crate::{
    canvas::{Act, Canvas},
    hunt::Hit,
    places, play,
    popup::{Extra, buttons, message, middle},
    shelf::{self, App, THEMES},
};
use os::{
    alloc::{format, string::String, vec, vec::Vec},
    icons::{self, Icon},
    net::Access,
    screen::*,
    ui::Line,
    words::Words,
};

const WIDE: i32 = 640;
const CHIP: i32 = 34;
/// Подпись, зазор, переключатель и зазор до следующего.
const NET: i32 = 26 + 4 + 40 + 8;
/// Длиннее имя группы не бывает: оно стоит и на кнопке, и в меню.
pub const LONGEST: usize = 24;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum What {
    /// Программу запускают в первый раз.
    #[default]
    First,
    /// Программа знакомая, но просит прав, которых у неё нет.
    Rights,
    /// Добавить в «Пуск», не запуская.
    Add,
    /// Перенести в другую группу.
    Group,
    /// Дискету уже запускали: с чем запустить теперь.
    Disk,
    /// То же, но спросили сами, из меню: можно только запомнить.
    Tune,
    /// Новое имя группы.
    Rename,
}
#[derive(Default)]
pub struct Ask {
    pub what: What,
    pub app: App,
    /// О каких правах просит, через пробел.
    pub rights: String,
    /// Просит и сеть: насколько далеко её пускать. Поэтому самого права `net` в списке нет — вместо него выбор.
    pub access: Option<Access>,
    /// Игра Evo: то, что она сохранит, пропадёт при сбросе.
    pub lost: bool,
    /// Спросить ли, добавлять ли в «Пуск», и что сейчас отвечено.
    pub offer: bool,
    pub add: bool,
    pub group: String,
    /// Имя новой группы, пока его набирают.
    pub typing: Option<Line>,
    /// Человек уже решил, что это та самая программа (`verify::Doubt`): служба programs ждёт его слова, даже если прав программа не просит.
    pub sure: bool,
    /// Файл, который программе дали открыть («Открыть с помощью»); пусто — просто запуск.
    pub open: String,
}

/// Слова, в которых `%` — имя программы или группы.
pub fn with(words: &Words, key: &str, name: &str) -> String {
    words.say(key).replace('%', name)
}
/// Где лежит программа, словами: «Карта Evo › GAMES».
pub fn whereabouts(words: &Words, path: &str) -> String {
    let mut parts = path[1..].split('/');
    let disk = places::disk_title(words, &format!("/{}", parts.next().unwrap_or("")), "");
    let mut folders: Vec<&str> = parts.collect();
    folders.pop();
    [&[disk.as_str()], &folders[..]].concat().join(" › ")
}

impl Ask {
    /// Выбирают ли здесь, как запускать дискету.
    pub fn tunes(&self) -> bool {
        matches!(self.what, What::First | What::Disk | What::Tune) && self.app.disk() && self.typing.is_none()
    }
    /// Запустится ли из этого окна игра Evo.
    fn plays(&self) -> bool {
        !matches!(self.what, What::Add | What::Group | What::Rename) && self.app.evo() != 0 && self.typing.is_none()
    }
    /// Показаны ли группы.
    fn grouping(&self) -> bool {
        matches!(self.what, What::Add | What::Group) || self.offer && self.add
    }
    /// Что сделает Enter, если ничего не выбрано.
    pub fn usual(&self) -> Act {
        match self.what {
            _ if self.typing.is_some() => Act::Named,
            What::Group | What::Rename => Act::Close,
            _ => Act::Launch,
        }
    }
    fn title(&self, words: &Words) -> String {
        let key = match self.what {
            What::First => "first.title",
            What::Rights => "ask.title",
            What::Add => "add.title",
            What::Group => "move.title",
            What::Disk | What::Tune => "disk.title",
            What::Rename => "rename.title",
        };
        with(words, key, &if self.what == What::Rename { shelf::title(words, &self.group) } else { self.app.title(words) })
    }
    /// Кнопки групп и их места, считая от левого верхнего угла. Последняя — «Новая группа…».
    fn chips(&self, c: &Canvas, extra: &Extra) -> Vec<(Rect, String, Act)> {
        let mut groups: Vec<String> = THEMES.iter().map(|(theme, _)| String::from(*theme)).collect();
        groups.extend(extra.shelf.groups().into_iter().filter(|group| group.starts_with('=')));
        if !groups.contains(&self.group) {
            groups.push(self.group.clone()); // только что придумана
        }
        let mut chips: Vec<_> = groups.into_iter().map(|group| (shelf::title(c.words, &group), Act::Pick(group))).collect();
        chips.push((c.say("group.new").into(), Act::NewGroup));
        let (mut x, mut y) = (0, 0);
        let mut place = |text: &str| {
            let wide = c.screen.width(BODY, text) + 28;
            if x > 0 && x + wide > WIDE - 48 {
                (x, y) = (0, y + CHIP + 8);
            }
            let at = Rect::new(x, y, wide, CHIP);
            x += wide + 8;
            at
        };
        chips.into_iter().map(|(text, act)| (place(&text), text, act)).collect()
    }
    pub fn draw(&self, c: &mut Canvas, extra: &Extra) -> Rect {
        let look = c.look;
        let rights: Vec<&str> = self.rights.split_whitespace().filter(|right| *right != "net").collect();
        let chips = if self.grouping() && self.typing.is_none() { self.chips(c, extra) } else { Vec::new() };
        // Сначала — сколько места нужно, потом плита, потом всё, что на ней.
        let warnings = if self.plays() { play::warnings(c.words, self.lost) } else { Vec::new() };
        let mut high = 72 + 66;
        high += if self.tunes() { play::HIGH } else { 0 };
        high += if warnings.is_empty() { 0 } else { warnings.len() as i32 * 26 + 8 };
        high += if rights.is_empty() { 0 } else { 30 + rights.len() as i32 * 26 + 8 };
        high += if self.access.is_some() { NET } else { 0 };
        high += if self.offer { 44 } else { 0 };
        high += chips.last().map_or(0, |(at, ..)| 30 + at.bottom() + 10);
        high += if self.typing.is_some() { 30 + 44 + 10 } else { 0 };
        let plate = middle(WIDE, high, extra.size);
        c.plate(plate, 16);
        let (left, wide) = (plate.x + 24, WIDE - 48);
        let icon: Icon = match self.what {
            What::Rights => &icons::LOCK,
            What::Rename => &icons::RENAME,
            _ => self.app.icon(),
        };
        c.icon(icon, left, plate.y + 24, 28, None);
        c.short(LABEL, Rect::new(left + 44, plate.y + 20, wide - 44, 36), &self.title(c.words), look.ink);
        let mut top = plate.y + 72;
        if !rights.is_empty() {
            c.short(BODY, Rect::new(left, top, wide, 26), c.say("ask.text"), look.soft);
            top += 30;
            for right in &rights {
                let words = extra.options.maybe(&format!("right.{right}")).unwrap_or(right);
                c.short(BODY, Rect::new(left + 16, top, wide - 16, 26), &format!("•  {words}"), look.ink);
                top += 26;
            }
            top += 8;
        }
        if let Some(access) = self.access {
            c.short(BODY, Rect::new(left, top, wide, 26), c.say("first.net"), look.dim);
            segments(c, Rect::new(left, top + 30, wide, 40), access, extra);
            top += NET;
        }
        if self.tunes() {
            play::rows(c, self.app.choice, left, top);
            top += play::HIGH;
        }
        if self.offer {
            let row = Rect::new(left - 8, top, wide + 16, 36);
            if c.zone(row, Act::Tick) {
                c.steps.round(row, look.hover, 9);
            }
            let tick = Rect::new(left, top + 7, 22, 22);
            c.steps.round(tick, if self.add { look.accent } else { look.field }, 6);
            c.steps.border(tick, if self.add { look.accent } else { look.dim }, 6);
            if self.add {
                c.icon(&icons::TICK, tick.x + 3, tick.y + 3, 16, Some(look.deep));
            }
            c.short(BODY, Rect::new(left + 34, top, wide - 34, 36), c.say("first.add"), look.ink);
            top += 44;
        }
        if !chips.is_empty() {
            c.short(BODY, Rect::new(left, top, wide, 26), c.say("first.theme"), look.dim);
            for (at, text, act) in chips {
                let at = at.moved(left, top + 30);
                let on = matches!(&act, Act::Pick(group) if *group == self.group);
                let new = act == Act::NewGroup;
                let hot = c.zone(at, act);
                c.steps.round(
                    at,
                    if on {
                        look.accent
                    } else if hot {
                        look.hover
                    } else {
                        look.lift
                    },
                    9,
                );
                if hot {
                    c.steps.border(at, if on { look.ink } else { look.accent }, 9);
                }
                c.center(
                    BODY,
                    at,
                    &text,
                    if on {
                        look.deep
                    } else if new {
                        look.accent
                    } else {
                        look.ink
                    },
                );
            }
        }
        if let Some(line) = &self.typing {
            c.short(BODY, Rect::new(left, top, wide, 26), c.say("group.name"), look.dim);
            line.draw(c, Rect::new(left, top + 30, wide, 44), true);
        }
        for (place, line) in warnings.iter().rev().enumerate() {
            c.short(BODY, Rect::new(left, plate.bottom() - 100 - place as i32 * 26, wide, 26), line, look.dim);
        }
        let (key, act) = match self.what {
            _ if self.typing.is_some() => ("group.done", Some(Act::Named)),
            What::Add => ("add.yes", Some(Act::Launch)),
            What::Group | What::Rename => ("", None),
            _ => ("first.start", Some(Act::Launch)),
        };
        let back = if self.typing.is_some() && self.what != What::Rename { ("back", Act::Untype) } else { ("cancel", Act::Close) };
        let keep = (self.what == What::Tune).then_some(("disk.keep", Act::Keep));
        buttons(c, plate, &act.map(|act| (key, act)).into_iter().chain(keep).chain([back]).collect::<Vec<_>>());
        plate
    }
}

/// Насколько далеко пускать в сеть: три равные части. Буквы здесь меньше обычных — иначе не помещается «Интернет и домашняя сеть».
fn segments(c: &mut Canvas, at: Rect, now: Access, extra: &Extra) {
    let look = c.look;
    c.steps.round(at, look.field, 10);
    c.steps.border(at, look.line, 10);
    let (from, room) = (at.x + 3, at.w - 6 - 2 * 2);
    for (place, access) in Access::ALL.into_iter().enumerate() {
        // Точки, которые не делятся на три, достаются середине: края остаются равными.
        let edge = |n: i32| from + 2 * n + (room * n + n) / 3;
        let (left, right) = (edge(place as i32), edge(place as i32 + 1) - 2);
        let part = Rect::new(left, at.y + 3, right - left, at.h - 6);
        let (hot, on) = (c.zone(part, Act::Access(access)), access == now);
        if on || hot {
            c.steps.round(part, if on { look.lift } else { look.hover }, 8);
        }
        if on {
            c.steps.round(Rect::new(part.x + (part.w - 24) / 2, part.bottom() - 3, 24, 2), look.accent, 1);
        }
        c.center(SMALL, part.inside(4), extra.options.say(access.word()), if on || hot { look.ink } else { look.dim });
    }
}

/// Окно поиска.
pub struct Hunt {
    pub number: u32,
    pub app: App,
    /// Файл, который ей хотели открыть; пусто — просто запускали.
    pub open: String,
    /// Где смотрим сейчас; `None` — уже везде посмотрели.
    pub now: Option<String>,
    pub hits: Vec<Hit>,
    pub top: usize,
}
/// Сколько находок видно сразу.
pub const HITS: usize = 5;

impl Hunt {
    pub fn draw(&self, c: &mut Canvas, extra: &Extra) -> Rect {
        let (words, name) = (c.words, self.app.name());
        if self.now.is_none() && self.hits.is_empty() {
            let choice = vec![("lost.forget", Act::Forget(self.app.path.clone())), ("cancel", Act::Close)];
            return message(c, &icons::SEARCH, &with(words, "hunt.title", name), &[c.say("hunt.none").into()], &choice, extra.size);
        }
        let look = c.look;
        let rows = self.hits.len().min(HITS) as i32;
        let plate = middle(WIDE, 72 + 36 + rows * 58 + 66, extra.size);
        c.plate(plate, 16);
        let (left, wide) = (plate.x + 24, WIDE - 48);
        c.icon(&icons::SEARCH, left, plate.y + 24, 28, None);
        c.short(LABEL, Rect::new(left + 44, plate.y + 20, wide - 44, 36), &with(words, "hunt.title", name), look.ink);
        let state = match self.now.as_deref() {
            None => c.say("hunt.pick").into(),
            Some("") => c.say("hunt.now").into(),
            Some(now) => format!("{} {}", c.say("hunt.now"), whereabouts(words, &format!("{now}/"))),
        };
        c.short(BODY, Rect::new(left, plate.y + 68, wide, 28), &state, look.soft);
        for (place, hit) in self.hits.iter().skip(self.top).take(HITS).enumerate() {
            let row = Rect::new(left - 8, plate.y + 104 + place as i32 * 58, wide + 16, 54);
            let hot = c.zone(row, Act::Take(hit.path.clone()));
            c.steps.round(row, if hot { look.hover } else { look.lift }, 9);
            c.icon(self.app.icon(), row.x + 14, row.y + 12, 30, None);
            let kind = if hit.same {
                c.say("hunt.same").into()
            } else if self.app.evo() != 0 {
                c.say("hunt.file").into() // версий у них нет
            } else {
                format!("{} {}.{}.{}", c.say("hunt.other"), hit.version >> 16, hit.version >> 8 & 255, hit.version & 255)
            };
            let edge = c.right(BODY, row.right() - 14, row.y, row.h, &kind, if hit.same { look.green } else { look.dim });
            let text = Rect::new(row.x + 58, row.y + 4, edge - row.x - 74, 24);
            let found = App { path: hit.path.clone(), ..App::default() };
            c.short(LABEL, text, found.name(), look.ink);
            c.short(BODY, text.moved(0, 23), &whereabouts(words, &hit.path), look.dim);
        }
        buttons(c, plate, &[("cancel", Act::Close)]);
        plate
    }
}
