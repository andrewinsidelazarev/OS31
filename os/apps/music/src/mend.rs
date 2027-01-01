//! Песня не заиграла или оборвалась. Что тут делать, зависит от причины.
//!
//! ДЕЛО В ФАЙЛЕ — он испорчен, его убрали, такого формата ОС не знает. Говорим об этом. Если песню выбрал не человек, а очередь дошла до неё сама,
//! идём к следующей.
//!
//! ПРОПАЛО ТО, ЧТО ЕЙ НУЖНО, — диск, карта Evo, банк инструментов. Чаще всего это перезагрузили Evo: на секунды исчезают и её карты, и её диски, и
//! карта microSD в Tang. Файл ни при чём, и песню надо не бросить, а продолжить с того же места, когда всё вернётся. Поэтому раз в секунду
//! смотрим, какие диски готовы, а о картах говорит служба. Человек ещё не успел отвыкнуть от музыки — играем сразу, а если прошло время, песня
//! встаёт на паузу: внезапный звук посреди тишины никому не нужен.
use crate::{Cards, LOOK, Look, Music, Phase};
use os::{Error, abi::*, alloc::string::String, names::extension, shell::Shell};

/// Сколько очередь ждёт оборванную песню, прежде чем пойти дальше; через сколько музыка уже не вернётся без просьбы; когда спрашивать о папке
/// для банков — диск с ними мог и пропасть на миг; сколько даём проигрывателю на новую попытку. Микросекунды.
const PATIENCE: u64 = 10_000_000;
const RECENT: u64 = 20_000_000;
const OFFER: u64 = 2_500_000;
const FETCHING: u64 = 1_800_000_000;
const REACTION: u64 = 300_000;
/// Столько ждём, пока рабочий поток узнает настоящую причину.
const NAMING: u64 = 1_000_000;
/// Сколько попыток подряд: диск, который то есть, то нет, не должен занять собой всё.
const TRIES: u32 = 5;

/// Беда нынешней песни.
#[derive(Default)]
pub struct Fall {
    why: Option<Error>,
    /// Песня уже звучала, а не просто не открылась.
    pub sounded: bool,
    /// Когда случилась и когда смотреть, не вернулось ли пропавшее.
    at: u64,
    next: u64,
    /// Какие диски были готовы в прошлый раз.
    ready: String,
    /// Дело не в файле: ждём.
    waits: bool,
    /// Очередь идти дальше не может: остаёмся на этой песне.
    stays: bool,
    /// Причина пока только угадана по ошибке: рабочий поток проверяет диск и файл.
    guess: bool,
    tries: u32,
    tried: u64,
}

