//! Стекло: на нём встречаются страница и то, что лежит поверх неё, — глобус, кнопки, строка адреса, плашки.
//!
//! ЗАЧЕМ ОНО. Страница рисует себя сама, плитками, и в любой миг: догрузилась картинка, мигнул курсор. Поверх в это время едет панель. Рисуй
//! каждый сам по себе — страница затирала бы кнопки, кнопки оставляли бы следы на странице, и всё это мигало бы. Поэтому на экран выводит только
//! стекло: кусок страницы и то, что над ним, уходят одним вызовом, и человек видит их сразу вместе.
//!
//! ПОЛОСА. Панель ездит по верхним `STRIP` точкам. Точки страницы под ней стекло помнит — иначе полупрозрачный глобус и уезжающие кнопки не на чем
//! было бы рисовать, пока страница занята своими делами. Под плашками точки не помним: плашка непрозрачная, а когда она уходит, это место заново
//! рисует страница.
use os::{
    alloc::{vec, vec::Vec},
    abi::SCREEN_STEPS,
    screen::{Rect, Screen, Steps},
};

/// Высота полосы: два ряда плиток страницы.
pub const STRIP: i32 = 48;

/// Рисунок одного цвета: у каждой точки четыре бита непрозрачности, старшая половина байта — левая точка.
#[derive(Clone, Copy)]
pub struct Mask {
    pub data: &'static [u8],
    pub width: i32,
    pub height: i32,
}
impl Mask {
    /// Непрозрачность точки, от 0 до 255.
    fn at(&self, x: i32, y: i32) -> u32 {
        let both = self.data[(y * (self.width / 2) + x / 2) as usize];
        u32::from(if x % 2 == 0 { both >> 4 } else { both & 15 }) * 17
    }
}
/// Что стекло рисует на полосе само, точка за точкой.
#[derive(Clone, Copy)]
pub enum Paint {
    /// Прямоугольник с круглыми углами. Непрозрачность — от 0 до 255.
    Plate { at: Rect, radius: i32, color: u32, part: u32 },
    Mask { mask: Mask, x: i32, y: i32, color: u32, part: u32 },
    Globe(Globe),
}
/// Глобус: круг радиусом 20 и на нём карта 32 × 32.
#[derive(Clone, Copy)]
pub struct Globe {
    pub map: Mask,
    /// Середина круга.
    pub x: i32,
    pub y: i32,
    pub disk: u32,
    pub land: u32,
    pub part: u32,
    /// Круг и карта просвечивают вместе, как одна картинка, а не каждый сам по себе; и край у круга — цвета карты.
    pub whole: bool,
    pub rim: bool,
}
/// То, что лежит на полосе.
#[derive(Default)]
pub struct Cover {
    /// Вне этого места полоса — просто страница.
    pub area: Rect,
    pub paints: Vec<Paint>,
    /// Слова и курсор строки адреса: их рисует служба экрана поверх точек, но только внутри `room`.
    pub steps: Steps,
    pub room: Rect,
}
/// Непрозрачная плашка поверх страницы.
struct Plate {
    number: u32,
    at: Rect,
    steps: Steps,
}
// В сохранённых 48 строках под кнопками обычно преобладает фон.
// Ровный участок хранит один RGB565, прочий — все точки без потерь.
// В худшем случае (фото) к 120 КиБ добавляется одна запись на 64 точки.
const SPAN: usize = 64;
struct Run {
    color: u16,
    pixels: Vec<u16>,
}
impl Run {
    fn write(&mut self, start: usize, n: usize, part: &[u16]) {
        if start == 0 && part.len() == n && part.iter().all(|v| *v == part[0]) {
            self.color = part[0];
            self.pixels = Vec::new();
        } else {
            if self.pixels.is_empty() {
                if part.iter().all(|v| *v == self.color) { return }
                self.pixels = vec![self.color; n];
            }
            self.pixels[start..start+part.len()].copy_from_slice(part);
            if start+part.len() == n && self.pixels.iter().all(|v| *v == part[0]) {
                self.color = part[0];
                self.pixels = Vec::new();
            }
        }
    }
}
pub struct Glass {
    pub screen: Screen,
    pub window: u32,
    pub revision: core::cell::Cell<u32>,
    header_key: core::cell::Cell<u32>,
    badge: bool,
    pub size: (i32, i32),
    under: Vec<Run>,
    cover: Cover,
    plates: Vec<Plate>,
    // Только внутри одного кадра с успешным COPY. Ограничение всего пакета — один вызов SCREEN_DRAW.
    batch: Option<Steps>,
    pointer: u32,
}
fn split(color: u32) -> [u32; 3] {
    [color >> 16 & 255, color >> 8 & 255, color & 255]
}
/// Цвет точкой экрана: RGB565.
fn small(color: u32) -> u16 {
    let [r, g, b] = split(color);
    ((r >> 3) << 11 | (g >> 2) << 5 | b >> 3) as u16
}
/// Положить цвет на точку. `part` — от 0 до 255.
#[inline]
fn mix(dot: u16, color: [u32; 3], part: u32) -> u16 {
    let part = part + (part >> 7); // 0…256: делить на 256 быстрее, чем на 255
    let own = [(dot >> 11) as u32 * 527 + 23 >> 6, (dot >> 5 & 63) as u32 * 259 + 33 >> 6, (dot & 31) as u32 * 527 + 23 >> 6];
    let one = |at: usize| own[at] * (256 - part) + color[at] * part >> 8;
    ((one(0) >> 3) << 11 | (one(1) >> 2) << 5 | one(2) >> 3) as u16
}
impl Glass {
    pub fn new(screen: Screen) -> Glass {
        Glass { screen, revision: Default::default(), header_key: Default::default(), badge: false, window: 0, size: (0, 0), under: Vec::new(), cover: Cover::default(), plates: Vec::new(), batch: None, pointer: u32::MAX }
    }
    /// Появилось новое окно.
    pub fn window(&mut self, window: u32, size: (i32, i32), ground: u32) {
        (self.window, self.size, self.pointer) = (window, size, u32::MAX);
        self.under = (0..(size.0 as usize).div_ceil(SPAN) * STRIP as usize)
            .map(|_| Run { color: small(ground), pixels: Vec::new() }).collect();
        self.batch = None;
        self.plates.clear();
        self.header_key.set(0);
        self.badge = false;
    }
    /// Нарисовать своё, минуя страницу: пока её нет.
    pub fn draw(&self, steps: &Steps) {
        if self.window != 0 {
            self.header_key.set(0);
            self.revision.set(self.revision.get().wrapping_add(1));
            let _ = self.screen.draw(self.window, steps);
        }
    }
    pub fn pointer(&mut self, shape: u32) {
        if self.window != 0 && self.pointer != shape {
            self.pointer = shape;
            let _ = self.screen.pointer(self.window, shape);
        }
    }

