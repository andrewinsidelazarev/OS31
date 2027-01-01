//! Числа, цвета и стиль: свойства элемента и правила CSS.
use super::xml::Tree;
use os::codec::add;
use os::{Result, alloc::vec::Vec};

/// Числа подряд, как их пишут в SVG: через пробел, запятую или вообще слитно — «1-2.5.5» это 1, −2.5 и 0.5.
pub struct Numbers<'a>(pub &'a [u8]);
impl<'a> Numbers<'a> {
    pub fn new(text: &'a str) -> Numbers<'a> {
        Numbers(text.as_bytes())
    }
    /// Пропустить пробелы и запятые.
    pub fn skip(&mut self) {
        while let [b' ' | b'\t' | b'\r' | b'\n' | b',', rest @ ..] = self.0 {
            self.0 = rest;
        }
    }
    /// Признак в команде дуги: один знак, 0 или 1, и за ним сразу может стоять число.
    pub fn flag(&mut self) -> Option<bool> {
        self.skip();
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        matches!(first, b'0' | b'1').then_some(first == b'1')
    }
}
impl Iterator for Numbers<'_> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        self.skip();
        let mut rest = self.0;
        let take = |what: &dyn Fn(u8) -> bool, rest: &mut &[u8]| rest.split_off_first_if(what);
        let minus = take(&|c| c == b'-', &mut rest).is_some();
        if !minus {
            take(&|c| c == b'+', &mut rest);
        }
        let (mut value, mut digits, mut power, mut point) = (0u32, 0, 0i32, false);
        loop {
            if let Some(digit) = take(&|c| c.is_ascii_digit(), &mut rest) {
                digits += 1;
                // Больше девяти знаков дробное число всё равно не помнит.
                if value < 100_000_000 {
                    value = value * 10 + u32::from(digit - b'0');
                    power -= i32::from(point);
                } else {
                    power += i32::from(!point);
                }
            } else if point || take(&|c| c == b'.', &mut rest).is_none() {
                break;
            } else {
                point = true;
            }
        }
        if digits == 0 {
            return None;
        }
        if let [b'e' | b'E', more @ ..] = rest {
            let (sign, more) = match more {
                [b'-', more @ ..] => (-1, more),
                [b'+', more @ ..] => (1, more),
                _ => (1, more),
            };
            let size = more.iter().take_while(|c| c.is_ascii_digit()).count();
            if size > 0 {
                power += sign * more[..size].iter().fold(0i32, |sum, c| (sum * 10 + i32::from(c - b'0')).min(99));
                rest = &more[size..];
            }
        }
        self.0 = rest;
        let mut value = value as f32;
        while power != 0 && value != 0.0 && value.is_finite() {
            let step = power.clamp(-9, 9);
            let scale = 10u32.pow(step.unsigned_abs()) as f32;
            value = if step > 0 { value * scale } else { value / scale };
            power -= step;
        }
        Some(if minus { -value } else { value }).filter(|v| v.is_finite())
    }
}
/// Взять первый байт, если он подходит.
trait Take {
    fn split_off_first_if(&mut self, what: &dyn Fn(u8) -> bool) -> Option<u8>;
}
impl Take for &[u8] {
    fn split_off_first_if(&mut self, what: &dyn Fn(u8) -> bool) -> Option<u8> {
        let (&first, rest) = self.split_first().filter(|(c, _)| what(**c))?;
        *self = rest;
        Some(first)
    }
}

/// Длина с единицами: точки, проценты от `all`, дюймы и прочее.
pub fn length(text: &str, all: f32) -> Option<f32> {
    let mut numbers = Numbers::new(text);
    let value = numbers.next()?;
    let unit = numbers.0.trim_ascii();
    Some(
        value
            * match unit {
                [b'%', ..] => all / 100.0,
                [b'p', b't', ..] => 96.0 / 72.0,
                [b'p', b'c', ..] => 16.0,
                [b'm', b'm', ..] => 96.0 / 25.4,
                [b'c', b'm', ..] => 96.0 / 2.54,
                [b'i', b'n', ..] => 96.0,
                [b'e', b'm', ..] | [b'r', b'e', b'm', ..] => 16.0,
                [b'e', b'x', ..] => 8.0,
                _ => 1.0,
            },
    )
}

