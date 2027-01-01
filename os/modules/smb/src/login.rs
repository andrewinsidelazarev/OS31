//! Вход по имени и паролю: NTLMv2 (MS-NLMP) в обёртке SPNEGO (RFC 4178).
//!
//! Пароль по сети не идёт. Сервер присылает случайное число, клиент — подпись этого числа ключом, который получается из
//! пароля. Из той же подписи обе стороны выводят ключ сеанса — им потом подписывают сообщения.
//!
//! Старые способы (LM, NTLMv1) не принимаем: по ним пароль подбирается за минуты.
use crate::{
    hash::{hmac_md5, md4, md5, rc4},
    share::{Account, same},
    wire::{Put, text, u16_at, u32_at, utf16},
};
use os::alloc::{string::String, vec, vec::Vec};

const NTLM: &[u8] = b"\x06\x0A\x2B\x06\x01\x04\x01\x82\x37\x02\x02\x0A"; // 1.3.6.1.4.1.311.2.2.10
const SPNEGO: &[u8] = b"\x06\x06\x2B\x06\x01\x05\x05\x02";
const MARK: &[u8] = b"NTLMSSP\0";

const UNICODE: u32 = 1;
const REQUEST_TARGET: u32 = 4;
const EXTENDED_SECURITY: u32 = 0x8_0000;
const TARGET_INFO: u32 = 0x80_0000;
const VERSION: u32 = 0x200_0000;
const KEY_128: u32 = 0x2000_0000;
const KEY_EXCHANGE: u32 = 0x4000_0000;
/// Что повторяем за клиентом: подпись и шифрование (0x30), NTLM, ALWAYS_SIGN, расширенная защита, длины ключа.
const AGREED: u32 = 0xE008_8230 | UNICODE | REQUEST_TARGET | EXTENDED_SECURITY | VERSION;

// ---- DER: вид, длина, содержимое ----

fn item(data: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&[kind, short], rest) = data.split_first_chunk()?;
    let (size, rest) = match short {
        0..0x80 => (usize::from(short), rest),
        0x80..=0x83 => {
            let (long, rest) = rest.split_at_checked(usize::from(short - 0x80))?;
            (long.iter().fold(0, |all, &byte| all << 8 | usize::from(byte)), rest)
        }
        _ => return None,
    };
    let (inside, rest) = rest.split_at_checked(size)?;
    Some((kind, inside, rest))
}
fn wrap(kind: u8, parts: &[&[u8]]) -> Vec<u8> {
    let size: usize = parts.iter().map(|part| part.len()).sum();
    let mut out = match size {
        0..0x80 => vec![kind, size as u8],
        0x80..0x100 => vec![kind, 0x81, size as u8],
        _ => vec![kind, 0x82, (size >> 8) as u8, size as u8],
    };
    parts.iter().for_each(|part| out.extend_from_slice(part));
    out
}
/// Поле с этим видом среди идущих подряд.
fn find(mut data: &[u8], kind: u8) -> Option<&[u8]> {
    loop {
        let (found, inside, rest) = item(data)?;
        if found == kind {
            return Some(inside);
        }
        data = rest;
    }
}

/// Первое слово сервера: «умею NTLM».
pub fn hello() -> Vec<u8> {
    let list = wrap(0xA0, &[&wrap(0x30, &[NTLM])]);
    wrap(0x60, &[SPNEGO, &wrap(0xA0, &[&wrap(0x30, &[&list])])])
}

/// Вход, который ещё идёт.
#[derive(Default)]
pub struct Login {
    /// Клиент говорит через SPNEGO, а не голым NTLM.
    wrapped: bool,
    /// Список способов входа от клиента, как он есть: его потом подписывают, чтобы никто не подменил по дороге.
    ways: Vec<u8>,
    negotiate: Vec<u8>,
    challenge: Vec<u8>,
}
pub enum Step {
    /// Ответить этим и ждать продолжения.
    More(Vec<u8>),
    /// Вошёл: последнее слово сервера и ключ сеанса.
    Inside(Vec<u8>, [u8; 16]),
    /// Имя или пароль неверны.
    Wrong,
    /// Прислана бессмыслица.
    Bad,
}