    // ---- Страница ----

    // Плашки и полоса с глобусом живут отдельно от документа. Ни одна строка
    // с ними не должна попасть в источник или назначение COPY.
    pub fn page_end(&self) -> i32 {
        self.plates.iter().map(|p| p.at.y).min().unwrap_or(self.size.1).clamp(0, self.size.1)
    }
    pub fn can_pan(&self) -> bool {
        let pinned = self.badge && self.header_key.get()!=0 && self.plates.len()==1 && self.plates[0].number==crate::NOTE;
        self.window != 0 && self.size == (1280,720) && (self.plates.is_empty() || pinned)
            && self.cover.area.w <= 64 && self.batch.is_none()
    }
    fn read_strip(&self, y: usize, x: usize, count: usize, out: &mut Vec<u16>) {
        let row = y*(self.size.0 as usize).div_ceil(SPAN);
        let mut at = x;
        while at < x+count {
            let item = &self.under[row+at/SPAN];
            let start = at%SPAN;
            let len = (SPAN-start).min(x+count-at);
            if item.pixels.is_empty() {
                out.resize(out.len()+len,item.color);
            } else {
                out.extend_from_slice(&item.pixels[start..start+len]);
            }
            at += len;
        }
    }
    pub fn move_pan(&self, key:u32, row:u32, frames:u32, rail:Option<[u16;5]>) -> os::Result<u32> {
        if let Some(data) = rail {
            match self.screen.pan(self.window,key,row,frames,&data) {
                // На старом экране команда с полосой не меняет ни одной строки.
                Err(os::Error::BAD_VALUE) => (),
                result => return result,
            }
        }
        self.screen.pan(self.window,key,row,frames,&[])
    }
    pub fn begin_pan(&self, lead: i32, top: i32) -> os::Result<u32> {
        self.begin_regions(lead,top,&[])
    }
    pub fn begin_regions(&self, lead: i32, top: i32, regions:&[u16]) -> os::Result<u32> {
        if !self.plates.is_empty() { return Err(os::Error::BUSY) }
        // Старый screen отклоняет ненулевую область. Остаётся SCREEN_SCROLL.
        let range = if top == 0 { 0 } else { (top as u32)<<16 | 720 };
        let mode = if regions.is_empty() { range } else { u32::MAX };
        let key = self.screen.pan(self.window,0,lead as u32,mode,regions)?;
        self.header_key.set(if top>=STRIP && regions.is_empty() { key } else { 0 });
        if top != 0 { return Ok(key) }
        // Лента содержит только документ, без плавающей кнопки.
        let mut pixels = Vec::with_capacity(1280*8);
        for y in (0..STRIP as usize).step_by(8) {
            pixels.clear();
            for row in y..y+8 { self.read_strip(row,0,1280,&mut pixels) }
            self.screen.pan(self.window,key,lead as u32+y as u32,0,&pixels)?;
        }
        Ok(key)
    }
    pub fn scroll(&mut self, from: i32, to: i32, lines: i32, collect: bool) -> bool {
        let shifted = self.window != 0 && from.min(to) >= STRIP && from.max(to) + lines <= self.page_end()
            && self.screen.scroll(self.window, from as u32, to as u32, lines as u32).is_ok();
        if shifted && collect && self.plates.is_empty() {
            self.batch = Some(Steps::new());
        }
        shifted
    }

