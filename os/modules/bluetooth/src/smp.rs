//! Сопряжение LE (SMP, том 3, часть H): договориться о ключе так, чтобы подслушавший его не узнал.
//!
//! Новый способ (Secure Connections, с 2014 года) — обмен открытыми ключами на кривой P-256. Старый (legacy) слабее: подслушавший весь
//! разговор найдёт ключ перебором. Какой взять, решает устройство: новый — если умеет.
//!
//! Чтобы между ним и нами не встал кто-то третий, человек сверяет или набирает число. У мыши ни экрана, ни клавиш для этого нет.
use crate::{
    aes::{Aes, cmac},
    curve,
    fault::{Done, Fault},
    host::Os,
    link::{Link, Peer},
    run::{until, within},
};
use core::time::Duration;
use os::{
    Call, Service,
    abi::*,
    alloc::{rc::Rc, vec, vec::Vec},
    random,
};

/// Ключ LE. `mark` — чем устройство узнаёт свой ключ при старом способе; при новом — нули.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Key {
    pub key: [u8; 16],
    pub mark: [u8; 10],
    /// Человек сверял число.
    pub checked: bool,
    /// Ключ, по которому узнают устройство, меняющее свой адрес.
    pub resolve: Option<[u8; 16]>,
}

type Block = [u8; 16];

fn turned<const N: usize>(mut bytes: [u8; N]) -> [u8; N] {
    bytes.reverse();
    bytes
}
/// Шифр AES над числами в порядке эфира: младшим байтом вперёд.
fn cipher(key: &Block, data: Block) -> Block {
    turned(Aes::new(&turned(*key)).block(&turned(data)))
}
fn mix(a: Block, b: &Block) -> Block {
    core::array::from_fn(|i| a[i] ^ b[i])
}

/// Тот ли это адрес, который устройство вывело из ключа `resolve`: в старшей половине случайное число, в младшей — его шифр.
pub fn resolves(resolve: &Block, address: &[u8; 6]) -> bool {
    let mut data = [0; 16];
    data[..3].copy_from_slice(&address[3..]);
    address[5] >> 6 == 1 && cipher(resolve, data)[..3] == address[..3]
}

/// Включить шифрование связи этим ключом.
pub async fn encrypt(os: Os, link: &Link, key: &Block, mark: &[u8; 10]) -> Done {
    let mut data = Vec::from(link.handle.to_le_bytes());
    data.extend_from_slice(&mark[2..]);
    data.extend_from_slice(&mark[..2]);
    data.extend_from_slice(key);
    link.news.clear();
    link.during(os.hci.ask(0x2019, &data)).await?;
    let (_, news) = link.event(&[0x08, 0x30], Duration::from_secs(10)).await?;
    match news.first() {
        Some(0) if link.secure.get() => Ok(()),
        Some(0) | None => Err(Fault::Odd),
        Some(&why) => Err(Fault::Air(why)),
    }
}

/// Как сверить число.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    /// Никак: у устройства нет ни экрана, ни клавиш.
    Trust,
    /// Мы показываем, человек набирает на устройстве.
    Show,
    /// Устройство показывает, человек набирает у нас.
    Enter,
    /// Показывают оба, человек сравнивает. Только при новом способе.
    Compare,
}
fn way(theirs: u8, new: bool) -> Way {
    match theirs {
        0 => Way::Enter,          // только экран
        1 if new => Way::Compare, // экран и «да — нет»
        1 => Way::Enter,          //
        2 => Way::Show,           // только клавиши
        4 if new => Way::Compare, // экран и клавиши
        4 => Way::Show,           //
        _ => Way::Trust,
    }
}

const REQUEST: u8 = 1;
const RESPONSE: u8 = 2;
const CONFIRM: u8 = 3;
const RANDOM: u8 = 4;
const FAILED: u8 = 5;
const KEY: u8 = 6;
const MARK: u8 = 7;
const RESOLVE: u8 = 8;
const IDENTITY: u8 = 9;
const PUBLIC_KEY: u8 = 0x0C;
const PROOF: u8 = 0x0D;

