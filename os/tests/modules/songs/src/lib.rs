//! Проигрыватель `os::music::Player` под управлением проверки: каждый вызов службы — один его приказ.
#![no_std]
use os::{
    Error, FOREVER, Message, Port, Request, Result,
    alloc::{format, string::String},
    music::{Coming, Order, Phase, Player},
    playlist,
};

os::program!(main);

fn main() -> Result {
    let port = Port::serve("test.songs")?;
    let player = Player::new("Проверка")?;
    let mut buffer = [0; 1024];
    loop {
        if let Ok(Message::Request(request, data)) = port.receive(&mut buffer, FOREVER) {
            let path = String::from_utf8_lossy(data).into_owned();
            let _ = answer(&player, request, &path);
        }
    }
}

fn answer(player: &Player, request: Request, path: &str) -> Result {
    let [first, song, at, paused] = request.arg();
    let order = || match playlist::is_web(path) {
        true => Order { at, paused: paused != 0, ..Order::net(first, path) },
        false => Order { song: Some(song), at, paused: paused != 0, ..Order::file(first, path) },
    };
    match request.code() {
        1 => player.open(order()),
        2 => player.next((!path.is_empty()).then(order)),
        3 => player.pause(first != 0),
        4 => player.seek(first),
        5 => player.turn(first),
        6 => player.level(first),
        7 => player.stop(),
        8 => {
            let state = player.state();
            let (phase, why) = match state.phase {
                Phase::Nothing => (0, 0),
                Phase::Opening => (1, 0),
                Phase::Playing => (2, 0),
                Phase::Paused => (3, 0),
                Phase::Ended => (4, 0),
                Phase::Failed(why) => (5, why.code()),
            };
            let title = state.about.as_ref().map_or("", |about| &about.title);
            let cover = state.cover.as_ref().map_or(0, |data| data.len());
            return request.reply(0, [phase | (cover as u32) << 8, state.id, state.at, why as u32], title.as_bytes());
        }
        9 => {
            let mut bars = [0; 32];
            player.bars(&mut bars);
            return request.reply(0, [0; 4], &bars);
        }
        10 => player.cards(first),
        11 => return request.reply(0, [player.state().card, 0, 0, 0], &[]),
        12 => {
            let mut levels = [0; 32];
            let count = player.voices(&mut levels);
            return request.reply(0, [count as u32, 0, 0, 0], &levels[..count]);
        }
        13 => {
            let about = player.state().about.unwrap_or_default();
            let text = format!(
                "{}\n{}\n{}\n{}\n{}\n{}\n{}",
                about.title,
                about.artist,
                about.album,
                about.format,
                about.bitrate,
                about.art,
                player.state().cover.map_or(0, |cover| cover.len())
            );
            return request.reply(0, [u32::from(about.live), u32::from(about.can_seek), about.length, about.rate], text.as_bytes());
        }
        14 => player.even(first != 0),
        15 => player.retry(first != 0),
        16 => {
            // Что известно о ссылке: ничего, станция или сколько тысячных файла скачано.
            let (what, share) = match player.coming() {
                Coming::Unknown => (0, 0),
                Coming::Air => (1, 0),
                Coming::File(share) => (2, (share * 1000.0) as u32),
            };
            return request.reply(0, [what, share, 0, 0], &[]);
        }
        _ => return request.refuse(Error::NO_OPERATION),
    }
    request.reply(0, [0; 4], &[])
}
