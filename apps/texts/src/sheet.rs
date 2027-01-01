//! Лист на экране: где он стоит, какой у него масштаб и как его нарисовать.
//!
//! Лист рисует ядро, точками (`engine::paint`), полосами: готовая полоса сразу уходит на экран. Перерисовать можно любой
//! кусок окна — от целого экрана до полоски под курсором: чем меньше кусок, тем меньше точек едет к экрану, и набор
//! буквы стоит одной строки, а не всего листа.
//!
//! Высоту документа считаем вдоль ЛЕНТЫ (`engine::flow`): пустые поля между страницами не показываются, на их месте —
//! тонкая черта с номером страницы.
use engine::{
    doc::{Doc, Page, Pos},
    flow::Flow,
    fonts::Book,
    mesh::DOT,
    num::{floor, round},
    paint::{self, Band, Cache, View, point},
};
use crate::grid::Grid;
use crate::parts::Marks;
use crate::photos::Photos;
use os::{
    alloc::{format, vec, vec::Vec},
    bytes_of,
    screen::*,
};

/// Цвета листа и стола вокруг него (дизайн: `design/export/office_texts.h`).
pub struct Colors {
    pub desk: u32,
    pub paper: u32,
    pub edge: u32,
    pub ink: u32,
    pub select: u32,
    /// Линии таблиц, рамка выделенных ячеек, буквы колонтитулов и слова с примечанием.
    pub line: u32,
    pub mark: u32,
    pub dim: u32,
    pub talk: u32,
    /// Пунктир под словами с примечанием, знаки сносок, черта над ними и линии таблицы внутри выделенных ячеек.
    pub dash: u32,
    pub note: u32,
    pub split: u32,
    pub seam: u32,
    /// Колонтитул, который правят: его черта, название и курсор в нём.
    pub rule: u32,
    pub live: u32,
}
pub static DAY: Colors = Colors { desk: 0xDCE2EF, paper: 0xFFFFFF, edge: 0xBEC9DD, ink: 0x181E34, select: 0xDAD5FF, line: 0x8997AB, mark: 0x5544C5, dim: 0x54647C, talk: 0xFFF1D9, dash: 0x99530A, note: 0x00396F, split: 0x8191A9, seam: 0x6E7C96, rule: 0x897CE0, live: 0x5544C5 };
pub static NIGHT: Colors = Colors { desk: 0x10131E, paper: 0x232835, edge: 0x444B60, ink: 0xF3F5FF, select: 0x494775, line: 0x8390A5, mark: 0xBBB3FF, dim: 0xA2AEC6, talk: 0x3B3129, dash: 0xFFBD61, note: 0x90CCFF, split: 0x8390A5, seam: 0x93A2BC, rule: 0x9A91E7, live: 0xB5ACFF };

/// Пустое место над первой строкой документа, точек.
pub const HEAD: i32 = 28;
/// Точек в одной полосе: вместе с заголовком шага она должна поместиться в один вызов экрана (64 КБ).
pub const DOTS: usize = 30000;

/// Как выбран масштаб. Все, кроме числа, — правило, а не число: сменится размер экрана или бумага — масштаб подстроится сам.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fit {
    /// Обычный: лист стоит между столбцом команд и плитками.
    Between,
    /// Лист — от края до края окна.
    Sheet,
    /// Текст — от края до края: поля листа уходят за окно.
    Text,
    /// Столько процентов, сколько выбрал человек.
    Percent(u32),
}
/// Готовые масштабы списка и ступени кнопок «−» и «+», проценты.
pub const ZOOMS: [u32; 9] = [50, 75, 90, 100, 110, 125, 150, 175, 200];
/// Точек в твипе (твип — 1/1440 дюйма) при масштабе в один процент.
const POINT: f32 = 96.0 / 1440.0 / 100.0;
/// Клетки простого текста стоят на целых точках, но дробное число точек считается с ошибкой: 16,9999 вместо 17, а целая часть
/// у него — 16. Эта добавка больше такой ошибки и меньше четверти точки, с которой уже сдвигаются буквы.
const HAIR: f32 = 0.1;
/// При масштабе «По ширине текста» от строки до края окна остаётся столько точек.
const EDGE: i32 = 16;

