//! Плашка в правом нижнем углу: какого шрифта документу не хватает, какой качается, сколько пришло, что не вышло.
//!
//! Печатать она не мешает: лежит на столе над сведениями о странице. Ширина у неё всегда одна, а высота зависит только от
//! имени шрифта — от числа процентов плашка не дрожит.
use crate::chooser;
use crate::fetch::{Load, Loads};
use crate::over::{self, Aim, Env, Hit};
use crate::pull::bar;
use os::{
    alloc::{format, string::String, vec::Vec},
    icons,
    screen::*,
    ui::{Canvas, Zone},
};
use engine::catalog::Offer;

const WIDE: i32 = crate::corner::WIDE;
const PAD: i32 = 12;
/// Столько места имени и словам рядом с крестиком.
const TEXT: i32 = 114;
const LINE: i32 = 20;
/// Шаг строк вопроса.
const ROW: i32 = 18;
/// На столько тень выходит за края.
const SHADE: i32 = 12;
/// Столько видно «готов», мкс.
const READY: u64 = 3_000_000;

/// Что нажали на плашке.
pub enum Act {
    /// Перестать качать или убрать неудавшееся.
    Stop(String),
    /// Скачать ещё раз.
    Again(String),
    /// Скачать шрифт документа — или не надо, ни этот, ни остальные.
    Take(Offer),
    Leave,
}
/// Шрифт, который есть в документе, но не на дисках.
pub struct Missing {
    pub offer: Offer,
    /// Каким он пока нарисован и той же ли ширины у него буквы.
    pub instead: String,
    pub same: bool,
}
enum State<'a> {
    Missing(&'a Missing),
    Going(&'a Load),
    Trouble(&'a Load, &'static str),
    Ready(&'a str),
}
#[derive(Default)]
pub struct Plate {
    aim: Aim,
    zones: Vec<Zone<Hit>>,
    /// Последний готовый шрифт и до какого времени о нём говорить. Время пойдёт, когда слова появятся на экране: перед ними
    /// заново раскладывается весь документ, а это может быть долго.
    ready: Option<(String, Option<u64>)>,
    /// Чего не хватает документу; спрашиваем по одному.
    missing: Vec<Missing>,
    /// Что она заняла на экране вместе с тенью и подсказкой: перед новым рисунком здесь надо вернуть лист.
    pub area: Option<Rect>,
    pub dirty: bool,
}
impl Plate {
    pub fn ready(&mut self, family: String) {
        (self.ready, self.dirty) = (Some((family, None)), true);
    }
    /// Предложить скачать эти шрифты. Пусто — больше не предлагать.
    pub fn suggest(&mut self, missing: Vec<Missing>) {
        self.dirty |= !(missing.is_empty() && self.missing.is_empty());
        self.missing = missing;
    }
    /// Имена шрифтов, о которых ещё не ответили.
    pub fn suggested(&self) -> Vec<String> {
        self.missing.iter().map(|one| one.offer.family.clone()).collect()
    }
    /// Об этом шрифте ответили: дальше — о следующем.
    pub fn answered(&mut self, family: &str) {
        self.missing.retain(|one| one.offer.family != family);
        (self.aim, self.dirty) = (Aim::default(), true);
    }
    pub fn tick(&mut self) {
        let now = os::clock_us();
        match &mut self.ready {
            Some((_, until @ None)) if !self.dirty => *until = Some(now + READY),
            Some((_, Some(until))) if now >= *until => (self.ready, self.dirty) = (None, true),
            _ => {}
        }
        self.dirty |= self.aim.ripe();
    }
    pub fn waits(&self) -> bool {
        self.aim.waits()
    }
    /// О чём сейчас говорить: о только что готовом, о том, что качается, о неудавшемся.
    fn state<'a>(&'a self, loads: &'a Loads) -> Option<State<'a>> {
        if let Some(one) = self.missing.first() {
            return Some(State::Missing(one));
        }
        if let Some((family, _)) = &self.ready {
            return Some(State::Ready(family));
        }
        let going = loads.list.iter().find(|load| load.trouble.is_none()).map(State::Going);
        going.or_else(|| loads.list.last().and_then(|load| load.trouble.map(|why| State::Trouble(load, why))))
    }
    /// Каким шрифтом писать имя с добавкой и влезает ли это в одну строку.
    fn fits(screen: &Screen, name: &str, more: &str, room: i32) -> (u32, bool) {
        let wide = |font: u32| screen.width(font, name) + screen.width(font, more);
        if wide(BODY) <= room { (BODY, true) } else { (SMALL, wide(SMALL) <= room) }
    }
    /// Строки вопроса о шрифте; `true` — строка с его именем.
    fn asks(env: &Env, one: &Missing) -> Vec<(String, bool)> {
        let size = chooser::size(env, u64::from(one.offer.size()));
        let mut parts = Vec::from([
            (env.say("fonts.miss").into(), false),
            (env.say("fonts.miss.name").replacen('%', &one.offer.family, 1), true),
            (env.say("fonts.miss.now").replacen('%', &one.instead, 1), false),
        ]);
        if one.same {
            parts.push((env.say("fonts.miss.same").into(), false));
        }
        parts.push((env.say("fonts.miss.ask").replacen('%', &size, 1), false));
        parts.into_iter().flat_map(|(text, name)| over::wrap(env.screen, SMALL, &text, WIDE - 2 * PAD).into_iter().map(move |row| (row, name))).collect()
    }
    /// Место плашки над виджетом в углу: `info`.
    pub fn place(&self, env: &Env, loads: &Loads, info: Rect) -> Option<Rect> {
        let high = match self.state(loads)? {
            State::Missing(one) => 96 + Self::asks(env, one).len() as i32 * ROW,
            State::Going(load) => 52 + if Self::fits(env.screen, &format!("{}:", load.offer.family), " 100 %", TEXT).1 { 0 } else { LINE },
            State::Trouble(load, why) => 78 + if Self::fits(env.screen, &format!("{}:", load.offer.family), &format!(" {}", env.say(why)), TEXT).1 { 0 } else { LINE },
            State::Ready(name) => 40 + if env.screen.width(SMALL, &format!("{name} {}", env.say("fonts.ready"))) <= WIDE - 2 * PAD - 24 { 0 } else { LINE },
        };
        Some(Rect::new(info.x, info.y - 8 - high, WIDE, high))
    }
    /// Плашка вместе с тенью.
    pub fn around(place: Rect) -> Rect {
        place.inside(-SHADE)
    }
    /// Мышь: `None` — она не над плашкой.
    pub fn mouse(&mut self, mouse: &Mouse, loads: &Loads) -> Option<Option<Act>> {
        self.dirty |= self.aim.at(&self.zones, mouse.x, mouse.y);
        let hit = self.aim.click(mouse);
        self.aim.hot?;
        let name = match self.state(loads)? {
            State::Going(load) | State::Trouble(load, _) => load.offer.family.clone(),
            State::Ready(_) => return Some(None),
            State::Missing(one) => {
                return Some(match hit {
                    Some(Hit::Button(0)) => Some(Act::Take(one.offer.clone())),
                    Some(Hit::Button(_)) => Some(Act::Leave),
                    _ => None,
                });
            }
        };
        Some(match hit {
            Some(Hit::Close) => Some(Act::Stop(name)),
            Some(Hit::Button(_)) => Some(Act::Again(name)),
            _ => None,
        })
    }
    pub fn draw(&mut self, env: &Env, paper: &mut Paper, loads: &Loads, info: Rect) {
        self.dirty = false;
        let (mut zones, mut area) = (Vec::new(), None);
        if let (Some(state), Some(at)) = (self.state(loads), self.place(env, loads, info)) {
            let look = env.look;
            let mut c = Canvas::new(env.screen, look, env.words, None);
            c.steps.shape(at.moved(0, 3), 0x5C << 24 | look.shadow, 10, 0, SHADE);
            c.steps.round(at, look.pop, 10);
            c.steps.border(at, look.edge, 10);
            c.zones.push(Zone { at, act: Hit::Name });
            let x = at.x + PAD;
            // Первая строка — имя; добавка к ней — рядом или строкой ниже, и крестик стоит на строке добавки.
            let row = |c: &mut Canvas<Hit>, name: &str, widest: &str, more: &str, color: u32| {
                let (font, one) = Self::fits(env.screen, name, widest, TEXT);
                let y = at.y + 10;
                c.short(font, Rect::new(x, y, WIDE - 2 * PAD, LINE), name, look.ink);
                let (left, y) = if one { (x + env.screen.width(font, name) + env.screen.width(font, " "), y) } else { (x, y + LINE) };
                c.short(font, Rect::new(left, y, x + TEXT - left, LINE), more, color);
                let close = Rect::new(at.right() - 6 - 28, y - 4, 28, 28);
                let hot = self.aim.hot == Some(Hit::Close);
                if hot {
                    c.steps.round(close, look.red, 7);
                }
                c.icon(icons::CLOSE, close.x + 5, close.y + 5, 18, Some(if hot { look.pop } else { look.soft }));
                c.zones.push(Zone { at: close, act: Hit::Close });
            };
            match state {
                State::Missing(one) => {
                    let rows = Self::asks(env, one);
                    for (number, (row, name)) in rows.iter().enumerate() {
                        c.text(SMALL, x, at.y + 11 + number as i32 * ROW, ROW, row, if *name { look.accent } else { look.ink });
                    }
                    for (number, (key, back, ink)) in [("fonts.miss.yes", look.accent, look.deep), ("fonts.miss.no", look.lift, look.ink)].into_iter().enumerate() {
                        let button = Rect::new(x, at.bottom() - PAD - 66 + number as i32 * 36, WIDE - 2 * PAD, 30);
                        c.steps.round(button, back, 7);
                        if self.aim.hot == Some(Hit::Button(number)) {
                            c.steps.border(button, if number == 0 { look.ink } else { look.accent }, 7);
                        }
                        c.center(SMALL, button, env.say(key), ink);
                        c.zones.push(Zone { at: button, act: Hit::Button(number) });
                    }
                }
                State::Going(load) => {
                    row(&mut c, &format!("{}:", load.offer.family), " 100 %", &format!("{} %", load.percent()), look.accent);
                    bar(&mut c.steps, look, Rect::new(x, at.bottom() - 16, WIDE - 2 * PAD, 4), load.percent());
                }
                State::Trouble(load, why) => {
                    row(&mut c, &format!("{}:", load.offer.family), &format!(" {}", env.say(why)), env.say(why), look.red);
                    let button = Rect::new(x, at.bottom() - PAD - 30, WIDE - 2 * PAD, 30);
                    c.steps.round(button, look.lift, 7);
                    if self.aim.hot == Some(Hit::Button(0)) {
                        c.steps.border(button, look.accent, 7);
                    }
                    c.center(SMALL, button, env.say("fonts.again"), look.accent);
                    c.zones.push(Zone { at: button, act: Hit::Button(0) });
                }
                State::Ready(name) => {
                    // Галочка и слова — одна группа посередине. Длинное имя занимает свою строку, а «готов» с галочкой — следующую.
                    let words = env.say("fonts.ready");
                    let whole = format!("{name} {words}");
                    let one = at.h == 40;
                    let text = if one { &whole } else { words };
                    let y = at.bottom() - PAD - 18;
                    if !one {
                        c.center(SMALL, Rect::new(x, y - LINE, WIDE - 2 * PAD, LINE), name, look.green);
                    }
                    let left = at.x + (at.w - env.screen.width(SMALL, text) - 24) / 2;
                    c.icon(icons::TICK, left, y + 1, 18, Some(look.green));
                    c.text(SMALL, left + 24, y, LINE, text, look.green);
                }
            }
            let mut taken = Self::around(at);
            let (trouble, missing) = match self.state(loads) {
                Some(State::Trouble(_, why)) => (Some(why), None),
                Some(State::Missing(one)) => (None, Some(one)),
                _ => (None, None),
            };
            // У самой плашки подсказка есть, когда что-то не вышло: что это значит и что делать.
            if let (true, Some(hot)) = (self.aim.tip, self.aim.hot.filter(|hot| trouble.is_some() || *hot != Hit::Name))
                && let Some(near) = c.zones.iter().rev().find(|zone| zone.act == hot).map(|zone| zone.at)
            {
                let tip = missing.map(|one| match hot {
                    Hit::Button(0) => env.say(if one.offer.ask.is_empty() { "fonts.free" } else { "fonts.theirs" }).replacen('%', &one.offer.owner, 1),
                    _ => env.say("fonts.miss.later").into(),
                });
                let text = match (hot, trouble) {
                    _ if tip.is_some() => tip.as_deref().unwrap_or(""),
                    (Hit::Name, Some(why)) => env.say(&format!("{why}.more")),
                    (Hit::Close, None) => env.say("fonts.stop"),
                    (Hit::Close, _) => env.say("fonts.hide"),
                    _ => env.say("fonts.again.tip"),
                };
                let tip = over::tip(&mut c, near, Rect::new(0, 0, env.size.0, env.size.1), text, "");
                let (x, y) = (taken.x.min(tip.x), taken.y.min(tip.y));
                taken = Rect::new(x, y, taken.right().max(tip.right()) - x, taken.bottom().max(tip.bottom()) - y);
            }
            area = Some(taken);
            paper.room(c.steps.size());
            paper.add(&c.steps);
            zones = c.zones;
        }
        (self.zones, self.area) = (zones, area);
    }
}