/// Имена цветов CSS.
const COLORS: &str = "aliceblue f0f8ff antiquewhite faebd7 aqua 00ffff aquamarine 7fffd4 azure f0ffff beige f5f5dc bisque ffe4c4 black 000000 \
blanchedalmond ffebcd blue 0000ff blueviolet 8a2be2 brown a52a2a burlywood deb887 cadetblue 5f9ea0 chartreuse 7fff00 chocolate d2691e coral ff7f50 \
cornflowerblue 6495ed cornsilk fff8dc crimson dc143c cyan 00ffff darkblue 00008b darkcyan 008b8b darkgoldenrod b8860b darkgray a9a9a9 darkgreen 006400 \
darkgrey a9a9a9 darkkhaki bdb76b darkmagenta 8b008b darkolivegreen 556b2f darkorange ff8c00 darkorchid 9932cc darkred 8b0000 darksalmon e9967a \
darkseagreen 8fbc8f darkslateblue 483d8b darkslategray 2f4f4f darkslategrey 2f4f4f darkturquoise 00ced1 darkviolet 9400d3 deeppink ff1493 \
deepskyblue 00bfff dimgray 696969 dimgrey 696969 dodgerblue 1e90ff firebrick b22222 floralwhite fffaf0 forestgreen 228b22 fuchsia ff00ff \
gainsboro dcdcdc ghostwhite f8f8ff gold ffd700 goldenrod daa520 gray 808080 green 008000 greenyellow adff2f grey 808080 honeydew f0fff0 hotpink ff69b4 \
indianred cd5c5c indigo 4b0082 ivory fffff0 khaki f0e68c lavender e6e6fa lavenderblush fff0f5 lawngreen 7cfc00 lemonchiffon fffacd lightblue add8e6 \
lightcoral f08080 lightcyan e0ffff lightgoldenrodyellow fafad2 lightgray d3d3d3 lightgreen 90ee90 lightgrey d3d3d3 lightpink ffb6c1 lightsalmon ffa07a \
lightseagreen 20b2aa lightskyblue 87cefa lightslategray 778899 lightslategrey 778899 lightsteelblue b0c4de lightyellow ffffe0 lime 00ff00 \
limegreen 32cd32 linen faf0e6 magenta ff00ff maroon 800000 mediumaquamarine 66cdaa mediumblue 0000cd mediumorchid ba55d3 mediumpurple 9370db \
mediumseagreen 3cb371 mediumslateblue 7b68ee mediumspringgreen 00fa9a mediumturquoise 48d1cc mediumvioletred c71585 midnightblue 191970 \
mintcream f5fffa mistyrose ffe4e1 moccasin ffe4b5 navajowhite ffdead navy 000080 oldlace fdf5e6 olive 808000 olivedrab 6b8e23 orange ffa500 \
orangered ff4500 orchid da70d6 palegoldenrod eee8aa palegreen 98fb98 paleturquoise afeeee palevioletred db7093 papayawhip ffefd5 peachpuff ffdab9 \
peru cd853f pink ffc0cb plum dda0dd powderblue b0e0e6 purple 800080 rebeccapurple 663399 red ff0000 rosybrown bc8f8f royalblue 4169e1 \
saddlebrown 8b4513 salmon fa8072 sandybrown f4a460 seagreen 2e8b57 seashell fff5ee sienna a0522d silver c0c0c0 skyblue 87ceeb slateblue 6a5acd \
slategray 708090 slategrey 708090 snow fffafa springgreen 00ff7f steelblue 4682b4 tan d2b48c teal 008080 thistle d8bfd8 tomato ff6347 turquoise 40e0d0 \
violet ee82ee wheat f5deb3 white ffffff whitesmoke f5f5f5 yellow ffff00 yellowgreen 9acd32";

