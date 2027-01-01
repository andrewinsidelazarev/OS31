//! Поиск устройств и соединение с LE. Всё это делает одно дело: искать и соединяться сразу контроллер не умеет.
//!
//! Устройства LE сами говорят, что они здесь: несколько раз в секунду или реже. Поиск — это слушать. Приёмник у Bluetooth и Wi-Fi один,
//! и пока слушаем, Wi-Fi вдвое медленнее. Поэтому новые устройства ищем, только когда попросили, а знакомых ждём вспышками.
use crate::{
    air,
    fault::{Bytes, Done, Fault, name},
    host::Os,
    link::{Link, Peer},
    run::{after, now, pause, stir, unless, until, within},
};
use core::{cell::RefCell, time::Duration};
use os::{
    abi::*,
    alloc::{rc::Rc, string::String, vec, vec::Vec},
};

/// Вспышка и тишина между ними.
const LISTEN: Duration = Duration::from_millis(100);
const SILENCE: Duration = Duration::from_millis(1200);

/// Устройство, которое мы услышали.
#[derive(Clone)]
pub struct Seen {
    pub peer: Peer,
    pub name: String,
    pub kind: u8,
    pub signal: i8,
    pub time: u64,
    /// Услышали во время поиска: показать человеку.
    pub found: bool,
    /// Звуковое, и надевают его на голову.
    pub ears: bool,
    /// Для вызова устройства Classic: как часто оно слушает и какая у него фаза.
    pub repeat: u8,
    pub clock: u16,
}

impl Seen {
    /// Устройство Classic: его «класс» говорит, что это такое.
    pub fn classic(peer: Peer, class: [u8; 3], signal: i8) -> Seen {
        Seen { peer, name: String::new(), kind: kind_of_class(class), signal, time: now(), found: false, ears: ears(class), repeat: 1, clock: 0 }
    }
}

/// Просьба соединиться с устройством LE.
pub struct Wish {
    peer: Peer,
    patience: Duration,
    /// Мыши и клавиатуре нужен быстрый ответ, датчику — беречь батарею.
    quick: bool,
    done: RefCell<Option<Done<Rc<Link>>>>,
}
/// Соединиться с устройством LE. Очередь подойдёт — соединит [`seek`].
pub async fn connect(os: Os, peer: Peer, patience: Duration, quick: bool) -> Done<Rc<Link>> {
    let wish = Rc::new(Wish { peer, patience, quick, done: RefCell::new(None) });
    os.wishes.borrow_mut().push_back(wish.clone());
    stir();
    until(|| if os.phase.get() == BLUETOOTH_READY { wish.done.borrow_mut().take() } else { Some(Err(Fault::Gone)) }).await
}

/// Дело, которое слушает эфир и соединяется, пока контроллер работает.
pub async fn seek(os: Os) -> Done {
    loop {
        let wish = os.wishes.borrow_mut().pop_front();
        if let Some(wish) = wish {
            let done = dial(os, wish.peer, wish.patience, wish.quick).await;
            if Rc::strong_count(&wish) == 1 {
                done.inspect(|link| link.hang_up(os)).ok(); // просивший передумал
            } else {
                wish.done.replace(Some(done));
                stir();
            }
            continue;
        }
        let calling = os.calling.borrow_mut().take();
        if let Some((device, peer)) = calling {
            if device.wanted() {
                match dial(os, peer, Duration::from_secs(3), true).await {
                    Ok(link) => os.tasks.add(os.serve(device, link)),
                    Err(why) => os.failed(&device, why),
                }
            }
            continue;
        }
        let busy = || (!os.wishes.borrow().is_empty() || os.calling.borrow().is_some()).then_some(Fault::Gone);
        let (searching, urgent) = (os.searching(), os.guests.urgent());
        if searching || urgent {
            scan(os, true, searching).await?;
            let more = until(|| (os.searching() != searching || os.guests.urgent() != urgent).then_some(()));
            let _ = unless(busy, within(Duration::from_secs(1), async { Ok(more.await) })).await;
            scan(os, false, false).await?;
        } else if waiting(os) {
            scan(os, true, false).await?;
            let _ = unless(busy, async { Ok(pause(LISTEN).await) }).await;
            scan(os, false, false).await?;
            let sooner = || busy().or_else(|| (os.searching() || os.guests.urgent()).then_some(Fault::Gone));
            let _ = unless(sooner, async { Ok(pause(SILENCE).await) }).await;
        } else {
            until(|| (busy().is_some() || os.searching() || waiting(os)).then_some(())).await;
        }
    }
}
/// Есть ли кого ждать вспышками.
fn waiting(os: Os) -> bool {
    os.guests.listening() || os.known.list.borrow().iter().any(|device| device.peer.le() && device.wanted())
}

