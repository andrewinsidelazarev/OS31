//! Служба smb: диски ОС в Проводнике Windows и в любой программе, которая умеет SMB (версии 2.0.2–3.1.1).
//!
//! `\\адрес\evo` — том `/evo`, `\\адрес\sys` — диск самой ОС, только для чтения. Вместо адреса годится имя платы
//! (настройка «Имя в сети»): `\\OS31\evo`.
//!
//! УСТРОЙСТВО:
//!  * `connection.rs` — разговор с одним клиентом: команда за командой;
//!  * `login.rs`      — вход по имени и паролю, NTLMv2;
//!  * `hash.rs`       — хеши и подписи, без которых Windows не разговаривает;
//!  * `tree.rs`       — открытые файлы всех клиентов: совместный доступ, замки, удаление;
//!  * `watch.rs`      — «скажи, когда в папке что-то изменится»;
//!  * `outbox.rs`     — ответы, которые уходят позже;
//!  * `info.rs`       — сведения о файлах и дисках;
//!  * `pipe.rs`       — список дисков сервера;
//!  * `names.rs`      — имя NetBIOS: по нему Проводник находит плату, `\\OS31`;
//!  * `wsd.rs`        — значок платы в разделе «Сеть» Проводника: ответы на поиск WS-Discovery;
//!  * `wire.rs`       — числа, строки и коды состояний.
//!
//! ЧЕГО НЕТ: шифрования сообщений. Пароль по сети не идёт никогда, сообщения подписываются, если клиент этого хочет, но
//! сами файлы в местной сети может увидеть тот, кто её прослушивает. Нет и прав доступа Windows: на FAT их хранить негде.
#![no_std]
use os::Result;

mod connection;
mod hash;
mod info;
mod login;
#[path = "../../common/moving.rs"]
mod moving;
mod names;
mod outbox;
mod pipe;
#[path = "../../common/share.rs"]
mod share;
mod tree;
mod watch;
mod wire;
mod wsd;

os::program!(main);

static RULES: share::Rules =
    share::Rules { name: "smb", interface: "share.smb", port: 445, guests: 8, stack: 24 * 1024, talk: connection::talk, crowded: |_| {}, open };

/// Доступ открыли или закрыли: вместе с ним открываются и закрываются имя NetBIOS и значок в «Сети».
fn open(yes: bool) {
    names::open(yes);
    wsd::open(yes);
}

fn main() -> Result {
    // Имя NetBIOS — своим потоком: вопросы о нём приходят сами по себе, не через соединения с гостями.
    let _names = os::thread::spawn(8 * 1024, 4, names::serve)?;
    // Значок в разделе «Сеть»: один поток отвечает на поиск, другой отдаёт подробности о плате.
    let _search = os::thread::spawn(16 * 1024, 4, wsd::search)?;
    let _answers = os::thread::spawn(16 * 1024, 4, wsd::answers)?;
    share::serve(&RULES)
}
