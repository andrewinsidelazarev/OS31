//! Classic: соединение, шифрование, клавиатура или мышь (HID Profile).
use crate::{
    fault::{Done, Fault},
    host::Os,
    known::{Device, Map, Part},
    link::{HID_CONTROL, HID_INTERRUPT, Link, Peer},
    run::{pause, stir, until, within},
    sdp,
    sink::Session,
};
use core::time::Duration;
use os::alloc::{rc::Rc, vec, vec::Vec};

/// Кого контроллер зовёт сейчас. Он умеет звать только одного, поэтому и вопросы об именах ([`seek::title`]) ждут, пока он занят.
struct Paging(Os);
impl Drop for Paging {
    fn drop(&mut self) {
        self.0.paging.set(None);
        stir();
    }
}
/// Позвать устройство. Контроллер сам сдастся через пять секунд.
pub async fn call(os: Os, peer: Peer) -> Done<Rc<Link>> {
    until(|| os.paging.get().is_none().then_some(())).await;
    os.paging.set(Some(peer));
    let _paging = Paging(os);
    until(|| (!os.naming.get().0).then_some(())).await;
    let (repeat, clock) = os.seen(peer).map_or((1, 0), |seen| (seen.repeat, seen.clock));
    let [low, high] = clock.to_le_bytes();
    os.calls[0].replace(None);
    let mut data = Vec::from(peer.address);
    data.extend_from_slice(&[0x18, 0xCC, repeat, 0, low, high, 1]);
    os.hci.ask(0x0405, &data).await?;
    within(Duration::from_secs(20), until(|| os.calls[0].borrow_mut().take())).await
}

/// Убедиться, что это то самое устройство, и включить шифрование.
pub async fn secure(os: Os, link: &Link) -> Done {
    let handle = link.handle.to_le_bytes();
    for attempt in 0.. {
        if link.secure.get() {
            break;
        }
        link.news.clear();
        link.during(os.hci.ask(0x0411, &handle)).await?;
        let (_, news) = link.event(&[0x06], Duration::from_secs(90)).await?;
        match news.first() {
            Some(0) => break,
            // Обе стороны начали одновременно: уступить и повторить.
            Some(0x23 | 0x2A | 0x0C) if attempt < 3 => pause(Duration::from_millis(200)).await,
            Some(&why) => return Err(Fault::Air(why)),
            None => return Err(Fault::Odd),
        }
    }
    if !link.secure.get() {
        link.news.clear();
        link.during(os.hci.ask(0x0413, &[handle[0], handle[1], 1])).await?;
        let (_, news) = link.event(&[0x08], Duration::from_secs(10)).await?;
        match news.first() {
            Some(0) if link.secure.get() => {}
            Some(0) | None => return Err(Fault::Odd),
            Some(&why) => return Err(Fault::Air(why)),
        }
    }
    // Подставной посредник может уговорить стороны на ключ в один байт. Стандарт велит такие не принимать.
    let size = link.during(os.hci.ask(0x1408, &handle)).await?;
    if size.get(2).is_some_and(|&size| size >= 7) { Ok(()) } else { Err(Fault::Odd) }
}

/// Прочесть описание кнопок. Пустое — устройство не клавиатура и не мышь.
pub async fn study(os: Os, link: &Link) -> Done<Map> {
    let mut map = Map::default();
    map.parts.extend(sdp::ask(os, link, sdp::KEYS, true).await?.iter().find_map(description).map(|map| Part { map, ..Part::default() }));
    Ok(map)
}
/// Описание кнопок в записи об услуге: свойство 0x0206 → список → пара «вид 0x22, само описание».
fn description(service: &sdp::Value) -> Option<Vec<u8>> {
    service.attribute(0x0206)?.inside().iter().find_map(|entry| match &entry.inside()[..] {
        [sdp::Value(1, kind), sdp::Value(4, map), ..] if kind[..] == [0x22] => Some(map.clone()),
        _ => None,
    })
}

/// Вести клавиатуру или мышь, пока есть связь. Связь уже шифруется.
pub async fn serve(os: Os, device: &Rc<Device>, link: &Rc<Link>) -> Done {
    let Some(part) = device.map.borrow().parts.first().cloned() else { return Ok(()) };
    let mut channels = Vec::new();
    for psm in [HID_CONTROL, HID_INTERRUPT] {
        let look = until(|| link.waiting(psm).map(Ok));
        let patience = Duration::from_secs(if link.ours { 0 } else { 5 });
        channels.push(match within(patience, look).await {
            Ok(channel) => link.accept(os, channel).await?,
            Err(_) => link.open(os, psm).await?,
        });
    }
    let [control, interrupt] = &channels[..] else { return Err(Fault::Odd) };
    let mut session = Session::new(&os.sink, &device.name, core::iter::once(&part.map[..]));
    os.connected(device);
    loop {
        let (news, order, lights) = until(|| {
            let (news, order) = (interrupt.inbox.pop(), control.inbox.pop());
            let lights = if news.is_none() { session.as_ref().and_then(Session::lights) } else { None };
            let over = control.closed() || interrupt.closed();
            (news.is_some() || order.is_some() || lights.is_some() || over).then_some((news, order, lights))
        })
        .await;
        if let (Some([0xA1, data @ ..]), Some(session)) = (news.as_deref(), &mut session) {
            session.report(0, None, data);
        }
        if order.as_deref() == Some(&[0x15]) || control.closed() || interrupt.closed() {
            return Ok(()); // устройство прощается
        }
        if let Some((_, number, data)) = lights {
            let mut message = vec![0xA2];
            message.extend((number != 0).then_some(number));
            message.extend(data);
            interrupt.send(os, link, &message);
        }
    }
}
