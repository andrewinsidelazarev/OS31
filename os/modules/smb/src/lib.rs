//! Служба smb: диски ОС в Проводнике Windows и в любой программе, которая умеет SMB (версии 2.0.2–3.1.1).
//!
//! `\\адрес\evo` — том `/evo`, `\\адрес\sys` — диск самой ОС, только для чтения.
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
//!  * `wire.rs`       — числа, строки и коды состояний.
//!
//! ЧЕГО НЕТ: шифрования сообщений. Пароль по сети не идёт никогда, сообщения подписываются, если клиент этого хочет, но
//! сами файлы в местной сети может увидеть тот, кто её прослушивает. Нет и прав доступа Windows: на FAT их хранить негде.
#![no_std]
use os::Result;

#[path = "../../common/share.rs"]
mod share;
mod connection;
mod hash;
mod info;
mod login;
mod outbox;
mod pipe;
mod tree;
mod watch;
mod wire;

os::program!(main);

static RULES: share::Rules = share::Rules { name: "smb", interface: "share.smb", port: 445, guests: 8, stack: 24 * 1024, talk: connection::talk, crowded: |_| {} };

fn main() -> Result {
    share::serve(&RULES)
}
