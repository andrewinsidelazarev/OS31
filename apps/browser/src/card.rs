//! Плашка скачивания внизу слева: имя файла, сколько его уже пришло и чем всё кончилось.
//!
//! Она непрозрачная и не мешает странице: читать и прокручивать можно дальше. Скачанное видно 5 секунд, неудача — 8, отмена — 3; пока на плашке
//! указатель, время стоит. Крестик на ходу отменяет скачивание, потом — убирает плашку. Нажали на готовую — «Файлы» покажут, где лежит файл.
//!
//! Размеры — из принятого дизайна (`TSafari VDAC4/design/DESIGN.md`, раздел 16а).
use crate::{
    bar::{WARNING, framed},
    glass::{Mask, stamp},
    saving::{self, Phase, Tale},
    skin::Skin,
};
use os::{
    alloc::{format, string::String},
    screen::*,
    words::Words,
};

macro_rules! mask {
    ($name:literal) => {
        Mask { data: include_bytes!(concat!("../art/", $name, ".l4")), width: 24, height: 24 }
    };
}
static DOWNLOAD: Mask = mask!("download");
static CHECK: Mask = mask!("check");
pub static CLOSE: Mask = mask!("close");

const SIZE: (i32, i32) = (512, 104);
/// На столько плашка поднимается, когда под ней показывают адрес ссылки.
const LIFT: i32 = 48;
const TRACK: i32 = 480;
/// Когда сервер не сказал размера, по дорожке ходит туда и обратно отрезок: столько точек и столько мс на оба пути.
const PIECE: i32 = 96;
const WALK: u64 = 1400;

