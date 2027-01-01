//! Упаковка точек холста на RV32. Эталон на Rust остаётся в Canvas::finish для ПК.
use core::{arch::asm, mem::MaybeUninit};

// Таблица в коде вместо двух делений для каждой новой точки. Сначала near(x, 31), затем near(x, 63).
static NEAR: [u8; 512] = {
    let mut table = [0; 512];
    let mut x = 0;
    while x < 256 {
        table[x] = ((x * 31 * 2 + 255) / 510) as u8;
        table[x + 256] = ((x * 63 * 2 + 255) / 510) as u8;
        x += 1;
    }
    table
};

pub(super) fn pack(dots: &[u32], out: &mut [MaybeUninit<u16>]) {
    assert_eq!(dots.len(), out.len());
    if dots.is_empty() {
        return;
    }
    // SAFETY: непересекающиеся срезы равной длины. За проход читаем один u32 и всегда
    // записываем один u16. Индексы таблицы ограничены маской 255 и смещением 0 или 256.
    unsafe {
        asm!(
            // Rust: let (mut last, mut color) = (0, 0);
            "li {last}, 0",
            "li {color}, 0",
            // Rust: for &dot in dots { if dot == last { out.push(color); continue; } last = dot;
            "j 2f",
            "5:",
            "sh {color}, 0({dst})",
            "addi {dst}, {dst}, 2",
            "beq {src}, {end}, 6f",
            "2:",
            "lw {dot}, 0({src})",
            "addi {src}, {src}, 4",
            "beq {last}, {dot}, 5b",
            "mv {last}, {dot}",
            // Rust: let (r, g, b) = (dot & 255, dot >> 8 & 255, dot >> 16 & 255);
            "andi {r}, {dot}, 255",
            "srli {g}, {dot}, 8",
            "srli {b}, {dot}, 16",
            "andi {g}, {g}, 255",
            "andi {b}, {b}, 255",
            // Rust: let grey = r.abs_diff(g) < 3 && g.abs_diff(b) < 3;
            // После прибавления 2 диапазон -2..=2 переходит в 0..5 без знака.
            "sub {d}, {r}, {g}",
            "sub {e}, {g}, {b}",
            "addi {d}, {d}, 2",
            "addi {e}, {e}, 2",
            // Rust: let red = near(r, 31); let hi = red << 11;
            "add {r}, {r}, {table}",
            "lbu {color}, 0({r})",
            "sltiu {d}, {d}, 5",
            "sltiu {e}, {e}, 5",
            "and {d}, {d}, {e}",
            "slli {hi}, {color}, 11",
            "bnez {d}, 3f",
            // Rust: let (green, blue) = (near(g, 63), near(b, 31));
            "add {g}, {g}, {table}",
            "add {b}, {b}, {table}",
            "lbu {g}, 256({g})",
            "lbu {color}, 0({b})",
            "j 4f",
            // Rust для серого: let (green, blue) = (red << 1 | red >> 4, red);
            "3:",
            "slli {g}, {color}, 1",
            "srli {b}, {color}, 4",
            "or {g}, {g}, {b}",
            // Rust: color = (hi | green << 5 | blue) as u16;
            "4:",
            "slli {g}, {g}, 5",
            "or {color}, {color}, {hi}",
            "or {color}, {color}, {g}",
            // Rust: out.push(color); }  (здесь место для всей строки уже выделено)
            "sh {color}, 0({dst})",
            "addi {dst}, {dst}, 2",
            "bne {src}, {end}, 2b",
            "6:",
            src = inout(reg) dots.as_ptr() => _,
            dst = inout(reg) out.as_mut_ptr() => _,
            end = in(reg) dots.as_ptr_range().end,
            table = in(reg) NEAR.as_ptr(),
            last = out(reg) _, color = out(reg) _, dot = out(reg) _,
            r = out(reg) _, g = out(reg) _, b = out(reg) _,
            d = out(reg) _, e = out(reg) _, hi = out(reg) _,
            options(nostack)
        );
    }
}