/// Место листа в окне.
#[derive(Clone, Copy, PartialEq)]
pub struct Sheet {
    pub fit: Fit,
    /// Масштаб, проценты: 100 — это 96 точек на дюйм. Дробный: «По ширине листа» — это ровно ширина окна, до точки.
    pub zoom: f32,
    /// На сколько точек документ прокручен вверх.
    pub scroll: i32,
    /// На сколько точек лист, который шире окна, сдвинут влево.
    pub side: i32,
    pub size: (i32, i32),
    /// Простой текст: листа нет, вместо него сетка знаков. Масштаба у неё тоже нет — точка экрана всегда 15 твипов.
    pub grid: Option<Grid>,
}
impl Sheet {
    /// Масштаб по этому правилу.
    ///
    /// «Между столбцами»: лист занимает всё место между столбцом команд и такой же полосой справа, где плитки: ни пустоты у
    /// столбца, ни бумаги под ним. Для A4 это 117 % на полном экране и 101 % на экране с полями. Мельче 100 % не делаем: альбомный
    /// лист уместился бы, но буквы стали бы мелкими. Два других правила — для чтения издалека: 161 и 206 % на полном экране.
    pub fn zoom_of(&self, fit: Fit, page: &Page) -> f32 {
        let fill = |room: i32, twips: u32| room as f32 / (twips.max(1) as f32 * POINT);
        match fit {
            Fit::Between => (round(fill(self.size.0 - 2 * crate::bar::WIDE, page.width)) as f32).clamp(100.0, 200.0),
            Fit::Sheet => fill(self.size.0, page.width).clamp(50.0, 300.0),
            Fit::Text => fill(self.size.0 - 2 * EDGE, page.width.saturating_sub(page.left + page.right)).clamp(50.0, 300.0),
            Fit::Percent(zoom) => zoom as f32,
        }
    }
    /// Пересчитать масштаб: сменилось правило, экран или бумага.
    pub fn settle(&mut self, page: &Page) {
        self.grid = None;
        self.zoom = self.zoom_of(self.fit, page);
        self.slide(self.side, page);
    }
    /// Точек в твипе.
    pub fn scale(&self) -> f32 {
        if self.grid.is_some() { 1.0 / DOT as f32 } else { self.zoom * POINT }
    }
    /// Левый край листа и его ширина. Лист стоит точно посередине окна, а «По ширине текста» посередине стоит сам текст: поля у листа
    /// бывают разные.
    pub fn paper(&self, page: &Page) -> (i32, i32) {
        if let Some(grid) = &self.grid {
            return (grid.edge, self.size.0 - grid.edge);
        }
        let (left, wide) = self.still(page);
        (left - self.side, wide)
    }
    /// То же, пока лист не сдвинут вбок.
    fn still(&self, page: &Page) -> (i32, i32) {
        let wide = round(page.width as f32 * self.scale());
        let shift = if self.fit == Fit::Text { round((page.right as f32 - page.left as f32) * self.scale()) } else { 0 };
        ((self.size.0 - wide + shift) / 2, wide)
    }
    /// Сдвинуть лист вбок: до любого из его краёв, но не дальше. Лист, который виден целиком, двигать незачем.
    pub fn slide(&mut self, to: i32, page: &Page) {
        if let Some(grid) = &self.grid {
            // Целыми клетками: у левого края не бывает половины буквы. До самого конца — уж как придётся.
            let most = grid.aside();
            self.side = if to >= most { most } else { (to.max(0) + grid.cell / 2) / grid.cell * grid.cell };
            return;
        }
        let (left, wide) = self.still(page);
        self.side = if wide > self.size.0 { to.clamp(left.min(0), (left + wide - self.size.0).max(0)) } else { 0 };
    }
    /// Где начинается колонка текста.
    pub fn text(&self, page: &Page) -> f32 {
        if let Some(grid) = &self.grid {
            return (grid.from - self.side) as f32 + HAIR;
        }
        self.paper(page).0 as f32 + page.left as f32 * self.scale()
    }
    /// Столбцу команд или плиткам некуда встать, кроме как поверх строк: полей листа им не хватает.
    pub fn covered(&self, page: &Page) -> bool {
        let (left, wide) = self.still(page);
        let edge = |twips: u32| floor(twips as f32 * self.scale()) as i32;
        left + edge(page.left) < crate::bar::WIDE || self.size.0 - left - wide + edge(page.right) < crate::bar::WIDE
    }
    /// Высота на ленте (твипы) → точка окна.
    pub fn y(&self, tape: f32) -> f32 {
        let head = self.grid.map_or(HEAD as f32, |grid| grid.top as f32 + HAIR);
        head + tape * self.scale() - self.scroll as f32
    }
    /// Точка окна → высота на ленте.
    pub fn tape(&self, y: i32) -> f32 {
        (y + self.scroll - self.grid.map_or(HEAD, |grid| grid.top)) as f32 / self.scale()
    }
    /// Простой текст прокручивается целыми строками: ближайшая к `to`.
    pub fn whole(&self, to: i32) -> i32 {
        self.grid.map_or(to, |grid| (to + grid.line / 2).div_euclid(grid.line) * grid.line)
    }
    /// Дальше этого прокручивать некуда: конец документа поднялся до середины окна.
    pub fn deepest(&self, height: f32) -> i32 {
        if let Some(grid) = &self.grid {
            // Всё видно и так — двигать нечего.
            let all = round(height * self.scale()) / grid.line;
            return if all <= grid.rows { 0 } else { (all - grid.rows / 2) * grid.line };
        }
        (round(height * self.scale()) + HEAD - self.size.1 / 2).max(0)
    }
}

