//! Хеши и подпись, которых требует SMB: MD4, MD5, RC4 — для входа NTLMv2; SHA-256, AES-128-CMAC — подпись сообщений;
//! SHA-512 — защита начала разговора в SMB 3.1.1.
//!
//! Данные отдаются кусками (`&[&[u8]]`), как будто это один сплошной текст: подписывать сообщение приходится с нулями на
//! том месте, где стоит сама подпись, и копировать его ради этого незачем.

#[path = "../../common/aes.rs"]
#[allow(dead_code)] // отдельный блок AES нужен службе bluetooth
mod aes;
#[path = "../../common/sha256.rs"]
mod sha256;
pub use aes::cmac;
pub use sha256::sha256;
use sha256::{blocks, words};

const MD5: [u32; 64] = [
    0xD76AA478, 0xE8C7B756, 0x242070DB, 0xC1BDCEEE, 0xF57C0FAF, 0x4787C62A, 0xA8304613, 0xFD469501, 0x698098D8, 0x8B44F7AF, 0xFFFF5BB1, 0x895CD7BE, 0x6B901122,
    0xFD987193, 0xA679438E, 0x49B40821, 0xF61E2562, 0xC040B340, 0x265E5A51, 0xE9B6C7AA, 0xD62F105D, 0x02441453, 0xD8A1E681, 0xE7D3FBC8, 0x21E1CDE6, 0xC33707D6,
    0xF4D50D87, 0x455A14ED, 0xA9E3E905, 0xFCEFA3F8, 0x676F02D9, 0x8D2A4C8A, 0xFFFA3942, 0x8771F681, 0x6D9D6122, 0xFDE5380C, 0xA4BEEA44, 0x4BDECFA9, 0xF6BB4B60,
    0xBEBFBC70, 0x289B7EC6, 0xEAA127FA, 0xD4EF3085, 0x04881D05, 0xD9D4D039, 0xE6DB99E5, 0x1FA27CF8, 0xC4AC5665, 0xF4292244, 0x432AFF97, 0xAB9423A7, 0xFC93A039,
    0x655B59C3, 0x8F0CCC92, 0xFFEFF47D, 0x85845DD1, 0x6FA87E4F, 0xFE2CE6E0, 0xA3014314, 0x4E0811A1, 0xF7537E82, 0xBD3AF235, 0x2AD7D2BB, 0xEB86D391,
];
const SHA512: [u64; 80] = [
    0x428A2F98D728AE22,
    0x7137449123EF65CD,
    0xB5C0FBCFEC4D3B2F,
    0xE9B5DBA58189DBBC,
    0x3956C25BF348B538,
    0x59F111F1B605D019,
    0x923F82A4AF194F9B,
    0xAB1C5ED5DA6D8118,
    0xD807AA98A3030242,
    0x12835B0145706FBE,
    0x243185BE4EE4B28C,
    0x550C7DC3D5FFB4E2,
    0x72BE5D74F27B896F,
    0x80DEB1FE3B1696B1,
    0x9BDC06A725C71235,
    0xC19BF174CF692694,
    0xE49B69C19EF14AD2,
    0xEFBE4786384F25E3,
    0x0FC19DC68B8CD5B5,
    0x240CA1CC77AC9C65,
    0x2DE92C6F592B0275,
    0x4A7484AA6EA6E483,
    0x5CB0A9DCBD41FBD4,
    0x76F988DA831153B5,
    0x983E5152EE66DFAB,
    0xA831C66D2DB43210,
    0xB00327C898FB213F,
    0xBF597FC7BEEF0EE4,
    0xC6E00BF33DA88FC2,
    0xD5A79147930AA725,
    0x06CA6351E003826F,
    0x142929670A0E6E70,
    0x27B70A8546D22FFC,
    0x2E1B21385C26C926,
    0x4D2C6DFC5AC42AED,
    0x53380D139D95B3DF,
    0x650A73548BAF63DE,
    0x766A0ABB3C77B2A8,
    0x81C2C92E47EDAEE6,
    0x92722C851482353B,
    0xA2BFE8A14CF10364,
    0xA81A664BBC423001,
    0xC24B8B70D0F89791,
    0xC76C51A30654BE30,
    0xD192E819D6EF5218,
    0xD69906245565A910,
    0xF40E35855771202A,
    0x106AA07032BBD1B8,
    0x19A4C116B8D2D0C8,
    0x1E376C085141AB53,
    0x2748774CDF8EEB99,
    0x34B0BCB5E19B48A8,
    0x391C0CB3C5C95A63,
    0x4ED8AA4AE3418ACB,
    0x5B9CCA4F7763E373,
    0x682E6FF3D6B2B8A3,
    0x748F82EE5DEFB2FC,
    0x78A5636F43172F60,
    0x84C87814A1F0AB72,
    0x8CC702081A6439EC,
    0x90BEFFFA23631E28,
    0xA4506CEBDE82BDE9,
    0xBEF9A3F7B2C67915,
    0xC67178F2E372532B,
    0xCA273ECEEA26619C,
    0xD186B8C721C0C207,
    0xEADA7DD6CDE0EB1E,
    0xF57D4F7FEE6ED178,
    0x06F067AA72176FBA,
    0x0A637DC5A2C898A6,
    0x113F9804BEF90DAE,
    0x1B710B35131C471B,
    0x28DB77F523047D84,
    0x32CAAB7B40C72493,
    0x3C9EBE0A15C9BEBC,
    0x431D67C49C100D4C,
    0x4CC5D4BECB3E42B6,
    0x597F299CFC657E2A,
    0x5FCB6FAB3AD6FAEC,
    0x6C44198C4A475817,
];

