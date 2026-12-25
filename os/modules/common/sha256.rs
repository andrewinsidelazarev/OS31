//! SHA-256 (FIPS 180-4) и нарезка данных на блоки, общая для всех хешей этого рода.
//!
//! Данные отдаются кусками (`&[&[u8]]`), как будто это один сплошной текст.

const SHA256: [u32; 64] = [
    0x428A2F98, 0x71374491, 0xB5C0FBCF, 0xE9B5DBA5, 0x3956C25B, 0x59F111F1, 0x923F82A4, 0xAB1C5ED5, 0xD807AA98, 0x12835B01, 0x243185BE, 0x550C7DC3, 0x72BE5D74,
    0x80DEB1FE, 0x9BDC06A7, 0xC19BF174, 0xE49B69C1, 0xEFBE4786, 0x0FC19DC6, 0x240CA1CC, 0x2DE92C6F, 0x4A7484AA, 0x5CB0A9DC, 0x76F988DA, 0x983E5152, 0xA831C66D,
    0xB00327C8, 0xBF597FC7, 0xC6E00BF3, 0xD5A79147, 0x06CA6351, 0x14292967, 0x27B70A85, 0x2E1B2138, 0x4D2C6DFC, 0x53380D13, 0x650A7354, 0x766A0ABB, 0x81C2C92E,
    0x92722C85, 0xA2BFE8A1, 0xA81A664B, 0xC24B8B70, 0xC76C51A3, 0xD192E819, 0xD6990624, 0xF40E3585, 0x106AA070, 0x19A4C116, 0x1E376C08, 0x2748774C, 0x34B0BCB5,
    0x391C0CB3, 0x4ED8AA4A, 0x5B9CCA4F, 0x682E6FF3, 0x748F82EE, 0x78A5636F, 0x84C87814, 0x8CC70208, 0x90BEFFFA, 0xA4506CEB, 0xBEF9A3F7, 0xC67178F2,
];

/// Нарезать данные на блоки по `N` байтов и дополнить последний: единица, нули и длина всего в битах.
pub fn blocks<const N: usize>(parts: &[&[u8]], big_endian: bool, mut eat: impl FnMut(&[u8; N])) {
    let (mut rest, mut used, mut total) = ([0; N], 0, 0u64);
    for mut part in parts.iter().copied() {
        total += part.len() as u64;
        if used > 0 {
            let take = part.len().min(N - used);
            rest[used..used + take].copy_from_slice(&part[..take]);
            (used, part) = (used + take, &part[take..]);
            if used < N {
                continue;
            }
            eat(&rest);
        }
        let (whole, tail) = part.as_chunks::<N>();
        whole.iter().for_each(&mut eat);
        rest[..tail.len()].copy_from_slice(tail);
        used = tail.len();
    }
    rest[used] = 0x80;
    rest[used + 1..].fill(0);
    if used + 1 > N - N / 8 {
        eat(&rest); // длина не поместилась: ей достаётся отдельный блок
        rest.fill(0);
    }
    let bits = (total * 8).to_le_bytes();
    if big_endian {
        bits.iter().rev().zip(&mut rest[N - 8..]).for_each(|(from, to)| *to = *from);
    } else {
        rest[N - 8..].copy_from_slice(&bits);
    }
    eat(&rest);
}
pub fn words(block: &[u8; 64], big_endian: bool) -> [u32; 16] {
    let from = if big_endian { u32::from_be_bytes } else { u32::from_le_bytes };
    let mut out = [0; 16];
    out.iter_mut().zip(block.as_chunks().0).for_each(|(word, bytes)| *word = from(*bytes));
    out
}
pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut state: [u32; 8] = [0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19];
    blocks(parts, true, |block| {
        // Слова после шестнадцатого считаются из прежних: хватает кольца из шестнадцати.
        let mut w = words(block, true);
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64usize {
            if i >= 16 {
                let (x, y) = (w[(i + 1) % 16], w[(i + 14) % 16]);
                let low = x.rotate_right(7) ^ x.rotate_right(18) ^ x >> 3;
                let high = y.rotate_right(17) ^ y.rotate_right(19) ^ y >> 10;
                w[i % 16] = w[i % 16].wrapping_add(low).wrapping_add(w[(i + 9) % 16]).wrapping_add(high);
            }
            let first = h
                .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                .wrapping_add(e & f ^ !e & g)
                .wrapping_add(SHA256[i])
                .wrapping_add(w[i % 16]);
            let second = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22)).wrapping_add(a & b ^ a & c ^ b & c);
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(first), c, b, a, first.wrapping_add(second));
        }
        for (old, new) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *old = old.wrapping_add(new);
        }
    });
    let mut out = [0; 32];
    out.as_chunks_mut().0.iter_mut().zip(state).for_each(|(bytes, word)| *bytes = word.to_be_bytes());
    out
}
