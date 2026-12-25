//! Программы самой ZX Evolution — SPG, hobeta, дискеты TRD и SCL: чем их окна отличаются от окон остальных программ.
//!
//! ЗАПУСКАЕТ их служба `evorun` (`abi/evorun.h`). После этого вся Evo — у игры: её экран, клавиатура и диски из ОС уходят, а вернёт их RESET
//! на Evo. Поэтому окно запуска говорит об этом заранее, а пока игра грузится, видно, сколько осталось.
//!
//! ДИСКЕТЕ можно выбрать, с чего начать, частоту процессора, память и кэш — то же, что в окне плагина WC «TR-DOS Mounter», и с теми же
//! клавишами: F, C, M. Выбор помнит ярлык игры: из «Пуска» она запускается сразу, с ним.
use crate::{
    ask::with,
    canvas::{Act, Canvas},
    popup::{Extra, buttons, middle},
    shelf::App,
};
use os::{
    Error,
    abi::*,
    alloc::{
        format,
        string::{String, ToString},
        vec::Vec,
    },
    evorun::{Choice, Trouble},
    screen::*,
    words::Words,
};

const ROW: i32 = 42;
/// Клавиша строки, её имя в словах и варианты в том порядке, в каком их видит человек.
const ROWS: [(u32, &str, &str, &[u32]); 4] = [
    (1, "B", "way", &[EVORUN_BOOT, EVORUN_TRDOS, EVORUN_BASIC]),
    (5, "F", "clock", &[EVORUN_3_5, EVORUN_7, EVORUN_14, EVORUN_14_PLUS]),
    (12, "M", "memory", &[EVORUN_128K, EVORUN_512K, EVORUN_1024K, EVORUN_AUTO]),
    (2, "C", "cache", &[0, 1]),
];
/// Сколько места занимают все строки.
pub const HIGH: i32 = ROWS.len() as i32 * ROW + 10;

fn get(choice: Choice, row: usize) -> u32 {
    match row {
        0 => choice.way.into(),
        1 => choice.clock.into(),
        2 => choice.memory.into(),
        _ => choice.cache.into(),
    }
}
fn set(mut choice: Choice, row: usize, value: u32) -> Choice {
    match row {
        0 => choice.way = value as u8,
        1 => choice.clock = value as u8,
        2 => choice.memory = value as u8,
        _ => choice.cache = value != 0,
    }
    choice
}
/// Клавиша строки выбирает следующий вариант, по кругу.
pub fn key(choice: Choice, code: u32) -> Option<Choice> {
    let row = ROWS.iter().position(|(letter, ..)| INPUT_KEY_A + letter == code)?;
    let all = ROWS[row].3;
    let now = all.iter().position(|&one| one == get(choice, row)).unwrap_or(0);
    Some(set(choice, row, all[(now + 1) % all.len()]))
}
/// Строки выбора: клавиша, что выбираем и варианты кнопками.
pub fn rows(c: &mut Canvas, choice: Choice, left: i32, mut top: i32) {
    let look = c.look;
    for (row, (_, letter, name, all)) in ROWS.iter().enumerate() {
        c.key(left, top + 5, letter, "");
        c.text(BODY, left + 32, top, 34, c.say(&format!("{name}.title")), look.soft);
        let mut x = left + 170;
        for &value in *all {
            let text = c.say(&format!("{name}.{value}"));
            let at = Rect::new(x, top, c.screen.width(BODY, text) + 24, 34);
            let on = get(choice, row) == value;
            let hot = c.zone(at, Act::Choose(set(choice, row, value)));
            let body = match (on, hot) {
                (true, _) => look.accent,
                (_, true) => look.hover,
                _ => look.lift,
            };
            c.steps.round(at, body, 9);
            if hot {
                c.steps.border(at, if on { look.ink } else { look.accent }, 9);
            }
            c.center(BODY, at, text, if on { look.deep } else { look.ink });
            x += at.w + 8;
        }
        top += ROW;
    }
}
/// О чём сказать заранее. `lost` — записи игры в файле не останутся.
pub fn warnings(words: &Words, lost: bool) -> Vec<&'static str> {
    [Some("evo.back"), lost.then_some("evo.lost")].into_iter().flatten().map(|key| words.say(key)).collect()
}

/// Окно, пока игра грузится.
pub struct Loading {
    pub app: App,
    /// Сколько уже в памяти Evo и сколько всего, КБ. Ещё не знаем — нули.
    pub done: u32,
    pub total: u32,
}
impl Loading {
    pub fn draw(&self, c: &mut Canvas, extra: &Extra) -> Rect {
        let look = c.look;
        let plate = middle(520, 214, extra.size);
        c.plate(plate, 16);
        c.icon(self.app.icon(), plate.x + 24, plate.y + 24, 28, None);
        c.short(LABEL, Rect::new(plate.x + 68, plate.y + 20, plate.w - 92, 36), &with(c.words, "evo.loading", self.app.name()), look.ink);
        let track = Rect::new(plate.x + 24, plate.y + 76, plate.w - 48, 10);
        c.steps.round(track, look.field, 5);
        // Полоса короче своих закруглений некрасива: пусть видно хотя бы их.
        let part = (track.w as u64 * u64::from(self.done.min(self.total)) / u64::from(self.total.max(1))) as i32;
        if self.total > 0 {
            c.steps.round(Rect { w: part.max(10), ..track }, look.accent, 5);
        }
        c.short(BODY, Rect::new(plate.x + 24, plate.y + 98, plate.w - 48, 30), c.say("evo.back"), look.soft);
        buttons(c, plate, &[("cancel", Act::Close)]);
        plate
    }
}

/// Что не так с файлом или с Evo: ключ слов. `None` — дело не в них.
pub fn trouble(why: u32) -> Option<&'static str> {
    Some(match why {
        EVORUN_E_KIND => "evo.e.kind",
        EVORUN_E_OLD_SPG => "evo.e.old",
        EVORUN_E_NEW_SPG => "evo.e.new",
        EVORUN_E_BROKEN => "evo.e.broken",
        EVORUN_E_TOO_LONG => "evo.e.long",
        EVORUN_E_TOO_LOW => "evo.e.low",
        EVORUN_E_NO_EVO => "evo.e.none",
        EVORUN_E_OLD_AGENT => "evo.e.agent",
        EVORUN_E_ORDER => "evo.e.order",
        _ => return None,
    })
}
/// Слова о неудаче: ключ и подробность. `None` — такие же, как у любого другого файла.
pub fn refusal(trouble: &Trouble, name: &str) -> Option<(&'static str, String)> {
    match trouble.why {
        EVORUN_E_ORDER => Some(("evo.e.order", format!("{name} ({})", trouble.text()))),
        0 if trouble.error == Error::BUSY => Some(("evo.e.busy", name.to_string())),
        why => self::trouble(why).map(|key| (key, name.to_string())),
    }
}