#[derive(Default)]
pub struct Card {
    tale: Option<Tale>,
    /// Сколько ещё показывать, мкс, и когда смотрели в последний раз.
    left: u64,
    seen: u64,
    lifted: bool,
    over: bool,
    /// Указатель на крестике.
    cross: bool,
    dirty: bool,
    high: i32,
}
impl Card {
    pub fn size(&mut self, high: i32) {
        (self.high, self.dirty) = (high, true);
    }
    pub fn stain(&mut self) {
        self.dirty = true;
    }
    fn at(&self) -> Rect {
        Rect::new(8, self.high - 8 - SIZE.1 - if self.lifted { LIFT } else { 0 }, SIZE.0, SIZE.1)
    }
    /// Идёт скачивание: плашку пора обновлять почаще.
    pub fn runs(&self) -> bool {
        self.tale.as_ref().is_some_and(|tale| tale.phase == Phase::Runs)
    }
    /// Где указатель. `true` — над плашкой.
    pub fn point(&mut self, x: i32, y: i32) -> bool {
        let at = self.at();
        let over = self.tale.is_some() && at.has(x, y);
        let cross = over && (x - at.x - 488).pow(2) + (y - at.y - 28).pow(2) <= 256;
        if (over, cross) != (self.over, self.cross) {
            (self.over, self.cross, self.dirty) = (over, cross, true);
        }
        over
    }
    /// Нажали левую кнопку. Ответ — папка, которую надо показать.
    pub fn press(&mut self) -> Option<String> {
        let tale = self.tale.as_ref()?;
        match tale.phase {
            Phase::Runs if self.cross => saving::cancel(tale.number),
            Phase::Runs => {}
            phase => {
                saving::forget(tale.number);
                return (phase == Phase::Done && !self.cross).then(|| tale.folder.clone());
            }
        }
        None
    }
    /// Проверить, что нового. `Some(None)` — плашки больше нет, `None` — всё по-прежнему. `status` — внизу стоит адрес ссылки.
    pub fn tick(&mut self, screen: &Screen, skin: &Skin, words: &Words, status: bool, now: u64) -> Option<Option<(Rect, Steps)>> {
        let had = self.tale.is_some();
        let last = saving::tales().pop();
        if last != self.tale {
            let phase = |tale: &Option<Tale>| tale.as_ref().map(|tale| (tale.number, tale.phase));
            if phase(&last) != phase(&self.tale) {
                self.left = match last.as_ref().map(|tale| tale.phase) {
                    Some(Phase::Done) => 5_000_000,
                    Some(Phase::Cancelled) => 3_000_000,
                    _ => 8_000_000,
                };
            }
            (self.tale, self.dirty) = (last, true);
        }
        let gone = now - core::mem::replace(&mut self.seen, now);
        let tale = self.tale.as_ref();
        if tale.is_none() {
            (self.over, self.cross, self.lifted) = (false, false, false);
            return had.then_some(None);
        }
        if tale.is_some_and(|tale| tale.phase != Phase::Runs) && !self.over {
            self.left = self.left.saturating_sub(gone);
            if self.left == 0 {
                tale.iter().for_each(|tale| saving::forget(tale.number));
            }
        }
        // Пока указатель на плашке, она не опускается: иначе крестик уехал бы из-под него.
        if self.lifted != status && (status || !self.over) {
            (self.lifted, self.dirty) = (status, true);
        }
        let walks = tale.is_some_and(|tale| tale.phase == Phase::Runs && tale.total.is_none());
        (core::mem::take(&mut self.dirty) || walks).then(|| Some((self.at(), self.draw(screen, skin, words, now))))
    }
    fn draw(&self, screen: &Screen, skin: &Skin, words: &Words, now: u64) -> Steps {
        let mut steps = Steps::new();
        let Some(tale) = &self.tale else { return steps };
        let at = self.at();
        let ground = if self.over && !self.cross && tale.phase == Phase::Done { skin.panel } else { skin.navy };
        framed(&mut steps, at, 8, ground, skin.plate_border.then_some(skin.edge));
        let size = |bytes: u64| {
            if bytes < 1 << 20 { format!("{} {}", bytes.div_ceil(1024), words.say("kb")) } else { format!("{}.{} {}", bytes >> 20, (bytes & 0xF_FFFF) * 10 >> 20, words.say("mb")) }
        };
        let (icon, tint, text) = match tale.phase {
            Phase::Runs if self.cross => (&DOWNLOAD, skin.mint, words.say("card.cancel").into()),
            Phase::Runs => {
                let text = tale.total.map_or_else(|| words.say("card.got").replacen('%', &size(tale.done), 1), |total| words.say("card.of").replacen('%', &size(tale.done), 1).replacen('%', &size(total), 1));
                (&DOWNLOAD, skin.mint, text)
            }
            Phase::Done => (&CHECK, skin.mint, words.say("saved").replacen('%', tale.folder.rsplit('/').next().unwrap_or(""), 1)),
            Phase::Cancelled => (&CLOSE, skin.mint, words.say("card.cancelled").into()),
            Phase::Full => (&WARNING, skin.error, words.say("card.full").into()),
            Phase::Disk => (&WARNING, skin.error, words.say("card.disk").into()),
            Phase::Net => (&WARNING, skin.error, words.say("card.net").into()),
        };
        stamp(&mut steps, *icon, at.x + 16, at.y + 16, tint, ground);
        let middle = |y: i32| at.y + y - screen.line(LABEL) / 2;
        steps.text(LABEL, at.x + 52, middle(28), &screen.fit_file(LABEL, &tale.name, 412), skin.ui_text);
        steps.text(LABEL, at.x + 16, middle(58), &screen.fit(LABEL, &text, TRACK), skin.ui_text);
        let around = if self.cross { skin.hover } else { ground };
        if self.cross {
            framed(&mut steps, Rect::new(at.x + 472, at.y + 12, 32, 32), 16, around, skin.state_border.then_some(skin.mint));
        }
        stamp(&mut steps, CLOSE, at.x + 476, at.y + 16, if self.cross { skin.mint } else { skin.ui_muted }, around);
        let track = Rect::new(at.x + 16, at.y + 84, TRACK, 6);
        steps.round(track, skin.download_track, 3);
        let done = match (tale.phase, tale.total) {
            (Phase::Done, _) => (0, TRACK),
            (Phase::Runs, Some(total)) => (0, (TRACK as u64 * tale.done.min(total) / total.max(1)) as i32),
            (Phase::Runs, None) => {
                let time = now / 1000 % WALK;
                (((TRACK - PIECE) as u64 * time.min(WALK - time) / (WALK / 2)) as i32, PIECE)
            }
            _ => (0, 0),
        };
        if done.1 > 0 {
            steps.round(Rect { x: track.x + done.0, w: done.1.max(6), ..track }, skin.mint, 3);
        }
        steps
    }
}
