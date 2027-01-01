//! Рисунки и надписи DOCX: чтение.
//!
//! КАК ОНИ ЗАПИСАНЫ. Новый Word пишет `w:drawing`: внутри либо `wp:inline` — рисунок стоит в строке как большая буква, — либо
//! `wp:anchor` — он лежит поверх листа, и сказано, где и как его обходит текст. Содержимое — картинка `pic:pic`, фигура `wps:wsp`
//! (надпись — это фигура, в которой есть текст) или группа из них. Старый Word писал то же самое языком VML: `w:pict`, `v:shape`,
//! а место и размер — строкой, как в CSS. Часто в файле лежат оба описания одного рисунка; тогда берём новое.
//!
//! ЧТО ПОКАЗЫВАЕМ. Картинки и прямоугольники с текстом или без. Круг, стрелка, выноска без текста пропадают, и программа об этом
//! говорит; если внутри фигуры был текст, она становится прямоугольником.
use super::*;
use crate::doc::{Base, Float, Frame, Hold, Home, Wrap};
use crate::table::{Edge, Line};
use alloc::boxed::Box;
use super::table::find;

/// Прямоугольник в EMU: место и размер.
#[derive(Clone, Copy, Default)]
struct Area {
    x: i64,
    y: i64,
    wide: i64,
    high: i64,
}
/// Как рисунок стоит на листе: весь его размер и место, если он не в строке.
#[derive(Clone, Copy)]
struct Stand {
    area: Area,
    float: Option<Float>,
}
const HALF_INCH: i64 = 457_200;

fn twips(emu: i64) -> i32 {
    (emu / EMU).clamp(-FAR, FAR) as i32
}
fn xfrm(text: &str) -> Area {
    let mut out = Area::default();
    for token in Reader::new(text) {
        let Token::Open { name, attrs, .. } = token else { continue };
        let pair = |x: &str, y: &str| (attrs.number(x).unwrap_or(0), attrs.number(y).unwrap_or(0));
        match local(name) {
            "off" => (out.x, out.y) = pair("x", "y"),
            "ext" => (out.wide, out.high) = pair("cx", "cy"),
            _ => {}
        }
    }
    out
}
/// Первая пометка с этим именем на любой глубине: её свойства и содержимое.
fn seek<'a>(text: &'a str, wanted: &str) -> Option<(Attrs<'a>, &'a str)> {
    let mut reader = Reader::new(text);
    while let Some(token) = reader.next() {
        if let Token::Open { name, attrs, alone } = token
            && local(name) == wanted
        {
            return Some((attrs, if alone { "" } else { reader.inner() }));
        }
    }
    None
}
/// Линия или заливка названа числом. `None` — ничего не названо.
fn number_after(text: &str, name: &str) -> Option<i64> {
    seek(text, name).and_then(|(_, inner)| xml::number(inner.trim()))
}
/// Ответ на вопрос «что записано в стиле `имя:значение;…`».
fn style_of<'a>(style: &'a str, name: &str) -> Option<&'a str> {
    style.split(';').find_map(|one| one.split_once(':').filter(|(key, _)| key.trim() == name)).map(|(_, value)| value.trim())
}
/// Длина из VML — в твипах: `120pt`, `1.5in`; число без единиц — точки по 1/96 дюйма.
fn length(value: &str, bare: f32) -> Option<f32> {
    let end = value.find(|sign: char| !sign.is_ascii_digit() && sign != '.' && sign != '-').unwrap_or(value.len());
    let number: f32 = value[..end].parse().ok()?;
    Some(number * match value[end..].trim() {
        "in" => 1440.0,
        "cm" => 566.93,
        "mm" => 56.693,
        "pt" => 20.0,
        "px" => 15.0,
        _ => bare,
    })
}
fn vml_color(value: Option<&str>) -> Option<u32> {
    let value = value?.split_whitespace().next()?;
    if let Some(digits) = value.strip_prefix('#') {
        let number = u32::from_str_radix(digits, 16).ok()?;
        return match digits.len() {
            6 => Some(number),
            3 => Some((number >> 8 & 15) * 0x11_0000 | (number >> 4 & 15) * 0x1100 | (number & 15) * 0x11),
            _ => None,
        };
    }
    Some(match value {
        "white" | "window" => 0xFF_FFFF,
        "black" | "windowText" => 0,
        "red" => 0xFF_0000,
        "yellow" => 0xFF_FF00,
        "blue" => 0x00_00FF,
        "green" => 0x00_8000,
        "gray" => 0x80_8080,
        "silver" => 0xC0_C0C0,
        _ => return None,
    })
}

