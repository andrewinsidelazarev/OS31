//! Рисунки поверх листа и надписи RTF: чтение.
//!
//! Новый способ — `{\shp{\*\shpinst …}}`: место названо командами (`\shpleft`), остальное — парами «имя — значение»:
//! `{\sp{\sn fillColor}{\sv 16777215}}`. Внутри — текст надписи (`\shptxt`) или картинка (свойство `pib`). Старый, Word 95 — `{\*\do …}`. Рядом
//! с новым стоит запасной вариант для старых программ, `\shprslt`: он пропускается.
use super::*;
use crate::doc::{Base, Float, Frame, Hold, Home, Wrap};
use crate::table::{Edge, Line};
use alloc::{boxed::Box, sync::Arc};

/// Единиц EMU в твипе: ими меряют толщину линий и поля.
const EMU: i32 = 635;

/// Фигура, пока она читается.
pub(super) struct Shp {
    kind: i32,
    /// Края: слева, сверху, справа, снизу; у части группы — в единицах группы.
    rect: [i32; 4],
    /// Если это группа — её собственные единицы: те же четыре края.
    units: Option<[i32; 4]>,
    base: (Base, Base),
    /// Прижата к краю: 0 — нет, 1–3 — к левому, посередине, к правому.
    side: (i32, i32),
    wrap: i32,
    below: bool,
    fill: Option<u32>,
    edge: Edge,
    lined: bool,
    pad: [i32; 4],
    gaps: [i32; 4],
    grows: bool,
    in_line: bool,
    text: Option<u32>,
    picture: Option<(Arc<Vec<u8>>, u32, u32)>,
    /// Уже поставила в абзац свои части.
    done: bool,
}
impl Shp {
    pub(super) fn new(kind: i32) -> Shp {
        Shp {
            kind,
            rect: [0; 4],
            units: None,
            base: (Base::Text, Base::Text),
            side: (0, 0),
            wrap: 3,
            below: false,
            fill: Some(0xFF_FFFF),
            edge: Edge { line: Line::Single, wide: 6, color: AUTO },
            lined: true,
            pad: [72, 144, 72, 144],
            gaps: [0, 180, 0, 180],
            grows: false,
            in_line: false,
            text: None,
            picture: None,
            done: false,
        }
    }
}