async fn scan(os: Os, on: bool, once: bool) -> Done {
    if on {
        // Слушать всё время: окно 30 мс из 30. А пока играет музыка — 30 мс из 100: остальное время нужно ей. Единица — 0,625 мс.
        // И спрашивать, нет ли у устройства ещё чего сказать: имя часто там.
        let every = if os.playing.get() == 0 { 48 } else { 160 };
        os.hci.ask(0x200B, &[1, every, 0, 48, 0, 0, 0]).await?;
    }
    os.hci.ask(0x200C, &[on.into(), once.into()]).await.map(drop) // once — об одном устройстве не повторять
}

/// Соединиться с устройством LE: услышать его и ответить.
async fn dial(os: Os, peer: Peer, patience: Duration, quick: bool) -> Done<Rc<Link>> {
    // Как часто встречаться, единица — 1,25 мс; сколько молчать, чтобы связь считалась потерянной, — 10 мс.
    let [slow, fast] = if quick { [12, 6] } else { [40, 24] };
    let mut data = vec![0x60, 0, 0x60, 0, 0, peer.random()];
    data.extend_from_slice(&peer.address);
    data.push(0);
    [fast, slow, 0, air::SILENCE, 0, 0].iter().for_each(|word| data.extend_from_slice(&word.to_le_bytes()));
    os.calls[1].replace(None);
    os.hci.ask(0x200D, &data).await?;
    let answer = || until(|| os.calls[1].borrow_mut().take());
    match within(patience, answer()).await {
        Err(Fault::Timeout) => {
            let _ = os.hci.ask(0x200E, &[]).await; // хватит ждать
            match within(Duration::from_secs(2), answer()).await {
                Ok(link) => Ok(link), // успело в последний миг
                Err(_) => Err(Fault::Timeout),
            }
        }
        done => done,
    }
}

// ---- Classic ----

/// Поискать устройства Classic, а потом спросить имена у тех, кто их не назвал.
pub async fn inquire(os: Os) -> Done {
    let left = Duration::from_micros(os.search.get().1.saturating_sub(now()));
    let length = (left.as_millis() / 1280).clamp(1, 48) as u8;
    os.inquiry.set(true);
    let done = async {
        os.hci.ask(0x0401, &[0x33, 0x8B, 0x9E, length, 0]).await?;
        until(|| (!os.inquiry.get()).then_some(())).await;
        Ok(())
    };
    let stop = || (!os.searching() || os.phase.get() != BLUETOOTH_READY).then_some(Fault::Gone);
    if unless(stop, done).await.is_err() {
        if os.inquiry.get() {
            os.hci.ask(0x0402, &[]).await?;
        }
        return Ok(());
    }
    let nameless: Vec<Seen> = os.heard.borrow().iter().filter(|seen| !seen.peer.le() && seen.name.is_empty()).cloned().collect();
    for seen in nameless {
        let _ = unless(stop, title(os, seen.peer)).await;
    }
    Ok(())
}
/// Вопрос об имени. Спросивший передумал — его надо отменить: контроллер зовёт устройство несколько секунд и никого другого тем временем не позовёт.
struct Naming(Os, Peer, u32);
impl Drop for Naming {
    fn drop(&mut self) {
        let Naming(os, peer, number) = *self;
        let over = move || os.naming.get() != (true, number);
        if over() {
            return; // ответ пришёл
        }
        os.tasks.add(async move {
            let _ = os.hci.ask(0x041A, &peer.address).await;
            let _ = within(Duration::from_secs(5), until(|| over().then_some(Ok(())))).await;
            if !over() {
                os.naming.set((false, number));
            }
            stir();
        });
    }
}
/// Спросить имя у устройства Classic. Не ответит — контроллер скажет об этом сам.
pub async fn title(os: Os, peer: Peer) -> Done<String> {
    until(|| (os.paging.get().is_none() && !os.naming.get().0).then_some(())).await;
    let number = os.naming.get().1.wrapping_add(1);
    os.naming.set((true, number));
    let _naming = Naming(os, peer, number);
    let (repeat, clock) = os.seen(peer).map_or((1, 0), |seen| (seen.repeat, seen.clock));
    let [low, high] = clock.to_le_bytes();
    let mut data = Vec::from(peer.address);
    data.extend_from_slice(&[repeat, 0, low, high]);
    os.title.replace(None);
    if let Err(why) = os.hci.ask(0x0419, &data).await {
        os.naming.set((false, number)); // отказался — значит, никого и не зовёт
        return Err(why);
    }
    within(Duration::from_secs(10), until(|| os.title.borrow_mut().take_if(|title| title.0 == peer).map(|title| Ok(title.1)))).await
}