impl<'a> Book<'a> {
    /// Цвет DrawingML: первая пометка цвета внутри куска. Цвета темы бывают светлее и темнее на сколько-то.
    fn tint(&self, text: &str) -> Option<u32> {
        let mut reader = Reader::new(text);
        while let Some(token) = reader.next() {
            let Token::Open { name, attrs, alone } = token else { continue };
            let base = match local(name) {
                "srgbClr" => color(attrs.raw("val")),
                "sysClr" if attrs.raw("val") == Some("windowText") => return Some(AUTO),
                "sysClr" => color(attrs.raw("lastClr")),
                "prstClr" => vml_color(attrs.raw("val")).unwrap_or(0),
                "schemeClr" => {
                    let name = match attrs.raw("val").unwrap_or("") {
                        "tx1" => "dk1",
                        "bg1" => "lt1",
                        "tx2" => "dk2",
                        "bg2" => "lt2",
                        name => name,
                    };
                    self.colors.iter().find(|(one, _)| one == name).map_or(0, |(_, color)| *color)
                }
                _ => continue,
            };
            let mut part = [base >> 16 & 255, base >> 8 & 255, base & 255].map(|one| one as f32);
            for token in Reader::new(if alone { "" } else { reader.inner() }) {
                let Token::Open { name, attrs, .. } = token else { continue };
                let share = attrs.number("val").unwrap_or(100_000).clamp(0, 200_000) as f32 / 100_000.0;
                match local(name) {
                    "lumMod" | "shade" => part = part.map(|one| one * share),
                    "lumOff" => part = part.map(|one| one + 255.0 * share),
                    "tint" => part = part.map(|one| 255.0 - (255.0 - one) * share),
                    _ => {}
                }
            }
            let part = part.map(|one| (one + 0.5).clamp(0.0, 255.0) as u32);
            return Some(part[0] << 16 | part[1] << 8 | part[2]);
        }
        None
    }