struct Talk<'a> {
    os: Os,
    link: &'a Rc<Link>,
}
impl Talk<'_> {
    fn say(&self, code: u8, data: &[u8]) {
        let mut message = vec![code];
        message.extend_from_slice(data);
        self.link.send(self.os, 6, &message);
    }
    /// Дождаться сообщения с этим кодом. Человек может набирать число долго.
    async fn hear<const N: usize>(&self, code: u8) -> Done<[u8; N]> {
        let look = until(|| {
            while let Some(message) = self.link.pairing.pop() {
                match message[..] {
                    [FAILED, why, ..] => return Some(Err(Fault::Pairing(why))),
                    [got, ref data @ ..] if got == code => return Some(data.try_into().map_err(|_| Fault::Odd)),
                    [0x0B | 0x0E, ..] => {} // «давайте шифроваться» и «набрана ещё цифра»
                    _ => return Some(Err(Fault::Odd)),
                }
            }
            None
        });
        self.link.during(within(Duration::from_secs(60), look)).await
    }
}

/// Сопрячь. Возвращает ключ и настоящий адрес устройства.
pub async fn pair(os: Os, link: &Rc<Link>) -> Done<(Key, Peer)> {
    let talk = Talk { os, link };
    let done = talk.pair().await;
    // Сказать, что бросили: иначе устройство ещё полминуты будет ждать.
    match done {
        Err(Fault::Odd | Fault::Code) => talk.say(FAILED, &[if done == Err(Fault::Code) { 4 } else { 8 }]),
        Err(Fault::Person) => talk.say(FAILED, &[8]),
        _ => {}
    }
    done
}