// ---- Что говорят устройства о себе ----

/// Что устройство сообщило: части «длина, вид, содержимое».
pub fn parts(data: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut rest = Bytes(data);
    core::iter::from_fn(move || {
        let size = rest.byte().ok().filter(|&size| size != 0)?;
        rest.take(size.into()).ok()?.split_first().map(|(kind, body)| (*kind, body))
    })
}

/// Вид устройства Classic по его «классу», том реестра Assigned Numbers, 2.8.
fn kind_of_class(class: [u8; 3]) -> u8 {
    let (group, detail) = (class[1] & 0x1F, class[0]);
    (match (group, detail >> 6, detail >> 2 & 15) {
        (5, _, 1 | 2) => BLUETOOTH_GAMEPAD,
        (5, 1, _) => BLUETOOTH_KEYBOARD,
        (5, 2, _) => BLUETOOTH_MOUSE,
        (5, 3, _) => BLUETOOTH_COMBO,
        (4, ..) => BLUETOOTH_SOUND,
        (2, ..) => BLUETOOTH_PHONE,
        (1, ..) => BLUETOOTH_COMPUTER,
        _ => BLUETOOTH_UNKNOWN,
    }) as u8
}
/// Гарнитура, наушники, плеер с наушниками — а не колонка и не машина.
fn ears(class: [u8; 3]) -> bool {
    class[1] & 0x1F == 4 && matches!(class[0] >> 2, 1 | 2 | 6 | 7)
}
/// Вид устройства LE по его «внешности», там же, 2.6.
fn kind_of_look(look: u16) -> u8 {
    (match (look >> 6, look & 63) {
        (0x0F, 1) => BLUETOOTH_KEYBOARD,
        (0x0F, 2) => BLUETOOTH_MOUSE,
        (0x0F, 3 | 4) => BLUETOOTH_GAMEPAD,
        (1, _) => BLUETOOTH_PHONE,
        (2, _) => BLUETOOTH_COMPUTER,
        (0x21 | 0x22 | 0x25, _) => BLUETOOTH_SOUND,
        (0x0C | 0x0D | 0x0E | 0x15 | 0x32, _) => BLUETOOTH_SENSOR, // термометр, пульс, давление, датчик, весы
        _ => BLUETOOTH_UNKNOWN,
    }) as u8
}

