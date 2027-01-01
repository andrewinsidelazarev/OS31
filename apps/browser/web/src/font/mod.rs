//! Шрифты страницы: какой файл взять для `font-family: Roboto, Arial, sans-serif` и сколько места занимает каждая буква.
//!
//! Разбор файлов (`ttf.rs`) и рисование букв (`raster.rs`) взяты из программы «Тексты»: там о них рассказано подробно.
pub mod raster;
pub mod ttf;

use crate::{
    css::{props::p, style::{Pack, Style}, value::Val, word::w},
    float::{floor, round},
};
use alloc::{boxed::Box, rc::Rc, string::String, vec::Vec};
use ttf::Face;

/// Как получить нужное начертание из файла, который есть.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Look {
    pub face: u16,
    /// Наклонить: курсивного файла нет.
    pub slant: bool,
    /// Утолщить: жирного файла нет.
    pub thick: bool,
}
/// Шрифт определённого размера: всё, что о нём спрашивает раскладка.
pub struct Font {
    pub look: Look,
    pub size: f32,
    /// От линии, на которой стоят буквы, до верха и до низа строки. Целые точки: так строки не «дышат».
    pub ascent: f32,
    pub descent: f32,
    /// Высота строки, если её не назвали.
    pub line: f32,
    pub x_height: f32,
    scale: f32,
    /// Чей это шрифт: пачка свойств, где лежит всё про текст. Пока она здесь, её адрес не достанется другой.
    pack: Rc<Pack>,
}
/// Ширины частых букв одного файла: искать их в таблицах шрифта каждый раз долго.
struct Known {
    face: Face,
    name: String,
    /// Номер рисунка и ширина для кодов 0x20–0x17F и 0x400–0x4FF; ширина 0xFFFF — ещё не узнавали.
    signs: Box<[(u16, u16)]>,
    /// Поправки для пар латинских букв: номер в списке `shifts`. Искать пару в таблице шрифта для каждой буквы абзаца — долго.
    pairs: Box<[u8]>,
    shifts: Vec<i16>,
}
/// Сколько знаков от пробела до `~`.
const PLAIN: usize = 0x5F;
fn plain(letter: char) -> Option<usize> {
    let code = letter as usize;
    (0x20..0x7F).contains(&code).then(|| code - 0x20)
}
impl Known {
    /// Заполнить `pairs` по таблице шрифта.
    fn learn_pairs(&mut self) {
        self.shifts.push(0);
        if !self.face.has_kerning() {
            return;
        }
        let mut pairs = alloc::vec![0u8; PLAIN * PLAIN];
        let glyphs: Vec<u16> = (0x20..0x7Fu8).map(|code| self.face.glyph(code as char)).collect();
        for (row, left) in glyphs.iter().enumerate() {
            for (column, right) in glyphs.iter().enumerate() {
                let shift = self.face.kern(*left, *right);
                if shift == 0 {
                    continue;
                }
                let at = match self.shifts.iter().position(|one| *one == shift) {
                    Some(at) => at,
                    None if self.shifts.len() < 256 => {
                        self.shifts.push(shift);
                        self.shifts.len() - 1
                    }
                    None => continue,
                };
                pairs[row * PLAIN + column] = at as u8;
            }
        }
        self.pairs = pairs.into();
    }
    fn pair(&mut self, before: char, letter: char) -> i16 {
        if self.shifts.is_empty() {
            self.learn_pairs();
        }
        if let (Some(row), Some(column)) = (plain(before), plain(letter)) {
            return self.pairs.get(row * PLAIN + column).map_or(0, |at| self.shifts[*at as usize]);
        }
        if self.pairs.is_empty() || !before.is_alphanumeric() || !letter.is_alphanumeric() {
            return 0;
        }
        let (left, right) = (self.face.glyph(before), self.face.glyph(letter));
        self.face.kern(left, right)
    }
}
const LATIN: usize = 0x160;
fn place_of(code: u32) -> Option<usize> {
    match code {
        0x20..=0x17F => Some(code as usize - 0x20),
        0x400..=0x4FF => Some(code as usize - 0x400 + LATIN),
        _ => None,
    }
}
#[derive(Default)]
pub struct Fonts {
    faces: Vec<Known>,
    pub list: Vec<Font>,
    /// Готовые рисунки букв.
    pub glyphs: crate::paint::glyphs::Glyphs,
}
/// Чем заменять: ширины букв у этих пар одинаковые или близкие.
const TWINS: &[(&str, &str)] = &[
    ("arial", "liberation sans"),
    ("helvetica", "liberation sans"),
    ("helvetica neue", "liberation sans"),
    ("times new roman", "liberation serif"),
    ("times", "liberation serif"),
    ("georgia", "liberation serif"),
    ("courier new", "liberation mono"),
    ("courier", "liberation mono"),
    ("consolas", "liberation mono"),
    ("lucida console", "liberation mono"),
    ("tahoma", "liberation sans"),
    ("verdana", "liberation sans"),
    ("segoe ui", "liberation sans"),
];
/// Чем заменить знак, которого нет ни в одном шрифте: тем, что выглядит почти так же.
fn twin(letter: char) -> Option<char> {
    Some(match letter {
        '\u{2010}' | '\u{2011}' | '\u{2212}' => '-',
        '\u{2000}' | '\u{2002}' | '\u{3000}' => '\u{2003}',
        '\u{2001}' | '\u{2003}'..='\u{200A}' | '\u{202F}' | '\u{205F}' => ' ',
        '₽' => 'Р',
        _ => return None,
    })
}
impl Fonts {
    pub fn add(&mut self, face: Face) {
        let name = face.family.to_lowercase();
        self.faces.push(Known { face, name, signs: alloc::vec![(0, 0xFFFF); LATIN + 0x100].into(), pairs: Box::default(), shifts: Vec::new() });
        self.list.clear();
        self.glyphs.clear();
    }
    pub fn face(&self, number: u16) -> &Face {
        &self.faces[number as usize].face
    }
    fn style(&self, family: &str, bold: bool, italic: bool) -> Option<Look> {
        let score = |face: &Face| (face.italic == italic) as u32 * 2 + (face.bold == bold) as u32;
        let fits = self.faces.iter().enumerate().filter(|one| one.1.name == family);
        let (at, best) = fits.max_by_key(|(at, one)| (score(&one.face), core::cmp::Reverse(*at)))?;
        Some(Look { face: at as u16, slant: italic && !best.face.italic, thick: bold && !best.face.bold })
    }
    fn pick(&self, family: &Val, bold: bool, italic: bool) -> Look {
        for one in family.layers() {
            let name = match one {
                Val::Name(name) | Val::Text(name) => name.to_lowercase(),
                Val::List(_) => one.text().to_lowercase(),
                Val::Word(word) => match *word {
                    w::serif | w::ui_serif | w::cursive | w::fantasy => "liberation serif".into(),
                    w::monospace | w::ui_monospace => "liberation mono".into(),
                    w::sans_serif | w::system_ui | w::ui_sans_serif => "liberation sans".into(),
                    word => word.text().into(),
                },
                _ => continue,
            };
            let twin = TWINS.iter().find(|twin| twin.0 == name).map_or(name.as_str(), |twin| twin.1);
            if let Some(look) = self.style(&name, bold, italic).or_else(|| self.style(twin, bold, italic)) {
                return look;
            }
        }
        self.style("liberation serif", bold, italic).unwrap_or_default()
    }
    /// Номер шрифта для этого стиля.
    pub fn of(&mut self, style: &Style) -> u16 {
        let pack = style.text_pack();
        if let Some(at) = self.list.iter().rposition(|font| Rc::ptr_eq(&font.pack, pack)) {
            return at as u16;
        }
        if self.list.len() >= 400 {
            self.list.clear();
        }
        let size = style.font_size().clamp(0.0, 2000.0);
        let bold = style.number(p::font_weight) >= 600.0;
        let italic = !style.is(p::font_style, w::normal);
        let look = self.pick(style.get(p::font_family), bold, italic);
        let mut font = Font { look, size, ascent: 0.0, descent: 0.0, line: 0.0, x_height: size * 0.5, scale: 0.0, pack: pack.clone() };
        if let Some(known) = self.faces.get(look.face as usize) {
            let face = &known.face;
            font.scale = size / face.units.max(1) as f32;
            font.ascent = round(face.ascent as f32 * font.scale);
            font.descent = round(face.descent as f32 * font.scale);
            font.line = font.ascent + font.descent + round(face.gap as f32 * font.scale);
            font.x_height = face.x_height as f32 * font.scale;
        } else {
            // Ни одного шрифта нет: раскладка всё равно должна работать.
            (font.ascent, font.descent, font.line, font.scale) = (round(size * 0.9), round(size * 0.21), round(size * 1.15), size / 2048.0);
        }
        self.list.push(font);
        self.list.len() as u16 - 1
    }
    /// Рисунок буквы и файл, в котором он нашёлся: чего нет в выбранном шрифте, ищем в остальных.
    pub fn glyph(&mut self, face: u16, letter: char) -> (u16, u16, u16) {
        let code = letter as u32;
        let place = place_of(code);
        if let (Some(place), Some(known)) = (place, self.faces.get(face as usize)) {
            let (glyph, width) = known.signs[place];
            if width != 0xFFFF {
                return (face, glyph, width);
            }
        }
        let only = self.faces.len() == 1;
        let Some(known) = self.faces.get_mut(face as usize) else { return (face, 0, 1000) };
        let glyph = known.face.glyph(letter);
        let width = known.face.advance(glyph);
        if glyph != 0 || only {
            if let Some(place) = place {
                known.signs[place] = (glyph, width);
            }
            return (face, glyph, width);
        }
        let found = self.faces.iter().enumerate().map(|(at, known)| (at as u16, known.face.glyph(letter))).find(|found| found.1 != 0);
        match found {
            Some((other, glyph)) => {
                // Единицы у шрифтов бывают разные: ширину приводим к единицам своего.
                let (own, other_face) = (self.face(face).units as u32, self.face(other));
                (other, glyph, (other_face.advance(glyph) as u32 * own / other_face.units.max(1) as u32) as u16)
            }
            None => match twin(letter) {
                Some(other) => self.glyph(face, other),
                None => (face, 0, width),
            },
        }
    }
    /// Ширина буквы в точках.
    pub fn letter(&mut self, font: u16, letter: char) -> f32 {
        // Невидимые знаки места не занимают.
        if matches!(letter, '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}' | '\u{FE00}'..='\u{FE0F}') {
            return 0.0;
        }
        let (face, scale) = (self.list[font as usize].look.face, self.list[font as usize].scale);
        self.glyph(face, letter).2 as f32 * scale
    }
    /// Насколько буква придвигается к той, что стоит перед ней: «AV», «To». Обычно это ноль или чуть меньше нуля.
    pub fn pair(&mut self, font: u16, before: char, letter: char) -> f32 {
        if before < ' ' {
            return 0.0;
        }
        let (face, scale) = (self.list[font as usize].look.face, self.list[font as usize].scale);
        self.faces.get_mut(face as usize).map_or(0.0, |known| known.pair(before, letter) as f32 * scale)
    }
    pub fn width(&mut self, font: u16, text: &str) -> f32 {
        let (mut total, mut before) = (0.0, '\0');
        for letter in text.chars() {
            total += self.letter(font, letter) + self.pair(font, before, letter);
            before = letter;
        }
        total
    }
}
/// Знаки, которых нет в шрифтах системы, но которые сайты любят: ▶ ✓ ★ ❯ ☰. Рисует их `tools/signs.py`. Добавлять последним: пусть
/// сначала ищут в настоящих шрифтах.
pub fn signs() -> Option<Face> {
    struct Fixed(&'static [u8]);
    impl ttf::Source for Fixed {
        fn read(&mut self, at: u32, to: &mut [u8]) -> bool {
            let part = self.0.get(at as usize..at as usize + to.len());
            part.map(|part| to.copy_from_slice(part)).is_some()
        }
    }
    Face::open(Box::new(Fixed(include_bytes!("signs.ttf"))), 0).ok()
}
/// Толщина линии под текстом.
pub fn line_width(size: f32) -> f32 {
    floor(size / 16.0 + 0.5).max(1.0)
}
