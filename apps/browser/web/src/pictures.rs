//! Картинки страницы: какую из предложенных взять, что уже пришло и какого оно размера.
//!
//! Размер картинки написан в первых байтах файла, и раскладке этого довольно. Распаковывается она позже и только если её видно:
//! распакованная занимает памяти в десятки раз больше, чем файл.
use crate::{
    bind::leading_int,
    css::value::{Unit, Val},
    dom::{Dom, Id, Space},
    layout::{Natural, build::Facts},
    names::n,
    net::{Purpose, Request},
    url::Url,
    world::{World, Task},
};
use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// Адрес известен, но просить рано: картинка далеко от окна.
    Idle,
    Waiting,
    Ready,
    Broken,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Png,
    Jpeg,
    Gif,
    WebP,
    Bmp,
    Svg,
}
/// Запись в каталоге HTML-копии. Данные не проходят через очередь ответов.
pub type ReadSection = Arc<dyn Fn() -> Option<Vec<u8>> + Send + Sync>;
pub struct Raster {
    pub format: Format,
    pub natural: Natural,
    pub read: ReadSection,
}
/// Где файл картинки. Чтобы нарисовать её другого размера, файл понадобится снова, но если программа хранит его на диске, память он не занимает.
#[derive(Clone)]
pub enum File {
    Here(Arc<Vec<u8>>),
    /// На диске, под этим номером: см. `Answer::kept`.
    Kept(u64),
    /// Временный файл вкладки. Не смешивать с обычным HTTP-кэшем.
    Section(ReadSection),
}
impl File {
    /// Байты, если они в памяти.
    pub fn bytes(&self) -> &[u8] {
        match self {
            File::Here(bytes) => bytes,
            File::Kept(_) | File::Section(_) => &[],
        }
    }
}
pub(crate) struct Decode {
    pub id: Id,
    pub number: u32,
    pub good: js::value::Value,
    pub bad: js::value::Value,
}
pub struct Picture {
    // Уникален для содержимого файла. Повторная распаковка того же
    // файла при освобождении JS не является сменой источника.
    pub(crate) revision: u32,
    pub url: Url,
    /// Адрес одной строкой: по нему картинку ищут.
    key: Box<str>,
    pub state: State,
    pub format: Format,
    pub size: (f32, f32),
    pub natural: Natural,
    /// Файл, как он пришёл.
    pub file: File,
    /// Кому сообщить, что она пришла.
    pub users: Vec<Id>,
}
impl Picture {
    fn ready(&mut self, format: Format, natural: Natural, file: File) {
        self.revision=self.revision.wrapping_add(1);
        self.state = State::Ready;
        self.format = format;
        self.natural = natural;
        // У рисунка из линий своего размера может не быть. Тогда он — наибольший, какой поместится в 300×150 с его соотношением сторон.
        self.size = match (natural.width, natural.height, natural.ratio) {
            (Some(wide), None, Some(ratio)) => (wide, wide / ratio),
            (None, Some(high), Some(ratio)) => (high * ratio, high),
            (None, None, Some(ratio)) => (ratio.min(2.0) * 150.0, 300.0 / ratio.max(2.0)),
            (wide, high, _) => (wide.unwrap_or(300.0), high.unwrap_or(150.0)),
        };
        self.file = file;
    }
}
pub type Catalogue = Box<dyn Fn(&str) -> Option<Raster>>;
#[derive(Default)]
pub struct Pictures {
    pub list: Vec<Picture>,
    /// Каталог подключается до первого шага парсера снимка. Никакого ввода-вывода в find.
    pub catalogue: Option<Catalogue>,
}
impl Pictures {
    /// Номер картинки с таким адресом, считая с единицы.
    fn find(&mut self, url: Url) -> u32 {
        let text = url.text();
        if let Some(number) = self.known(&text) {
            return number;
        }
        let mut picture = Picture { revision:0, url, key: text.into(), state: State::Idle, format: Format::Png, size: (0.0, 0.0), natural: Natural::default(), file: File::Here(Arc::default()), users: Vec::new() };
        if let Some(raster) = self.catalogue.as_ref().and_then(|lookup| lookup(&picture.key)) {
            picture.ready(raster.format, raster.natural, File::Section(raster.read));
        }
        self.list.push(picture);
        self.list.len() as u32
    }
    /// Номер картинки, если о ней уже слышали.
    pub fn known(&self, url: &str) -> Option<u32> {
        self.list.iter().position(|one| *one.key == *url).map(|at| at as u32 + 1)
    }
    pub fn get(&self, number: u32) -> Option<&Picture> {
        self.list.get((number as usize).wrapping_sub(1))
    }
}
/// Число и буква после него: `640w`, `2x`.
fn candidates(text: &str) -> Vec<(&str, f32, bool)> {
    let mut list = Vec::new();
    let mut rest = text.trim_start_matches([' ', '\n', '\t', '\r', ',']);
    while !rest.is_empty() {
        let end = rest.find(|letter: char| letter.is_ascii_whitespace()).unwrap_or(rest.len());
        let (mut url, mut after) = rest.split_at(end);
        let mut about = "";
        if url.ends_with(',') {
            url = url.trim_end_matches(',');
        } else {
            let end = after.find(',').unwrap_or(after.len());
            (about, after) = after.split_at(end);
        }
        let about = about.trim();
        let number = about.get(..about.len().saturating_sub(1)).and_then(|text| text.parse::<f32>().ok()).unwrap_or(1.0);
        list.push((url, number, about.ends_with('w')));
        rest = after.trim_start_matches([' ', '\n', '\t', '\r', ',']);
    }
    list
}
impl World {
    /// Лучшая из предложенных: не меньше, чем нужно, но и не больше.
    fn best_of(&self, text: &str, sizes: Option<&str>) -> Option<String> {
        let list = candidates(text);
        let mut wide = self.view.width;
        for part in sizes.unwrap_or("").split(',') {
            let part = part.trim();
            let (rule, size) = match part.rfind(')') {
                Some(at) if part.starts_with('(') && at + 1 < part.len() => (&part[..=at], &part[at + 1..]),
                _ => ("", part),
            };
            if rule.is_empty() || crate::css::sheet::media(rule, &self.view) {
                let items = crate::css::value::parse(size.trim()).unwrap_or_default();
                match items.first() {
                    Some(Val::Dim(number, Unit::Px)) => wide = *number,
                    Some(Val::Dim(number, Unit::Vw)) => wide = self.view.width * number / 100.0,
                    Some(Val::Dim(number, Unit::Vh)) => wide = self.view.height * number / 100.0,
                    _ => {}
                }
                break;
            }
        }
        let score = |one: &(&str, f32, bool)| if one.2 { one.1 / wide } else { one.1 };
        let enough = list.iter().filter(|one| score(one) >= 0.99).min_by(|a, b| score(a).total_cmp(&score(b)));
        enough.or_else(|| list.iter().max_by(|a, b| score(a).total_cmp(&score(b)))).map(|one| one.0.into())
    }
    pub fn picture_url(&self, id: Id) -> String {
        let dom = &self.dom;
        let up = dom[id].parent;
        let full = |text: &str| self.full_url(text).map_or(String::new(), |url| url.text());
        if dom[up].is(n::picture) {
            for source in dom.children(up).take_while(|child| *child != id).filter(|child| dom[*child].is(n::source)) {
                let node = &dom[source];
                let kind = node.attr(n::r#type).unwrap_or("").to_ascii_lowercase();
                let good = kind.is_empty() || matches!(&*kind, "image/webp" | "image/png" | "image/jpeg" | "image/gif" | "image/bmp" | "image/svg+xml");
                if good
                    && node.attr(n::media).is_none_or(|text| crate::css::sheet::media(text, &self.view))
                    && let Some(best) = node.attr(n::srcset).and_then(|text| self.best_of(text, node.attr(n::sizes)))
                {
                    return full(&best);
                }
            }
        }
        if let Some(best) = dom[id].attr(n::srcset).and_then(|text| self.best_of(text, dom[id].attr(n::sizes))) {
            return full(&best);
        }
        dom[id].attr(n::src).filter(|url| !url.trim().is_empty()).map_or(String::new(), full)
    }
    /// В отличие от complete и события load, decode() ждёт готовых точек.
    /// Для явной просьбы не требуется, чтобы картинка уже была в окне.
    pub(crate) fn decode_image(&mut self, id: Id, good: js::value::Value, bad: js::value::Value) {
        let number = self.dom[id].extra.as_ref().map_or(0, |extra| extra.image);
        if number == 0 {
            self.tasks.push_back(Task::Call(bad));
            return;
        }
        self.ask_picture(number);
        self.decoding.push(Decode { id, number, good, bad });
    }
    pub(crate) fn settle_images(&mut self) {
        self.decoding.retain(|pending| {
            let Some(ok) = self.stock.decode(&self.pictures, pending.number, &mut self.layout.fonts) else { return true };
            self.tasks.push_back(Task::Call(if ok { pending.good } else { pending.bad }));
            false
        });
    }
    /// У `<img>` появился или поменялся адрес.
    pub fn load_picture(&mut self, id: Id) {
        let url = self.picture_url(id);
        let old = self.dom[id].extra.as_ref().map_or(0, |extra| extra.image);
        let number = match Url::parse(&url, None) {
            Some(url) if !url.text().is_empty() && !self.dom[id].attr(n::src).unwrap_or(&url.text()).is_empty() => self.pictures.find(url),
            _ => 0,
        };
        if number == 0 && old == 0 {
            return;
        }
        self.dom.extra(id).image = number;
        self.dom.reshape(id);
        self.dom.changes += 1;
        if old != 0 && old != number {
            // Отменяем только старую просьбу данного узла. Другие img с тем же
            // адресом по-прежнему могут ждать тот же ответ декодера.
            self.decoding.retain(|pending| {
                if pending.id != id { return true }
                self.tasks.push_back(Task::Call(pending.bad));
                false
            });
            self.pictures.list[old as usize - 1].users.retain(|user| *user != id);
        }
        if number == 0 {
            return;
        }
        let picture = &mut self.pictures.list[number as usize - 1];
        match picture.state {
            State::Ready => self.tasks.push_back(crate::world::Task::Fire(id, "load")),
            State::Broken => self.tasks.push_back(crate::world::Task::Fire(id, "error")),
            _ => {
                if !picture.users.contains(&id) {
                    picture.users.push(id);
                }
                // `loading="lazy"`: просить, когда картинка подойдёт к окну.
                if !self.dom[id].attr(n::loading).is_some_and(|text| text.eq_ignore_ascii_case("lazy")) {
                    self.ask_picture(number);
                }
            }
        }
    }
    /// Номер картинки для фона: `background-image: url(…)`.
    pub fn picture_for(&mut self, url: &str) -> u32 {
        match Url::parse(url, None) {
            Some(url) => self.pictures.find(url),
            None => 0,
        }
    }
    pub fn ask_picture(&mut self, number: u32) {
        let Some(picture) = self.pictures.list.get_mut((number as usize).wrapping_sub(1)) else { return };
        if picture.state == State::Idle {
            picture.state = State::Waiting;
            let request = Request::new(self.pictures.list[number as usize - 1].url.clone(), Purpose::Picture(number));
            self.send(request);
        }
    }
    /// Картинки у самого окна пора просить, даже если они «ленивые».
    pub fn wake_pictures(&mut self) {
        for at in 0..self.pictures.list.len() {
            if self.pictures.list[at].state != State::Idle {
                continue;
            }
            let users = self.pictures.list[at].users.clone();
            let near = users.iter().any(|id| {
                let rect = self.layout.rects(&self.dom, *id).first().copied();
                rect.is_some_and(|[x, y, w, h]| x < self.view.width * 1.5 && x + w > -self.view.width * 0.5 && y < self.view.height * 2.0 && y + h > -self.view.height)
            });
            if near {
                self.ask_picture(at as u32 + 1);
            }
        }
    }
    /// Картинка пришла (или не пришла).
    pub fn picture_arrived(&mut self, number: u32, body: Option<Vec<u8>>, kept: u64) {
        let Some(picture) = self.pictures.list.get_mut((number as usize).wrapping_sub(1)) else { return };
        if let Some((format, natural)) = body.as_ref().and_then(|bytes| about(bytes)) {
            // Чертёж SVG рисуем сами и сразу, поэтому он всегда под рукой.
            let file = if kept != 0 && format != Format::Svg { File::Kept(kept) } else { File::Here(Arc::new(body.unwrap_or_default())) };
            picture.ready(format, natural, file);
        } else {
            picture.state = State::Broken;
        }
        let event = if picture.state == State::Ready { "load" } else { "error" };
        for id in core::mem::take(&mut picture.users) {
            if self.dom.nodes.get(id as usize).is_some_and(|node| node.is(n::img)) {
                self.dom.reshape(id);
                self.tasks.push_back(crate::world::Task::Fire(id, event));
            }
        }
        self.redraw = true;
    }
    pub fn picture_size(&self, id: Id) -> (f32, f32) {
        self.pictures.get(self.dom[id].extra.as_ref().map_or(0, |extra| extra.image)).map_or((0.0, 0.0), |picture| picture.size)
    }
    pub fn picture_ready(&self, id: Id) -> bool {
        self.pictures.get(self.dom[id].extra.as_ref().map_or(0, |extra| extra.image)).is_none_or(|picture| matches!(picture.state, State::Ready | State::Broken))
    }
    /// Держат ли картинки событие `load` всей страницы.
    pub fn pictures_wait(&self) -> bool {
        self.pictures.list.iter().any(|picture| picture.state == State::Waiting)
    }
}
impl Facts for Pictures {
    fn natural(&self, dom: &Dom, id: Id) -> Natural {
        let node = &dom[id];
        let number = |name| node.attr(name).and_then(leading_int).filter(|number| *number >= 0).map(|number| number as f32);
        if node.space == Space::Svg {
            return svg_size(node.attr(n::width), node.attr(n::height), node.attr(n::view_box));
        }
        match node.tag {
            n::img | n::input => {
                let picture = self.get(node.extra.as_ref().map_or(0, |extra| extra.image)).filter(|picture| picture.state == State::Ready);
                match picture {
                    Some(picture) => picture.natural,
                    None => {
                        // Картинки ещё нет, но пропорции могли написать в атрибутах: страница не будет прыгать.
                        let ratio = number(n::width).zip(number(n::height)).filter(|size| size.1 > 0.0 && size.0 > 0.0).map(|size| size.0 / size.1);
                        Natural { width: Some(0.0), height: if ratio.is_some() { None } else { Some(0.0) }, ratio, base: None }
                    }
                }
            }
            _ => {
                let size = (number(n::width).unwrap_or(300.0), number(n::height).unwrap_or(150.0));
                let ratio = matches!(node.tag, n::canvas | n::video).then_some(size.0 / size.1.max(1.0));
                Natural { width: Some(size.0), height: Some(size.1), ratio, base: None }
            }
        }
    }
}
/// Размер из атрибутов `<svg width="24" viewBox="0 0 24 24">`.
fn svg_size(width: Option<&str>, height: Option<&str>, area: Option<&str>) -> Natural {
    let size = |text: Option<&str>| {
        let text = text?.trim();
        let end = text.find(|letter: char| !letter.is_ascii_digit() && letter != '.').unwrap_or(text.len());
        let number = text[..end].parse::<f32>().ok()?;
        match &text[end..] {
            "" | "px" => Some(number),
            "pt" => Some(number * 4.0 / 3.0),
            "em" => Some(number * 16.0),
            "mm" => Some(number * 96.0 / 25.4),
            "cm" => Some(number * 96.0 / 2.54),
            "in" => Some(number * 96.0),
            _ => None,
        }
    };
    let (width, height) = (size(width), size(height));
    let area: Vec<f32> = area.unwrap_or("").split([' ', ',', '\n', '\t']).filter(|part| !part.is_empty()).filter_map(|part| part.parse().ok()).collect();
    let ratio = match (&area[..], width, height) {
        ([_, _, wide, tall], ..) if *wide > 0.0 && *tall > 0.0 => Some(wide / tall),
        (_, Some(wide), Some(tall)) if tall > 0.0 && wide > 0.0 => Some(wide / tall),
        _ => None,
    };
    Natural { width, height, ratio, base: None }
}
/// Что это за файл и какого размера картинка внутри.
pub fn about(file: &[u8]) -> Option<(Format, Natural)> {
    let big = |at: usize| file.get(at..at + 4).map(|bytes| u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]));
    let two = |at: usize| file.get(at..at + 2).map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]) as u32);
    let low = |at: usize| file.get(at..at + 2).map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]) as u32);
    let done = |format: Format, w: u32, h: u32| {
        (w > 0 && h > 0 && w < 65536 && h < 65536).then(|| (format, Natural { width: Some(w as f32), height: Some(h as f32), ratio: Some(w as f32 / h as f32), base: None }))
    };
    if file.starts_with(b"\x89PNG\r\n\x1A\n") {
        return done(Format::Png, big(16)?, big(20)?);
    }
    if file.starts_with(b"GIF8") {
        return done(Format::Gif, low(6)?, low(8)?);
    }
    if file.starts_with(b"BM") {
        return done(Format::Bmp, low(18)?, (low(22)? as i16).unsigned_abs() as u32);
    }
    if file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WEBP") {
        return match file.get(12..16)? {
            b"VP8 " => done(Format::WebP, low(26)? & 0x3FFF, low(28)? & 0x3FFF),
            b"VP8L" => {
                let bits = low(21)? | low(23)? << 16;
                done(Format::WebP, (bits & 0x3FFF) + 1, (bits >> 14 & 0x3FFF) + 1)
            }
            _ => done(Format::WebP, (low(24)? | (*file.get(26)? as u32) << 16) + 1, (low(27)? | (*file.get(29)? as u32) << 16) + 1),
        };
    }
    if file.starts_with(&[0xFF, 0xD8]) {
        // JPEG состоит из кусков; размер — в том, что начинается с FFC0…FFCF.
        let mut at = 2;
        while let (Some(mark), Some(size)) = (two(at), two(at + 2)) {
            if mark >> 8 != 0xFF {
                at += 1;
                continue;
            }
            if matches!(mark, 0xFFC0..=0xFFCF) && !matches!(mark, 0xFFC4 | 0xFFC8 | 0xFFCC) {
                return done(Format::Jpeg, two(at + 7)?, two(at + 5)?);
            }
            at += if mark == 0xFFFF { 1 } else { 2 + size as usize };
        }
        return None;
    }
    // SVG — текст: ищем открывающую метку и её атрибуты.
    let head = core::str::from_utf8(&file[..file.len().min(4096)]).or_else(|error| core::str::from_utf8(&file[..error.valid_up_to()])).ok()?;
    let from = head.find("<svg")?;
    let tag = &head[from..from + head[from..].find('>').unwrap_or(head.len() - from)];
    let attr = |name: &str| {
        let at = tag.match_indices(name).find(|(at, _)| tag[..*at].ends_with([' ', '\n', '\t', '\r']) && tag[at + name.len()..].trim_start().starts_with('='))?.0;
        let rest = tag[at + name.len()..].trim_start().strip_prefix('=')?.trim_start();
        let quote = rest.chars().next().filter(|quote| matches!(quote, '"' | '\''))?;
        rest[1..].split(quote).next()
    };
    Some((Format::Svg, svg_size(attr("width"), attr("height"), attr("viewBox"))))
}