/// Устройство подало голос: запомнить, что оно о себе сказало. `class` — вид, если он уже известен.
pub fn heard(os: Os, mut fresh: Seen, data: &[u8]) {
    fresh.found = os.searching();
    for (kind, body) in parts(data) {
        match (kind, body) {
            (0x09, _) => fresh.name = name(body),
            (0x08, _) if fresh.name.is_empty() => fresh.name = name(body), // сокращённое
            (0x19, &[low, high]) if fresh.kind == 0 => fresh.kind = kind_of_look(u16::from_le_bytes([low, high])),
            (0x16, _) if fresh.kind == 0 => fresh.kind = BLUETOOTH_SENSOR as u8, // рассылает данные всем: так делают датчики
            _ => {}
        }
    }
    let mut list = os.heard.borrow_mut();
    match list.iter_mut().find(|known| known.peer == fresh.peer) {
        Some(known) => {
            // Вид и имя приходят в разных сообщениях: не терять того, что уже знаем.
            let news = (fresh.name.len() > known.name.len() || (!fresh.name.is_empty() && known.name.is_empty())) || (known.kind == 0 && fresh.kind != 0);
            if fresh.name.is_empty() {
                fresh.name = core::mem::take(&mut known.name);
            }
            if fresh.kind == 0 || fresh.kind == BLUETOOTH_SENSOR as u8 && known.kind != 0 {
                fresh.kind = known.kind;
            }
            let news = news || (fresh.found && !known.found);
            fresh.found |= known.found;
            *known = fresh;
            if news && os.searching() {
                drop(list);
                os.changed();
            }
        }
        None => {
            if list.len() >= 128 {
                let oldest = (0..list.len()).min_by_key(|&i| list[i].time).unwrap_or(0);
                list.swap_remove(oldest);
            }
            list.push(fresh);
            if os.searching() {
                drop(list);
                os.changed();
            }
        }
    }
}

/// Объявления LE из события контроллера.
pub fn adverts(os: Os, body: &[u8]) -> Done {
    let mut rest = Bytes(body);
    for _ in 0..rest.byte()? {
        let (event, kind, address, size) = (rest.byte()?, rest.byte()?, rest.array()?, rest.byte()?);
        let data = rest.take(size.into())?;
        let signal = rest.byte()? as i8;
        let peer = Peer::from_le(kind, address);
        if !data.is_empty() {
            heard(os, Seen { peer, name: String::new(), kind: 0, signal, time: now(), found: false, ears: false, repeat: 0, clock: 0 }, data);
            os.guests.advert(os, peer, signal, data);
        }
        // Знакомая мышь или клавиатура. Событие 0 — «соединяйтесь», 1 — «соединитесь именно вы».
        if event <= 1
            && os.calling.borrow().is_none()
            && !os.pairing(peer)
            && let Some(device) = os.known.find(peer).filter(|device| device.wanted() && device.rest.get() <= now())
        {
            os.calling.replace(Some((device, peer)));
            stir();
        }
    }
    Ok(())
}

/// Ответы на поиск Classic: у трёх событий одно начало.
pub fn answers(os: Os, code: u8, body: &[u8]) -> Done {
    let mut rest = Bytes(body);
    let count = usize::from(rest.byte()?);
    let size = if code == 0x2F { rest.0.len() } else { 14 };
    for _ in 0..count.min(if code == 0x2F { 1 } else { 255 }) {
        let mut row = Bytes(rest.take(size)?);
        let (address, repeat) = (row.array()?, row.byte()?);
        row.take(if code == 0x02 { 2 } else { 1 })?;
        let (class, clock) = (row.array()?, row.word()?);
        let signal = if code == 0x02 { 127 } else { row.byte()? as i8 };
        let seen = Seen::classic(Peer { address, kind: BLUETOOTH_CLASSIC as u8 }, class, signal);
        heard(os, Seen { repeat, clock: clock | 0x8000, ..seen }, row.0);
    }
    Ok(())
}

/// Искать столько секунд, 0 — хватит.
pub fn search(os: Os, seconds: u32) {
    let start = now();
    if seconds != 0 {
        os.heard.borrow_mut().iter_mut().for_each(|seen| seen.found = false); // список — о новом поиске, а не о прошлом
    }
    os.search.set((start, if seconds == 0 { start } else { after(Duration::from_secs(seconds.into())) }));
    if seconds != 0 {
        os.tasks.add(async move {
            let _ = inquire(os).await;
        });
        os.tasks.add(async move {
            // О конце поиска тоже надо сказать. Если его тем временем сменил другой, скажет он.
            let mine = os.search.get();
            let other = || (os.search.get() != mine).then_some(Fault::Gone);
            if unless(other, async { Ok(pause(Duration::from_secs(seconds.into())).await) }).await.is_ok() {
                os.changed();
            }
        });
    }
    os.changed();
}