    /// Отдать остаток до смены плашки или завершения кадра. Буфер после кадра не удерживаем.
    pub fn finish_page(&mut self) {
        if let Some(steps) = self.batch.take() && steps.size() != 0 {
            self.draw(&steps);
        }
    }


    fn remember(&mut self, at: Rect, dots: &[u16]) {
        let row = at.w as usize;
        for (line, part) in dots.chunks_exact(row).enumerate().take((STRIP - at.y).clamp(0, at.h) as usize) {
            let width = self.size.0 as usize;
            let from = (at.y as usize+line)*width.div_ceil(SPAN);
            let mut off = 0;
            while off < row {
                let x = at.x as usize + off;
                let len = (SPAN-x%SPAN).min(row-off);
                let n = SPAN.min(width-x/SPAN*SPAN);
                self.under[from+x/SPAN].write(x%SPAN,n,&part[off..off+len]);
                off += len;
            }
        }
    }

    /// Изменение содержимого при живой ленте с неподвижной шапкой.
    /// В движении сюда не заходим. Ревизия и номер строки защищают
    /// от смены окна либо прокрутки между подготовкой и передачей.
    pub fn patch(&mut self, key: u32, revision: u32, row: i32, [l,t,r,b]: [i32;4], dots: &[u16]) -> bool {
        if !self.can_pan() || self.revision.get() != revision || !(0..=720).contains(&row)
            || l < 0 || t < 0 || r > 1280 || b > 720 || l >= r || t >= b || (l | r) & 1 != 0
            || dots.len() != ((r-l)*(b-t)) as usize { return false }
        let at = Rect::new(l,t,r-l,b-t);
        let mut composed;
        let pixels = if t < STRIP && at.touches(&self.cover.area) {
            if self.cover.steps.size() != 0 { return false }
            composed = Vec::new();
            if composed.try_reserve_exact(dots.len()).is_err() { return false }
            composed.extend_from_slice(dots);
            self.overlay(&mut composed,at);
            &composed
        } else { dots };
        let pos = (row as u32)<<16 | t as u32;
        let patch = 0x8000_0000 | (l as u32)<<16 | at.w as u32;
        if self.screen.pan(self.window,key,pos,patch,pixels) != Ok(key) { return false }
        if t < STRIP { self.remember(at, dots) }
        true
    }

