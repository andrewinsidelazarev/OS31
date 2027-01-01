//! Сад виджетов: что на столе растёт, на чём и где.
//!
//! САД — обычный текст, по виджету в строке. Отступ говорит, на ком он стоит: без отступа — прямо на столе, глубже — на том, кто
//! записан выше с меньшим отступом. За словом-видом идут свойства `имя=значение`:
//!
//! ```text
//! panel place=bottom long=yes room=yes      подложка: полоса вдоль нижнего края
//!   start                                   на ней — кнопка «Пуск»
//!   stretch                                 всё свободное место
//!   clock date=yes                          и часы у другого конца
//! clock place=top-right size=big            а эти часы стоят сами по себе
//! folder                                    значки папки: занимают места, свободные от виджетов
//! ```
//!
//! Ребёнок лежит на родителе. Дети стоят в ряд, на полосе у левого или правого края — столбиком.
//!
//! Свойства корней: `place` — к какому краю или углу прижат; `margin` — сколько точек до края; `long=yes` — во всю длину края;
//! `room=yes` — окна кончаются у него. У всех: `floor` — этаж (без него — как у родителя, у корня 1, у значков −2), `over=yes` — видно и
//! поверх приложения на весь экран.
use os::{abi::SCREEN_FLOOR_FULL, alloc::vec::Vec, screen::Rect};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Panel,
    Stretch,
    Gap,
    Start,
    Groups,
    Windows,
    App,
    Language,
    Bluetooth,
    Sound,
    Wifi,
    Clock,
    /// Погода в выбранном месте.
    Weather,
    /// Что играет свёрнутая программа.
    Playing,
    Title,
    Folder,
}
const KINDS: &[(&str, Kind)] = &[
    ("panel", Kind::Panel),
    ("stretch", Kind::Stretch),
    ("gap", Kind::Gap),
    ("start", Kind::Start),
    ("groups", Kind::Groups),
    ("windows", Kind::Windows),
    ("app", Kind::App),
    ("language", Kind::Language),
    ("bluetooth", Kind::Bluetooth),
    ("sound", Kind::Sound),
    ("wifi", Kind::Wifi),
    ("clock", Kind::Clock),
    ("weather", Kind::Weather),
    ("playing", Kind::Playing),
    ("title", Kind::Title),
    ("folder", Kind::Folder),
];

pub struct Plant<'a> {
    pub kind: Kind,
    line: &'a str,
    parent: Option<usize>,
    children: Vec<usize>,
    pub floor: i32,
}
impl<'a> Plant<'a> {
    pub fn get(&self, name: &str) -> &'a str {
        self.line.split_whitespace().skip(1).find_map(|word| word.strip_prefix(name)?.strip_prefix('=')).unwrap_or("")
    }
    pub fn number(&self, name: &str, otherwise: i32) -> i32 {
        self.get(name).parse().unwrap_or(otherwise)
    }
    /// Стоит сам по себе, прямо на обоях.
    pub fn alone(&self) -> bool {
        self.parent.is_none()
    }
    /// Видно и поверх приложения на весь экран.
    pub fn over(&self) -> bool {
        self.floor > SCREEN_FLOOR_FULL as i32
    }
    fn yes(&self, name: &str) -> bool {
        self.get(name) == "yes"
    }
}

/// Растения в том порядке, в каком они ложатся друг на друга: родитель всегда раньше детей.
pub struct Garden<'a>(pub Vec<Plant<'a>>);

/// Где что стоит.
pub struct Plan {
    pub at: Vec<Rect>,
    /// Сколько точек у краёв экрана не для окон: слева, сверху, справа, снизу.
    pub edges: [i32; 4],
    /// Место, свободное от полос во всю длину: в нём — значки папки.
    pub free: Rect,
}

/// Панель в панели, а в ней ещё одна — глубже никому не нужно. И размеры считаются по этому дереву в глубину: предел бережёт стек.
const DEEP: usize = 8;
const PAD: i32 = 6;
const GAP: i32 = 4;