/// Цвет: имя, `#rgb`, `#rrggbb` (и с прозрачностью), `rgb(…)`, `hsl(…)`.
pub fn color(text: &str) -> Option<[u8; 4]> {
    let hex = |text: &str| {
        let value = u32::from_str_radix(text, 16).ok()?;
        let short = |n: u32| (value >> n & 15) as u8 * 17;
        Some(match text.len() {
            3 => [short(8), short(4), short(0), 255],
            4 => [short(12), short(8), short(4), short(0)],
            6 => (value << 8 | 255).to_be_bytes(),
            8 => value.to_be_bytes(),
            _ => return None,
        })
    };
    if let Some(digits) = text.strip_prefix('#') {
        return hex(digits);
    }
    if text.eq_ignore_ascii_case("transparent") {
        return Some([0; 4]);
    }
    let byte = |value: f32| (value + 0.5) as u8;
    if let Some((name, inside)) = text.split_once('(') {
        let mut parts = inside.trim_end_matches(')').split([',', ' ', '/', '\t', '\n']).filter(|part| !part.is_empty());
        let mut next = |all: f32| length(parts.next()?, all);
        if name.starts_with("rgb") {
            let [r, g, b] = [next(255.0)?, next(255.0)?, next(255.0)?].map(byte);
            return Some([r, g, b, next(1.0).map_or(255, |a| byte(a * 255.0))]);
        }
        if name.starts_with("hsl") {
            let (h, s, l) = (next(360.0)?, next(1.0)?, next(1.0)?);
            let a = s * l.min(1.0 - l);
            // Цветовой круг: у каждого из трёх цветов своё плечо, сдвинутое на треть.
            let part = |n: f32| {
                let k = (n + h / 30.0) % 12.0;
                let k = if k < 0.0 { k + 12.0 } else { k };
                byte((l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0)
            };
            return Some([part(0.0), part(8.0), part(4.0), next(1.0).map_or(255, |a| byte(a * 255.0))]);
        }
        return None;
    }
    let mut words = COLORS.split_ascii_whitespace();
    while let (Some(name), Some(value)) = (words.next(), words.next()) {
        if name.eq_ignore_ascii_case(text) {
            return hex(value);
        }
    }
    None
}

/// Чем красить.
#[derive(Clone, Copy)]
pub enum Paint<'a> {
    None,
    Color([u8; 4]),
    /// Цветом из свойства `color`.
    Current,
    /// Градиентом с этим именем; нет его — запасным цветом.
    Link(&'a str, Option<[u8; 4]>),
}
#[derive(Clone, Copy, PartialEq)]
pub enum Cap {
    Butt,
    Round,
    Square,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Join {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Copy)]
pub struct Style<'a> {
    pub fill: Paint<'a>,
    pub stroke: Paint<'a>,
    pub color: [u8; 4],
    pub fill_opacity: f32,
    pub stroke_opacity: f32,
    /// Непрозрачность элемента. От родителя не достаётся: полупрозрачная группа рисуется целиком и ложится на картинку уже готовой.
    pub opacity: f32,
    pub even_odd: bool,
    /// То же для фигуры, по которой обрезают.
    pub clip_even_odd: bool,
    /// По чему обрезать и что служит маской: имена. Тоже не достаются от родителя.
    pub clip: &'a str,
    pub mask: &'a str,
    pub width: f32,
    pub cap: Cap,
    pub join: Join,
    pub miter: f32,
    pub dash: &'a str,
    pub dash_from: f32,
    pub stop: Paint<'a>,
    pub stop_opacity: f32,
    pub shown: bool,
    /// `display: none`: нет ни его, ни того, что внутри.
    pub gone: bool,
}
impl Default for Style<'_> {
    fn default() -> Self {
        let black = [0, 0, 0, 255];
        Style {
            fill: Paint::Color(black),
            stroke: Paint::None,
            color: black,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            opacity: 1.0,
            even_odd: false,
            clip_even_odd: false,
            clip: "",
            mask: "",
            width: 1.0,
            cap: Cap::Butt,
            join: Join::Miter,
            miter: 4.0,
            dash: "",
            dash_from: 0.0,
            stop: Paint::Color(black),
            stop_opacity: 1.0,
            shown: true,
            gone: false,
        }
    }
}
impl<'a> Style<'a> {
    /// Ссылка `url(#имя)`: имя и что сказано после неё.
    fn link(text: &'a str) -> Option<(&'a str, &'a str)> {
        let link = text.strip_prefix("url(")?;
        let (id, instead) = link.split_once(')').unwrap_or((link, ""));
        Some((id.trim_matches(['"', '\'', ' ', '#']), instead.trim()))
    }
    fn paint(text: &'a str, was: Paint<'a>) -> Paint<'a> {
        if let Some((id, instead)) = Style::link(text) {
            return Paint::Link(id, color(instead));
        }
        match text {
            "none" => Paint::None,
            "currentColor" | "currentcolor" => Paint::Current,
            _ => color(text).map_or(was, Paint::Color),
        }
    }
    /// Одно свойство. `own` — непрозрачность самого элемента.
    fn set(&mut self, name: &str, value: &'a str, own: &mut f32) {
        let value = value.trim();
        let value = value.strip_suffix("!important").map_or(value, str::trim_end);
        if value == "inherit" {
            return;
        }
        let share = |was: f32| length(value, 1.0).map_or(was, |v| v.clamp(0.0, 1.0));
        match name {
            "fill" => self.fill = Style::paint(value, self.fill),
            "stroke" => self.stroke = Style::paint(value, self.stroke),
            "stop-color" => self.stop = Style::paint(value, self.stop),
            "color" => self.color = color(value).unwrap_or(self.color),
            "fill-opacity" => self.fill_opacity = share(self.fill_opacity),
            "stroke-opacity" => self.stroke_opacity = share(self.stroke_opacity),
            "stop-opacity" => self.stop_opacity = share(self.stop_opacity),
            "opacity" => *own = share(1.0),
            "fill-rule" => self.even_odd = value == "evenodd",
            "clip-rule" => self.clip_even_odd = value == "evenodd",
            "clip-path" => self.clip = Style::link(value).map_or("", |link| link.0),
            "mask" => self.mask = Style::link(value).map_or("", |link| link.0),
            "stroke-width" => self.width = length(value, 100.0).unwrap_or(self.width),
            "stroke-linecap" => {
                self.cap = if value == "round" {
                    Cap::Round
                } else if value == "square" {
                    Cap::Square
                } else {
                    Cap::Butt
                }
            }
            "stroke-linejoin" => {
                self.join = if value == "round" {
                    Join::Round
                } else if value == "bevel" {
                    Join::Bevel
                } else {
                    Join::Miter
                }
            }
            "stroke-miterlimit" => self.miter = length(value, 1.0).unwrap_or(self.miter),
            "stroke-dasharray" => self.dash = if value == "none" { "" } else { value },
            "stroke-dashoffset" => self.dash_from = length(value, 1.0).unwrap_or(0.0),
            "visibility" => self.shown = value == "visible",
            "display" => self.gone = value == "none",
            _ => {}
        }
    }
    fn declare(&mut self, body: &'a str, own: &mut f32) {
        for (name, value) in body.split(';').filter_map(|part| part.split_once(':')) {
            self.set(name.trim(), value, own);
        }
    }
}