    /// Готовый кусок страницы: место (левый, верхний, правый, нижний края) и точки.
    pub fn page(&mut self, area: [i32; 4], dots: &[u16]) {
        let at = Rect::new(area[0], area[1], area[2] - area[0], area[3] - area[1]);
        if self.window == 0 || at.right() > self.size.0 || at.bottom() > self.size.1 {
            return;
        }
        self.remember(at, dots);
        if at.y < STRIP && at.touches(&self.cover.area) {
            // Полосу показываем из запаса: в ней кусок уже лежит.
            return self.strip(at);
        }
        // Панель печатается сразу. Для остальных прямоугольников очередной вызов
        // экрана нужен только когда они вместе не помещаются в один пакет.
        let row = at.w as usize;
        let mut collect = at.y >= STRIP && self.batch.is_some();
        let mut steps = if collect { self.batch.take().unwrap() } else { Steps::new() };
        if steps.size() + Steps::dots(at) > SCREEN_STEPS as usize && steps.size() != 0 {
            self.draw(&steps);
            steps.clear();
        }
        if collect && steps.0.capacity() == 0 && steps.0.try_reserve_exact(SCREEN_STEPS as usize).is_err() {
            // Места на пакет нет. Небольшой прямоугольник всё ещё можно отдать отдельно.
            collect = false;
        }
        steps.make_rows(at, |line, out| {
            let from = line as usize * row;
            // SAFETY: точки — простые числа; у этой платы и у ПК младший байт первым, как и нужно экрану.
            out.extend_from_slice(unsafe { core::slice::from_raw_parts(dots[from..from + row].as_ptr().cast(), row * 2) });
        });
        if collect {
            self.batch = Some(steps);
        } else {
            self.over(at, &mut steps);
            self.draw(&steps);
        }
    }
    /// Добавить плашки, которые лежат над этим местом.
    fn over(&self, at: Rect, steps: &mut Steps) {
        let plates = self.plates.iter().filter(|plate| plate.at.touches(&at));
        let mut any = false;
        for plate in plates {
            if !any {
                steps.clip(Some(at));
                any = true;
            }
            steps.add(&plate.steps);
        }
        if any {
            steps.clip(None);
        }
    }

    // ---- Полоса ----