fn little(state: [u32; 4]) -> [u8; 16] {
    let mut out = [0; 16];
    out.as_chunks_mut().0.iter_mut().zip(state).for_each(|(bytes, word)| *bytes = word.to_le_bytes());
    out
}
const START: [u32; 4] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476];

pub fn md4(parts: &[&[u8]]) -> [u8; 16] {
    let mut state = START;
    blocks(parts, false, |block| {
        let x = words(block, false);
        let [mut a, mut b, mut c, mut d] = state;
        for step in 0..48usize {
            let (i, round) = (step % 16, step / 16);
            let (mix, at, turn) = match round {
                0 => (b & c | !b & d, i, [3, 7, 11, 19][i % 4]),
                1 => ((b & c | b & d | c & d).wrapping_add(0x5A82_7999), i / 4 + i % 4 * 4, [3, 5, 9, 13][i % 4]),
                _ => ((b ^ c ^ d).wrapping_add(0x6ED9_EBA1), [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15][i], [3, 9, 11, 15][i % 4]),
            };
            let next = a.wrapping_add(mix).wrapping_add(x[at]).rotate_left(turn);
            (a, b, c, d) = (d, next, b, c);
        }
        for (old, new) in state.iter_mut().zip([a, b, c, d]) {
            *old = old.wrapping_add(new);
        }
    });
    little(state)
}

pub fn md5(parts: &[&[u8]]) -> [u8; 16] {
    let mut state = START;
    blocks(parts, false, |block| {
        let x = words(block, false);
        let [mut a, mut b, mut c, mut d] = state;
        for i in 0..64usize {
            let (mix, at, turn) = match i / 16 {
                0 => (b & c | !b & d, i, [7, 12, 17, 22]),
                1 => (d & b | !d & c, 5 * i + 1, [5, 9, 14, 20]),
                2 => (b ^ c ^ d, 3 * i + 5, [4, 11, 16, 23]),
                _ => (c ^ (b | !d), 7 * i, [6, 10, 15, 21]),
            };
            let next = a.wrapping_add(mix).wrapping_add(x[at % 16]).wrapping_add(MD5[i]).rotate_left(turn[i % 4]);
            (a, b, c, d) = (d, b.wrapping_add(next), b, c);
        }
        for (old, new) in state.iter_mut().zip([a, b, c, d]) {
            *old = old.wrapping_add(new);
        }
    });
    little(state)
}

