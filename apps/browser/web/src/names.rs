//! Имена: тегов, атрибутов, классов. Одинаковые имена хранятся один раз, а сравниваются по номеру — за одно действие.
use alloc::{string::String, vec::Vec};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Name(pub u32);

pub struct Names {
    /// Все имена подряд, одной строкой: на большой странице их десять тысяч, и каждому отдельный кусок памяти стоил бы дороже самих букв.
    texts: String,
    /// Где в этой строке кончается каждое имя.
    ends: Vec<u32>,
    /// Таблица поиска: номер + 1 на месте, которое подсказывает сумма букв; 0 — свободно.
    table: Vec<u32>,
    /// Страница живёт по старым правилам (`Dom::quirks`): большие и маленькие буквы в классах не различаются.
    pub old: bool,
}
fn hash(text: &str) -> usize {
    text.bytes().fold(0x811C_9DC5u32, |sum, byte| (sum ^ byte as u32).wrapping_mul(0x0100_0193)) as usize
}
impl Default for Names {
    fn default() -> Names {
        let mut names = Names { table: alloc::vec![0; 2048], ..Names::empty() };
        for text in KNOWN {
            names.add(text);
        }
        names
    }
}
impl Names {
    /// Без имён HTML: для своих свойств страницы.
    pub fn empty() -> Names {
        Names { texts: String::new(), ends: Vec::new(), table: alloc::vec![0; 64], old: false }
    }
    fn at(&self, index: usize) -> &str {
        let from = if index == 0 { 0 } else { self.ends[index - 1] as usize };
        &self.texts[from..self.ends[index] as usize]
    }
    fn place(&self, text: &str) -> usize {
        let mask = self.table.len() - 1;
        let mut at = hash(text) & mask;
        while self.table[at] != 0 && *self.at(self.table[at] as usize - 1) != *text {
            at = (at + 1) & mask;
        }
        at
    }
    /// Имя, если такое уже встречалось.
    pub fn find(&self, text: &str) -> Option<Name> {
        match self.table[self.place(text)] {
            0 => None,
            number => Some(Name(number - 1)),
        }
    }
    pub fn add(&mut self, text: &str) -> Name {
        let at = self.place(text);
        if self.table[at] != 0 {
            return Name(self.table[at] - 1);
        }
        self.texts.push_str(text);
        self.ends.push(self.texts.len() as u32);
        self.table[at] = self.ends.len() as u32;
        if self.ends.len() * 4 > self.table.len() * 3 {
            let size = self.table.len() * 2;
            self.table = alloc::vec![0; size];
            for index in 0..self.ends.len() {
                let at = self.place(self.at(index));
                self.table[at] = index as u32 + 1;
            }
        }
        Name(self.ends.len() as u32 - 1)
    }
    /// То же, но большие латинские буквы заменяются маленькими: так HTML читает теги и атрибуты.
    pub fn lower(&mut self, text: &str) -> Name {
        if text.bytes().any(|byte| byte.is_ascii_uppercase()) { self.add(&text.to_ascii_lowercase()) } else { self.add(text) }
    }
    /// Имя класса.
    pub fn class(&mut self, text: &str) -> Name {
        if self.old { self.lower(text) } else { self.add(text) }
    }
    pub fn text(&self, name: Name) -> &str {
        self.at(name.0 as usize)
    }
    pub fn len(&self) -> usize {
        self.ends.len()
    }
    pub fn is_empty(&self) -> bool {
        false
    }
}
macro_rules! names {
    ($($id:ident $($text:literal)?,)*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        enum Order { $($id,)* }
        /// Имена, которые нужны самому браузеру: `n::div`, `n::href`.
        #[allow(non_upper_case_globals)]
        pub mod n {
            use super::{Name, Order};
            $(pub const $id: Name = Name(Order::$id as u32);)*
        }
        const KNOWN: &[&str] = &[$(names!(@ $id $($text)?),)*];
    };
    (@ $id:ident $text:literal) => { $text };
    (@ $id:ident) => { stringify!($id) };
}
names! {
    empty "",
    // Теги.
    html, head, body, title, base, link, meta, style, script, noscript, template, slot,
    div, span, p, a, br, hr, img, pre, h1, h2, h3, h4, h5, h6, ul, ol, li, dl, dt, dd, menu, dir,
    b, i, u, s, em, strong, small, big, sub, sup, code, kbd, samp, tt, var, cite, dfn, q, abbr, acronym, mark, ins, del, strike, font, center, bdo, bdi,
    nobr, wbr, time, data, address, blockquote, figure, figcaption, article, aside, header, footer, main, nav, section, hgroup, details, summary, dialog,
    table, caption, colgroup, col, thead, tbody, tfoot, tr, td, th,
    form, input, button, select, option, optgroup, textarea, label, fieldset, legend, datalist, output, progress, meter, search,
    iframe, frame, frameset, noframes, embed, object, param, applet, audio, video, source, track, canvas, map, area, picture, marquee, plaintext, xmp, listing, xmlns,
    image, noembed, isindex, keygen, bgsound, basefont, ruby, rb, rt, rtc, rp,
    svg, math, g, defs, symbol, r#use "use", path, rect, circle, ellipse, line, polyline, polygon, text, tspan, stop, mask, pattern, marker, filter,
    linear_gradient "linearGradient", radial_gradient "radialGradient", clip_path "clipPath", foreign_object "foreignObject", desc,
    mi, mo, mn, ms, mtext, annotation_xml "annotation-xml",
    // Атрибуты.
    id, class, href, src, srcset, sizes, alt, name, value, r#type "type", rel, media, content, charset, http_equiv "http-equiv", lang, tabindex, target, width,
    height, align, valign, bgcolor, background, color, face, size, border, cellpadding, cellspacing, colspan, rowspan, nowrap, noshade, hspace, vspace,
    checked, disabled, selected, readonly, required, multiple, hidden, open, r#for "for", action, method, enctype, placeholder, maxlength, minlength, rows, cols, wrap,
    min, max, step, low, high, optimum, start, reversed, r#async "async", defer, nomodule, integrity, crossorigin, loading, autofocus, autocomplete, accept,
    is, r#as "as", novalidate, formaction, formmethod, formnovalidate, inert, contenteditable, draggable, download, slot_name "slotname", part, scope, clear, compact,
    shadowrootmode, usemap, ismap, coords, shape, controls, autoplay, r#loop "loop", muted, poster, preload, role, text_color "textcolor", vlink, alink, leftmargin, topmargin, rightmargin, bottommargin, marginwidth, marginheight, bordercolor,
    view_box "viewBox", preserve_aspect_ratio "preserveAspectRatio", fill, stroke, d, cx, cy, r, rx, ry, fx, fy, x, y, x1, y1, x2, y2, points, transform, offset, opacity,
    xlink_href "xlink:href", gradient_units "gradientUnits", gradient_transform "gradientTransform", spread_method "spreadMethod",
    fill_opacity "fill-opacity", stroke_opacity "stroke-opacity", stroke_width "stroke-width", stop_color "stop-color", stop_opacity "stop-opacity",
    clip_path_units "clipPathUnits", mask_units "maskUnits", mask_content_units "maskContentUnits", pattern_units "patternUnits",
}
