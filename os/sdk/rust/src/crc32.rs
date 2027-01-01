//! Контрольная сумма CRC-32: по ней архивы, PNG и gzip узнают испорченные данные.

/// Продолжить сумму `sum` этими байтами. Начинают с нуля.
pub fn crc32(sum: u32, data: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let (mut table, mut i) = ([0; 256], 0);
        while i < 256 {
            let (mut value, mut bit) = (i as u32, 0);
            while bit < 8 {
                value = if value & 1 != 0 { value >> 1 ^ 0xEDB8_8320 } else { value >> 1 };
                bit += 1;
            }
            table[i] = value;
            i += 1;
        }
        table
    };
    !data.iter().fold(!sum, |sum, &byte| TABLE[usize::from(sum as u8 ^ byte)] ^ sum >> 8)
}
