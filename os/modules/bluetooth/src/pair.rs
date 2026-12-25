//! Сопряжение: соединиться, договориться о ключе, узнать, что устройство умеет, и запомнить.
use crate::{
    av,
    fault::{Done, Fault},
    gatt::long,
    hidp, hogp,
    host::Os,
    known::{Map, Secret},
    link::{Link, Peer},
    run::{now, stir, unless, until, within},
    sdp, seek, smp,
};
use core::time::Duration;
use os::{
    abi::*,
    alloc::{format, rc::Rc, string::String, vec, vec::Vec},
};

/// Сопряжение, которое идёт сейчас. Одно: человек занят одним устройством.
pub struct Pairing {
    pub peer: Peer,
    pub kind: u8,
    /// Что есть у устройства Classic для сверки числа: 3 — ни экрана, ни клавиш.
    able: u8,
    /// Ключ Classic присылает контроллер.
    key: Option<([u8; 16], bool)>,
    /// Пришло само: телефон нашёл нас в своём списке. Тогда «да» говорит человек, даже если сверять нечего.
    guest: bool,
    /// Дело дошло до ключа.
    begun: bool,
}

/// Начать.
pub fn start(os: Os, peer: Peer) -> os::Result {
    if os.phase.get() != BLUETOOTH_READY {
        return Err(os::Error::STOPPED);
    }
    if os.now_pairing.borrow().is_some() {
        return Err(os::Error::BUSY);
    }
    lead(os, peer, false, work(os, peer));
    Ok(())
}
/// Пришло незнакомое устройство, пока ОС видна. Или знакомое — может быть, оно забыло прежний ключ.
pub fn welcome(os: Os, link: Rc<Link>) {
    lead(os, link.peer, true, async move {
        // Начинает тот, кто пришёл. Телефоны часто только спрашивают, что мы умеем, и уходят.
        let known = os.known.find(link.peer);
        let begun = || os.now_pairing.borrow().as_ref().is_some_and(|pairing| pairing.begun);
        let look = until(|| (begun() || link.secure.get()).then_some(Ok(())));
        match (link.during(within(Duration::from_secs(if known.is_some() { 3 } else { 30 }), look)).await, known) {
            (Err(Fault::Timeout), Some(device)) => {
                os.tasks.add(os.serve(device, link));
                return Ok(());
            }
            (done, _) => done?,
        }
        link.during(until(|| link.secure.get().then_some(Ok(())))).await?;
        if !begun() {
            let device = os.known.find(link.peer).ok_or(Fault::Odd)?; // подошёл прежний ключ
            os.tasks.add(os.serve(device, link));
            return Ok(());
        }
        hidp::secure(os, &link).await?;
        learn(os, link).await
    });
}
/// Вести сопряжение до конца: человек может отказаться, а узнать, чем кончилось, должны все.
fn lead(os: Os, peer: Peer, guest: bool, work: impl Future<Output = Done> + 'static) {
    let kind = os.seen(peer).map_or(0, |seen| seen.kind);
    os.now_pairing.replace(Some(Pairing { peer, kind, able: 3, key: None, guest, begun: false }));
    os.refused.set(false);
    os.tasks.add(async move {
        let stop = || if os.refused.get() { Some(Fault::Person) } else { (os.phase.get() != BLUETOOTH_READY).then_some(Fault::Gone) };
        let done = unless(stop, within(Duration::from_secs(180), work)).await;
        if done.is_err() {
            // Связь, брошенную на полпути, закрыть.
            let half: Vec<Rc<Link>> = os.hci.links.borrow().iter().filter(|link| link.peer == peer).cloned().collect();
            half.iter().for_each(|link| link.hang_up(os));
        }
        let quiet = os.now_pairing.take().is_none_or(|pairing| pairing.guest && !pairing.begun);
        os.question.set((BLUETOOTH_NOTHING, 0));
        if quiet {
            return os.changed(); // гость ничего не просил
        }
        let why = done.map_or_else(|why| if why == Fault::System(os::Error::NO_SPACE) { BLUETOOTH_WHY_FULL } else { why.why() }, |()| BLUETOOTH_WHY_NONE);
        match done {
            Ok(()) => os::info!("{peer} is paired"),
            Err(why) => os::warn!("{peer} was not paired: {why:?}"),
        }
        os.tell(BLUETOOTH_PAIRED, [why, 0, 0, 0]);
        if guest && done.is_ok() { os.show_up(0) } else { os.changed() } // кого ждали, тот пришёл: больше не показываться
    });
    os.changed();
}

