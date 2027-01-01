//! Цвета: имена, `#abc`, `rgb()`, `hsl()`, `oklch()`, `color-mix()`.
use super::{
    value::{COMMA, SLASH, Short, Unit, Val},
    word::{Word, find, sorted, w},
};
use crate::float::{cbrt, cos, floor, sin, sqrt};
use alloc::{string::String, vec::Vec};
use core::fmt::Write;

pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}
pub const CLEAR: u32 = 0;
pub const BLACK: u32 = rgba(0, 0, 0, 255);
pub const GRAY: u32 = rgba(128, 128, 128, 255);
pub const WHITE: u32 = rgba(255, 255, 255, 255);
pub fn alpha(color: u32) -> u8 {
    (color >> 24) as u8
}

const COUNT: usize = 148;
const NAMES: [&str; COUNT] = [
    "aliceblue", "antiquewhite", "aqua", "aquamarine", "azure", "beige", "bisque", "black", "blanchedalmond", "blue", "blueviolet", "brown", "burlywood", "cadetblue", "chartreuse",
    "chocolate", "coral", "cornflowerblue", "cornsilk", "crimson", "cyan", "darkblue", "darkcyan", "darkgoldenrod", "darkgray", "darkgreen", "darkgrey", "darkkhaki", "darkmagenta",
    "darkolivegreen", "darkorange", "darkorchid", "darkred", "darksalmon", "darkseagreen", "darkslateblue", "darkslategray", "darkslategrey", "darkturquoise", "darkviolet", "deeppink",
    "deepskyblue", "dimgray", "dimgrey", "dodgerblue", "firebrick", "floralwhite", "forestgreen", "fuchsia", "gainsboro", "ghostwhite", "gold", "goldenrod", "gray", "green",
    "greenyellow", "grey", "honeydew", "hotpink", "indianred", "indigo", "ivory", "khaki", "lavender", "lavenderblush", "lawngreen", "lemonchiffon", "lightblue", "lightcoral",
    "lightcyan", "lightgoldenrodyellow", "lightgray", "lightgreen", "lightgrey", "lightpink", "lightsalmon", "lightseagreen", "lightskyblue", "lightslategray", "lightslategrey",
    "lightsteelblue", "lightyellow", "lime", "limegreen", "linen", "magenta", "maroon", "mediumaquamarine", "mediumblue", "mediumorchid", "mediumpurple", "mediumseagreen",
    "mediumslateblue", "mediumspringgreen", "mediumturquoise", "mediumvioletred", "midnightblue", "mintcream", "mistyrose", "moccasin", "navajowhite", "navy", "oldlace", "olive",
    "olivedrab", "orange", "orangered", "orchid", "palegoldenrod", "palegreen", "paleturquoise", "palevioletred", "papayawhip", "peachpuff", "peru", "pink", "plum", "powderblue",
    "purple", "rebeccapurple", "red", "rosybrown", "royalblue", "saddlebrown", "salmon", "sandybrown", "seagreen", "seashell", "sienna", "silver", "skyblue", "slateblue", "slategray",
    "slategrey", "snow", "springgreen", "steelblue", "tan", "teal", "thistle", "tomato", "turquoise", "violet", "wheat", "white", "whitesmoke", "yellow", "yellowgreen",
];
const CODES: [u32; COUNT] = [
    0xF0F8FF, 0xFAEBD7, 0x00FFFF, 0x7FFFD4, 0xF0FFFF, 0xF5F5DC, 0xFFE4C4, 0x000000, 0xFFEBCD, 0x0000FF, 0x8A2BE2, 0xA52A2A, 0xDEB887, 0x5F9EA0, 0x7FFF00, 0xD2691E, 0xFF7F50, 0x6495ED,
    0xFFF8DC, 0xDC143C, 0x00FFFF, 0x00008B, 0x008B8B, 0xB8860B, 0xA9A9A9, 0x006400, 0xA9A9A9, 0xBDB76B, 0x8B008B, 0x556B2F, 0xFF8C00, 0x9932CC, 0x8B0000, 0xE9967A, 0x8FBC8F, 0x483D8B,
    0x2F4F4F, 0x2F4F4F, 0x00CED1, 0x9400D3, 0xFF1493, 0x00BFFF, 0x696969, 0x696969, 0x1E90FF, 0xB22222, 0xFFFAF0, 0x228B22, 0xFF00FF, 0xDCDCDC, 0xF8F8FF, 0xFFD700, 0xDAA520, 0x808080,
    0x008000, 0xADFF2F, 0x808080, 0xF0FFF0, 0xFF69B4, 0xCD5C5C, 0x4B0082, 0xFFFFF0, 0xF0E68C, 0xE6E6FA, 0xFFF0F5, 0x7CFC00, 0xFFFACD, 0xADD8E6, 0xF08080, 0xE0FFFF, 0xFAFAD2, 0xD3D3D3,
    0x90EE90, 0xD3D3D3, 0xFFB6C1, 0xFFA07A, 0x20B2AA, 0x87CEFA, 0x778899, 0x778899, 0xB0C4DE, 0xFFFFE0, 0x00FF00, 0x32CD32, 0xFAF0E6, 0xFF00FF, 0x800000, 0x66CDAA, 0x0000CD, 0xBA55D3,
    0x9370DB, 0x3CB371, 0x7B68EE, 0x00FA9A, 0x48D1CC, 0xC71585, 0x191970, 0xF5FFFA, 0xFFE4E1, 0xFFE4B5, 0xFFDEAD, 0x000080, 0xFDF5E6, 0x808000, 0x6B8E23, 0xFFA500, 0xFF4500, 0xDA70D6,
    0xEEE8AA, 0x98FB98, 0xAFEEEE, 0xDB7093, 0xFFEFD5, 0xFFDAB9, 0xCD853F, 0xFFC0CB, 0xDDA0DD, 0xB0E0E6, 0x800080, 0x663399, 0xFF0000, 0xBC8F8F, 0x4169E1, 0x8B4513, 0xFA8072, 0xF4A460,
    0x2E8B57, 0xFFF5EE, 0xA0522D, 0xC0C0C0, 0x87CEEB, 0x6A5ACD, 0x708090, 0x708090, 0xFFFAFA, 0x00FF7F, 0x4682B4, 0xD2B48C, 0x008080, 0xD8BFD8, 0xFF6347, 0x40E0D0, 0xEE82EE, 0xF5DEB3,
    0xFFFFFF, 0xF5F5F5, 0xFFFF00, 0x9ACD32,
];
static SORTED: [u16; COUNT] = sorted(&NAMES);

