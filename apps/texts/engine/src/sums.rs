//! Контрольная сумма SHA-256: тот ли это файл.
//!
//! По содержимому файла любой длины считается число из 32 байтов. Изменился в файле хоть один бит — число выйдет совсем
//! другим, а подобрать другой файл с тем же числом никто не умеет. В каталоге шрифтов записана сумма каждого файла:
//! сошлась — из сети пришло ровно то, что проверили мы, а не обрывок и не подмена.
//!
//! Считать можно по частям: файл приходит из сети кусками, и держать его в памяти целиком незачем.

/// Начальные значения и постоянные шагов взяты из самого стандарта (FIPS 180-4): это дробные части корней простых чисел.
const START: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
const STEPS: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74,
    0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d,
    0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e,
    0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5,
    0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub type Sum = [u8; 32];

pub struct Sha256 {
    state: [u32; 8],
    /// Неполный кусок: сумма считается кусками по 64 байта.
    rest: [u8; 64],
    /// Сколько байтов уже прошло.
    size: u64,
}
impl Default for Sha256 {
    fn default() -> Self {
        Sha256 { state: START, rest: [0; 64], size: 0 }
    }
}
impl Sha256 {
    pub fn new() -> Sha256 {
        Sha256::default()
    }
    pub fn add(&mut self, mut bytes: &[u8]) {
        let kept = (self.size % 64) as usize;
        self.size += bytes.len() as u64;
        if kept > 0 {
            let take = bytes.len().min(64 - kept);
            self.rest[kept..kept + take].copy_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if kept + take < 64 {
                return;
            }
            let block = self.rest;
            self.block(&block);
        }
        let mut blocks = bytes.chunks_exact(64);
        for block in &mut blocks {
            self.block(block.try_into().unwrap_or(&[0; 64]));
        }
        let tail = blocks.remainder();
        self.rest[..tail.len()].copy_from_slice(tail);
    }
    /// Перемешать один кусок в 64 байта.
    fn block(&mut self, block: &[u8; 64]) {
        let mut words = [0u32; 64];
        for (word, bytes) in words.iter_mut().zip(block.chunks_exact(4)) {
            *word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        }
        for i in 16..64 {
            let (a, b) = (words[i - 15], words[i - 2]);
            let low = a.rotate_right(7) ^ a.rotate_right(18) ^ a >> 3;
            let high = b.rotate_right(17) ^ b.rotate_right(19) ^ b >> 10;
            words[i] = words[i - 16].wrapping_add(low).wrapping_add(words[i - 7]).wrapping_add(high);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let mixed = (e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25)).wrapping_add(e & f ^ !e & g);
            let one = h.wrapping_add(mixed).wrapping_add(STEPS[i]).wrapping_add(words[i]);
            let two = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22)).wrapping_add(a & b ^ a & c ^ b & c);
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(one), c, b, a, one.wrapping_add(two));
        }
        for (state, new) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *state = state.wrapping_add(new);
        }
    }
    /// Всё прошло — сумма.
    pub fn sum(mut self) -> Sum {
        // В конец дописывают единичный бит, нули и длину файла в битах — так, чтобы вышло ровно по 64 байта.
        let bits = self.size * 8;
        self.add(&[0x80]);
        while self.size % 64 != 56 {
            self.add(&[0]);
        }
        self.add(&bits.to_be_bytes());
        let mut sum = [0; 32];
        for (out, word) in sum.chunks_exact_mut(4).zip(self.state) {
            out.copy_from_slice(&word.to_be_bytes());
        }
        sum
    }
}
/// Сумма, записанная 64 шестнадцатеричными знаками.
pub fn parse(text: &str) -> Option<Sum> {
    let mut sum = [0; 32];
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    for (byte, pair) in sum.iter_mut().zip(text.as_bytes().chunks_exact(2)) {
        *byte = u8::from_str_radix(core::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(bytes: &[u8], step: usize) -> Sum {
        let mut sha = Sha256::new();
        bytes.chunks(step).for_each(|part| sha.add(part));
        sha.sum()
    }
    #[test]
    fn known_sums() {
        // Примеры из стандарта: пустой файл, «abc» и строка в 56 байтов (не влезает в один кусок вместе с длиной).
        let known = [
            ("", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
            ("abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
            ("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq", "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"),
        ];
        for (text, sum) in known {
            assert_eq!(Some(of(text.as_bytes(), 64)), parse(sum), "{text}");
        }
        assert_eq!(Some(of(&[b'a'; 1_000_000], 977)), parse("cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"));
    }
    #[test]
    fn pieces_do_not_matter() {
        let bytes: Vec<u8> = (0..1000u32).map(|i| (i * 7) as u8).collect();
        for step in [1, 3, 63, 64, 65, 127, 1000] {
            assert_eq!(of(&bytes, step), of(&bytes, 512), "{step}");
        }
    }
    #[test]
    fn not_a_sum() {
        assert_eq!(parse("12"), None);
        assert_eq!(parse(&"zz".repeat(32)), None);
        assert_eq!(parse(&"я".repeat(32)), None);
    }
}