/// Конец первого полного изображения в GIF, включая нулевой блок. Байт 0x3b внутри
/// палитры или сжатых данных не завершает файл. Незавершённый вход можно дополнить.
pub fn gif_frame(bytes: &[u8]) -> Option<usize> {
    if !matches!(bytes.get(..6)?, b"GIF87a" | b"GIF89a") { return None }
    let palette = |flags: u8| if flags & 128 == 0 { 0 } else { 6usize << (flags & 7) };
    let mut at = 13 + palette(*bytes.get(10)?);
    loop {
        let image = match *bytes.get(at)? {
            0x21 => { at += 2; false } // Расширение, затем блоки произвольной длины.
            0x2c => {
                at += 10 + palette(*bytes.get(at + 9)?) + 1; // описание, местная палитра, разрядность LZW
                true
            }
            _ => return None,
        };
        loop {
            let count = *bytes.get(at)? as usize;
            at += 1;
            if count == 0 { break }
            at += count;
        }
        if image { return Some(at) }
    }
}

#[cfg(test)]
mod gif_tests {
    #[test]
    fn only_a_complete_first_frame() {
        let data = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff\x21\xf9\x04\0\0\0\0\0\x2c\0\0\0\0\x01\0\x01\0\x80\x3b\0\0\xff\xff\xff\x02\x02\x44\x01\0";
        for end in 0..data.len() {
            assert_eq!(super::gif_frame(&data[..end]), None);
        }
        assert_eq!(super::gif_frame(data), Some(data.len()));
        let mut more = data.to_vec();
        more.extend_from_slice(b"\x21\xfe\x01\x3b\0\x3b");
        assert_eq!(super::gif_frame(&more), Some(data.len()));
        assert_eq!(super::gif_frame(b"not a GIF"), None);
    }
}
