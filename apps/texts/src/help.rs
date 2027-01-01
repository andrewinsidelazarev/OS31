//! «Все клавиши» (F1): что делает программа и как позвать это без мыши.
//!
//! Два столбца по одиннадцать строк, страницы листают кнопками в заголовке или
//! PgUp и PgDn. В списке только то, что программа уже умеет: строка о том, чего нет, учила бы человека клавише, которая молчит.
use crate::bar::Act;
use crate::over::{self, Aim, Env, Hit};
use os::{
    abi::*,
    alloc::{format, vec::Vec},
    icons,
    screen::*,
    ui::{Canvas, Zone},
};

const SIZE: (i32, i32) = (872, 533);
/// Строк в столбце, шаг между ними и середина первой.
const ROWS: usize = 13;
const STEP: i32 = 33;
const TOP: i32 = 86;
/// Кнопки листания: размер, где левая от правого края окна, где правая от левой.
const TURN: (i32, i32) = (36, 32);
const TURN_AT: i32 = 216;
const TURN_SPAN: i32 = 100;

/// Клавиши, ключ слов и кнопка столбца, которая делает то же: пока она «ещё не сделана», строки в списке нет.
static ALL: [(&str, &str, Option<Act>); 37] = [
    ("Ctrl+N", "tip.new", None),
    ("Ctrl+O", "tip.open", None),
    ("Ctrl+S", "tip.save", None),
    ("Ctrl+Shift+S", "tip.saveas", None),
    ("Ctrl+Z / Ctrl+Y", "keys.undo", None),
    ("Ctrl+X / C / V", "keys.clip", None),
    ("Ctrl+A", "keys.all", None),
    ("Ctrl+F / Ctrl+H", "keys.find", Some(Act::Find)),
    ("Ctrl+Enter", "tip.break", None),
    ("Alt+T", "tip.table", None),
    ("Ctrl+K", "tip.link", Some(Act::Link)),
    ("Alt+I", "tip.picture", Some(Act::Picture)),
    ("Alt+S", "tip.sign", Some(Act::Sign)),
    ("Alt+P", "tip.page", Some(Act::Page)),
    ("Ctrl+B / I / U", "keys.bold", None),
    ("Ctrl+Shift+X", "tip.strike", None),
    ("Ctrl+. / Ctrl+,", "keys.index", None),
    ("Ctrl+M", "tip.clear", None),
    ("Ctrl+Shift+F", "tip.font", None),
    ("Ctrl+Shift+P", "tip.size", None),
    ("Ctrl+Shift+A", "tip.style", Some(Act::Style)),
    ("Ctrl+Shift+C / M", "keys.ink", Some(Act::Ink)),
    ("Ctrl+L / E / R / J", "keys.align", None),
    ("Ctrl+[ / ]", "keys.indent", None),
    ("Ctrl+Shift+7 / 9", "keys.lists", Some(Act::Bullets)),
    ("Ctrl+Shift+D", "tip.spacing", Some(Act::Spacing)),
    ("Alt+A", "tip.para", Some(Act::Para)),
    ("Ctrl+Shift+8", "tip.marks", Some(Act::Marks)),
    ("Ctrl+- / Ctrl++", "keys.zoom", None),
    ("Ctrl+0", "zoom.between", None),
    ("Alt+Z", "tip.zoom", None),
    ("keys.wheel.key", "keys.wheel", None),
    ("Alt+D", "tip.theme", None),
    ("F11", "keys.window", None),
    ("F10", "keys.bar", None),
    ("keys.menu.key", "keys.menu", None),
    ("Esc", "keys.esc", None),
];

/// То же для простого текста: оформления в нём нет, зато есть свои клавиши.
static PLAIN: [(&str, &str, Option<Act>); 23] = [
    ("Ctrl+N", "tip.new", None),
    ("Ctrl+O", "tip.open", None),
    ("Ctrl+S", "tip.save", None),
    ("Ctrl+Shift+S", "tip.saveas", None),
    ("Ctrl+Z / Ctrl+Y", "keys.undo", None),
    ("Ctrl+X / C / V", "keys.clip", None),
    ("Ctrl+A", "keys.all", None),
    ("Ctrl+F / Ctrl+H", "keys.find", Some(Act::Find)),
    ("Ctrl+- / Ctrl++", "keys.zoom", None),
    ("Ctrl+0", "keys.cell", None),
    ("Alt+Z", "tip.cell", None),
    ("keys.wheel.key", "keys.wheel.plain", None),
    ("Ctrl+Shift+F", "tip.font", None),
    ("Alt+W", "tip.wrap", None),
    ("Alt+N", "tip.lines", None),
    ("Alt+T", "tip.tabs", None),
    ("Alt+E", "keys.codec", None),
    ("Alt+L", "keys.ends", None),
    ("Alt+D", "tip.theme", None),
    ("F11", "keys.window", None),
    ("F10", "keys.bar", None),
    ("keys.menu.key", "keys.menu", None),
    ("Esc", "keys.esc", None),
];