    /// Рисунок любого вида: `w:drawing`, `w:pict`, `w:object`.
    pub(super) fn picture(&mut self, drawing: &'a str, style: CharStyle) {
        let mut found = false;
        let mut reader = Reader::new(drawing);
        while let Some(token) = reader.next() {
            let Token::Open { name, attrs, alone } = token else { continue };
            let inner = if alone { "" } else { reader.inner() };
            found |= match local(name) {
                "drawing" | "pict" => {
                    self.picture(inner, style);
                    true
                }
                "inline" | "anchor" => self.drawing(attrs, inner, local(name) == "anchor", style),
                "shape" | "rect" | "roundrect" | "group" => self.vml(local(name), attrs, inner, None, style),
                "line" | "oval" | "polyline" | "arc" | "curve" => false,
                _ => continue, // `v:shapetype` — описание вида фигуры, `o:OLEObject` — то, что показывала картинка
            };
        }
        if !found {
            self.lost.add(Lost::SHAPES);
        }
    }
    fn drawing(&mut self, attrs: Attrs<'a>, inner: &'a str, floats: bool, style: CharStyle) -> bool {
        let size = find(inner, "extent").map_or(Area::default(), |attrs| Area { wide: attrs.number("cx").unwrap_or(0), high: attrs.number("cy").unwrap_or(0), ..Area::default() });
        let wrap = |name: &str| find(inner, name).is_some();
        let float = floats.then(|| Float {
            across: self.hold(part(inner, "positionH"), find(inner, "positionH"), false),
            down: self.hold(part(inner, "positionV"), find(inner, "positionV"), true),
            wrap: if wrap("wrapNone") {
                if attrs.raw("behindDoc").is_some_and(|value| value == "1" || value == "true") { Wrap::Under } else { Wrap::Over }
            } else if wrap("wrapTopAndBottom") {
                Wrap::Between
            } else {
                Wrap::Around
            },
            gaps: ["distT", "distL", "distB", "distR"].map(|name| twips(attrs.number(name).unwrap_or(0)).max(0)),
        });
        let data = seek(inner, "graphicData").map_or("", |(_, inner)| inner);
        self.pieces(data, Stand { area: size, float }, None, style, 0)
    }
    /// Место поверх листа по одному направлению.
    fn hold(&self, inner: &str, attrs: Option<Attrs>, down: bool) -> Hold {
        let page = self.page;
        let from = attrs.and_then(|attrs| attrs.raw("relativeFrom")).unwrap_or("");
        let far = |a: u32, b: u32| a as i32 - b as i32;
        let (base, more) = match from {
            "margin" => (Base::Margin, 0),
            "page" | "leftMargin" | "insideMargin" | "topMargin" => (Base::Page, 0),
            "rightMargin" | "outsideMargin" => (Base::Page, far(page.width, page.right)),
            "bottomMargin" => (Base::Page, far(page.height, page.bottom)),
            _ => (Base::Text, 0),
        };
        let side = seek(inner, "align").map(|(_, word)| match word.trim() {
            "center" => 0,
            "right" | "bottom" | "outside" => 1,
            _ => -1,
        });
        // Место бывает записано и долей листа, а запасным способом — числом: число и берём.
        let shift = if let Some((_, spare)) = seek(inner, "Fallback") { number_after(spare, "posOffset") } else { number_after(inner, "posOffset") };
        // Полоса поля у́же листа: прижать к её краю — это уже не прижать к краю бумаги.
        let side = side.filter(|_| more == 0 && !matches!(from, "leftMargin" | "topMargin") && !(down && base == Base::Text));
        Hold { base, shift: twips(shift.unwrap_or(0)) + more, side }
    }
    /// Содержимое рисунка: картинки, фигуры, группы. `group` — чем меряли внутри группы: её место в своих единицах.
    fn pieces(&mut self, data: &'a str, stand: Stand, group: Option<Area>, style: CharStyle, deep: u32) -> bool {
        let mut found = false;
        let mut reader = Reader::new(data);
        while let Some(token) = reader.next() {
            let Token::Open { name, alone, .. } = token else { continue };
            let inner = if alone { "" } else { reader.inner() };
            let mine = |from: &str| match group {
                None => stand,
                Some(own) => inside(stand, own, xfrm(part(part(inner, from), "xfrm"))),
            };
            found |= match local(name) {
                "pic" => self.image(inner, mine("spPr"), style),
                "wsp" => self.figure(inner, mine("spPr"), style),
                "wgp" | "grpSp" | "wpc" if deep < 8 => {
                    let own = part(inner, "grpSpPr");
                    let place = part(own, "xfrm");
                    let stand = if group.is_some() { mine("grpSpPr") } else { stand };
                    let mut area = Area { wide: stand.area.wide, high: stand.area.high, ..Area::default() };
                    for token in Reader::new(place) {
                        let Token::Open { name, attrs, .. } = token else { continue };
                        let pair = |x: &str, y: &str| (attrs.number(x).unwrap_or(0), attrs.number(y).unwrap_or(0));
                        match local(name) {
                            "chOff" => (area.x, area.y) = pair("x", "y"),
                            "chExt" => (area.wide, area.high) = pair("cx", "cy"),
                            _ => {}
                        }
                    }
                    let stand = self.scatter(stand);
                    self.pieces(inner, stand, Some(area), style, deep + 1)
                }
                // Диаграмма, схема — их рисует отдельная программа.
                "chart" | "relIds" => {
                    self.lost.add(Lost::OBJECTS);
                    true
                }
                "cNvGrpSpPr" | "grpSpPr" | "bg" | "whole" | "cNvPr" | "extLst" => continue,
                "AlternateContent" => self.pieces(part(inner, "Choice"), stand, group, style, deep + 1),
                _ => {
                    self.lost.add(Lost::SHAPES);
                    continue;
                }
            };
        }
        found
    }
    /// Группа распадается на свои части, и каждой нужно своё место поверх листа. «Прижать к краю» поэтому переводим в числа.
    fn scatter(&mut self, mut stand: Stand) -> Stand {
        let page = self.page;
        let mut float = stand.float.unwrap_or_else(|| {
            self.lost.add(Lost::TRIFLES); // группа стояла в строке, а встанет под ней
            let hold = Hold { base: Base::Text, shift: 0, side: None };
            Float { across: hold, down: hold, wrap: Wrap::Between, gaps: [0; 4] }
        });
        let text = (page.width.saturating_sub(page.left + page.right) as i32, page.height.saturating_sub(page.top + page.bottom) as i32);
        for (hold, whole, margin, own) in [(&mut float.across, page.width as i32, text.0, twips(stand.area.wide)), (&mut float.down, page.height as i32, text.1, twips(stand.area.high))] {
            if let Some(side) = hold.side.take() {
                let room = if hold.base == Base::Page { whole } else { margin };
                hold.shift = (room - own) * (i32::from(side) + 1) / 2;
            }
        }
        stand.float = Some(float);
        stand
    }
    fn image(&mut self, inner: &'a str, stand: Stand, style: CharStyle) -> bool {
        let Some((blip, _)) = seek(inner, "blip") else { return false };
        if seek(inner, "srcRect").is_some_and(|(attrs, _)| ["l", "r", "t", "b"].iter().any(|side| attrs.number(side).unwrap_or(0) != 0)) || turned(inner) {
            self.lost.add(Lost::TRIFLES); // картинка была обрезана или повёрнута, а покажем как есть
        }
        let size = (stand.area.wide > 0).then(|| (rich::side(stand.area.wide / EMU), rich::side(stand.area.high / EMU)));
        self.place_picture(blip.raw("embed").or(blip.raw("link")), size, stand.float, style)
    }
    fn place_picture(&mut self, id: Option<&str>, size: Option<(u32, u32)>, float: Option<Float>, style: CharStyle) -> bool {
        let Some(link) = id.and_then(|id| self.links.iter().find(|link| link.id == id)) else { return false };
        let data = if link.outside { None } else { self.zip.file(&place(&self.folder, &link.target), BIG) };
        let Some(data) = data else {
            self.lost.add(Lost::SHAPES); // картинка лежала не в файле, а где-то в сети или на чужом диске
            return true;
        };
        let (width, height) = size.unwrap_or_else(|| {
            let (wide, high) = rich::dots(&data).unwrap_or((96, 96));
            (rich::side(i64::from(wide) * 15), rich::side(i64::from(high) * 15))
        });
        self.put(Object::Picture { data: data.into(), width, height, float: float.map(Box::new) }, style);
        true
    }
    /// Фигура нового Word.
    fn figure(&mut self, inner: &'a str, stand: Stand, style: CharStyle) -> bool {
        let text = part(part(inner, "txbx"), "txbxContent");
        let (look, spare) = (part(inner, "spPr"), part(inner, "style"));
        let kind = find(look, "prstGeom").and_then(|attrs| attrs.raw("prst")).unwrap_or("rect");
        if kind != "rect" {
            self.lost.add(Lost::SHAPES);
            if text.is_empty() {
                return true;
            }
        }
        // Заливка и линия: прямо у фигуры, а если там молчат — из стиля фигуры.
        let named = |name: &str| find(spare, name).and_then(|attrs| attrs.number("idx")).unwrap_or(0) > 0;
        let fill = if find(look, "noFill").is_some() {
            AUTO
        } else if find(look, "solidFill").is_some() {
            self.tint(part(look, "solidFill")).unwrap_or(AUTO)
        } else if ["gradFill", "pattFill", "blipFill"].iter().any(|name| find(look, name).is_some()) {
            self.lost.add(Lost::TRIFLES);
            self.tint(look).unwrap_or(AUTO)
        } else if named("fillRef") {
            self.tint(part(spare, "fillRef")).unwrap_or(AUTO)
        } else {
            AUTO
        };
        let line = part(look, "ln");
        let drawn = find(look, "ln");
        let edge = if find(line, "noFill").is_some() || drawn.is_none() && !named("lnRef") {
            Edge::NONE
        } else {
            let wide = drawn.and_then(|attrs| attrs.number("w")).unwrap_or(9525);
            let color = self.tint(part(line, "solidFill")).or_else(|| self.tint(part(spare, "lnRef")));
            let kind = match find(line, "prstDash").and_then(|attrs| attrs.raw("val")) {
                _ if drawn.and_then(|attrs| attrs.raw("cmpd")).is_some_and(|kind| kind != "sng") => Line::Double,
                None | Some("solid") => Line::Single,
                Some("dot" | "sysDot") => Line::Dotted,
                _ => Line::Dashed,
            };
            // Линия без цвета — это линия, которой не видно.
            color.map_or(Edge::NONE, |color| Edge { line: kind, wide: ((wide * 8 + 6350) / 12_700).clamp(2, 96) as u8, color })
        };
        let body = find(inner, "bodyPr");
        let pad = |name: &str, usual: i64| twips(body.and_then(|attrs| attrs.number(name)).unwrap_or(usual)).max(0);
        if turned(inner) || body.is_some_and(|attrs| attrs.raw("vert").is_some_and(|value| value != "horz") || attrs.raw("anchor").is_some_and(|value| value != "t")) {
            self.lost.add(Lost::TRIFLES);
        }
        let frame = Frame {
            home: 0,
            width: rich::side(stand.area.wide / EMU),
            height: rich::side(stand.area.high / EMU),
            grows: find(part(inner, "bodyPr"), "spAutoFit").is_some(),
            pad: [pad("tIns", 45_720), pad("lIns", 91_440), pad("bIns", 45_720), pad("rIns", 91_440)],
            fill,
            edge,
            float: stand.float,
            tall: 0,
        };
        self.frame(frame, text, style)
    }
    fn frame(&mut self, mut frame: Frame, text: &'a str, style: CharStyle) -> bool {
        if self.deep > 8 {
            self.lost.add(Lost::SHAPES);
            return true;
        }
        let room = frame.width.saturating_sub((frame.pad[1] + frame.pad[3]) as u32).max(300);
        let room = core::mem::replace(&mut self.room, room);
        frame.home = self.story(Home::Frame, text);
        self.room = room;
        self.put(Object::Frame(Box::new(frame)), style);
        true
    }
    /// Фигура, картинка или группа старого Word.
    fn vml(&mut self, kind: &str, attrs: Attrs<'a>, inner: &'a str, group: Option<(Stand, Area)>, style: CharStyle) -> bool {
        let look = attrs.get("style").unwrap_or_default();
        let get = |name: &str| style_of(&look, name);
        let (left, top) = (get("margin-left").or(get("left")), get("margin-top").or(get("top")));
        let stand = if let Some((stand, own)) = group {
            // Внутри группы — числа без единиц, в мере самой группы.
            let bare = |value: Option<&str>| value.and_then(|value| length(value, 1.0)).unwrap_or(0.0) as i64;
            inside(stand, own, Area { x: bare(get("left")), y: bare(get("top")), wide: bare(get("width")), high: bare(get("height")) })
        } else {
            let emu = |value: Option<&str>| (value.and_then(|value| length(value, 20.0)).unwrap_or(0.0) * EMU as f32) as i64;
            let area = Area { wide: emu(get("width")), high: emu(get("height")), ..Area::default() };
            let float = (get("position") == Some("absolute")).then(|| {
                let hold = |side: Option<&str>, from: Option<&str>, shift: i64, down: bool| {
                    let base = match from {
                        Some("margin") => Base::Margin,
                        Some("page") => Base::Page,
                        _ => Base::Text,
                    };
                    let side = match side {
                        Some("center") => Some(0),
                        Some("right" | "bottom" | "outside") => Some(1),
                        Some("left" | "top" | "inside") => Some(-1),
                        _ => None,
                    };
                    Hold { base, shift: twips(shift), side: side.filter(|_| !(down && base == Base::Text)) }
                };
                let wrap = find(inner, "wrap").and_then(|attrs| attrs.raw("type"));
                let behind = get("z-index").is_some_and(|value| value.starts_with('-'));
                let gap = |name: &str, usual: f32| get(name).and_then(|value| length(value, 20.0)).unwrap_or(usual) as i32;
                Float {
                    across: hold(get("mso-position-horizontal"), get("mso-position-horizontal-relative"), emu(left), false),
                    down: hold(get("mso-position-vertical"), get("mso-position-vertical-relative"), emu(top), true),
                    wrap: match wrap {
                        Some("topAndBottom") => Wrap::Between,
                        Some("square" | "tight" | "through") => Wrap::Around,
                        _ if behind => Wrap::Under,
                        _ => Wrap::Over,
                    },
                    gaps: [gap("mso-wrap-distance-top", 0.0), gap("mso-wrap-distance-left", 180.0), gap("mso-wrap-distance-bottom", 0.0), gap("mso-wrap-distance-right", 180.0)],
                }
            });
            Stand { area, float }
        };
        if get("rotation").is_some_and(|value| value != "0") {
            self.lost.add(Lost::TRIFLES);
        }
        if kind == "group" {
            let pair = |name: &str, usual: (i64, i64)| attrs.raw(name).and_then(|text| text.split_once(',')).map_or(usual, |(x, y)| (xml::number(x).unwrap_or(usual.0), xml::number(y).unwrap_or(usual.1)));
            let ((x, y), (wide, high)) = (pair("coordorigin", (0, 0)), pair("coordsize", (1000, 1000)));
            let stand = self.scatter(stand);
            let mut found = false;
            let mut reader = Reader::new(inner);
            while let Some(token) = reader.next() {
                let Token::Open { name, attrs, alone } = token else { continue };
                let inner = if alone { "" } else { reader.inner() };
                match local(name) {
                    name @ ("shape" | "rect" | "roundrect" | "group") => found |= self.vml(name, attrs, inner, Some((stand, Area { x, y, wide, high })), style),
                    "line" | "oval" | "polyline" | "arc" | "curve" => self.lost.add(Lost::SHAPES),
                    _ => {}
                }
            }
            return found;
        }
        let size = (stand.area.wide > 0).then(|| (rich::side(stand.area.wide / EMU), rich::side(stand.area.high / EMU)));
        if let Some(image) = find(inner, "imagedata") {
            if ["cropleft", "cropright", "croptop", "cropbottom"].iter().any(|side| image.raw(side).is_some_and(|value| !value.starts_with("0"))) {
                self.lost.add(Lost::TRIFLES);
            }
            return self.place_picture(image.raw("id"), size, stand.float, style);
        }
        let text = part(part(inner, "textbox"), "txbxContent");
        let boxes = attrs.raw("type").is_some_and(|value| value.ends_with("_t202"));
        if kind != "rect" && !boxes {
            self.lost.add(Lost::SHAPES);
            if text.is_empty() {
                return true;
            }
        }
        let no = |name: &str| attrs.raw(name).is_some_and(|value| value == "f" || value == "false");
        let edge = if no("stroked") {
            Edge::NONE
        } else {
            let wide = attrs.raw("strokeweight").and_then(|value| length(value, 1.0 / 635.0)).unwrap_or(15.0);
            Edge { line: Line::Single, wide: ((wide * 0.4) as i64).clamp(2, 96) as u8, color: vml_color(attrs.raw("strokecolor")).unwrap_or(0) }
        };
        let own = find(inner, "textbox");
        let mut pad = [72, 144, 72, 144];
        if let Some(inset) = own.and_then(|attrs| attrs.raw("inset")) {
            for (at, value) in inset.split(',').take(4).enumerate().filter(|(_, value)| !value.trim().is_empty()) {
                pad[[1, 0, 3, 2][at]] = length(value.trim(), 1.0 / 635.0).unwrap_or(0.0) as i32;
            }
        }
        let grows = own.and_then(|attrs| attrs.get("style")).is_some_and(|look| style_of(&look, "mso-fit-shape-to-text").is_some_and(|value| value.starts_with('t')));
        let (width, height) = size.unwrap_or((2880, 1440));
        let fill = if no("filled") { AUTO } else { vml_color(attrs.raw("fillcolor")).unwrap_or(0xFF_FFFF) };
        self.frame(Frame { home: 0, width, height, grows, pad, fill, edge, float: stand.float, tall: 0 }, text, style)
    }
}
/// Повёрнута ли фигура.
fn turned(inner: &str) -> bool {
    seek(inner, "xfrm").is_some_and(|(attrs, _)| attrs.number("rot").unwrap_or(0) != 0)
}
/// Место части группы: её доля от места всей группы.
fn inside(stand: Stand, own: Area, it: Area) -> Stand {
    let across = |value: i64| (value as f64 * stand.area.wide as f64 / own.wide.max(1) as f64) as i64;
    let down = |value: i64| (value as f64 * stand.area.high as f64 / own.high.max(1) as f64) as i64;
    let float = stand.float.map(|mut float| {
        float.across.shift += twips(across(it.x - own.x));
        float.down.shift += twips(down(it.y - own.y));
        float
    });
    // Группа пустого размера — ошибка в файле: берём размеры частей как есть, но видимыми.
    let size = |value: i64, whole: i64| if whole > 0 { value } else { value.max(HALF_INCH) };
    Stand { area: Area { x: 0, y: 0, wide: size(across(it.wide), stand.area.wide), high: size(down(it.high), stand.area.high) }, float }
}