/// Всё, что нужно, чтобы нарисовать кусок листа.
pub struct Scene<'a> {
    pub doc: &'a Doc,
    pub flow: &'a Flow,
    pub book: &'a Book,
    pub cache: &'a mut Cache,
    pub photos: &'a Photos,
    /// Краски ОС и слова для картинки, которую показать нельзя.
    pub screen: &'a Screen,
    pub look: &'static Look,
    pub blind: &'static str,
    pub sheet: Sheet,
    pub colors: &'a Colors,
    pub select: Option<(Pos, Pos)>,
    /// Курсор, если он сейчас виден.
    pub caret: Option<Rect>,
    /// Колонтитул, в котором стоит курсор: его рассказ и страница.
    pub live: Option<(usize, usize)>,
    /// Рамка надписи, граница столбца в руке — и подпись с размером.
    pub marks: Marks,
}

/// Как ядру рисовать буквы и всё вокруг них.
pub fn view<'a>(scene: &Scene<'a>) -> View<'a> {
    let colors = scene.colors;
    View { scale: scene.sheet.scale(), ink: colors.ink, select: colors.select, paper: colors.paper, frame: colors.desk, line: colors.line, mark: colors.mark, dim: colors.dim, talk: colors.talk, dash: colors.dash, note: colors.note, rule: colors.split, seam: colors.seam, night: core::ptr::eq(colors, &NIGHT).then_some(colors.paper), live: scene.live, pages: Default::default(), pictures: scene.photos }
}
/// Перерисовать этот кусок окна.
pub fn paint(scene: &mut Scene, paper: &mut Paper, area: Rect) {
    let Some(area) = area.cut(&Rect::new(0, 0, scene.sheet.size.0, scene.sheet.size.1)) else { return };
    let (sheet, doc, flow, colors) = (scene.sheet, scene.doc, scene.flow, scene.colors);
    let (left, wide) = sheet.paper(&doc.page);
    let column = sheet.text(&doc.page);
    let view = view(scene);
    let chosen = scene.select.map(|(from, to)| doc.chosen(from, to));
    let across = area.w as usize;
    let most = (DOTS / across).max(1);
    let mut dots = vec![0u16; across * most.min(area.h as usize)];
    let mut top = area.y;
    while top < area.bottom() {
        let high = most.min((area.bottom() - top) as usize);
        let mut band = Band { pixels: &mut dots[..across * high], width: across, height: high, left: area.x, top };
        let bottom = top + high as i32;
        band.fill(area.x, top, area.right(), bottom, point(colors.desk));
        band.fill(left - 1, top, left + wide + 1, bottom, point(colors.edge));
        band.fill(left, top, left + wide, bottom, point(colors.paper));
        // Черта на стыке страниц — под буквами: хвостик «у» с последней строки её перекроет, а не она его.
        for leaf in flow.leaves.iter().skip(1) {
            let y = floor(sheet.y(leaf.line)) as i32;
            band.fill(left, y, left + wide, y + 1, point(colors.edge));
        }
        paint::tape(&mut band, doc, flow, scene.book, scene.cache, &view, column, sheet.y(0.0), chosen.as_ref());
        for (place, solid) in &scene.marks.fills {
            band.fill(place.x, place.y, place.right(), place.bottom(), point(if *solid { colors.mark } else { colors.paper }));
        }
        if let Some((rule, ..)) = &scene.marks.head {
            band.fill(rule.x, rule.y, rule.right(), rule.bottom(), point(colors.rule));
        }
        if let Some(caret) = scene.caret {
            // В колонтитуле курсор лиловый, как подпись рядом: видно, что набор идёт не в текст.
            let color = if scene.live.is_some() { colors.live } else { colors.ink };
            band.fill(caret.x, caret.y, caret.right(), caret.bottom(), point(color));
        }
        let place = Rect::new(area.x, top, area.w, high as i32);
        paper.room(Steps::dots(place));
        paper.rows(place, dots[..across * high].chunks_exact(across).map(bytes_of));
        top = bottom;
    }
    // Номера страниц — словами ОС, поверх готовых точек. Только внутри перерисованного куска: буква, положенная на
    // саму себя второй раз, стала бы жирнее.
    paper.clip(Some(area));
    for (page, leaf) in flow.leaves.iter().enumerate().skip(1) {
        let y = floor(sheet.y(leaf.line)) as i32;
        if y >= area.y - 20 && y < area.bottom() + 20 {
            paper.text(SMALL, left + wide - 34, y + 2, &format!("{}", page + 1), colors.edge);
        }
    }
    if let Some((rule, x, text)) = &scene.marks.head
        && (area.y - 12..area.bottom() + 12).contains(&rule.y)
    {
        paper.text(SMALL, *x, rule.y - scene.screen.line(SMALL) / 2, text, colors.live);
    }
    if let Some((place, text)) = &scene.marks.label
        && place.touches(&area)
    {
        paper.round(*place, scene.look.accent, 7);
        let wide = scene.screen.width(BODY, text);
        paper.text(BODY, place.x + (place.w - wide) / 2, place.y + 5, text, scene.look.pop);
    }
    // Картинка есть, но показать её нечем: говорим об этом прямо на её месте.
    for place in scene.photos.lost().iter().filter(|place| place.touches(&area)) {
        let (x, y) = (place.x + place.w / 2, place.y + place.h / 2);
        let words = scene.screen.width(SMALL, scene.blind);
        let told = place.w > words + 16 && place.h > 64;
        if place.w > 30 && place.h > 30 {
            paper.icon(os::icons::PICTURE, x - 12, y - if told { 22 } else { 12 }, 24, scene.look, Some(scene.look.dim));
        }
        if told {
            paper.text(SMALL, x - words / 2, y + 8, scene.blind, scene.look.dim);
        }
    }
    paper.clip(None);
}

/// Привести в порядок испорченные места: повторы и соседние куски слить, а далёкие оставить порознь.
///
/// Рисовать кусками выгодно, пока их немного: у каждого свои расходы. Но и сливать всё подряд нельзя: курсор в левом верхнем
/// углу и плашка в правом нижнем вместе дали бы целый экран. Поэтому каждый раз сливаются те два, от слияния которых
/// лишнего прибавится меньше всего.
pub fn tidy(mut dirt: Vec<Rect>) -> Vec<Rect> {
    let area = |place: &Rect| place.w * place.h;
    let both = |a: &Rect, b: &Rect| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Rect::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
    };
    dirt.retain(|place| place.w > 0 && place.h > 0);
    loop {
        let pairs = (0..dirt.len()).flat_map(|one| (0..one).map(move |two| (one, two)));
        let best = pairs.map(|(one, two)| (area(&both(&dirt[one], &dirt[two])) - area(&dirt[one]) - area(&dirt[two]), one, two)).min();
        match best {
            Some((extra, one, two)) if extra <= 0 || dirt.len() > 8 => {
                dirt[two] = both(&dirt[one], &dirt[two]);
                dirt.swap_remove(one);
            }
            _ => return dirt,
        }
    }
}