async fn work(os: Os, peer: Peer) -> Done {
    if !os.known.room(peer) {
        return Err(Fault::System(os::Error::NO_SPACE));
    }
    // Старая связь с ним, если была, держится на прежнем ключе.
    let old: Vec<Rc<Link>> = os.hci.links.borrow().iter().filter(|link| link.peer == peer).cloned().collect();
    for link in old {
        link.hang_up(os);
        let _ = link.event(&[], Duration::from_secs(5)).await;
    }
    seek::search(os, 0); // поиск мешает соединяться
    let link = if peer.le() { seek::connect(os, peer, Duration::from_secs(20), true).await? } else { hidp::call(os, peer).await? };
    if !peer.le() {
        hidp::secure(os, &link).await?;
        return learn(os, link).await;
    }
    let (key, identity) = link.during(smp::pair(os, &link)).await?;
    let map = link.during(hogp::study(os, &link)).await?;
    let table = link.table(os).await?;
    let find = |short: u16| table.iter().find(|value| value.uuid == long(short)).map(|value| value.number);
    let mut title = os.seen(peer).map(|seen| seen.name).unwrap_or_default();
    if title.is_empty()
        && let Some(number) = find(0x2A00)
    {
        title = crate::fault::name(&link.read(os, number).await.unwrap_or_default());
    }
    remember(os, link, identity, Secret::Le(key), title, map, 0)
}
/// Classic: ключ есть. Узнать, что это за устройство.
async fn learn(os: Os, link: Rc<Link>) -> Done {
    let peer = link.peer;
    let key = os.now_pairing.borrow().as_ref().and_then(|pairing| pairing.key).ok_or(Fault::Odd)?;
    let seen = os.seen(peer);
    let ears = seen.as_ref().is_some_and(|seen| seen.ears);
    let mut title = seen.map(|seen| seen.name).unwrap_or_default();
    if title.is_empty() {
        title = link.during(seek::title(os, peer)).await.unwrap_or_default();
    }
    let map = match link.during(hidp::study(os, &link)).await {
        Ok(map) => map,
        Err(Fault::Gone) => return Err(Fault::Gone),
        Err(_) => Map::default(), // не клавиатура и не мышь: услуги HID нет
    };
    let mut sound = 0;
    for (service, able) in [(sdp::SOUND_SINK, av::PLAYS | if ears { av::EARS } else { 0 }), (sdp::SOUND_SOURCE, av::SENDS)] {
        match link.during(sdp::ask(os, &link, service, false)).await {
            Ok(records) if !records.is_empty() => sound |= able,
            Err(Fault::Gone) => return Err(Fault::Gone),
            _ => {}
        }
    }
    // Телефон и компьютер — источники, даже если молчат об этом: Windows заводит свой звук, только когда разглядит наши услуги. А звук ОС к ним
    // идёт, лишь когда они попросят сами: иначе телефон, которым хотели играть здесь, стал бы её наушниками.
    let kind = u32::from(os.seen(peer).map_or(0, |seen| seen.kind));
    if [BLUETOOTH_PHONE, BLUETOOTH_COMPUTER].contains(&kind) && sound != av::PLAYS {
        sound = av::SENDS;
    }
    remember(os, link, peer, Secret::Classic(key.0, key.1), title, map, sound)
}
fn remember(os: Os, link: Rc<Link>, identity: Peer, secret: Secret, mut title: String, map: Map, sound: u8) -> Done {
    let kind = match os.seen(link.peer).map_or(0, |seen| seen.kind) {
        kind if !map.parts.is_empty() => kind_of(&map, kind),
        0..=4 => (if sound & av::PLAYS != 0 { BLUETOOTH_SOUND } else { BLUETOOTH_UNKNOWN }) as u8,
        kind => kind,
    };
    if title.is_empty() {
        title = format!("{identity}");
    }
    let device = os.known.add(identity, &title, kind, sound, secret, map)?;
    os.known_changed();
    if device.keys() || sound != 0 {
        os.tasks.add(os.serve(device, link));
    } else if !os.guests.uses(&link) {
        link.hang_up(os); // ключ есть, а говорить пока не о чем: соединится, когда попросит программа
    }
    Ok(())
}

/// Вид устройства, если само оно его не назвало.
fn kind_of(map: &Map, said: u8) -> u8 {
    use crate::hid::{Decoder, Kind::*};
    if (1..=4).contains(&said) {
        return said;
    }
    let kinds: Vec<_> = map
        .parts
        .iter()
        .filter_map(|part| Decoder::new(&part.map))
        .flat_map(|decoder| decoder.kinds().to_vec())
        .filter(|kind| kind.1)
        .map(|kind| kind.0)
        .collect();
    (match (kinds.contains(&Keyboard), kinds.contains(&Mouse), kinds.contains(&Gamepad)) {
        (_, _, true) => BLUETOOTH_GAMEPAD,
        (true, true, _) => BLUETOOTH_COMBO,
        (_, true, _) => BLUETOOTH_MOUSE,
        _ => BLUETOOTH_KEYBOARD,
    }) as u8
}