pub struct Help {
    rows: Vec<(&'static str, &'static str)>,
    page: usize,
    aim: Aim,
    zones: Vec<Zone<Hit>>,
    pub dirty: bool,
}
impl Help {
    /// `plain` — открыт простой текст; `ready` — сделана ли уже эта кнопка.
    pub fn new(plain: bool, ready: impl Fn(Act) -> bool) -> Help {
        let all: &[_] = if plain { &PLAIN } else { &ALL };
        let rows = all.iter().filter(|(.., act)| act.is_none_or(&ready)).map(|(keys, words, _)| (*keys, *words)).collect();
        Help { rows, page: 0, aim: Aim::default(), zones: Vec::new(), dirty: true }
    }
    fn pages(&self) -> usize {
        self.rows.len().div_ceil(2 * ROWS)
    }
    fn turn(&mut self, on: bool) {
        let page = if on { (self.page + 1).min(self.pages() - 1) } else { self.page.saturating_sub(1) };
        (self.dirty, self.page) = (self.dirty || page != self.page, page);
    }
    /// `true` — окно пора закрыть.
    pub fn key(&mut self, key: &Key) -> bool {
        match key.code {
            INPUT_KEY_PAGE_DOWN | INPUT_KEY_RIGHT | INPUT_KEY_DOWN => self.turn(true),
            INPUT_KEY_PAGE_UP | INPUT_KEY_LEFT | INPUT_KEY_UP => self.turn(false),
            code => return code == INPUT_KEY_ESC || code == INPUT_KEY_F1 || over::enter(key),
        }
        false
    }
    pub fn mouse(&mut self, mouse: &Mouse) -> bool {
        self.dirty |= self.aim.at(&self.zones, mouse.x, mouse.y);
        if mouse.lines != 0 {
            self.turn(mouse.lines < 0);
        }
        match self.aim.click(mouse) {
            Some(Hit::Close) => return true,
            Some(Hit::Button(number)) => self.turn(number == 1),
            _ => {}
        }
        false
    }
    pub fn tick(&mut self) {
        self.dirty |= self.aim.ripe();
    }
    pub fn waits(&self) -> bool {
        self.aim.waits()
    }
    pub fn draw(&mut self, env: &Env, c: &mut Canvas<Hit>, fresh: bool) {
        let look = env.look;
        c.zones.clear();
        let at = over::middle(env.size, SIZE.0, SIZE.1);
        over::frame(c, at, fresh, icons::KEYBOARD, env.say("tip.keys"), self.aim.hot);
        let middle = at.y + 38;
        if self.pages() > 1 {
            let left = at.right() - TURN_AT;
            for (number, icon, able) in [(0, icons::LEFT, self.page > 0), (1, icons::RIGHT, self.page + 1 < self.pages())] {
                let place = Rect::new(left + number as i32 * TURN_SPAN, middle - TURN.1 / 2, TURN.0, TURN.1);
                c.steps.round(place, if able { look.lift } else { look.field }, 7);
                if able && self.aim.hot == Some(Hit::Button(number)) {
                    c.steps.border(place, look.accent, 7);
                }
                c.icon(icon, place.x + (place.w - 16) / 2, place.y + (place.h - 16) / 2, 16, Some(if able { look.ink } else { look.muted }));
                c.zones.push(Zone { at: place, act: Hit::Button(number) });
            }
            let text = format!("{} {} {}", self.page + 1, env.say("of"), self.pages());
            c.center(SMALL, Rect::new(left + TURN.0, middle - 12, TURN_SPAN - TURN.0, 24), &text, look.soft);
        }
        for (number, (keys, words)) in self.rows.iter().skip(self.page * 2 * ROWS).take(2 * ROWS).enumerate() {
            let (column, row) = (number / ROWS, number % ROWS);
            let keys = if keys.contains('.') && keys.starts_with("keys") { env.say(keys) } else { keys };
            c.key(at.x + 24 + column as i32 * (SIZE.0 - 48) / 2, at.y + TOP - 12 + row as i32 * STEP, keys, env.say(words));
        }
        if self.aim.tip && self.aim.hot == Some(Hit::Close) {
            let near = c.zones[0].at;
            c.steps.clip(Some(at.inside(1)));
            over::tip(c, near, at, env.say("tip.close"), "Esc");
            c.steps.clip(None);
        }
        self.zones = core::mem::take(&mut c.zones);
        self.dirty = false;
    }
}