    /// Поверх полосы теперь это. Перерисовывается прежнее место и новое.
    pub fn cover(&mut self, cover: Cover) {
        let old = core::mem::replace(&mut self.cover, cover).area;
        let new = self.cover.area;
        let left = if old.w == 0 { new.x } else if new.w == 0 { old.x } else { old.x.min(new.x) };
        let right = old.right().max(new.right()).min(self.size.0);
        let left = left.max(0);
        if right > left {
            self.strip(Rect::new(left, 0, right - left, STRIP));
            // Последний кадр индикатора меняет ревизию, когда движок уже
            // спит. Восстановить ленту сразу, до первой клавиши пользователя.
            crate::engine::BELL.ring();
        }
    }
    /// Показать кусок полосы: страница, на ней панель.
    fn strip(&self, at: Rect) {
        let at = Rect::new(at.x, at.y, at.w, at.h.min(STRIP - at.y));
        // Один вызов вмещает 64 КБ: широкое показываем по частям.
        let room = (SCREEN_STEPS as usize).saturating_sub(self.cover.steps.size() + 256);
        if Steps::dots(at) > room {
            let half = at.w / 2 & !3;
            self.strip(Rect::new(at.x, at.y, half, at.h));
            return self.strip(Rect::new(at.x + half, at.y, at.w - half, at.h));
        }
        let mut dots: Vec<u16> = Vec::with_capacity((at.w * at.h) as usize);
        for y in at.y..at.bottom() {
            self.read_strip(y as usize,at.x as usize,at.w as usize,&mut dots);
        }
        self.overlay(&mut dots,at);
        let mut steps = Steps::new();
        let row = at.w as usize;
        // SAFETY: см. выше.
        steps.rows(at, dots.chunks_exact(row).map(|line| unsafe { core::slice::from_raw_parts(line.as_ptr().cast(), row * 2) }));
        if let Some(room) = at.cut(&self.cover.room).filter(|_| self.cover.steps.size() > 0) {
            steps.clip(Some(room));
            steps.add(&self.cover.steps);
            steps.clip(None);
        }
        if self.header_key.get()!=0 && self.cover.area.w <= 64 && self.screen.draw(self.window,&steps).is_ok() { return }
        self.draw(&steps);
    }

    fn overlay(&self, dots: &mut [u16], at: Rect) {
        for paint in &self.cover.paints {
            match *paint {
                Paint::Plate { at: plate, radius, color, part } => plate_on(dots, at, plate, radius, split(color), part),
                Paint::Mask { mask, x, y, color, part } => mask_on(dots, at, mask, (x, y), split(color), part),
                Paint::Globe(globe) => globe_on(dots, at, &globe),
            }
        }
    }

    // ---- Плашки ----

