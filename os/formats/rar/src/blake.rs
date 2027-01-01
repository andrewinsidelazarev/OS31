//! BLAKE2sp: по этой сумме RAR 5 проверяет файлы, если архив собран с ключом `-htb`. Восемь сумм BLAKE2s считаются по очереди, каждая по
//! своим 64 байтам из каждых 512, а девятая — по их ответам. Правила — RFC 7693 и описание BLAKE2 его авторов.
use os::{Result, alloc::vec::Vec, codec::room};

const START: [u32; 8] = [0x6A09_E667, 0xBB67_AE85, 0x3C6E_F372, 0xA54F_F53A, 0x510E_527F, 0x9B05_688C, 0x1F83_D9AB, 0x5BE0_CD19];
const ORDER: [[u8; 16]; 10] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];
const BLOCK: usize = 64;

/// Одна сумма BLAKE2s.
#[derive(Clone)]
struct One {
    state: [u32; 8],
    count: u64,
    block: [u8; BLOCK],
    have: usize,
    /// Последняя среди своих соседей: её последний блок отмечают ещё раз.
    last: bool,
}
impl One {
    /// `leaf` — номер среди восьми; девятая сумма, верхняя, — `None`.
    fn new(leaf: Option<u32>) -> One {
        let mut state = START;
        // Длина ответа 32, ключа нет, восемь ветвей, два этажа; номер ветви; этаж и длина ответа нижних.
        state[0] ^= 32 | 8 << 16 | 2 << 24;
        state[2] ^= leaf.unwrap_or(0);
        state[3] ^= 32 << 24 | if leaf.is_none() { 1 << 16 } else { 0 };
        One { state, count: 0, block: [0; BLOCK], have: 0, last: leaf.is_none_or(|leaf| leaf == 7) }
    }
    fn mix(&mut self, end: bool) {
        self.count += self.have as u64;
        self.block[self.have..].fill(0);
        let word = |at: u8| {
            let at = usize::from(at) * 4;
            u32::from_le_bytes([self.block[at], self.block[at + 1], self.block[at + 2], self.block[at + 3]])
        };
        let mut v = [0; 16];
        v[..8].copy_from_slice(&self.state);
        v[8..].copy_from_slice(&START);
        v[12] ^= self.count as u32;
        v[13] ^= (self.count >> 32) as u32;
        if end {
            v[14] = !v[14];
            if self.last {
                v[15] = !v[15];
            }
        }
        for order in &ORDER {
            for (at, [a, b, c, d]) in
                [[0, 4, 8, 12], [1, 5, 9, 13], [2, 6, 10, 14], [3, 7, 11, 15], [0, 5, 10, 15], [1, 6, 11, 12], [2, 7, 8, 13], [3, 4, 9, 14]]
                    .into_iter()
                    .enumerate()
            {
                for (word, turn_d, turn_b) in [(word(order[at * 2]), 16, 12), (word(order[at * 2 + 1]), 8, 7)] {
                    v[a] = v[a].wrapping_add(v[b]).wrapping_add(word);
                    v[d] = (v[d] ^ v[a]).rotate_right(turn_d);
                    v[c] = v[c].wrapping_add(v[d]);
                    v[b] = (v[b] ^ v[c]).rotate_right(turn_b);
                }
            }
        }
        (0..8).for_each(|at| self.state[at] ^= v[at] ^ v[at + 8]);
        self.have = 0;
    }
    fn add(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            // Последний блок считают иначе, поэтому полный ждёт, пока не придёт ещё хоть байт.
            if self.have == BLOCK {
                self.mix(false);
            }
            let part = data.len().min(BLOCK - self.have);
            self.block[self.have..self.have + part].copy_from_slice(&data[..part]);
            self.have += part;
            data = &data[part..];
        }
    }
    fn end(mut self) -> [u8; 32] {
        self.mix(true);
        let mut sum = [0; 32];
        sum.chunks_exact_mut(4).zip(self.state).for_each(|(place, word)| place.copy_from_slice(&word.to_le_bytes()));
        sum
    }
}

pub struct Blake {
    leaves: Vec<One>,
    count: usize,
}
impl Blake {
    pub fn new() -> Result<Blake> {
        let mut leaves = room::<Option<One>>(8)?;
        leaves.iter_mut().zip(0..).for_each(|(leaf, at)| *leaf = Some(One::new(Some(at))));
        Ok(Blake { leaves: leaves.into_iter().flatten().collect(), count: 0 })
    }
    pub fn add(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            let part = data.len().min(BLOCK - self.count % BLOCK);
            self.leaves[self.count / BLOCK % 8].add(&data[..part]);
            self.count = (self.count + part) % (BLOCK * 8);
            data = &data[part..];
        }
    }
    pub fn end(self) -> [u8; 32] {
        let mut top = One::new(None);
        self.leaves.into_iter().for_each(|leaf| top.add(&leaf.end()));
        top.end()
    }
}
