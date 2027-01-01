//! Набор шрифтов: какой файл взять для «Arial, жирный курсив».
//!
//! В документе шрифт назван по имени, а на диске лежат файлы: по одному на НАЧЕРТАНИЕ (обычное, жирное, курсив,
//! жирный курсив) каждой ГАРНИТУРЫ. Набор отвечает на три вопроса:
//!
//! 1. **Нет такой гарнитуры — чем заменить?** Документы Word написаны шрифтами Microsoft, которых у нас нет и раздавать
//!    которые нельзя. Зато есть свободные шрифты с ТЕМИ ЖЕ ШИРИНАМИ букв: Liberation Sans вместо Arial, Liberation
//!    Serif вместо Times New Roman, Liberation Mono вместо Courier New, Carlito вместо Calibri, Caladea вместо Cambria.
//!    С ними строки и страницы разбиваются так же, как в Word. Совсем незнакомый шрифт заменяется по роду: с
//!    засечками, без засечек или с буквами одной ширины.
//! 2. **Нет файла жирного или курсива — как быть?** Берём обычное начертание и говорим растеризатору утолщить или
//!    наклонить буквы.
//! 3. **В шрифте нет нужного знака — где взять?** Ищем его в остальных шрифтах набора.

use crate::ttf::Face;
use alloc::{string::String, vec::Vec};

/// Какой шрифт выбран и что с ним надо сделать при рисовании.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pick {
    /// Номер в наборе.
    pub face: usize,
    /// Наклонить: курсивного файла нет.
    pub slant: bool,
    /// Утолщить: жирного файла нет.
    pub thick: bool,
}

/// Чем заменяют чужие шрифты: имя в документе (маленькими буквами) → имя свободного шрифта с теми же ширинами.
const TWINS: [(&str, &str); 16] = [
    ("arial", "liberation sans"),
    ("helvetica", "liberation sans"),
    ("times new roman", "liberation serif"),
    ("times", "liberation serif"),
    ("courier new", "liberation mono"),
    ("courier", "liberation mono"),
    ("calibri", "carlito"),
    ("cambria", "caladea"),
    ("arial narrow", "liberation sans narrow"),
    ("consolas", "liberation mono"),
    ("lucida console", "liberation mono"),
    ("segoe ui", "liberation sans"),
    ("tahoma", "liberation sans"),
    ("verdana", "dejavu sans"),
    ("georgia", "liberation serif"),
    ("symbol", "liberation serif"),
];

/// Род шрифта: по нему ищут замену, когда имя ни о чём не говорит.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Serif,
    Sans,
    Mono,
}
fn kind_of(name: &str) -> Kind {
    if ["mono", "courier", "consol", "typewriter", "terminal", "fixed"].iter().any(|word| name.contains(word)) {
        Kind::Mono
    } else if ["sans", "arial", "helvet", "gothic", "grotesk", "calibri", "carlito", "tahoma", "verdana", "segoe", "roboto", "inter"].iter().any(|word| name.contains(word)) {
        Kind::Sans
    } else {
        Kind::Serif
    }
}
fn lower(name: &str) -> String {
    name.trim().to_lowercase()
}

#[derive(Default)]
pub struct Book {
    faces: Vec<Face>,
    /// Имена гарнитур маленькими буквами — чтобы не переводить их при каждом поиске.
    names: Vec<String>,
}
impl Book {
    pub fn new() -> Book {
        Book::default()
    }
    pub fn add(&mut self, face: Face) -> usize {
        self.names.push(lower(&face.family));
        self.faces.push(face);
        self.faces.len() - 1
    }
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }
    /// Есть ли уже такое начертание этой гарнитуры.
    pub fn holds(&self, one: &Face) -> bool {
        self.faces.iter().any(|face| face.family == one.family && face.style == one.style)
    }
    pub fn face(&self, number: usize) -> &Face {
        &self.faces[number]
    }
    /// Названия гарнитур без повторов, по алфавиту: для списка шрифтов.
    pub fn families(&self) -> Vec<&str> {
        let mut all: Vec<&str> = self.faces.iter().map(|face| face.family.as_str()).collect();
        all.sort_unstable();
        all.dedup();
        all
    }
    /// Есть ли такая гарнитура сама, без замены.
    pub fn has(&self, family: &str) -> bool {
        let wanted = lower(family);
        self.names.iter().any(|name| *name == wanted)
    }
    /// Показан ли этот шрифт заменой с точно такими же ширинами букв: строки документа тогда стоят, где стояли у автора.
    pub fn same_width(&self, family: &str) -> bool {
        // Первые девять пар таблицы — шрифты, которые для того и нарисованы. Остальные просто похожи.
        let wanted = lower(family);
        TWINS[..9].iter().any(|(theirs, ours)| *theirs == wanted && self.has(ours))
    }
    /// Лучшее начертание гарнитуры `family` (имя маленькими буквами). Очки: совпал курсив — 2, совпала жирность — 1.
    fn style(&self, family: &str, bold: bool, italic: bool) -> Option<Pick> {
        let score = |face: &Face| u32::from(face.italic == italic) * 2 + u32::from(face.bold == bold);
        let best = (0..self.faces.len()).filter(|&i| self.names[i] == family).max_by_key(|&i| (score(&self.faces[i]), core::cmp::Reverse(i)))?;
        let face = &self.faces[best];
        Some(Pick { face: best, slant: italic && !face.italic, thick: bold && !face.bold })
    }
    /// Шрифт для этого имени и начертания. Набор не должен быть пуст.
    pub fn pick(&self, family: &str, bold: bool, italic: bool) -> Pick {
        let wanted = lower(family);
        if let Some(pick) = self.style(&wanted, bold, italic) {
            return pick;
        }
        if let Some(pick) = TWINS.iter().find(|(theirs, _)| *theirs == wanted).and_then(|(_, ours)| self.style(ours, bold, italic)) {
            return pick;
        }
        // По роду: сначала свои Liberation, потом любой шрифт того же рода, потом хоть какой-нибудь.
        let kind = kind_of(&wanted);
        let own = match kind {
            Kind::Serif => "liberation serif",
            Kind::Sans => "liberation sans",
            Kind::Mono => "liberation mono",
        };
        let same = self.names.iter().find(|name| kind_of(name) == kind);
        self.style(own, bold, italic)
            .or_else(|| same.and_then(|name| self.style(name, bold, italic)))
            .or_else(|| self.names.first().and_then(|name| self.style(name, bold, italic)))
            .unwrap_or(Pick { face: 0, slant: italic, thick: bold })
    }
    /// Глиф знака: в выбранном шрифте, а если там его нет — в первом шрифте набора, где он есть. Ответ — в каком
    /// шрифте нашёлся и какой глиф; не нашёлся нигде — глиф 0 выбранного шрифта («пустой квадратик»).
    pub fn glyph(&self, pick: Pick, sign: char) -> (usize, u16) {
        let own = self.faces[pick.face].glyph(sign);
        if own != 0 {
            return (pick.face, own);
        }
        (0..self.faces.len()).filter(|&i| i != pick.face).map(|i| (i, self.faces[i].glyph(sign))).find(|(_, glyph)| *glyph != 0).unwrap_or((pick.face, 0))
    }
}