pub fn named(name: &str) -> Option<u32> {
    let code = CODES[find(&NAMES, &SORTED, name)? as usize];
    Some(rgba((code >> 16) as u8, (code >> 8) as u8, code as u8, 255))
}
/// Системные цвета: `Canvas`, `ButtonText`… Берутся как на светлой странице.
pub fn system(name: &str) -> Option<u32> {
    Some(match name.to_ascii_lowercase().as_str() {
        "canvas" | "field" | "buttonhighlight" | "highlighttext" | "window" => WHITE,
        "canvastext" | "fieldtext" | "buttontext" | "windowtext" | "marktext" | "text" => BLACK,
        "buttonface" => rgba(240, 240, 240, 255),
        "buttonborder" => rgba(118, 118, 118, 255),
        "linktext" => rgba(0, 0, 238, 255),
        "visitedtext" => rgba(85, 26, 139, 255),
        "graytext" => rgba(128, 128, 128, 255),
        "highlight" | "selecteditem" | "accentcolor" => rgba(25, 103, 210, 255),
        "mark" => rgba(255, 255, 0, 255),
        _ => return None,
    })
}
pub fn hex(text: &str) -> Option<u32> {
    let code = u32::from_str_radix(text, 16).ok()?;
    let wide = |shift: u32| ((code >> shift & 15) * 17) as u8;
    Some(match text.len() {
        3 => rgba(wide(8), wide(4), wide(0), 255),
        4 => rgba(wide(12), wide(8), wide(4), wide(0)),
        6 => rgba((code >> 16) as u8, (code >> 8) as u8, code as u8, 255),
        8 => rgba((code >> 24) as u8, (code >> 16) as u8, (code >> 8) as u8, code as u8),
        _ => return None,
    })
}
fn byte(number: f32) -> u8 {
    (number.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}
fn pack(c: [f32; 4]) -> u32 {
    rgba(byte(c[0]), byte(c[1]), byte(c[2]), byte(c[3]))
}
fn unpack(color: u32) -> [f32; 4] {
    color.to_le_bytes().map(|part| part as f32 / 255.0)
}
fn hsl(h: f32, s: f32, l: f32) -> [f32; 3] {
    let part = |n: f32| {
        let k = (n + h / 30.0) - floor((n + h / 30.0) / 12.0) * 12.0;
        l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [part(0.0), part(8.0), part(4.0)]
}
fn to_curve(part: f32) -> f32 {
    if part <= 0.0031308 { part * 12.92 } else { 1.055 * power(part, 1.0 / 2.4) - 0.055 }
}
fn from_curve(part: f32) -> f32 {
    if part <= 0.04045 { part / 12.92 } else { power((part + 0.055) / 1.055, 2.4) }
}
fn power(base: f32, by: f32) -> f32 {
    crate::float::exp(crate::float::ln(base) * by)
}
fn from_oklab(l: f32, a: f32, b: f32) -> [f32; 3] {
    let cube = |x: f32| x * x * x;
    let (x, y, z) = (cube(l + 0.396_337_8 * a + 0.215_803_76 * b), cube(l - 0.105_561_346 * a - 0.063_854_17 * b), cube(l - 0.089_484_18 * a - 1.291_485_5 * b));
    [4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z, -1.268_438 * x + 2.609_757_4 * y - 0.341_319_4 * z, -0.004_196_086_3 * x - 0.703_418_6 * y + 1.707_614_7 * z].map(to_curve)
}
fn to_oklab(c: [f32; 4]) -> [f32; 3] {
    let [r, g, b] = [c[0], c[1], c[2]].map(from_curve);
    let (x, y, z) = (
        cbrt(0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b),
        cbrt(0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b),
        cbrt(0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b),
    );
    [0.210_454_26 * x + 0.793_617_8 * y - 0.004_072_047 * z, 1.977_998_5 * x - 2.428_592_2 * y + 0.450_593_7 * z, 0.025_904_037 * x + 0.782_771_77 * y - 0.808_675_77 * z]
}
fn from_lab(l: f32, a: f32, b: f32) -> [f32; 3] {
    let y = (l + 16.0) / 116.0;
    let part = |t: f32| if t > 6.0 / 29.0 { t * t * t } else { (t - 16.0 / 116.0) * 3.0 * (6.0 / 29.0) * (6.0 / 29.0) };
    let (x, y, z) = (0.964_3 * part(y + a / 500.0), part(y), 0.825_1 * part(y - b / 200.0));
    [3.134_136 * x - 1.617_386 * y - 0.490_663 * z, -0.978_795 * x + 1.916_254 * y + 0.033_443 * z, 0.071_955 * x - 0.228_977 * y + 1.405_386 * z].map(to_curve)
}
/// Цвет из функции. `None` — это не цвет; функция с `currentcolor` внутри остаётся как есть до встречи с элементом.
pub fn function(name: Word, args: &[Val]) -> Option<Val> {
    if name == w::color_mix {
        return Some(mix(args).map_or_else(|| super::value::func(name, args.to_vec()), Val::Color));
    }
    if !matches!(name, w::rgb | w::rgba | w::hsl | w::hsla | w::hwb | w::oklab | w::oklch | w::lab | w::lch | w::color) {
        return None;
    }
    let args = if name == w::color { &args[1..] } else { args };
    let items: Vec<&Val> = args.iter().filter(|item| **item != COMMA && **item != SLASH).collect();
    if items.len() < 3 {
        return None;
    }
    // Проценты считаются от своего для каждой части числа.
    let part = |index: usize, full: f32| -> Option<f32> {
        Some(match items.get(index)? {
            Val::Num(number) | Val::Dim(number, Unit::Deg) => *number,
            Val::Dim(number, Unit::Percent) => number * full / 100.0,
            Val::Word(w::none) => 0.0,
            _ => return None,
        })
    };
    let polar = |hue: f32, size: f32| (size * cos(hue.to_radians()), size * sin(hue.to_radians()));
    let rgb = match name {
        w::rgb | w::rgba => [part(0, 255.0)? / 255.0, part(1, 255.0)? / 255.0, part(2, 255.0)? / 255.0],
        w::hsl | w::hsla => hsl(part(0, 360.0)?, part(1, 100.0)?.clamp(0.0, 100.0) / 100.0, part(2, 100.0)?.clamp(0.0, 100.0) / 100.0),
        w::hwb => {
            let (white, black) = (part(1, 100.0)? / 100.0, part(2, 100.0)? / 100.0);
            let total = (white + black).max(1.0);
            hsl(part(0, 360.0)?, 1.0, 0.5).map(|part| part * (1.0 - (white + black) / total) + white / total)
        }
        w::oklab => from_oklab(part(0, 1.0)?, part(1, 0.4)?, part(2, 0.4)?),
        w::oklch => {
            let (a, b) = polar(part(2, 360.0)?, part(1, 0.4)?);
            from_oklab(part(0, 1.0)?, a, b)
        }
        w::lab => from_lab(part(0, 100.0)?, part(1, 125.0)?, part(2, 125.0)?),
        w::lch => {
            let (a, b) = polar(part(2, 360.0)?, part(1, 150.0)?);
            from_lab(part(0, 100.0)?, a, b)
        }
        _ => [part(0, 1.0)?, part(1, 1.0)?, part(2, 1.0)?],
    };
    let opacity = if items.len() > 3 { part(3, 1.0)? } else { 1.0 };
    Some(Val::Color(pack([rgb[0], rgb[1], rgb[2], opacity])))
}
/// `color-mix(in srgb, red 30%, blue)`.
pub fn mix(args: &[Val]) -> Option<u32> {
    let mut parts = args.split(|item| *item == COMMA);
    let space = parts.next()?.get(1)?.word()?;
    let mut read = || {
        let items = parts.next()?;
        let mut color = None;
        let mut share = None;
        for item in items {
            match item {
                Val::Color(code) => color = Some(*code),
                Val::Word(w::transparent) => color = Some(CLEAR),
                Val::Dim(number, Unit::Percent) => share = Some(number / 100.0),
                _ => return None,
            }
        }
        Some((color?, share))
    };
    let ((a, share_a), (b, share_b)) = (read()?, read()?);
    let (share_a, share_b) = match (share_a, share_b) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) => (a, 1.0 - a),
        (None, Some(b)) => (1.0 - b, b),
        _ => (0.5, 0.5),
    };
    let total = share_a + share_b;
    if total <= 0.0 {
        return None;
    }
    let (part_a, part_b) = (share_a / total, share_b / total);
    let (a, b) = (unpack(a), unpack(b));
    let opacity = a[3] * part_a + b[3] * part_b;
    if opacity <= 0.0 {
        return Some(CLEAR);
    }
    let blend = |x: f32, y: f32| (x * a[3] * part_a + y * b[3] * part_b) / opacity;
    let rgb = if matches!(space, w::oklab | w::oklch | w::lab | w::lch) {
        let (x, y) = (to_oklab(a), to_oklab(b));
        from_oklab(blend(x[0], y[0]), blend(x[1], y[1]), blend(x[2], y[2]))
    } else if space == w::srgb_linear {
        [0, 1, 2].map(|index| to_curve(blend(from_curve(a[index]), from_curve(b[index]))))
    } else {
        [0, 1, 2].map(|index| blend(a[index], b[index]))
    };
    Some(pack([rgb[0], rgb[1], rgb[2], opacity * total.min(1.0)]))
}
pub fn write(color: u32, to: &mut String) {
    let [r, g, b, a] = color.to_le_bytes();
    let _ = if a == 255 {
        write!(to, "rgb({r}, {g}, {b})")
    } else {
        // Непрозрачность пишут двумя знаками, если их хватает, чтобы вернуть тот же байт.
        let short = floor(a as f32 / 2.55 + 0.5) / 100.0;
        let exact = if byte(short) == a { short } else { floor(a as f32 / 0.255 + 0.5) / 1000.0 };
        write!(to, "rgba({r}, {g}, {b}, {})", Short(exact))
    };
}
/// Смешать два цвета: `part` второго.
pub fn between(a: u32, b: u32, part: f32) -> u32 {
    let (a, b) = (unpack(a), unpack(b));
    let opacity = a[3] + (b[3] - a[3]) * part;
    if opacity <= 0.0 {
        return CLEAR;
    }
    let blend = |index: usize| (a[index] * a[3] * (1.0 - part) + b[index] * b[3] * part) / opacity;
    pack([blend(0), blend(1), blend(2), opacity])
}
pub fn length_of(x: f32, y: f32) -> f32 {
    sqrt(x * x + y * y)
}
