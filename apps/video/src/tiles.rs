//! Видимая часть окна может измениться уже после декодирования. Разворачиваем
//! команды JPEG_HW_DECODE в том же буфере, без второго обращения к декодеру.
pub fn unpack(data: &mut [u8], used: usize, width: usize, height: usize) -> bool {
    if !(16..=640).contains(&width) || width % 16 != 0 || !(8..=480).contains(&height) || height % 8 != 0 {
        return false;
    }
    let bound = width * height / 128 * 260;
    if used > bound || bound > data.len() { return false }
    let mut at = data.len() - used;
    data.copy_within(..used, at);
    let stride = width * 2;
    let mut strip = [0u8; 640 * 2 * 8];
    for y in (0..height).step_by(8) {
        for x in (0..stride).step_by(32) {
            let Some(tag) = data.get(at..at + 4) else { return false };
            at += 4;
            match u32::from_le_bytes([tag[0], tag[1], tag[2], tag[3]]) {
                0..=65535 => {
                    for pixel in strip[x..x + 32].chunks_exact_mut(2) {
                        pixel.copy_from_slice(&tag[..2]);
                    }
                }
                0x10000 => {
                    let Some(row) = data.get(at..at + 32) else { return false };
                    strip[x..x + 32].copy_from_slice(row);
                    at += 32;
                }
                0x20000 => {
                    let Some(tile) = data.get(at..at + 256) else { return false };
                    for (dy, row) in tile.chunks_exact(32).enumerate() {
                        let dest = dy * stride + x;
                        strip[dest..dest + 32].copy_from_slice(row);
                    }
                    at += 256;
                    continue;
                }
                _ => return false,
            }
            for dy in 1..8 {
                strip.copy_within(x..x + 32, dy * stride + x);
            }
        }
        // На оставшиеся команды нужно не более 260 байт на 256 байт рисунка.
        // Копируем только после чтения всей полосы, не затирая следующую.
        let end = (y + 8) * stride;
        if end > at { return false }
        data[y * stride..end].copy_from_slice(&strip[..8 * stride]);
    }
    at == data.len()
}

// Перекрытую плоскость рисует обычная поверхность.
pub fn expand4(input: &[u8], image: &mut [u8], stride: usize) {
    fn lanes(c: u32) -> u32 {
        ((c & 0xf800) << 7) | ((c & 0x7e0) << 4) | (c & 31)
    }
    fn round(v: u32) -> u16 {
        (((v >> 10) & 0xf800) | ((v >> 7) & 0x7e0) | ((v >> 3) & 31)) as u16
    }
    let columns = stride / 8;
    for (n, src) in input.chunks_exact(8).enumerate() {
        let a = u16::from_le_bytes([src[0],src[1]]);
        let b = u16::from_le_bytes([src[2],src[3]]);
        let (x,y) = (lanes(a.into()),lanes(b.into()));
        let t = (x+y)*3 + (4<<18) + (4<<9) + 4;
        let p = [a, round(t+2*x), round(t+2*y), b];
        for (dy, &byte) in src[4..].iter().enumerate() {
            let start = (4*(n/columns)+dy)*stride + (n%columns)*8;
            for k in 0..4 {
                let i = start+2*k;
                image[i..i+2].copy_from_slice(&p[((byte>>(k*2))&3) as usize].to_le_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_and_full_bands() {
        for mixed in [true, false] {
            let (w, h) = (640, 472);
            let mut raw = vec![0; w * h * 2];
            let mut buf = Vec::new();
            for y in (0..h).step_by(8) {
                for x in (0..w).step_by(16) {
                    let n = if mixed { [0, 1, 8][(x / 16 + y / 8) % 3] } else { 8 };
                    let tag: u32 = match n { 0 => 0xabcd, 1 => 0x10000, _ => 0x20000 };
                    buf.extend_from_slice(&tag.to_le_bytes());
                    for dy in 0..8 {
                        for dx in 0..16 {
                            let c = if n == 0 { 0xabcd } else { ((y + dy % n) * w + x + dx) as u16 };
                            let i = ((y + dy) * w + x + dx) * 2;
                            raw[i..i+2].copy_from_slice(&c.to_le_bytes());
                            if dy < n { buf.extend_from_slice(&c.to_le_bytes()); }
                        }
                    }
                }
            }
            let len = buf.len();
            buf.resize(w * h / 128 * 260, 0);
            assert!(unpack(&mut buf, len, w, h));
            assert!(buf[..raw.len()] == raw);
        }
    }

    #[test]
    fn invalid_commands() {
        let mut buf = [0; 260];
        buf[2] = 2;
        assert!(!unpack(&mut buf, 256, 16, 8));
        buf[2] = 3;
        assert!(!unpack(&mut buf, 4, 16, 8));
        assert!(!unpack(&mut [0; 260], 8, 16, 8));
        assert!(!unpack(&mut [0; 260], 4, 17, 8));
    }
}