    /// Поставить плашку или сменить её рисунок. Ответ — место, которое она освободила: его должна заново нарисовать страница.
    pub fn plate(&mut self, number: u32, new: Option<(Rect, Steps)>) -> Option<Rect> {
        self.finish_page();
        let old = self.plates.iter().position(|plate| plate.number == number).map(|at| self.plates.remove(at));
        let mut free = old.as_ref().map(|plate| plate.at);
        let key = self.header_key.get();
        if number == crate::NOTE {
            let held = core::mem::take(&mut self.badge);
            if key != 0 && self.plates.is_empty() {
                if let Some((r,steps)) = new.as_ref() {
                    let rect = [r.x as u16,r.y as u16,r.right() as u16,r.bottom() as u16];
                    if self.screen.pan(self.window,key,0,0x4000_0000,&rect) == Ok(key) {
                        let mut clipped = Steps::new();
                        clipped.clip(Some(*r));
                        clipped.add(steps);
                        clipped.clip(None);
                        if self.screen.draw(self.window,&clipped).is_ok() {
                            self.badge = true;
                            free = None;
                        } else {
                            let _ = self.screen.pan(self.window,key,0,0x4000_0000,&[]);
                        }
                    }
                } else if held && self.screen.pan(self.window,key,0,0x4000_0000,&[]) == Ok(key) {
                    return None
                }
            }
        }
        if let Some((at, steps)) = new {
            if old.as_ref().is_some_and(|plate| plate.at == at) {
                free = None;
            }
            if !(number == crate::NOTE && self.badge) && !old.is_some_and(|plate| plate.at == at && plate.steps == steps) {
                self.draw(&steps);
            }
            self.plates.push(Plate { number, at, steps });
        }
        free
    }
}
/// Рисунок на плашке. Плашка одного цвета и непрозрачная, поэтому его точки можно посчитать сразу.
pub fn stamp(steps: &mut Steps, mask: Mask, x: i32, y: i32, color: u32, ground: u32) {
    let at = Rect::new(x, y, mask.width, mask.height);
    let mut dots = vec![small(ground); (at.w * at.h) as usize];
    mask_on(&mut dots, at, mask, (x, y), split(color), 255);
    // SAFETY: точки — простые числа; у этой платы и у ПК младший байт первым, как и нужно экрану.
    steps.pixels(at, unsafe { core::slice::from_raw_parts(dots.as_ptr().cast(), dots.len() * 2) });
}
/// Глобус поверх страницы. У тёмной темы круг и карта ложатся друг на друга по очереди; у светлой сначала смешиваются между собой, а потом один раз
/// со страницей — иначе полупрозрачная карта на белом сайте пропала бы.
fn globe_on(dots: &mut [u16], area: Rect, globe: &Globe) {
    let plate = Rect::new(globe.x - 20, globe.y - 20, 40, 40);
    let (disk, land) = (split(globe.disk), split(globe.land));
    if !globe.whole {
        plate_on(dots, area, plate, 20, disk, globe.part);
        return mask_on(dots, area, globe.map, (globe.x - 16, globe.y - 16), land, globe.part);
    }
    for y in area.y.max(plate.y)..area.bottom().min(plate.bottom()) {
        for x in area.x.max(plate.x)..area.right().min(plate.right()) {
            // Сколько шагов от середины: она лежит между точками, поэтому первая точка с каждой стороны — первый шаг.
            let steps = |at: i32, middle: i32| if at < middle { middle - at } else { at - middle + 1 };
            let (wide, high) = (steps(x, globe.x), steps(y, globe.y));
            let cover = corner(wide, high, 20);
            if cover == 0 {
                continue;
            }
            let (left, top) = (x - globe.x + 16, y - globe.y + 16);
            let map = if (0..32).contains(&left) && (0..32).contains(&top) { globe.map.at(left, top) } else { 0 };
            let rim = if globe.rim { cover - corner(wide, high, 19).min(cover) } else { 0 };
            let map = map + ((255 - map) * rim + cover / 2) / cover;
            let color = [0, 1, 2].map(|one| (disk[one] * (255 - map) + land[one] * map + 127) / 255);
            let dot = &mut dots[((y - area.y) * area.w + x - area.x) as usize];
            *dot = mix(*dot, color, globe.part * cover >> 8);
        }
    }
}
fn plate_on(dots: &mut [u16], area: Rect, plate: Rect, radius: i32, color: [u32; 3], part: u32) {
    for y in area.y.max(plate.y)..area.bottom().min(plate.bottom()) {
        let row = ((y - area.y) * area.w) as usize;
        // Насколько строка заходит в круглый угол: от его центра вверх или вниз.
        let high = (plate.y + radius - y).max(y - (plate.bottom() - 1 - radius)).max(0);
        for x in area.x.max(plate.x)..area.right().min(plate.right()) {
            let wide = (plate.x + radius - x).max(x - (plate.right() - 1 - radius)).max(0);
            let cover = if high > 0 && wide > 0 { corner(wide, high, radius) } else { 256 };
            if cover > 0 {
                let dot = &mut dots[row + (x - area.x) as usize];
                *dot = mix(*dot, color, part * cover >> 8);
            }
        }
    }
}
/// Какая доля точки (0…256) лежит внутри круга: точка стоит на `wide` и `high` шагов дальше его центра. Считаем по сетке 4 × 4.
fn corner(wide: i32, high: i32, radius: i32) -> u32 {
    let (near, far) = (|step: i32| step * 8 - 8, radius * 8);
    let inside = |dot: i32| {
        let (dx, dy) = (near(wide) + dot % 4 * 2 + 1, near(high) + dot / 4 * 2 + 1);
        dx * dx + dy * dy <= far * far
    };
    (0..16).filter(|dot| inside(*dot)).count() as u32 * 16
}
fn mask_on(dots: &mut [u16], area: Rect, mask: Mask, (left, top): (i32, i32), color: [u32; 3], part: u32) {
    for y in area.y.max(top)..area.bottom().min(top + mask.height) {
        for x in area.x.max(left)..area.right().min(left + mask.width) {
            let cover = mask.at(x - left, y - top);
            if cover > 0 {
                let dot = &mut dots[((y - area.y) * area.w + x - area.x) as usize];
                *dot = mix(*dot, color, part * cover / 255);
            }
        }
    }
}