// ---- Вопросы контроллера при сопряжении Classic ----

/// Контроллер спрашивает о ключе или о сверке числа. У всех этих событий в начале — адрес устройства.
pub fn question(os: Os, code: u8, body: &[u8]) -> Done {
    let mut rest = crate::fault::Bytes(body);
    if code == 0x36 {
        return Ok(()); // чем кончилось — то же скажет Authentication Complete
    }
    let peer = Peer { address: rest.array()?, kind: BLUETOOTH_CLASSIC as u8 };
    let mut pairing = os.now_pairing.borrow_mut();
    let pairing = pairing.as_mut().filter(|pairing| pairing.peer == peer);
    let answer = |command: u16, more: &[u8]| {
        let mut data = Vec::from(peer.address);
        data.extend_from_slice(more);
        os.order(command, data);
    };
    match (code, pairing) {
        // Ключ. Когда сопрягаем мы, прежний не годится: его, может быть, уже нет на той стороне.
        (0x17, None | Some(Pairing { guest: true, .. })) => match os.known.find(peer).map(|device| device.secret) {
            Some(Secret::Classic(key, _)) => answer(0x040B, &key),
            _ => answer(0x040C, &[]),
        },
        (0x17, Some(_)) => answer(0x040C, &[]),
        // Старый способ, до 2007 года: общее число. На клавиатуре его наберёт человек, у мыши оно всегда 0000.
        (0x16, Some(pairing)) if !pairing.guest => {
            let mut pin = String::from("0000");
            if pairing.kind == BLUETOOTH_KEYBOARD as u8 || pairing.kind == BLUETOOTH_COMBO as u8 {
                let mut bytes = [0; 4];
                os::random(&mut bytes)?;
                let code = u32::from_le_bytes(bytes) % 1_000_000;
                pin = format!("{code:06}");
                os.show(code);
            }
            let mut data = vec![pin.len() as u8];
            data.extend_from_slice(pin.as_bytes());
            data.resize(17, 0);
            answer(0x040D, &data);
        }
        (0x16, _) => answer(0x040E, &[]),
        // Что у нас есть: экран и «да — нет». Число сверять, ключ запомнить.
        (0x31, Some(pairing)) => {
            pairing.begun = true;
            answer(0x042B, &[1, 0, 5]);
        }
        (0x31, None) => answer(0x0434, &[0x18]), // сопрягаться никто не просил
        (0x32, Some(pairing)) => pairing.able = rest.byte()?,
        (0x33, Some(pairing)) => {
            let code = u32::from(rest.word()?) | u32::from(rest.word()?) << 16;
            let blind = pairing.able == 3; // у него ни экрана, ни клавиш: числа человек не увидит
            if blind && !pairing.guest {
                answer(0x042C, &[]);
            } else {
                os.tasks.add(async move {
                    let ask = if blind { os.ask(BLUETOOTH_ALLOW, 0) } else { os.ask(BLUETOOTH_CONFIRM, code) };
                    let done = unless(|| (!os.pairing(peer)).then_some(Fault::Gone), ask).await;
                    match done {
                        Ok(_) => os.order(0x042C, peer.address.into()),
                        Err(Fault::Person) => {
                            os.order(0x042D, peer.address.into()); // никто не подошёл
                            os.refused.set(true);
                            stir();
                        }
                        Err(_) => {} // сопряжение уже кончилось
                    }
                });
            }
        }
        (0x33, None) => answer(0x042D, &[]),
        (0x34, _) => answer(0x042F, &[]), // числа набирать у нас не просим
        (0x3B, Some(_)) => os.show(u32::from(rest.word()?) | u32::from(rest.word()?) << 16),
        (0x18, Some(pairing)) => {
            let key = rest.array()?;
            pairing.key = Some((key, matches!(rest.byte()?, 5 | 8) || pairing.kind == BLUETOOTH_KEYBOARD as u8));
        }
        _ => {}
    }
    stir();
    Ok(())
}

/// Сколько отдыхать после неудачи: с каждым разом дольше, до минуты.
pub fn rest(failures: u32) -> u64 {
    now() + u64::from((2u32 << failures.min(5)).min(60)) * 1_000_000
}