impl Login {
    /// `name` — имя этой машины в сети, `now` — время Windows (0 — неизвестно).
    pub fn step(&mut self, token: &[u8], account: &Account, name: &str, now: u64) -> Step {
        let (message, mic) = match self.unwrap(token) {
            Some(found) => found,
            None => return Step::Bad,
        };
        match message {
            None => Step::More(self.wrap_up(1, None, None)), // первым клиент назвал другой способ: пусть начнёт с NTLM
            Some(message) if message.starts_with(MARK) => match u32_at(message, 8) {
                Ok(1) => {
                    let Some(ours) = challenge(message, name, now) else { return Step::Bad };
                    self.challenge = ours;
                    self.negotiate = message.into();
                    Step::More(if self.wrapped { self.wrap_up(1, Some(&self.challenge), None) } else { self.challenge.clone() })
                }
                Ok(3) if !self.challenge.is_empty() => self.finish(message, mic, account),
                _ => Step::Bad,
            },
            Some(_) => Step::Bad,
        }
    }

    /// Достать сообщение NTLM и подпись списка способов.
    #[allow(clippy::type_complexity)]
    fn unwrap<'a>(&mut self, token: &'a [u8]) -> Option<(Option<&'a [u8]>, Option<&'a [u8]>)> {
        if token.starts_with(MARK) {
            return Some((Some(token), None));
        }
        self.wrapped = true;
        let (kind, inside, _) = item(token)?;
        let octets = |field: &'a [u8]| find(field, 0x04);
        match kind {
            0x60 => {
                let inside = inside.strip_prefix(SPNEGO)?;
                let fields = find(find(inside, 0xA0)?, 0x30)?;
                self.ways = find(fields, 0xA0)?.into();
                let ntlm_first = find(&self.ways, 0x30)?.starts_with(NTLM);
                Some((if ntlm_first { find(fields, 0xA2).and_then(octets) } else { None }, None))
            }
            0xA1 => {
                let fields = find(inside, 0x30)?;
                Some((Some(find(fields, 0xA2).and_then(octets)?), find(fields, 0xA3).and_then(octets)))
            }
            _ => None,
        }
    }
    /// Ответ SPNEGO. `state`: 0 — вошёл, 1 — продолжаем.
    fn wrap_up(&self, state: u8, message: Option<&[u8]>, mic: Option<&[u8]>) -> Vec<u8> {
        let mut fields = wrap(0xA0, &[&[0x0A, 1, state]]);
        if state == 1 {
            fields.extend(wrap(0xA1, &[NTLM]));
        }
        for (kind, bytes) in [(0xA2, message), (0xA3, mic)] {
            if let Some(bytes) = bytes {
                fields.extend(wrap(kind, &[&wrap(0x04, &[bytes])]));
            }
        }
        wrap(0xA1, &[&wrap(0x30, &[&fields])])
    }

    fn finish(&self, message: &[u8], mic: Option<&[u8]>, account: &Account) -> Step {
        let Some(given) = Answer::read(message) else { return Step::Bad };
        let Some((proof, blob)) = given.response.split_first_chunk::<16>().filter(|(_, blob)| blob.len() >= 28) else { return Step::Wrong };
        // Ключ: подпись имени и домена хешем пароля. Имя — большими буквами: у Windows они от малых не отличаются.
        let big: String = given.user.chars().map(big_letter).collect();
        let secret = hmac_md5(&md4(&[&utf16(&account.password)]), &[&utf16(&big), &utf16(&given.domain)]);
        let right = hmac_md5(&secret, &[&self.challenge[24..32], blob]);
        let same_name = same(big.as_bytes(), account.user.chars().map(big_letter).collect::<String>().as_bytes());
        if !same(&right, proof) || !same_name {
            return Step::Wrong;
        }
        let mut key = hmac_md5(&secret, &[proof]);
        if given.flags & KEY_EXCHANGE != 0 {
            let Ok(mut fresh) = <[u8; 16]>::try_from(given.key) else { return Step::Bad };
            rc4(&key, &mut fresh);
            key = fresh;
        }
        // Клиент подписал все три сообщения: никто не ослабил вход по дороге.
        if given.signed {
            let Some(theirs) = message.get(72..88) else { return Step::Bad };
            let ours = hmac_md5(&key, &[&self.negotiate, &self.challenge, &message[..72], &[0; 16], &message[88..]]);
            if !same(&ours, theirs) {
                return Step::Wrong;
            }
        }
        if !self.wrapped {
            return Step::Inside(Vec::new(), key);
        }
        let ours = match mic {
            Some(theirs) if !same(&list_mic(&key, given.flags, &self.ways, true), theirs) => return Step::Wrong,
            Some(_) => Some(list_mic(&key, given.flags, &self.ways, false)),
            None => None,
        };
        Step::Inside(self.wrap_up(0, None, ours.as_ref().map(|mic| &mic[..])), key)
    }
}

