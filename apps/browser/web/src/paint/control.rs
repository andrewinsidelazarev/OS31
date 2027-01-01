//! Поля ввода, галочки, списки: то, что браузер рисует сам.
//!
//! Рамку и фон задаёт CSS, как у любой коробки (правила — в `usual.css`), а здесь рисуется содержимое: набранный текст, палочка курсора,
//! выделение, галочка, стрелка списка. Страница может отказаться от вида браузера (`appearance: none`): тогда галочек и стрелок нет.
use super::list::{Paint, Painter, Place};
use crate::{
    css::{
        color,
        props::p,
        select::{self, is_checked},
        style::Style,
        word::w,
    },
    dom::Id,
    float::round,
    layout::{build::{button_text, option_text}, inline::{Tail, field_lines}},
    names::n,
    paint::{ink::{faded, premultiplied}, path::{Path, Stroke}},
};
use alloc::{rc::Rc, string::String, vec::Vec};

/// Цвет, которым браузер отмечает выбранное.
const ACCENT: u32 = color::rgba(0, 117, 255, 255);
const PICKED: u32 = color::rgba(51, 144, 255, 110);

impl Painter<'_> {
    pub(super) fn control(&mut self, id: Id, style: &Rc<Style>, place: &Place, content: [f32; 4], whole: [f32; 4]) {
        let dom = self.dom;
        let own = style.is(p::appearance, w::auto);
        let clip = self.clip(place, content, &[(0.0, 0.0); 4]);
        let inner = Place { matrix: place.matrix, clip };
        match dom[id].tag {
            n::textarea => self.field(id, style, &inner, content, true, false),
            n::select => self.choice(id, style, place, &inner, content, whole, own),
            n::progress | n::meter if own => self.gauge(id, place, whole),
            n::input => match &*dom[id].attr(n::r#type).unwrap_or("text").to_ascii_lowercase() {
                kind @ ("submit" | "reset" | "button") => {
                    let text = select::field_value(dom, id);
                    let text = if text.is_empty() && !dom[id].has_attr(n::value) { button_text(kind).into() } else { text };
                    let font = self.fonts.of(style);
                    let wide = self.fonts.width(font, &text);
                    let line = self.fonts.list[font as usize].line;
                    self.letters(style, &inner, (content[0] + (content[2] - wide) / 2.0, content[1] + (content[3] - line) / 2.0), &text, 0.0, Tail::None);
                }
                "checkbox" if own => self.tick(id, place, whole, false),
                "radio" if own => self.tick(id, place, whole, true),
                "checkbox" | "radio" | "hidden" => {}
                "range" if own => self.slider(id, place, whole),
                "range" => {}
                "color" => {
                    let text = select::field_value(dom, id);
                    self.rect(place, content, Painter::plain(color::hex(text.trim_start_matches('#')).unwrap_or(color::BLACK)));
                }
                "file" => self.letters(style, &inner, (content[0], content[1]), "Choose file…", 0.0, Tail::None),
                "password" => self.field(id, style, &inner, content, false, true),
                _ => self.field(id, style, &inner, content, false, false),
            },
            _ => {}
        }
    }
    /// Поле, в которое пишут.
    fn field(&mut self, id: Id, style: &Rc<Style>, place: &Place, content: [f32; 4], many: bool, secret: bool) {
        let dom = self.dom;
        let value = select::field_value(dom, id);
        let font = self.fonts.of(style);
        let (font_line, ascent, descent) = {
            let font = &self.fonts.list[font as usize];
            (font.line, font.ascent, font.descent)
        };
        let line = if many { style.line_height().unwrap_or(font_line) } else { font_line };
        let extra = dom[id].extra.as_ref();
        let (caret, scroll) = extra.map_or(((0, 0), (0.0, 0.0)), |extra| (extra.caret, extra.scroll));
        let top = if many { content[1] - scroll.1 } else { content[1] + (content[3] - line) / 2.0 };
        let left = content[0] - scroll.0;
        let lift = (line - ascent - descent) / 2.0;
        let focused = self.focus == id;
        if value.is_empty() {
            if let Some(hint) = dom[id].attr(n::placeholder).filter(|hint| !hint.is_empty()) {
                let tint = self.styles.placeholder(dom, id, style);
                self.letters_with(style, place, (left, top + lift), hint, 0.0, Tail::None, Some(Painter::plain(tint)));
            }
            if focused && self.caret {
                self.stick(style, place, left, top + lift, ascent + descent);
            }
            return;
        }
        let lines = field_lines(self.fonts, font, &value, if many { content[2] } else { f32::MAX }, secret);
        // Курсор считается в знаках UTF-16, как в JavaScript, а текст лежит байтами.
        let (mut units, mut spots) = (0, [value.len(), value.len()]);
        let (first, last) = (caret.0.min(caret.1), caret.0.max(caret.1));
        for (at, letter) in value.char_indices() {
            for (spot, want) in spots.iter_mut().zip([first, last]) {
                if units == want {
                    *spot = at;
                }
            }
            units += letter.len_utf16() as u32;
        }
        let shown = |text: &str| -> String { if secret { text.chars().map(|_| '•').collect() } else { text.replace('\t', "    ") } };
        for (row, (from, to)) in lines.iter().enumerate() {
            let y = top + row as f32 * line;
            if y + line < content[1] || y > content[1] + content[3] {
                continue;
            }
            let text = shown(&value[*from..*to]);
            if focused && spots[0] != spots[1] && spots[0] <= *to && spots[1] >= *from {
                let begin = self.fonts.width(font, &shown(&value[*from..spots[0].clamp(*from, *to)]));
                let end = self.fonts.width(font, &shown(&value[*from..spots[1].clamp(*from, *to)]));
                self.rect(place, [left + begin, y + lift, end - begin, ascent + descent], Painter::plain(PICKED));
            }
            self.letters(style, place, (left, y + lift), &text, 0.0, Tail::None);
            let next = lines.get(row + 1).map_or(usize::MAX, |next| next.0);
            if focused && self.caret && spots[0] == spots[1] && spots[0] >= *from && (spots[0] <= *to && spots[0] < next) {
                let x = self.fonts.width(font, &shown(&value[*from..spots[0]]));
                self.stick(style, place, left + x, y + lift, ascent + descent);
            }
        }
    }
    /// Палочка курсора.
    fn stick(&mut self, style: &Style, place: &Place, x: f32, y: f32, high: f32) {
        self.rect(place, [round(x), y, 1.0, high], Painter::plain(style.color(p::color)));
    }
    #[allow(clippy::too_many_arguments)]
    fn choice(&mut self, id: Id, style: &Rc<Style>, place: &Place, inner: &Place, content: [f32; 4], whole: [f32; 4], own: bool) {
        let dom = self.dom;
        let options = crate::bind::element::options(dom, id);
        let chosen = crate::bind::element::chosen(dom, id);
        let font = self.fonts.of(style);
        let line = self.fonts.list[font as usize].line;
        let line = if own { line } else { style.line_height().unwrap_or(line) };
        let rows = dom[id].attr(n::size).and_then(crate::bind::leading_int).unwrap_or(1);
        if dom[id].has_attr(n::multiple) || rows > 1 {
            // Открытый список: все строки сразу.
            let scroll = dom[id].extra.as_ref().map_or(0.0, |extra| extra.scroll.1);
            for (row, option) in options.iter().enumerate() {
                let y = content[1] + row as f32 * (line + 2.0) - scroll;
                if y > content[1] + content[3] || y + line < content[1] {
                    continue;
                }
                if chosen.contains(option) {
                    self.rect(inner, [content[0], y, content[2], line + 2.0], Painter::plain(PICKED));
                }
                self.letters(style, inner, (content[0] + 2.0, y), option_text(dom, *option).trim(), 0.0, Tail::None);
            }
            return;
        }
        if let Some(option) = chosen.first().or(options.first()) {
            let text = option_text(dom, *option);
            let text: Vec<&str> = text.split_ascii_whitespace().collect();
            let left = if own { crate::layout::build::CHOICE_LEFT } else { 0.0 };
            self.letters(style, inner, (content[0] + left, content[1] + (content[3] - line) / 2.0), &text.join(" "), 0.0, Tail::None);
        }
        if own {
            // Стрелка вниз.
            let (x, y) = (whole[0] + whole[2] - 13.0, whole[1] + whole[3] / 2.0 - 2.0);
            let mut path = Path::new(place.zoom());
            path.start(x, y);
            path.line(x + 4.0, y + 4.0);
            path.line(x + 8.0, y);
            self.stroke(place, path, 1.6, Painter::plain(style.color(p::color)));
        }
    }
    fn stroke(&mut self, place: &Place, path: Path, width: f32, paint: Paint) {
        let how = Stroke { width, cap: w::butt, join: w::miter, miter: 4.0, dash: Vec::new(), offset: 0.0 };
        self.shape(place, path.stroke(&how), false, paint);
    }
    /// Галочка или кружок выбора.
    fn tick(&mut self, id: Id, place: &Place, whole: [f32; 4], circle: bool) {
        let dom = self.dom;
        let on = is_checked(dom, id);
        let middle = dom[id].extra.as_ref().is_some_and(|extra| extra.indeterminate) && !circle;
        let off = select::is_disabled(dom, id);
        let size = whole[2].min(whole[3]);
        let (x, y) = (whole[0] + (whole[2] - size) / 2.0, whole[1] + (whole[3] - size) / 2.0);
        let radius = if circle { size / 2.0 } else { 2.5 };
        let tint = if off { color::rgba(160, 160, 160, 255) } else if on || middle { ACCENT } else { color::rgba(118, 118, 118, 255) };
        let rect = [x, y, size, size];
        self.rounded(place, rect, &[(radius, radius); 4], None, Painter::plain(tint));
        let inside = [x + 1.0, y + 1.0, size - 2.0, size - 2.0];
        let hole = (radius - 1.0).max(0.0);
        if circle {
            self.rounded(place, inside, &[(hole, hole); 4], None, Painter::plain(color::WHITE));
            if on {
                let gap = size * 0.23;
                self.rounded(place, [x + gap, y + gap, size - 2.0 * gap, size - 2.0 * gap], &[(size, size); 4].map(|_| ((size - 2.0 * gap) / 2.0, (size - 2.0 * gap) / 2.0)), None, Painter::plain(tint));
            }
            return;
        }
        if !on && !middle {
            return self.rounded(place, inside, &[(hole, hole); 4], None, Painter::plain(color::WHITE));
        }
        let mut path = Path::new(place.zoom());
        if middle {
            path.start(x + size * 0.22, y + size * 0.5);
            path.line(x + size * 0.78, y + size * 0.5);
        } else {
            path.start(x + size * 0.2, y + size * 0.52);
            path.line(x + size * 0.42, y + size * 0.74);
            path.line(x + size * 0.8, y + size * 0.28);
        }
        self.stroke(place, path, size * 0.14, Painter::plain(color::WHITE));
    }
    fn share(&self, id: Id, usual: f32) -> f32 {
        let number = |name, usual: f32| self.dom[id].attr(name).and_then(|text| text.trim().parse::<f32>().ok()).unwrap_or(usual);
        let (low, high) = (number(n::min, 0.0), number(n::max, usual));
        let value = if self.dom[id].is(n::input) { select::field_value(self.dom, id).trim().parse().unwrap_or((low + high) / 2.0) } else { number(n::value, 0.0) };
        ((value - low) / (high - low).max(1e-6)).clamp(0.0, 1.0)
    }
    fn slider(&mut self, id: Id, place: &Place, whole: [f32; 4]) {
        let share = self.share(id, 100.0);
        let [x, y, wide, high] = whole;
        let (knob, thick) = (high.min(16.0), 5.0);
        let track = y + (high - thick) / 2.0;
        let spot = (wide - knob) * share;
        self.rounded(place, [x, track, wide, thick], &[(2.5, 2.5); 4], None, Painter::plain(color::rgba(205, 205, 205, 255)));
        self.rounded(place, [x, track, spot + knob / 2.0, thick], &[(2.5, 2.5); 4], None, Painter::plain(ACCENT));
        self.rounded(place, [x + spot, y + (high - knob) / 2.0, knob, knob], &[(knob / 2.0, knob / 2.0); 4], None, Painter::plain(ACCENT));
    }
    fn gauge(&mut self, id: Id, place: &Place, whole: [f32; 4]) {
        let share = self.share(id, 1.0);
        let round = (whole[3] / 2.0).min(4.0);
        self.rounded(place, whole, &[(round, round); 4], None, Painter::plain(color::rgba(225, 225, 225, 255)));
        let tint = if self.dom[id].is(n::meter) { color::rgba(16, 124, 16, 255) } else { ACCENT };
        if share > 0.0 && (self.dom[id].has_attr(n::value) || self.dom[id].is(n::meter)) {
            self.rounded(place, [whole[0], whole[1], whole[2] * share, whole[3]], &[(round, round); 4], None, Painter::plain(tint));
        }
    }
}
/// Бледнее в `part` раз, сразу точкой холста.
pub fn pale(color: u32, part: f32) -> u32 {
    premultiplied(faded(color, part))
}