pub fn sha512(parts: &[&[u8]]) -> [u8; 64] {
    let mut state: [u64; 8] = [
        0x6A09E667F3BCC908,
        0xBB67AE8584CAA73B,
        0x3C6EF372FE94F82B,
        0xA54FF53A5F1D36F1,
        0x510E527FADE682D1,
        0x9B05688C2B3E6C1F,
        0x1F83D9ABFB41BD6B,
        0x5BE0CD19137E2179,
    ];
    blocks::<128>(parts, true, |block| {
        let mut w = [0u64; 16];
        w.iter_mut().zip(block.as_chunks().0).for_each(|(word, bytes)| *word = u64::from_be_bytes(*bytes));
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..80usize {
            if i >= 16 {
                let (x, y) = (w[(i + 1) % 16], w[(i + 14) % 16]);
                let low = x.rotate_right(1) ^ x.rotate_right(8) ^ x >> 7;
                let high = y.rotate_right(19) ^ y.rotate_right(61) ^ y >> 6;
                w[i % 16] = w[i % 16].wrapping_add(low).wrapping_add(w[(i + 9) % 16]).wrapping_add(high);
            }
            let first = h
                .wrapping_add(e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41))
                .wrapping_add(e & f ^ !e & g)
                .wrapping_add(SHA512[i])
                .wrapping_add(w[i % 16]);
            let second = (a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39)).wrapping_add(a & b ^ a & c ^ b & c);
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(first), c, b, a, first.wrapping_add(second));
        }
        for (old, new) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *old = old.wrapping_add(new);
        }
    });
    let mut out = [0; 64];
    out.as_chunks_mut().0.iter_mut().zip(state).for_each(|(bytes, word)| *bytes = word.to_be_bytes());
    out
}

/// Подпись ключом (RFC 2104). Ключи здесь не длиннее 64 байтов — блока MD5 и SHA-256.
fn hmac<const N: usize>(hash: fn(&[&[u8]]) -> [u8; N], key: &[u8], parts: &[&[u8]]) -> [u8; N] {
    let pad = |with: u8| {
        let mut block = [with; 64];
        block.iter_mut().zip(key).for_each(|(byte, key)| *byte ^= key);
        block
    };
    let (inner, mut list) = (pad(0x36), [&[][..]; 8]);
    list[0] = &inner;
    list[1..=parts.len()].copy_from_slice(parts);
    hash(&[&pad(0x5C), &hash(&list[..=parts.len()])])
}
pub fn hmac_md5(key: &[u8], parts: &[&[u8]]) -> [u8; 16] {
    hmac(md5, key, parts)
}
pub fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    hmac(sha256, key, parts)
}

/// Шифр RC4: его NTLM всё ещё требует, чтобы передать ключ сеанса.
pub fn rc4(key: &[u8], data: &mut [u8]) {
    let mut s: [u8; 256] = core::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, j.into());
    }
    let (mut i, mut j) = (0u8, 0u8);
    for byte in data {
        i = i.wrapping_add(1);
        j = j.wrapping_add(s[usize::from(i)]);
        s.swap(i.into(), j.into());
        *byte ^= s[usize::from(s[usize::from(i)].wrapping_add(s[usize::from(j)]))];
    }
}

/// Получить из ключа сеанса ключ для одного дела (SP800-108, счётчик, HMAC-SHA256).
pub fn derive(key: &[u8; 16], label: &[u8], context: &[u8]) -> [u8; 16] {
    let long = hmac_sha256(key, &[&[0, 0, 0, 1], label, &[0], context, &[0, 0, 0, 128]]);
    core::array::from_fn(|i| long[i])
}