impl Talk<'_> {
    async fn pair(&self) -> Done<(Key, Peer)> {
        self.link.pairing.clear();
        // Что умеем: экран и клавиши. Что хотим: запомнить ключ, сверить число, новый способ. Ключ до 16 байтов. Наш ключ в обмен —
        // для старого способа; их ключ и настоящий адрес.
        let ours = [4, 0, 0x0D, 16, 1, 3];
        self.say(REQUEST, &ours);
        let theirs: [u8; 6] = self.hear(RESPONSE).await?;
        let new = theirs[2] & 8 != 0;
        // Ключ короче подобрать легче, и так связь подслушивали на деле («KNOB», 2019). Все нынешние устройства умеют полный.
        if theirs[3] != 16 || theirs[4] & !ours[4] != 0 || theirs[5] & !ours[5] != 0 {
            return Err(Fault::Odd);
        }
        let way = way(theirs[0], new);
        let mut key = Key { checked: way != Way::Trust, ..Key::default() };
        if new {
            key.key = self.new_way(way, &ours, &theirs).await?;
            encrypt(self.os, self.link, &key.key, &[0; 10]).await?;
        } else {
            let first = self.old_way(way, &ours, &theirs).await?;
            encrypt(self.os, self.link, &first, &[0; 10]).await?;
        }
        // Теперь связь шифруется, и устройство отдаёт то, что мы запомним.
        if theirs[5] & 1 != 0 && !new {
            key.key = self.hear(KEY).await?;
            key.mark = self.hear(MARK).await?;
        } else if !new {
            return Err(Fault::Odd); // ключа на будущее не дали — в следующий раз не узнаем друг друга
        }
        let mut peer = self.link.peer;
        if theirs[5] & 2 != 0 {
            let resolve: Block = self.hear(RESOLVE).await?;
            let [kind, address @ ..]: [u8; 7] = self.hear(IDENTITY).await?;
            if resolve != [0; 16] {
                key.resolve = Some(resolve);
            }
            if address != [0; 6] {
                peer = Peer::from_le(kind, address);
            }
        }
        if theirs[4] & 1 != 0 && !new {
            // Наш ключ нужен, только если бы позвало устройство, а мы бы были ведомым. Так не бывает, поэтому он одноразовый.
            let mut data = [0; 26];
            random(&mut data)?;
            self.say(KEY, &data[..16]);
            self.say(MARK, &data[16..]);
        }
        Ok((key, peer))
    }
    async fn person(&self, way: Way, code: impl FnOnce() -> u32) -> Done<u32> {
        match way {
            Way::Trust => Ok(0),
            Way::Compare => self.link.during(self.os.ask(BLUETOOTH_CONFIRM, code())).await,
            Way::Enter => self.link.during(self.os.ask(BLUETOOTH_ENTER, 0)).await,
            Way::Show => {
                let mut bytes = [0; 4];
                random(&mut bytes)?;
                let code = u32::from_le_bytes(bytes) % 1_000_000;
                self.os.show(code);
                Ok(code)
            }
        }
    }
    /// Адреса сторон в порядке эфира и какие они.
    fn addresses(&self) -> ([u8; 7], [u8; 7]) {
        let put = |address: [u8; 6], kind: u8| core::array::from_fn(|i| if i < 6 { address[i] } else { kind });
        (put(self.os.address.get(), 0), put(self.link.peer.address, self.link.peer.random()))
    }

    // ---- Старый способ ----

    async fn old_way(&self, way: Way, ours: &[u8; 6], theirs: &[u8; 6]) -> Done<Block> {
        let mut secret = [0; 16];
        secret[..4].copy_from_slice(&self.person(way, || 0).await?.to_le_bytes());
        let (a, b) = self.addresses();
        // Каждая сторона сначала показывает «отпечаток» своего случайного числа и лишь потом само число: подобрать его под чужое нельзя.
        let print = |number: &Block| {
            let (mut one, mut two) = ([0; 16], [0; 16]);
            (one[0], one[1], one[2], one[9]) = (a[6], b[6], REQUEST, RESPONSE);
            one[3..9].copy_from_slice(ours);
            one[10..].copy_from_slice(theirs);
            two[..6].copy_from_slice(&b[..6]);
            two[6..12].copy_from_slice(&a[..6]);
            cipher(&secret, mix(cipher(&secret, mix(one, number)), &two))
        };
        let mut mine = [0; 16];
        random(&mut mine)?;
        self.say(CONFIRM, &print(&mine));
        let promise: Block = self.hear(CONFIRM).await?;
        self.say(RANDOM, &mine);
        let theirs: Block = self.hear(RANDOM).await?;
        if print(&theirs) != promise {
            return Err(Fault::Code);
        }
        let mut both = [0; 16];
        both[..8].copy_from_slice(&mine[..8]);
        both[8..].copy_from_slice(&theirs[..8]);
        Ok(cipher(&secret, both))
    }

    // ---- Новый способ ----

    async fn new_way(&self, way: Way, ours: &[u8; 6], theirs: &[u8; 6]) -> Done<Block> {
        let crypto = Service::open("crypto")?;
        let multiply = |number: &[u8; 32], point: &[u8; 64]| -> os::Result<[u8; 64]> {
            let (mut data, mut out) = ([0; 96], [0; 64]);
            data[..32].copy_from_slice(number);
            data[32..].copy_from_slice(point);
            crypto.call(Call::new(CRYPTO_POINT).args([32, CRYPTO_SECRET, 0, 0]).send(&data).receive(&mut out)).map(|_| out)
        };
        // Секретное число — на одно сопряжение. Старший байт меньше, чем у порядка кривой, поэтому оно всегда годится.
        let mut secret = [0; 32];
        random(&mut secret)?;
        secret[31] &= 0x7F;
        secret[0] |= 1;
        let public = multiply(&secret, &START)?;
        self.say(PUBLIC_KEY, &public);
        let point: [u8; 64] = self.hear(PUBLIC_KEY).await?;
        // Свой же ключ назад присылает тот, кто хочет притвориться устройством.
        if point[..32] == public[..32] || !curve::holds(&point) {
            return Err(Fault::Odd);
        }
        let half = |point: &[u8; 64]| -> [u8; 32] { turned(core::array::from_fn(|i| point[i])) };
        let (px, qx) = (half(&public), half(&point));
        // f4: отпечаток случайного числа вместе с обоими ключами.
        let print = |u: &[u8; 32], v: &[u8; 32], number: &Block, bit: u8| cmac(&turned(*number), &[u, v, &[bit]]);
        let (mut mine, mut other, mut code) = ([0; 16], [0; 16], 0);
        if matches!(way, Way::Trust | Way::Compare) {
            let promise: Block = self.hear(CONFIRM).await?;
            random(&mut mine)?;
            self.say(RANDOM, &mine);
            other = self.hear(RANDOM).await?;
            if turned(print(&qx, &px, &other, 0)) != promise {
                return Err(Fault::Code);
            }
            // g2: число, которое должно совпасть на обоих экранах.
            self.person(way, || {
                let all = cmac(&turned(mine), &[&px, &qx, &turned(other)]);
                u32::from_be_bytes([all[12], all[13], all[14], all[15]]) % 1_000_000
            })
            .await?;
        } else {
            // Число сверяется по одному разряду за раз: подслушавший и подставной узнает не больше одного разряда.
            code = self.person(way, || 0).await?;
            for round in 0..20 {
                let bit = 0x80 | (code >> round & 1) as u8;
                random(&mut mine)?;
                self.say(CONFIRM, &turned(print(&px, &qx, &mine, bit)));
                let promise: Block = self.hear(CONFIRM).await?;
                self.say(RANDOM, &mine);
                other = self.hear(RANDOM).await?;
                if turned(print(&qx, &px, &other, bit)) != promise {
                    return Err(Fault::Code);
                }
            }
        }
        // f5: из общей точки — ключ связи и ключ для последней проверки.
        let shared = half(&multiply(&secret, &point)?);
        let (a, b) = self.addresses();
        let (a, b, n, m) = (turned(a), turned(b), turned(mine), turned(other));
        let root = cmac(&SALT, &[&shared]);
        let derive = |index: u8| cmac(&root, &[&[index], b"btle", &n, &m, &a, &b, &[1, 0]]);
        let (check, key) = (derive(0), derive(1));
        // f6: доказательство, что обе стороны видели одно и то же.
        let mut number = [0; 16];
        number[12..].copy_from_slice(&code.to_be_bytes());
        let proof = |first: &Block, second: &Block, able: &[u8; 6], from: &[u8; 7], to: &[u8; 7]| {
            turned(cmac(&check, &[first, second, &number, &[able[2], able[1], able[0]], from, to]))
        };
        self.say(PROOF, &proof(&n, &m, ours, &a, &b));
        let answer: Block = self.hear(PROOF).await?;
        if answer != proof(&m, &n, theirs, &b, &a) {
            return Err(Fault::Code);
        }
        Ok(turned(key))
    }
}

const SALT: Block = [0x6C, 0x88, 0x83, 0x91, 0xAA, 0xF5, 0xA5, 0x38, 0x60, 0x37, 0x0B, 0xDB, 0x5A, 0x60, 0x83, 0xBE];
/// Начальная точка кривой P-256: X, Y, младший байт — первый.
const START: [u8; 64] = [
    0x96, 0xC2, 0x98, 0xD8, 0x45, 0x39, 0xA1, 0xF4, 0xA0, 0x33, 0xEB, 0x2D, 0x81, 0x7D, 0x03, 0x77, 0xF2, 0x40, 0xA4, 0x63, 0xE5, 0xE6, 0xBC, 0xF8, 0x47, 0x42,
    0x2C, 0xE1, 0xF2, 0xD1, 0x17, 0x6B, 0xF5, 0x51, 0xBF, 0x37, 0x68, 0x40, 0xB6, 0xCB, 0xCE, 0x5E, 0x31, 0x6B, 0x57, 0x33, 0xCE, 0x2B, 0x16, 0x9E, 0x0F, 0x7C,
    0x4A, 0xEB, 0xE7, 0x8E, 0x9B, 0x7F, 0x1A, 0xFE, 0xE2, 0x42, 0xE3, 0x4F,
];