fn big_letter(letter: char) -> char {
    let mut big = letter.to_uppercase();
    if big.len() == 1 { big.next().unwrap_or(letter) } else { letter } // «ß» из одной буквы двумя не делаем
}

/// Подпись сообщения средствами самого NTLM: ею удостоверяют список способов входа.
fn list_mic(key: &[u8; 16], flags: u32, list: &[u8], from_client: bool) -> [u8; 16] {
    let (sign, seal): (&[u8], &[u8]) = if from_client {
        (b"session key to client-to-server signing key magic constant\0", b"session key to client-to-server sealing key magic constant\0")
    } else {
        (b"session key to server-to-client signing key magic constant\0", b"session key to server-to-client sealing key magic constant\0")
    };
    let mut sum = [0; 8];
    sum.copy_from_slice(&hmac_md5(&md5(&[key, sign]), &[&[0; 4], list])[..8]);
    if flags & KEY_EXCHANGE != 0 {
        let length = if flags & KEY_128 != 0 {
            16
        } else if flags & 0x8000_0000 != 0 {
            7
        } else {
            5
        };
        rc4(&md5(&[&key[..length], seal]), &mut sum);
    }
    let mut out = [0; 16];
    out[0] = 1;
    out[4..12].copy_from_slice(&sum);
    out
}

/// Второе сообщение: случайное число и сведения о сервере. Без настоящей случайности входа нет.
fn challenge(negotiate: &[u8], name: &str, now: u64) -> Option<Vec<u8>> {
    let flags = u32_at(negotiate, 12).unwrap_or(0) & AGREED | UNICODE | TARGET_INFO | 0x2_0200; // NTLM, «это сервер, а не домен»
    let short: String = name.chars().take(15).map(big_letter).collect();
    let target = utf16(&short);
    let mut about = Vec::new();
    for (kind, value) in [(2, &short), (1, &short), (4, &String::from(name)), (3, &String::from(name))] {
        about.p16(kind);
        about.p16(value.encode_utf16().count() as u16 * 2);
        about.text(value);
    }
    if now != 0 {
        about.p16(7); // время сервера: увидев его, клиент подпишет все сообщения входа
        about.p16(8);
        about.p64(now);
    }
    about.zeros(4);
    let mut random = [0; 8];
    os::random(&mut random).ok()?;
    let mut out = Vec::from(MARK);
    out.p32(2);
    let mut at = 56;
    let mut field = |out: &mut Vec<u8>, size: usize| {
        out.p16(size as u16);
        out.p16(size as u16);
        out.p32(at);
        at += size as u32;
    };
    field(&mut out, target.len());
    out.p32(flags);
    out.extend_from_slice(&random);
    out.zeros(8);
    field(&mut out, about.len());
    out.extend_from_slice(&[10, 0, 0, 0, 0, 0, 0, 15]); // версия: её пишут только для журналов
    out.extend_from_slice(&target);
    out.extend_from_slice(&about);
    Some(out)
}

/// Третье сообщение: кто входит и доказательство, что он знает пароль.
struct Answer<'a> {
    response: &'a [u8],
    domain: String,
    user: String,
    key: &'a [u8],
    flags: u32,
    /// В конце входа есть подпись всех сообщений.
    signed: bool,
}
impl<'a> Answer<'a> {
    fn read(message: &'a [u8]) -> Option<Answer<'a>> {
        let field = |at: usize| {
            let (size, from) = (usize::from(u16_at(message, at).ok()?), u32_at(message, at + 4).ok()? as usize);
            if size == 0 { Some(&[][..]) } else { message.get(from..from.checked_add(size)?) }
        };
        let response = field(20)?;
        // За 16 байтами доказательства — 28 байтов о времени и случайном числе клиента, дальше — записи: вид, размер, значение.
        let mut records = response.get(44..).unwrap_or(&[]);
        let mut signed = false;
        while let (Ok(kind), Ok(size)) = (u16_at(records, 0), u16_at(records, 2)) {
            if kind == 0 {
                break;
            }
            signed |= kind == 6 && u32_at(records, 4).ok()? & 2 != 0;
            records = records.get(4 + usize::from(size)..)?;
        }
        Some(Answer { response, domain: text(field(28)?).ok()?, user: text(field(36)?).ok()?, key: field(52)?, flags: u32_at(message, 60).ok()?, signed })
    }
}