impl Music {
    /// Песня не играет, но говорить об этом рано: карты в Evo ещё ищут, или идёт новая попытка.
    pub fn unsure(&self) -> bool {
        matches!(self.sound.phase, Phase::Failed(_)) && self.failed != self.sound.id
    }
    /// Причина ещё не известна точно. Сказать «Диск не отвечает», а через миг «Нет звуков OPL4» — значит сбить с толку: чуть подождём.
    pub fn unnamed(&self) -> bool {
        self.unsure() || self.fall.guess && matches!(self.sound.phase, Phase::Failed(_))
    }
    /// Когда заняться этим снова.
    pub fn mend_at(&self) -> u64 {
        match () {
            () if self.unsure() => os::clock_us() + 30_000,
            () if self.unnamed() => self.fall.at + NAMING,
            // Рабочий поток ещё смотрит — разбудит его ответ.
            () if self.fall.waits && !LOOK.busy() && matches!(self.sound.phase, Phase::Failed(_)) => self.fall.next,
            () => u64::MAX,
        }
    }
    /// Зовётся на каждом круге окна.
    pub fn mend(&mut self) {
        let now = os::clock_us();
        let Phase::Failed(why) = self.sound.phase else {
            if self.sound.phase == Phase::Playing && now > self.fall.tried + 3_000_000 {
                self.fall.tries = 0;
            }
            return;
        };
        if self.failed != self.sound.id {
            // Новую попытку проигрыватель начинает не в тот же миг. А если карты ещё ищут, песню, может быть, сыграют они.
            if now < self.fall.tried + REACTION || self.chosen && self.cards == Cards::Looking {
                return;
            }
            return self.trip(why);
        }
        if self.fall.guess && now >= self.fall.at + NAMING {
            (self.fall.guess, self.dirty) = (false, true); // диск молчит: похоже, первая догадка и верна
        }
        if !self.fall.waits {
            return;
        }
        // Звуков нет ни на одном диске. ПЗУ OPL4 оболочка предложит скачать, а папку для банков — создать, если нет и её: один раз и только если
        // песню выбрал сам человек.
        if no_sounds(self.trouble) && self.by_hand && now > self.fall.at + OFFER && !self.offered.contains(&self.trouble) {
            let asked = Shell::open().and_then(|shell| if self.trouble == "fault.rom" { shell.need("YRW801.ROM") } else { shell.folder("SOUNDFONTS") });
            if asked != Err(Error::BUSY) {
                self.offered.push(self.trouble); // иначе оболочка ещё занята прошлой просьбой: спросим чуть позже
            }
        }
        if !self.by_hand && !self.fall.stays && now > self.fall.at + PATIENCE {
            return self.skip();
        }
        if now >= self.fall.next && !LOOK.busy() {
            self.look_again(self.fall.ready.clone());
        }
    }
    fn trip(&mut self, why: Error) {
        let now = os::clock_us();
        self.failed = self.sound.id;
        // Кое-что видно по самой ошибке. Остальное узнаёт рабочий поток: на месте ли диск и файл.
        self.trouble = match why {
            Error::NO_MEMORY | Error::TOO_BIG => "fault.memory",
            Error::NO_MEDIA | Error::IO | Error::TIMEOUT => "fault.read",
            _ => "fault.broken",
        };
        (self.fall.why, self.fall.at, self.fall.waits, self.fall.stays, self.fall.guess) = (Some(why), now, false, false, false);
        self.dirty = true;
        if let Some(item) = self.queue.now.and_then(|now| self.queue.item(now)) {
            item.fault = Some(self.trouble);
            self.fall.guess = true;
            LOOK.give(Look::Why { id: item.id, path: item.path.clone(), why, sounded: self.fall.sounded, ready: None, lacks: "" });
        }
    }
    fn look_again(&mut self, ready: String) {
        // Первую минуту смотрим каждую секунду, а потом реже: песню могли и бросить, а диски Evo медленные.
        let now = os::clock_us();
        self.fall.next = now + if now > self.fall.at + 60_000_000 { 5_000_000 } else { 1_000_000 };
        if let (Some(id), Some(why)) = (self.queue.now, self.fall.why) {
            LOOK.give(Look::Why { id, path: self.path.clone(), why, sounded: self.fall.sounded, ready: Some(ready), lacks: self.trouble });
        }
    }
    /// Рабочий поток узнал, в чём дело.
    pub fn found_why(&mut self, id: u32, key: &'static str, ready: String, back: bool, cards: u32) {
        if let Some(item) = self.queue.item(id).filter(|item| item.fault.is_some()) {
            item.fault = Some(key);
        }
        if self.queue.now != Some(id) || !matches!(self.sound.phase, Phase::Failed(_)) || self.unsure() {
            return;
        }
        (self.trouble, self.fall.guess) = (key, false);
        let back = back || no_sounds(key) && self.given() & cards != 0;
        if back && self.fall.tries < TRIES {
            return self.revive();
        }
        self.fall.ready = ready;
        self.fall.waits = !back && (no_sounds(key) || matches!(key, "fault.disk" | "fault.read"));
        self.fall.next = os::clock_us() + 1_000_000;
        // Музыка шла сама — идёт и дальше, к следующей песне, которую можно сыграть. Но ту, что оборвалась на середине, сначала подождём.
        if !self.by_hand && !(self.fall.waits && self.fall.sounded) {
            self.skip();
        }
    }
    /// Всё на месте: продолжить песню оттуда, где она оборвалась.
    fn revive(&mut self) {
        let now = os::clock_us();
        // Файл, которого не хватало, человек сам велел скачать и ждёт песню: она заиграет, сколько бы это ни длилось.
        let asked = self.trouble == "fault.rom" && self.offered.contains(&self.trouble);
        let late = now > self.fall.at + if asked { FETCHING } else { RECENT };
        self.player.retry(late);
        self.resting |= late;
        (self.fall.tries, self.fall.tried, self.fall.waits) = (self.fall.tries + 1, now, false);
        (self.failed, self.since) = (0, now);
        if let Some(item) = self.queue.now.and_then(|now| self.queue.item(now)) {
            item.fault = None;
        }
        self.planned_after = 0; // песня открывается заново, и о следующей проигрывателю нужно сказать снова
        self.plan();
    }
    /// К следующей песне. Что лежит на том же пропавшем диске или ждёт того же банка, тоже не сыграть: помечаем сразу, чтобы не пробовать по одной.
    fn skip(&mut self) {
        let disk = |path: &str| path.split('/').nth(1).map(String::from);
        let (key, lost) = (self.trouble, disk(&self.path));
        for item in self.queue.items.iter_mut().filter(|item| item.fault.is_none()) {
            let midi = item.tags.as_ref().and_then(|tags| tags.cards).is_some_and(|cards| cards & EVO_CARD_MIDI != 0);
            let moon = extension(&item.path).eq_ignore_ascii_case("mwm"); // у этих песен все звуки — из ПЗУ
            if key == "fault.disk" && disk(&item.path) == lost || key == "fault.bank" && midi || key == "fault.rom" && moon {
                item.fault = Some(key);
            }
        }
        match self.queue.step(false, true).filter(|next| Some(*next) != self.queue.now) {
            Some(next) => self.start(next, false),
            None => self.fall.stays = true,
        }
        self.dirty = true;
    }
    /// Карты Evo нашлись, а вместе с ней вернулись и её диски: песни, которым не хватало только этого, снова можно играть.
    pub fn evo_is_back(&mut self) {
        let passing = |key: &str| no_sounds(key) || matches!(key, "fault.disk" | "fault.read");
        let now = self.queue.now;
        self.queue.items.iter_mut().filter(|item| Some(item.id) != now && item.fault.is_some_and(passing)).for_each(|item| item.fault = None);
        self.dirty = true;
        if matches!(self.sound.phase, Phase::Failed(_)) && !self.unsure() && passing(self.trouble) {
            (self.fall.waits, self.fall.tries) = (true, 0);
            self.look_again("?".into());
        }
    }
}
/// Песне не хватает звуков, которые человек кладёт в `SYSTEM31/SOUNDFONTS`: банка для MIDI или ПЗУ для OPL4.
fn no_sounds(key: &str) -> bool {
    matches!(key, "fault.bank" | "fault.rom")
}