/// Правило CSS: к кому относится, насколько оно точное и что говорит.
struct Rule<'a> {
    tag: &'a str,
    id: Option<&'a str>,
    class: Option<&'a str>,
    rank: u8,
    body: &'a str,
}
pub struct Rules<'a>(Vec<Rule<'a>>);
impl<'a> Rules<'a> {
    /// Собрать правила из всех `<style>`. Сложных — «такой внутри такого» — не бывает почти никогда; их пропускаем.
    pub fn read(tree: &Tree<'a>) -> Result<Rules<'a>> {
        let mut rules = Vec::new();
        for node in tree.nodes.iter().filter(|node| node.name == "style") {
            let text = node.text.trim();
            let mut text = text.strip_prefix("<![CDATA[").map_or(text, |text| text.trim_end_matches("]]>"));
            loop {
                text = text.trim_ascii_start();
                if let Some(rest) = text.strip_prefix("/*") {
                    text = rest.split_once("*/").map_or("", |parts| parts.1);
                    continue;
                }
                let Some((selectors, rest)) = text.split_once('{') else { break };
                if selectors.starts_with('@') {
                    // @media и прочее: пропустить вместе со всем, что внутри
                    let mut depth = 1;
                    let end = rest.find(|c| {
                        depth += i32::from(c == '{') - i32::from(c == '}');
                        depth == 0
                    });
                    text = end.map_or("", |end| &rest[end + 1..]);
                    continue;
                }
                let (body, rest) = rest.split_once('}').unwrap_or((rest, ""));
                text = rest;
                for one in selectors.split(',').map(str::trim) {
                    if one.contains(|c: char| c.is_ascii_whitespace() || matches!(c, '>' | '+' | '~' | ':' | '[')) {
                        continue;
                    }
                    let end = one.find(['.', '#']).unwrap_or(one.len());
                    let (tag, more) = one.split_at(end);
                    let class = more.strip_prefix('.');
                    let id = more.strip_prefix('#');
                    if class.is_some_and(|c| c.contains(['.', '#'])) {
                        continue;
                    }
                    add(&mut rules, Rule { tag, id, class, rank: if id.is_some() { 2 } else { u8::from(class.is_some()) }, body })?;
                }
            }
        }
        rules.sort_by_key(|rule| rule.rank); // точное слово — последнее; среди равных — то, что ниже в файле
        Ok(Rules(rules))
    }
    /// Стиль элемента: что досталось от родителя, его свойства, правила CSS, его `style`.
    pub fn apply(&self, tree: &Tree<'a>, node: u32, style: &mut Style<'a>) {
        let mut own = 1.0;
        (style.clip, style.mask) = ("", "");
        let (mut classes, mut id, mut inline) = ("", "", "");
        for &(name, value) in tree.attributes(node) {
            match name {
                "class" => classes = value,
                "id" => id = value,
                "style" => inline = value,
                _ => style.set(name, value, &mut own),
            }
        }
        let tag = tree.nodes[node as usize].name;
        for rule in &self.0 {
            let fits = matches!(rule.tag, "" | "*") || rule.tag == tag;
            if fits && rule.id.is_none_or(|rule| rule == id) && rule.class.is_none_or(|rule| classes.split_ascii_whitespace().any(|class| class == rule)) {
                style.declare(rule.body, &mut own);
            }
        }
        style.declare(inline, &mut own);
        style.opacity = own;
    }
}
