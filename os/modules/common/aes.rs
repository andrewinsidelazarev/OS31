//! AES-128 — шифр, который меняет 16 байтов на другие 16, — и CMAC, подпись на его основе (RFC 4493).
//!
//! Числа здесь — старшим байтом вперёд, как в самих стандартах.

const fn twice(byte: u8) -> u8 {
    byte << 1 ^ if byte & 0x80 != 0 { 0x1B } else { 0 }
}
/// Таблица замен AES: обратный элемент поля и поворот. Считается при сборке.
static SBOX: [u8; 256] = {
    let (mut table, mut p, mut q) = ([0; 256], 1u8, 1u8);
    loop {
        p ^= twice(p); // p обходит всё поле, умножаясь на 3, а q делится на 3 — это всегда обратный к p
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        q ^= if q & 0x80 != 0 { 9 } else { 0 };
        table[p as usize] = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4) ^ 0x63;
        if p == 1 {
            break;
        }
    }
    table[0] = 0x63;
    table
};
/// Замена сразу с перемешиванием столбца: четыре поиска вместо шестнадцати умножений.
static MIX: [u32; 256] = {
    let (mut table, mut i) = ([0; 256], 0);
    while i < 256 {
        let s = SBOX[i];
        table[i] = u32::from_be_bytes([twice(s), s, s, twice(s) ^ s]);
        i += 1;
    }
    table
};

pub struct Aes([[u32; 4]; 11]);
impl Aes {
    pub fn new(key: &[u8; 16]) -> Aes {
        let mut keys = [[0; 4]; 11];
        keys[0].iter_mut().zip(key.as_chunks().0).for_each(|(word, bytes)| *word = u32::from_be_bytes(*bytes));
        let mut constant = 1;
        for round in 1..11 {
            let last = keys[round - 1];
            let turned = last[3].rotate_left(8).to_be_bytes().map(|byte| SBOX[usize::from(byte)]);
            let mut word = u32::from_be_bytes(turned) ^ u32::from(constant) << 24;
            for i in 0..4 {
                word ^= last[i];
                keys[round][i] = word;
            }
            constant = twice(constant);
        }
        Aes(keys)
    }
    fn encrypt(&self, state: [u32; 4]) -> [u32; 4] {
        let byte = |word: u32, shift: u32| (word >> shift & 255) as usize;
        let mut s: [u32; 4] = core::array::from_fn(|i| state[i] ^ self.0[0][i]);
        for key in &self.0[1..10] {
            s = core::array::from_fn(|i| {
                MIX[byte(s[i], 24)]
                    ^ MIX[byte(s[(i + 1) % 4], 16)].rotate_right(8)
                    ^ MIX[byte(s[(i + 2) % 4], 8)].rotate_right(16)
                    ^ MIX[byte(s[(i + 3) % 4], 0)].rotate_right(24)
                    ^ key[i]
            });
        }
        core::array::from_fn(|i| {
            let bytes = [SBOX[byte(s[i], 24)], SBOX[byte(s[(i + 1) % 4], 16)], SBOX[byte(s[(i + 2) % 4], 8)], SBOX[byte(s[(i + 3) % 4], 0)]];
            u32::from_be_bytes(bytes) ^ self.0[10][i]
        })
    }
    /// Зашифровать один блок.
    pub fn block(&self, data: &[u8; 16]) -> [u8; 16] {
        let words = data.as_chunks().0;
        bytes(self.encrypt(core::array::from_fn(|i| u32::from_be_bytes(words[i]))))
    }
}
fn bytes(words: [u32; 4]) -> [u8; 16] {
    let mut out = [0; 16];
    out.as_chunks_mut().0.iter_mut().zip(words).for_each(|(bytes, word)| *bytes = word.to_be_bytes());
    out
}

pub fn cmac(key: &[u8; 16], parts: &[&[u8]]) -> [u8; 16] {
    let aes = Aes::new(key);
    let (mut state, mut block, mut used) = ([0; 4], [0u8; 16], 0);
    let mut eat = |block: &[u8; 16], extra: u128| {
        let block = (u128::from_be_bytes(*block) ^ extra).to_be_bytes();
        let words = block.as_chunks().0;
        state = aes.encrypt(core::array::from_fn(|i| state[i] ^ u32::from_be_bytes(words[i])));
    };
    for mut part in parts.iter().copied() {
        while !part.is_empty() {
            if used == 16 {
                eat(&block, 0); // блок полный, и за ним есть ещё данные: значит, не последний
                used = 0;
            }
            let take = part.len().min(16 - used);
            block[used..used + take].copy_from_slice(&part[..take]);
            (used, part) = (used + take, &part[take..]);
        }
    }
    let zero = aes.encrypt([0; 4]);
    let first = zero.iter().fold(0u128, |all, &word| all << 32 | u128::from(word));
    let double = |value: u128| value << 1 ^ if value >> 127 != 0 { 0x87 } else { 0 };
    if used == 16 {
        eat(&block, double(first));
    } else {
        block[used] = 0x80;
        block[used + 1..].fill(0);
        eat(&block, double(double(first)));
    }
    bytes(state)
}
