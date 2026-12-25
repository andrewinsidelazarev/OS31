//! Чем закрыт разговор: из кода платы и двух случайных чисел получаются ключи, у каждого направления свои.
//!
//! Всё построено на одном HMAC-SHA256: он есть и у Windows, и у Python, ставить на компьютер ничего не нужно.
//! ШИФР. HMAC от номера кадра и номера куска — 32 байта, которые без ключа не отличить от случайных; текст складывается с
//! ними по модулю 2. Номер кадра в разговоре не повторяется, а в следующем разговоре другие ключи.
//! ПЕЧАТЬ. HMAC от номера кадра и всего, что в нём лежит: чужой, изменённый, повторённый или пропущенный кадр не подойдёт.
use os::{
    Result,
    alloc::{format, string::String, vec::Vec},
    random,
};

#[path = "../../common/sha256.rs"]
mod sha256;
use sha256::sha256;

pub const SEAL: usize = 16;

/// Подпись данных общим кодом (RFC 2104). Ключ не длиннее 64 байтов.
pub fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let pad = |with: u8| {
        let mut block = [with; 64];
        block.iter_mut().zip(key).for_each(|(byte, key)| *byte ^= key);
        block
    };
    let (inner, outer) = (pad(0x36), pad(0x5C));
    let mut all: Vec<&[u8]> = [&inner[..]].into();
    all.extend(parts);
    sha256(&[&outer, &sha256(&all)])
}
/// Сравнить так, чтобы по времени ответа нельзя было угадать, сколько первых букв совпало.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |all, (x, y)| all | (x ^ y)) == 0
}
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
/// Случайное число, которого раньше не было.
pub fn nonce() -> Result<String> {
    let mut bytes = [0; 32];
    random(&mut bytes)?;
    Ok(hex(&bytes))
}

/// Что подписывают и из чего делают ключи: назначение и оба числа.
pub fn sign(code: &str, purpose: &str, ours: &str, theirs: &str) -> [u8; 32] {
    hmac(code.as_bytes(), &[format!("VDAC4 OS console {purpose}\n{ours}\n{theirs}\n").as_bytes()])
}

/// Одно направление разговора.
pub struct Way {
    cipher: [u8; 32],
    seal: [u8; 32],
    count: u64,
}
impl Way {
    pub fn new(code: &str, name: &str, ours: &str, theirs: &str) -> Way {
        let key = |what: &str| sign(code, &format!("{name} {what}"), ours, theirs);
        Way { cipher: key("cipher"), seal: key("seal"), count: 0 }
    }
    fn mix(&self, text: &mut [u8]) {
        for (number, part) in text.chunks_mut(32).enumerate() {
            let noise = hmac(&self.cipher, &[&self.count.to_le_bytes(), &(number as u32).to_le_bytes()]);
            part.iter_mut().zip(noise).for_each(|(byte, noise)| *byte ^= noise);
        }
    }
    fn stamp(&self, head: &[u8], body: &[u8]) -> [u8; SEAL] {
        let whole = hmac(&self.seal, &[&self.count.to_le_bytes(), head, body]);
        *whole.first_chunk().unwrap_or(&[0; SEAL])
    }
    /// Готовый кадр: вид, длина, текст под шифром, печать.
    pub fn close(&mut self, kind: u8, text: &[u8]) -> Vec<u8> {
        let [low, high] = (text.len() as u16).to_le_bytes();
        let head = [kind, low, high];
        let mut body = text.to_vec();
        self.mix(&mut body);
        let stamp = self.stamp(&head, &body);
        self.count += 1;
        [&head[..], &body, &stamp].concat()
    }
    /// Снять печать и шифр. `false` — кадр не наш.
    pub fn open(&mut self, head: &[u8; 3], body: &mut [u8], stamp: &[u8]) -> bool {
        if !same(&self.stamp(head, body), stamp) {
            return false;
        }
        self.mix(body);
        self.count += 1;
        true
    }
}
