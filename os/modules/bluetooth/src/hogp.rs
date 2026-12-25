//! Клавиатура, мышь или геймпад LE: отчёты HID лежат в таблице величин (HID over GATT).
use crate::{
    fault::{Done, Fault},
    gatt::{HID_SERVICE, long},
    host::Os,
    known::{Device, Map, Part, Report},
    link::Link,
    run::until,
    sink::Session,
};
use os::alloc::{rc::Rc, vec::Vec};

/// Прочесть, что умеет устройство. Делается один раз, при сопряжении.
pub async fn study(os: Os, link: &Link) -> Done<Map> {
    let table = link.table(os).await?;
    let mut map = Map::default();
    let mut last = 0;
    for value in table.iter().filter(|value| value.service == HID_SERVICE) {
        if value.first != last {
            last = value.first;
            map.parts.push(Part::default());
        }
        let Some(part) = map.parts.last_mut() else { continue };
        if value.uuid == long(0x2A4B) {
            part.map = link.read(os, value.number).await?;
        } else if value.uuid == long(0x2A4D) {
            // Какой это отчёт и куда он — в пояснении к величине.
            let notes = link.notes(os, value).await?;
            let note = |kind: u16| notes.iter().find(|note| note.1 == kind).map(|note| note.0);
            let Some(place) = note(0x2908) else { continue };
            let about = link.read(os, place).await?;
            match (&about[..], note(0x2902)) {
                (&[id, 1], Some(extra)) => part.inputs.push(Report { id, number: value.number, extra }),
                (&[id, 2], _) => part.outputs.push(Report { id, number: value.number, extra: u16::from(value.abilities & 4 != 0) }),
                _ => {}
            }
        }
    }
    map.parts.retain(|part| !part.map.is_empty() && !part.inputs.is_empty());
    if let Some(value) = table.iter().find(|value| value.uuid == long(0x2A19)) {
        let notes = link.notes(os, value).await?;
        map.battery = Some((value.number, notes.iter().find(|note| note.1 == 0x2902).map_or(0, |note| note.0)));
    }
    Ok(map)
}

/// Вести устройство, пока есть связь. Она уже шифруется.
pub async fn serve(os: Os, device: &Rc<Device>, link: &Rc<Link>) -> Done {
    if device.map.borrow().parts.is_empty() && device.keys() {
        let map = study(os, link).await?; // файл с описаниями пропал
        listen(link, &map);
        device.map.replace(map);
        os.known.save();
    }
    let map = device.map.borrow().clone();
    let mut session = Session::new(&os.sink, &device.name, map.parts.iter().map(|part| &part.map[..]));
    // Просьбы «присылай» — отдельным делом: нажатия тем временем уже идут.
    let (asker, asked) = (link.clone(), device.clone());
    os.tasks.add(async move {
        let _ = subscribe(os, &asked, &asker).await;
    });
    loop {
        let (news, lights) = until(|| {
            let news = link.att.news.pop();
            let lights = if news.is_none() { session.as_ref().and_then(Session::lights) } else { None };
            (news.is_some() || lights.is_some()).then_some((news, lights))
        })
        .await;
        if let Some((number, data)) = news.as_ref().and_then(|news| news.split_first_chunk()) {
            let number = u16::from_le_bytes(*number);
            if map.battery.is_some_and(|battery| battery.0 == number) {
                os.battery(device, data);
            } else if let Some(session) = &mut session {
                let found = map.parts.iter().enumerate().find_map(|(i, part)| Some((i, part.inputs.iter().find(|input| input.number == number)?.id)));
                if let Some((part, id)) = found {
                    session.report(part, Some(id), data);
                }
            }
        }
        if let Some((part, id, data)) = lights
            && let Some(output) = map.parts[part].outputs.iter().find(|output| output.id == id)
        {
            match link.write(os, output.number, &data, output.extra != 0).await {
                Ok(()) | Err(Fault::Value(_)) => {}
                Err(why) => return Err(why),
            }
        }
    }
}

/// Какие величины отдавать этой службе, а не программам. Сказать это надо до шифрования: нажатия могут прийти сразу за ним.
pub fn listen(link: &Link, map: &Map) {
    let mut numbers: Vec<u16> = map.parts.iter().flat_map(|part| part.inputs.iter().map(|input| input.number)).collect();
    numbers.extend(map.battery.map(|battery| battery.0));
    link.att.reports.replace(numbers);
}

async fn subscribe(os: Os, device: &Rc<Device>, link: &Link) -> Done {
    let map = device.map.borrow().clone();
    // Устройство обязано помнить просьбу и само, но помнят не все.
    for input in map.parts.iter().flat_map(|part| &part.inputs) {
        link.write(os, input.extra, &[1, 0], false).await.or_else(|why| if matches!(why, Fault::Value(_)) { Ok(()) } else { Err(why) })?;
    }
    if let Some((number, extra)) = map.battery {
        os.battery(device, &link.read(os, number).await?);
        if extra != 0 {
            link.write(os, extra, &[1, 0], false).await?;
        }
    }
    Ok(())
}
