//! Плашка внизу посередине: чего программа не взяла из открытого документа.
//!
//! НИЧЕГО НЕ ТЕРЯЕТСЯ МОЛЧА. Документы Word умеют больше, чем эта программа. Человек должен знать об этом до того, как сохранит
//! документ на прежнее место, поэтому сама плашка не уходит: её закрывают кнопкой «Понятно» или Esc. Печатать она не мешает.
use crate::over::{self, Aim, Env, Hit};
use os::{
    alloc::{string::String, vec::Vec},
    icons,
    screen::*,
    ui::{Canvas, Zone},
};

const WIDE: i32 = 660;
/// Где начинается текст и сколько места справа занимает кнопка с полями.
const TEXT: i32 = 54;
const BUTTON: (i32, i32) = (104, 40);
const PAD: i32 = 16;
const LINE: i32 = 25;
/// Фон: в тёмной теме и в светлой (дизайн: `OFFICE_NOTICE`).
const BACK: [u32; 2] = [0x3B3129, 0xFFF1D9];
const SHADE: i32 = 32;

#[derive(Default)]
pub struct Notice {
    text: Option<String>,
    aim: Aim,
    zones: Vec<Zone<Hit>>,
    /// Что она занимает на экране вместе с тенью и подсказкой.
    pub area: Option<Rect>,
    pub dirty: bool,
}
impl Notice {
    pub fn set(&mut self, text: Option<String>) {
        self.dirty |= self.text != text;
        self.text = text;
        self.aim = Aim::default();
    }
    pub fn shown(&self) -> bool {
        self.text.is_some()
    }
    pub fn tick(&mut self) {
        self.dirty |= self.aim.ripe();
    }
    pub fn waits(&self) -> bool {
        self.aim.waits()
    }
    fn lay(&self, env: &Env) -> Option<(Rect, Vec<String>)> {
        let wide = WIDE.min(env.size.0 - 32);
        let button = env.screen.width(BODY, env.say("notice.ok")) + 32;
        let rows = over::wrap(env.screen, BODY, self.text.as_ref()?, wide - TEXT - 2 * PAD - button.max(BUTTON.0));
        let high = (42 + rows.len() as i32 * LINE).max(72);
        Some((Rect::new((env.size.0 - wide) / 2, env.size.1 - 12 - high, wide, high), rows))
    }
    /// Где она будет вместе с тенью.
    pub fn around(&self, env: &Env) -> Option<Rect> {
        self.lay(env).map(|(at, _)| at.moved(0, 4).inside(-SHADE))
    }
    /// Мышь: `None` — она не над плашкой, `Some(true)` — нажали «Понятно».
    pub fn mouse(&mut self, mouse: &Mouse) -> Option<bool> {
        self.dirty |= self.aim.at(&self.zones, mouse.x, mouse.y);
        let hit = self.aim.click(mouse);
        self.aim.hot?;
        Some(matches!(hit, Some(Hit::Button(_))))
    }
    pub fn draw(&mut self, env: &Env, paper: &mut Paper) {
        self.dirty = false;
        let (mut zones, mut area) = (Vec::new(), None);
        if let Some((at, rows)) = self.lay(env) {
            let look = env.look;
            let mut c = Canvas::new(env.screen, look, env.words, None);
            c.steps.shape(at.moved(0, 4), 96 << 24 | look.shadow, 12, 0, SHADE);
            c.steps.round(at, BACK[usize::from(look.light)], 12);
            c.steps.border(at, look.edge, 12);
            c.zones.push(Zone { at, act: Hit::Name });
            let middle = at.y + at.h / 2;
            c.icon(icons::WARNING, at.x + 28 - 11, middle - 11, 22, Some(look.yellow));
            let top = middle - rows.len() as i32 * LINE / 2;
            for (number, row) in rows.iter().enumerate() {
                c.text(BODY, at.x + TEXT, top + number as i32 * LINE, LINE, row, look.ink);
            }
            let wide = (env.screen.width(BODY, env.say("notice.ok")) + 32).max(BUTTON.0);
            let button = Rect::new(at.right() - PAD - wide, middle - BUTTON.1 / 2, wide, BUTTON.1);
            c.steps.round(button, look.lift, 9);
            let hot = self.aim.hot == Some(Hit::Button(0));
            if hot {
                c.steps.border(button, look.accent, 9);
            }
            c.center(BODY, button, env.say("notice.ok"), look.ink);
            c.zones.push(Zone { at: button, act: Hit::Button(0) });
            let mut taken = at.moved(0, 4).inside(-SHADE);
            if self.aim.tip && hot {
                let tip = over::tip(&mut c, button, Rect::new(0, 0, env.size.0, env.size.1), env.say("notice.hide"), "Esc");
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