impl Reader<'_> {
    pub(super) fn shape_starts(&mut self, name: &str) {
        self.flush();
        self.settle();
        let mut it = Shp::new(match name {
            "do" => 202,
            _ => 1,
        });
        if name == "shpgrp" {
            it.units = Some([0, 0, 1, 1]);
        }
        self.shapes.push(it);
        (self.now.to, self.now.shp) = (To::Shape, self.now.shp + 1);
    }
    /// Команда внутри фигуры.
    pub(super) fn shape_word(&mut self, name: &str, number: i32) {
        match name {
            "shp" | "shpgrp" if self.shapes.len() < 40 => return self.shape_starts(name),
            "shp" | "shpgrp" | "shprslt" => return self.now.to = To::Skip,
            "shptxt" | "dptxbxtext" => {
                if self.may(4, Lost::SHAPES) {
                    let home = self.story(Home::Frame);
                    if let Some(it) = self.shapes.last_mut() {
                        it.text = Some(home);
                    }
                }
                return;
            }
            "sn" | "sv" => {
                self.name.clear();
                return self.now.to = if name == "sn" { To::PropName } else { To::PropValue };
            }
            "pict" => {
                (self.now.to, self.picture) = (To::Picture, Picture::default());
                return;
            }
            _ => {}
        }
        let number = number.clamp(-FAR, FAR);
        let Some(it) = self.shapes.last_mut() else { return };
        match name {
            "shpleft" | "dpx" => it.rect[0] = number,
            "shptop" | "dpy" => it.rect[1] = number,
            "shpright" => it.rect[2] = number,
            "shpbottom" => it.rect[3] = number,
            "dpxsize" => it.rect[2] = it.rect[0] + number,
            "dpysize" => it.rect[3] = it.rect[1] + number,
            "shpbxpage" | "dobxpage" => it.base.0 = Base::Page,
            "shpbxmargin" | "dobxmargin" => it.base.0 = Base::Margin,
            "shpbxcolumn" | "dobxcolumn" => it.base.0 = Base::Text,
            "shpbypage" | "dobypage" => it.base.1 = Base::Page,
            "shpbymargin" | "dobymargin" => it.base.1 = Base::Margin,
            "shpbypara" | "dobypara" => it.base.1 = Base::Text,
            "shpwr" => it.wrap = number,
            "shpfblwtxt" => it.below = number == 1,
            "dprect" => it.kind = 1,
            "dpellipse" | "dpline" | "dparc" | "dppolyline" | "dpcallout" => it.kind = -1,
            _ => {}
        }
    }
    /// Свойство прочитано целиком.
    pub(super) fn shape_value(&mut self) {
        let (name, value) = (core::mem::take(&mut self.prop), core::mem::take(&mut self.name));
        let number = value.trim().parse::<i64>().unwrap_or(0).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        let color = || (number as u32 & 255) << 16 | number as u32 & 0xFF00 | number as u32 >> 16 & 255; // байты цвета — в обратном порядке
        let emu = |number: i32| (number / EMU).clamp(0, FAR);
        let base = |number: i32, usual: Base| match number {
            0 => Base::Margin,
            1 => Base::Page,
            2 | 3 => Base::Text,
            _ => usual,
        };
        let Some(it) = self.shapes.last_mut() else { return };
        match name.as_str() {
            "shapeType" => it.kind = number,
            "fillColor" => it.fill = it.fill.map(|_| color()),
            "fFilled" if number == 0 => it.fill = None,
            "lineColor" => it.edge.color = color(),
            "fLine" => it.lined = number != 0,
            "lineWidth" => it.edge.wide = ((i64::from(number) * 8 + 6350) / 12_700).clamp(2, 96) as u8,
            "lineStyle" if number > 0 => it.edge.line = Line::Double,
            "lineDashing" => {
                it.edge.line = match number {
                    0 => it.edge.line,
                    2 | 5 => Line::Dotted,
                    _ => Line::Dashed,
                }
            }
            "dxTextLeft" => it.pad[1] = emu(number),
            "dyTextTop" => it.pad[0] = emu(number),
            "dxTextRight" => it.pad[3] = emu(number),
            "dyTextBottom" => it.pad[2] = emu(number),
            "dxWrapDistLeft" => it.gaps[1] = emu(number),
            "dyWrapDistTop" => it.gaps[0] = emu(number),
            "dxWrapDistRight" => it.gaps[3] = emu(number),
            "dyWrapDistBottom" => it.gaps[2] = emu(number),
            "fFitShapeToText" => it.grows = number != 0,
            "fPseudoInline" => it.in_line = number != 0,
            "fBehindDocument" => it.below |= number != 0,
            "posh" => it.side.0 = number,
            "posv" => it.side.1 = number,
            "posrelh" => it.base.0 = base(number, it.base.0),
            "posrelv" => it.base.1 = base(number, it.base.1),
            "relLeft" => it.rect[0] = number,
            "relTop" => it.rect[1] = number,
            "relRight" => it.rect[2] = number,
            "relBottom" => it.rect[3] = number,
            "groupLeft" => it.units.get_or_insert([0, 0, 1, 1])[0] = number,
            "groupTop" => it.units.get_or_insert([0, 0, 1, 1])[1] = number,
            "groupRight" => it.units.get_or_insert([0, 0, 1, 1])[2] = number,
            "groupBottom" => it.units.get_or_insert([0, 0, 1, 1])[3] = number,
            "rotation" if number != 0 => self.lost.add(Lost::TRIFLES),
            _ => {}
        }
    }
    /// Края фигуры на листе: у части группы они посчитаны в единицах группы.
    fn rect(&self, at: usize) -> [i32; 4] {
        let own = self.shapes[at].rect;
        let Some((out, units)) = at.checked_sub(1).and_then(|above| Some((self.rect(above), self.shapes[above].units?))) else { return own };
        let scale = |value: i32, side: usize| {
            let whole = i64::from(units[side + 2]) - i64::from(units[side]);
            let part = (i64::from(value) - i64::from(units[side])) * (i64::from(out[side + 2]) - i64::from(out[side])) / whole.max(1);
            (i64::from(out[side]) + part).clamp(-i64::from(FAR), i64::from(FAR)) as i32
        };
        [scale(own[0], 0), scale(own[1], 1), scale(own[2], 0), scale(own[3], 1)]
    }
    /// Группа фигуры закрылась.
    pub(super) fn shape_ready(&mut self) {
        let Some(at) = self.shapes.len().checked_sub(1) else { return };
        let rect = self.rect(at);
        // Обтекание и начало отсчёта — у самой внешней группы.
        let (base, side, wrap, below, gaps) = (self.shapes[0].base, self.shapes[0].side, self.shapes[0].wrap, self.shapes[0].below, self.shapes[0].gaps);
        let (outer, page) = (self.rect(0), self.build.doc.page);
        let Some(it) = self.shapes.pop() else { return };
        if let Some(above) = self.shapes.last_mut() {
            above.done = true;
        }
        if it.units.is_some() {
            if !it.done {
                self.lost.add(Lost::SHAPES);
            }
            return;
        }
        let hold = |base: Base, side: i32, near: i32, (from, to): (i32, i32), (whole, text): (u32, u32)| {
            let side = (1..=3).contains(&side).then(|| side - 2);
            if at == 0 || side.is_none() {
                // У прижатой к краю отступ ничего не значит.
                return Hold { base, shift: if side.is_some() { 0 } else { near }, side: side.map(|side| side as i8) };
            }
            // Прижата вся группа, а её часть стоит от края группы на своём месте.
            let room = if base == Base::Page { whole } else { text } as i32;
            Hold { base, shift: (room - (to - from)) * (side.unwrap_or(0) + 1) / 2 + near - from, side: None }
        };
        let text = (page.width.saturating_sub(page.left + page.right), page.height.saturating_sub(page.top + page.bottom));
        let float = (!it.in_line).then(|| Float {
            across: hold(base.0, side.0, rect[0], (outer[0], outer[2]), (page.width, text.0)),
            down: hold(base.1, if base.1 == Base::Text { 0 } else { side.1 }, rect[1], (outer[1], outer[3]), (page.height, text.1)),
            wrap: match wrap {
                1 => Wrap::Between,
                2 | 4 | 5 => Wrap::Around,
                _ if below => Wrap::Under,
                _ => Wrap::Over,
            },
            gaps,
        });
        let size = |from: usize| rich::side(i64::from(rect[from + 2]) - i64::from(rect[from]));
        if self.now.hidden {
            return;
        }
        if let Some((data, width, height)) = it.picture {
            if it.text.is_some() {
                self.lost.add(Lost::SHAPES); // текст поверх картинки
            }
            let (width, height) = if rect[2] > rect[0] { (size(0), size(1)) } else { (width, height) };
            return self.put(Object::Picture { data, width, height, float: float.map(Box::new) }, self.now.look);
        }
        if !matches!(it.kind, 1 | 202) {
            self.lost.add(Lost::SHAPES);
            if it.text.is_none() {
                return;
            }
        }
        let home = match it.text {
            Some(home) => home,
            None => {
                // Прямоугольник без текста: внутри него — один пустой абзац.
                let home = self.build.place(Home::Frame);
                self.build.enter(home);
                self.build.leave();
                home
            }
        };
        let edge = if it.lined { it.edge } else { Edge::NONE };
        let frame = Frame { home, width: size(0), height: size(1), grows: it.grows, pad: it.pad, fill: it.fill.unwrap_or(AUTO), edge, float, tall: 0 };
        self.put(Object::Frame(Box::new(frame)), self.now.look);
    }
    /// Картинка внутри фигуры.
    pub(super) fn shape_picture(&mut self, data: Vec<u8>, width: u32, height: u32) {
        if let Some(it) = self.shapes.last_mut() {
            it.picture = Some((data.into(), width, height));
        }
    }
}
