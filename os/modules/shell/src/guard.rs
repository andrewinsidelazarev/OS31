//! Сообщение «программу не пустили в сеть».
//!
//! ЗАЧЕМ. Правила для программ проверяет служба `net` (`abi/net.h`, «Кому можно в сеть»). Отказ она даёт программе, а та чаще всего просто скажет «не
//! соединилось». Человек решил бы, что сломалась сеть, поэтому причину называем мы — один раз, и сразу с кнопкой «Разрешить». Рисунок — Codex,
//! `design/firewall.py`.
//!
//! ОДИН РАЗ. Программа может стучаться без конца. Снова о ней говорим, только когда её запустили заново или человек сменил правило.
use crate::canvas::{Act, Canvas};
use core::time::Duration;
use os::{
    alloc::{format, string::String, vec::Vec},
    icons::{self, Icon},
    net::{Access, Block},
    screen::*,
    settings::Settings,
};

/// Сообщение уходит само через столько, мкс. Под указателем — ждёт, а потом даёт дочитать.
const LONG: u64 = 15_000_000;
const REST: u64 = 3_000_000;
/// Отказ старше этого — не новость, мс.
const OLD: u32 = 5000;

pub const SIZE: (i32, i32) = (360, 120);
const PAD: i32 = 16;
const GAP: i32 = 12;

struct Note {
    client: String,
    to: String,
    wanted: Access,
}
/// О чём уже сказали: кому, чего не хватило и какое правило было тогда.
struct Told {
    client: String,
    wanted: Access,
    rule: Access,
    /// Программу с тех пор запустили заново: попытки позже этого мига — уже новые. Служба помнит и прежние, поэтому «забыть» было бы мало.
    again: Option<u64>,
}
#[derive(Default)]
pub struct Guard {
    /// Первое — на экране, остальные ждут, пока оно уйдёт.
    notes: Vec<Note>,
    told: Vec<Told>,
    until: u64,
}
impl Guard {
    pub fn learn(&mut self, blocks: Vec<Block>, settings: &Settings) {
        let now = os::clock_us();
        for Block { client, to, wanted, ms } in blocks.into_iter().filter(|block| block.ms < OLD) {
            // Пока новость шла, правило могли и сменить. Не прочлось — скажем в следующий раз: служба напомнит.
            let Ok(rule) = Access::of(settings, &client) else { continue };
            let tried = now.saturating_sub(u64::from(ms) * 1000);
            let same = |told: &Told| told.client == client && told.wanted == wanted;
            if rule >= wanted || self.told.iter().any(|told| same(told) && told.again.is_none_or(|start| tried < start)) {
                continue;
            }
            self.told.retain(|told| !same(told));
            self.told.push(Told { client: client.clone(), wanted, rule, again: None });
            // О той же программе говорим одно: чего ей не хватило в последний раз.
            match self.notes.iter_mut().find(|note| note.client == client) {
                Some(note) => *note = Note { client, to, wanted },
                None => self.notes.push(Note { client, to, wanted }),
            }
            if self.notes.len() == 1 {
                self.until = os::clock_us() + LONG;
            }
        }
    }
    /// Программу запустили снова.
    pub fn started(&mut self, program: &str) {
        for told in self.told.iter_mut().filter(|told| told.client == program) {
            told.again = Some(os::clock_us());
        }
    }
    /// Правила сменились.
    pub fn settle(&mut self, settings: &Settings) {
        // Не прочлось — всё остаётся как было: об этом скажет следующая перемена.
        self.told.retain(|told| Access::of(settings, &told.client).is_ok_and(|rule| rule == told.rule));
        let first = self.client().map(String::from);
        self.notes.retain(|note| Access::of(settings, &note.client).is_ok_and(|rule| rule < note.wanted));
        if self.client() != first.as_deref() {
            self.until = os::clock_us() + LONG;
        }
    }
    /// О ком сейчас говорим.
    pub fn client(&self) -> Option<&str> {
        self.notes.first().map(|note| note.client.as_str())
    }
    pub fn pause(&self) -> Option<Duration> {
        self.client()?;
        Some(Duration::from_micros(self.until.saturating_sub(os::clock_us()).max(1000)))
    }
    /// Не пора ли уйти. `over` — указатель на плашке. Ответ — изменилось ли что-нибудь.
    pub fn tick(&mut self, over: bool) -> bool {
        let now = os::clock_us();
        if over {
            self.until = self.until.max(now + REST);
        }
        let late = !self.notes.is_empty() && now >= self.until;
        if late {
            self.hide();
        }
        late
    }
    pub fn hide(&mut self) {
        if !self.notes.is_empty() {
            self.notes.remove(0);
            self.until = os::clock_us() + LONG;
        }
    }
    /// «Разрешить»: ровно то, чего не хватило.
    pub fn allow(&mut self, settings: &Settings) -> os::Result {
        self.notes.first().map_or(Ok(()), |note| note.wanted.give(settings, &note.client))
    }

    // ---- Рисунок ----

    /// Место плашки: `right` и `bottom` — края места, которое она занимает.
    pub fn place(right: i32, bottom: i32) -> Rect {
        Rect::new(right - GAP - SIZE.0, bottom - GAP - SIZE.1, SIZE.0, SIZE.1)
    }
    pub fn draw(&self, c: &mut Canvas, icon: Icon, name: &str) {
        let Some(note) = self.notes.first() else { return };
        let look = c.look;
        let whole = Rect::new(0, 0, SIZE.0, SIZE.1);
        c.steps.round(whole, look.pop, 16);
        c.steps.border(whole, look.edge, 16);
        c.icon(icon, PAD, 25, 28, None);
        let (left, right) = (PAD + 40, SIZE.0 - PAD);
        c.short(LABEL, Rect::new(left, 16, right - 24 - 8 - left, 24), name, look.ink);
        // Причина целиком, а длинный адрес сокращается в середине: и начало имени, и его конец человеку нужны.
        let mut why = String::from(c.say(if note.wanted == Access::Everywhere { "guard.all" } else { "guard.home" }));
        if !note.to.is_empty() {
            why.push_str(" · ");
            let room = right - 32 - left - c.screen.width(SMALL, &why);
            why = format!("{why}{}", c.screen.fit_host(SMALL, &note.to, room));
        }
        c.text(SMALL, left, 40, 20, &why, look.dim);
        let cross = Rect::new(right - 24, 16, 24, 24);
        let hot = c.zone(cross.inside(-4), Act::Unguard);
        c.steps.round(cross, if hot { look.hover } else { look.lift }, 6);
        c.steps.border(cross, look.edge, 6);
        c.icon(&icons::CLOSE, cross.x + 3, cross.y + 3, 18, Some(look.ink));
        let allow = Rect::new(right - 128, 70, 128, 34);
        let hot = c.zone(allow, Act::Permit);
        c.steps.round(allow, look.accent, 9);
        if hot {
            c.steps.border(allow, look.ink, 9);
        }
        c.center(BODY, allow.inside(4), c.say("guard.allow"), look.deep);
    }
}