impl<'a> Garden<'a> {
    /// `hide` и `over` — виды виджетов через пробел: каких не сажать и какие поднять поверх всего, что бы ни было записано в саду.
    /// `strange` узнаёт о строках, которых мы не понимаем: они пропускаются, остальное растёт.
    pub fn read(text: &'a str, hide: &str, over: &str, mut strange: impl FnMut(&str)) -> Garden<'a> {
        let mut plants: Vec<Plant> = Vec::new();
        let mut branch: Vec<(usize, usize)> = Vec::new(); // отступ и номер тех, на ком стоим
        for line in text.lines() {
            let indent = line.len() - line.trim_start().len();
            let line = line.trim();
            let Some(word) = line.split_whitespace().next().filter(|word| !word.starts_with('#')) else { continue };
            let Some(&(_, kind)) = KINDS.iter().find(|(name, _)| *name == word) else {
                strange(line);
                continue;
            };
            let named = |list: &str| list.split_whitespace().any(|name| name == word);
            if named(hide) {
                continue;
            }
            branch.retain(|&(deep, _)| deep < indent);
            if branch.len() >= DEEP {
                strange(line);
                continue;
            }
            let parent = branch.last().map(|&(_, plant)| plant).filter(|&plant| plants[plant].kind == Kind::Panel);
            let mut plant = Plant { kind, line, parent, children: Vec::new(), floor: 0 };
            // Значки — ниже всех виджетов, выше только обоев. Лист со столбиком значков — во всю высоту стола, и мышь
            // достаётся ему везде, где он стоит, а не только на самих значках. Виджет «под окнами» (floor=-1) на одном
            // с ним этаже оказался бы под листом: видно его, а нажать нельзя.
            let own = if kind == Kind::Folder { -2 } else { 1 };
            plant.floor =
                plant.number("floor", parent.map_or(own, |parent| plants[parent].floor)).clamp(1 - SCREEN_FLOOR_FULL as i32, 2 * SCREEN_FLOOR_FULL as i32 - 1);
            if plant.floor == 0 {
                plant.floor = 1; // этаж окон
            }
            if plant.yes("over") || (named(over) && kind != Kind::Folder) {
                plant.floor = SCREEN_FLOOR_FULL as i32 + 1;
            }
            let number = plants.len();
            if let Some(parent) = parent {
                plants[parent].children.push(number);
            }
            branch.push((indent, number));
            plants.push(plant);
        }
        Garden(plants)
    }

    pub fn column(&self, plant: usize) -> bool {
        match self.0[plant].get("way") {
            "row" => false,
            "column" => true,
            _ => matches!(self.0[plant].get("place"), "left" | "right"),
        }
    }

    /// Сколько места нужно растению вместе с детьми. `leaf` — размер виджета самого по себе.
    fn size(&self, plant: usize, leaf: &dyn Fn(usize) -> (i32, i32)) -> (i32, i32) {
        if self.0[plant].kind != Kind::Panel {
            return leaf(plant);
        }
        let (mut along, mut across) = (0, 0);
        for (_, (w, h)) in self.present(plant, leaf) {
            let (length, thickness) = if self.column(plant) { (h, w) } else { (w, h) };
            along += length + GAP;
            across = across.max(thickness);
        }
        // Поперёк подложка шире самого толстого виджета на поля с обеих сторон. Но если её толщину назвали (`size=34`) и
        // виджеты в неё помещаются, она такая, как названа: поля — то, что осталось. Иначе тонкая полоса в 34 точки с
        // виджетами по 28 вырастала до 40 (замечание дизайнера, 27.12.2026).
        let named = self.0[plant].number("size", 0);
        let (along, across) = (along - GAP.min(along) + 2 * PAD, if named >= across { named.max(across) } else { across + 2 * PAD });
        if self.column(plant) { (across, along) } else { (along, across) }
    }

    /// Дети, которым есть что показать, и их размеры: остальные не занимают ни места, ни промежутка. Размер каждого считается один раз.
    fn present(&self, plant: usize, leaf: &dyn Fn(usize) -> (i32, i32)) -> Vec<(usize, (i32, i32))> {
        let all = self.0[plant].children.iter().map(|&child| (child, self.size(child, leaf)));
        all.filter(|&(child, size)| self.0[child].kind == Kind::Stretch || size != (0, 0)).collect()
    }

    pub fn arrange(&self, width: i32, height: i32, leaf: &dyn Fn(usize) -> (i32, i32)) -> Plan {
        let mut plan = Plan { at: self.0.iter().map(|_| Rect::default()).collect(), edges: [0; 4], free: Rect::new(0, 0, width, height) };
        let roots = || (0..self.0.len()).filter(|&plant| self.0[plant].parent.is_none() && self.0[plant].kind != Kind::Folder);
        // Сначала полосы: каждая берёт свой край целиком, остальным достаётся то, что между ними.
        for plant in roots().filter(|&plant| self.0[plant].yes("long")) {
            let (w, h) = self.size(plant, leaf);
            let (margin, free) = (self.0[plant].number("margin", 0), plan.free);
            let (at, side) = match self.0[plant].get("place") {
                "left" => (Rect::new(free.x + margin, free.y + margin, w, free.h - 2 * margin), 0),
                "top" => (Rect::new(free.x + margin, free.y + margin, free.w - 2 * margin, h), 1),
                "right" => (Rect::new(free.right() - w - margin, free.y + margin, w, free.h - 2 * margin), 2),
                _ => (Rect::new(free.x + margin, free.bottom() - h - margin, free.w - 2 * margin, h), 3),
            };
            plan.at[plant] = at;
            match side {
                0 => plan.free = Rect::new(at.right(), free.y, free.right() - at.right(), free.h),
                1 => plan.free = Rect::new(free.x, at.bottom(), free.w, free.bottom() - at.bottom()),
                2 => plan.free.w = at.x - free.x,
                _ => plan.free.h = at.y - free.y,
            }
            self.keep_room(plant, side, &mut plan, width, height);
            self.stand(plant, leaf, &mut plan.at);
        }
        // Потом остальные. Кто просится в уже занятый угол, встаёт рядом, дальше от края.
        let mut taken: Vec<(&str, i32)> = Vec::new();
        for plant in roots().filter(|&plant| !self.0[plant].yes("long")) {
            let (w, h) = self.size(plant, leaf);
            if (w, h) == (0, 0) {
                continue;
            }
            let (w, h) = (w.min(plan.free.w), h.min(plan.free.h));
            let place = match self.0[plant].get("place") {
                "" => "top-right",
                place => place,
            };
            let margin = self.0[plant].number("margin", 12);
            let used = taken.iter().filter(|(other, _)| *other == place).map(|(_, size)| *size).sum::<i32>();
            let free = plan.free;
            let upward = place.starts_with("bottom");
            let x = if place.ends_with("left") {
                free.x + margin
            } else if place.ends_with("right") {
                free.right() - w - margin
            } else {
                free.x + (free.w - w) / 2
            };
            let y = if place.starts_with("top") {
                free.y + margin + used
            } else if upward {
                free.bottom() - h - margin - used
            } else {
                free.y + (free.h - h) / 2 + used
            };
            plan.at[plant] = Rect::new(x, y, w, h);
            taken.push((place, h + margin));
            let side = match place {
                "left" => 0,
                "top" => 1,
                "right" => 2,
                _ => 3,
            };
            self.keep_room(plant, side, &mut plan, width, height);
            self.stand(plant, leaf, &mut plan.at);
        }
        for plant in 0..self.0.len() {
            if self.0[plant].kind == Kind::Folder {
                plan.at[plant] = plan.free;
            }
        }
        plan
    }

    /// Окна кончаются у этого растения.
    fn keep_room(&self, plant: usize, side: usize, plan: &mut Plan, width: i32, height: i32) {
        if self.0[plant].yes("room") {
            let at = plan.at[plant];
            plan.edges[side] = plan.edges[side].max([at.right(), at.bottom(), width - at.x, height - at.y][side]);
        }
    }

    /// Расставить детей подложки.
    fn stand(&self, plant: usize, leaf: &dyn Fn(usize) -> (i32, i32), at: &mut [Rect]) {
        let (column, home) = (self.column(plant), at[plant]);
        let (children, sizes): (Vec<usize>, Vec<(i32, i32)>) = self.present(plant, leaf).into_iter().unzip();
        if children.is_empty() {
            return;
        }
        let whole = if column { home.h } else { home.w } - 2 * PAD - GAP * (children.len() as i32 - 1);
        let mut sizes: Vec<(i32, i32)> = sizes.into_iter().map(|(w, h)| if column { (h, w) } else { (w, h) }).collect();
        let used: i32 = sizes.iter().map(|size| size.0).sum();
        let count = |kind| children.iter().filter(|&&child| self.0[child].kind == kind).count() as i32;
        let (springs, lists) = (count(Kind::Stretch), count(Kind::Windows));
        for (size, &child) in sizes.iter_mut().zip(&children) {
            match self.0[child].kind {
                Kind::Stretch if whole > used => size.0 += (whole - used) / springs,
                Kind::Windows if whole < used => size.0 = (size.0 - (used - whole) / lists).max(0), // тесно — уступают кнопки окон
                _ => {}
            }
        }
        let mut next = if column { home.y } else { home.x } + PAD;
        for (&(length, thickness), &child) in sizes.iter().zip(&children) {
            at[child] = if column {
                Rect::new(home.x + (home.w - thickness) / 2, next, thickness, length)
            } else {
                Rect::new(next, home.y + (home.h - thickness) / 2, length, thickness)
            };
            next += length + GAP;
            self.stand(child, leaf, at);
        }
    }
}
