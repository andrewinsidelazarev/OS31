//! Рассказ сервера файлов о том, что он сейчас передаёт одному гостю: из него оболочка рисует виджет передачи.
//!
//! Большой файл — отдельная передача: имя, сколько прошло и сколько осталось. Мелкие идут один за другим, и полоса у каждого успевала бы только
//! мигнуть, поэтому они вместе — одна передача: имя нынешнего файла и сколько прошло всего.
use os::{
    abi::NET_FLOW_DONE,
    alloc::collections::BTreeMap,
    clock_us,
    net::{Address, Net, Transfer},
};

/// С этого размера файл — сам себе передача.
const BIG: u64 = 1 << 20;
/// Столько мелких файлов нет — череда кончилась.
const PAUSE: u16 = 2;

/// Кусок файла, который только что прошёл.
pub struct Part<'a> {
    pub file: u64,
    /// К нам.
    pub comes: bool,
    pub name: &'a str,
    /// Размер файла; 0 — ещё неизвестен.
    pub total: u64,
    /// Сколько этого файла прошло до этого куска.
    pub before: u64,
    pub bytes: u64,
}

#[derive(Default)]
pub struct Moving {
    big: BTreeMap<u64, Transfer>,
    small: [Option<(Transfer, u64)>; 2],
}
impl Moving {
    pub fn moved(&mut self, net: &Net, peer: Address, part: Part) {
        if part.bytes == 0 {
            return;
        }
        if part.total.max(part.before + part.bytes) >= BIG {
            let tale = self.big.entry(part.file).or_insert_with(|| {
                let mut tale = Transfer::new(net, part.comes, peer, part.name, part.total);
                tale.already(part.before);
                tale
            });
            if part.total > 0 {
                tale.total(part.total);
            }
            tale.moved(part.bytes);
            return;
        }
        let now = clock_us();
        let place = &mut self.small[usize::from(part.comes)];
        if place.as_ref().is_some_and(|(_, last)| now - last > u64::from(PAUSE) * 1_000_000) {
            *place = None;
        }
        let (tale, last) = place.get_or_insert_with(|| {
            let mut tale = Transfer::new(net, part.comes, peer, part.name, 0);
            tale.series(PAUSE);
            (tale, now)
        });
        *last = now;
        tale.rename(part.name);
        tale.moved(part.bytes);
    }
    /// Файл закрыт. `how` — чем кончилось: `NET_FLOW_DONE` — так и задумано.
    pub fn over(&mut self, file: u64, how: u32) {
        if let Some(tale) = self.big.remove(&file) {
            // Прочли не до конца и закрыли сами — передумали: это не обрыв.
            if how == NET_FLOW_DONE && tale.short() { tale.forget() } else { tale.close(how) }
        }
    }
}
