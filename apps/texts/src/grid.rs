//! Простой текст на экране: TXT, INI, тексты программ.
//!
//! У такого файла нет ни страниц, ни оформления, поэтому нет и листа: всё окно — одна бумага, а буквы стоят по клеткам
//! (`engine::mesh`). Вместо номера страницы — номер строки, вместо масштаба — сколько точек занимает знак.
//!
//! МЕСТО. Слева направо: столбец команд, если он закреплён; полоса номеров строк, если её включили; строки. От открытого
//! столбца до букв 12 точек, от края экрана — 24: в этом поле стоит маленькая круглая кнопка. Незакреплённый столбец
//! ложится поверх строк полупрозрачным, как и при крупном масштабе документа: сдвигать из-за него текст, а через секунду
//! возвращать обратно значило бы дёргать его под глазами.
//!
//! ВЫСОТА. Видно целое число строк, и прокрутка идёт целыми строками: половин букв у края нет. Что осталось, делится
//! поровну сверху и снизу.
//!
//! ВБОК. Длинные строки либо переносятся, либо уходят вправо. Тогда внизу появляется дорожка: по ней видно, какая часть
//! самой длинной строки сейчас на экране. Номера строк при этом стоят на месте.
use crate::sheet::{self, Scene};
use engine::{
    mesh::{self, Mesh},
    num::floor,
    paint::{self, Band, point},
};
use os::{
    alloc::{format, vec},
    bytes_of,
    screen::*,
    settings::Settings,
};

/// Поле до букв: у края экрана и у открытого столбца команд.
const FREE: i32 = 24;
const NEAR: i32 = 12;
/// От черты у номеров до букв — вместе с самой чертой; от цифр до черты.
const GAP: i32 = 9;
const DIGITS: i32 = 6;
/// Под номера всегда есть место для трёх цифр: на сотой строке текст не поедет вбок.
const LEAST: i32 = 3;
/// Дорожка внизу: сколько под неё отведено, её толщина, самая короткая длина бегунка.
const TRACK: i32 = 8;
const THICK: i32 = 4;
const THUMB: i32 = 32;
/// Ширина курсора.
const CARET: i32 = 2;
/// Метка у левого края строки с курсором.
const MARK: i32 = 3;

// Краски: каждая пара — для тёмной темы и для светлой (`design/export/office_texts.h`, `OFFICE_TXT_…`).
const PAPER: [u32; 2] = [0x1B1F2C, 0xFEFEFF];
// Экран хранит по пять бит красного и синего: 0xF0 он показал бы как 0xF7, и сиреневая строка вышла бы розовой. 0xEF — почти то
// же число, но показывается оно правильно.
const ROW: [u32; 2] = [0x2C304D, 0xEFEFFF];
const STRIP: [u32; 2] = [0x222737, 0xF4F6FA];

/// Как человек смотрит на простой текст. Это про экран, а не про файл: выбор один на все файлы и запоминается.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Taste {
    pub mesh: Mesh,
    /// Показывать номера строк.
    pub numbers: bool,
}
impl Taste {
    pub fn load(settings: &Settings) -> Taste {
        let number = |key: &str| settings.get(key).ok().and_then(|text| text.parse::<u32>().ok());
        let yes = |key: &str, usual: bool| settings.get(key).map_or(usual, |text| text == "yes");
        let usual = Taste::default();
        Taste {
            mesh: Mesh {
                cell: number("texts.cell").filter(|cell| mesh::CELLS.iter().any(|(one, _)| one == cell)).unwrap_or(usual.mesh.cell),
                tab: number("texts.tab").filter(|tab| mesh::TABS.contains(tab)).unwrap_or(usual.mesh.tab),
                wrap: yes("texts.wrap", usual.mesh.wrap),
                mono: yes("texts.mono", usual.mesh.mono),
            },
            numbers: yes("texts.numbers", usual.numbers),
        }
    }
    /// Запомнить то, чем новый выбор отличается от прежнего. Обычное не записываем: настройки лежат во flash платы.
    pub fn keep(&self, was: &Taste, settings: &Settings) {
        let usual = Taste::default();
        let word = |yes: bool| if yes { "yes" } else { "no" };
        let put = |key: &str, changed: bool, plain: bool, text: &str| {
            if changed {
                let _ = if plain { settings.remove(key) } else { settings.set(key, text) };
            }
        };
        put("texts.cell", self.mesh.cell != was.mesh.cell, self.mesh.cell == usual.mesh.cell, &format!("{}", self.mesh.cell));
        put("texts.tab", self.mesh.tab != was.mesh.tab, self.mesh.tab == usual.mesh.tab, &format!("{}", self.mesh.tab));
        put("texts.wrap", self.mesh.wrap != was.mesh.wrap, self.mesh.wrap == usual.mesh.wrap, word(self.mesh.wrap));
        put("texts.mono", self.mesh.mono != was.mesh.mono, self.mesh.mono == usual.mesh.mono, word(self.mesh.mono));
        put("texts.numbers", self.numbers != was.numbers, self.numbers == usual.numbers, word(self.numbers));
    }
    /// Соседняя ступень: знаки крупнее или мельче. `None` — дальше некуда.
    pub fn step(&self, up: bool) -> Option<u32> {
        let at = mesh::CELLS.iter().position(|(cell, _)| *cell == self.mesh.cell)?;
        let to = if up { at + 1 } else { at.checked_sub(1)? };
        mesh::CELLS.get(to).map(|(cell, _)| *cell)
    }
}

/// Где в окне стоит сетка знаков.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Grid {
    /// Левый край бумаги: край окна или правый край закреплённого столбца команд.
    pub edge: i32,
    /// Где начинается первая клетка строки и за какой край буквы не заходят.
    pub from: i32,
    pub to: i32,
    /// Есть ли полоса номеров: она занимает место от `edge` до `from`.
    pub numbers: bool,
    /// Клетка: ширина знака и высота строки, точек.
    pub cell: i32,
    pub line: i32,
    /// Верх первой строки и сколько строк видно целиком.
    pub top: i32,
    pub rows: i32,
    /// Длина самой длинной строки, точек, — вместе с местом для курсора за её последней буквой.
    pub wide: i32,
}
impl Grid {
    /// `edge` — где кончается столбец команд; `lines` — сколько в тексте строк; `wide` — ширина самой длинной.
    pub fn new(size: (i32, i32), edge: i32, taste: &Taste, lines: usize, wide: i32) -> Grid {
        let (cell, line) = (taste.mesh.cell as i32, taste.mesh.line() as i32);
        let digits = lines.max(1).ilog10() as i32 + 1;
        let strip = if taste.numbers { digits.max(LEAST) * cell + GAP } else { 0 };
        let from = edge + if edge > 0 { NEAR } else { FREE } + strip;
        let to = (size.0 - FREE).max(from + 10 * cell);
        let wide = if taste.mesh.wrap { 0 } else { wide };
        let high = size.1 - if wide > to - from { TRACK } else { 0 };
        let rows = (high / line).max(1);
        Grid { edge, from, to, numbers: taste.numbers, cell, line, top: (high - rows * line) / 2, rows, wide }
    }
    /// На сколько точек текст можно сдвинуть вбок.
    pub fn aside(&self) -> i32 {
        (self.wide - (self.to - self.from)).max(0)
    }
    /// Дорожка внизу и бегунок на ней, когда текст сдвинут на `side`. `None` — все строки помещаются.
    pub fn track(&self, high: i32, side: i32) -> Option<(Rect, Rect)> {
        let most = self.aside();
        if most == 0 {
            return None;
        }
        let track = Rect::new(self.from, high - TRACK + (TRACK - THICK) / 2, self.to - self.from, THICK);
        let long = (i64::from(track.w) * i64::from(track.w) / i64::from(self.wide)) as i32;
        let long = long.max(THUMB);
        let at = (i64::from(track.w - long) * i64::from(side.min(most)) / i64::from(most)) as i32;
        Some((track, Rect { x: track.x + at, w: long, ..track }))
    }
    /// Место под дорожку: на него можно нажать.
    pub fn foot(&self, high: i32) -> Option<Rect> {
        (self.aside() > 0).then(|| Rect::new(self.edge, high - TRACK, self.to + FREE - self.edge, TRACK))
    }
    /// Сдвиг, при котором середина бегунка окажется под указателем.
    pub fn side_at(&self, x: i32) -> i32 {
        let Some((track, thumb)) = self.track(0, 0) else { return 0 };
        let free = (track.w - thumb.w).max(1);
        (i64::from((x - track.x - thumb.w / 2).clamp(0, free)) * i64::from(self.aside()) / i64::from(free)) as i32
    }
}

/// Перерисовать этот кусок окна. `row` — верх строки, на которой стоит курсор; `para` — её номер, с нуля.
pub fn paint(scene: &mut Scene, paper: &mut Paper, area: Rect, row: Option<i32>, para: usize) {
    let (sheet, look, tone) = (scene.sheet, scene.look, usize::from(scene.look.light));
    let Some(grid) = sheet.grid else { return };
    let (wide, high) = sheet.size;
    let Some(area) = area.cut(&Rect::new(grid.edge, 0, wide - grid.edge, high)) else { return };
    let row = row.map(|y| Rect::new(grid.edge, y, wide - grid.edge, grid.line));
    let (foot, rule) = (grid.foot(high), grid.from - GAP);
    // Строки — готовыми точками: их рисует ядро. Всё остальное — заливки, их экран делает сам. Залить сначала всё место, а
    // потом положить буквы было бы проще, но при прокрутке текст мигал бы: на миг видна была бы пустая бумага.
    let text = Rect::new(grid.from, grid.top, grid.to + CARET - grid.from, grid.rows * grid.line);
    paper.room(1024);
    for piece in area.around(&text) {
        paper.clip(Some(piece));
        paper.fill(piece, PAPER[tone]);
        if grid.numbers {
            paper.fill(Rect::new(grid.edge, 0, rule - grid.edge, high), STRIP[tone]);
            paper.fill(Rect::new(rule, 0, 1, high), look.line);
        }
        if let Some(row) = row {
            paper.fill(row, ROW[tone]);
            paper.fill(Rect { w: MARK, ..row }, look.accent);
        }
    }
    paper.clip(None);
    if let Some(place) = area.cut(&text) {
        letters(scene, paper, place, row, tone);
    }
    // Номера и дорожка уходят одним вызовом: граница, внутри которой рисуем, живёт только в нём.
    paper.room(4096);
    if grid.numbers
        && let Some(place) = area.cut(&Rect { x: grid.edge, w: rule - grid.edge, ..text })
    {
        paper.clip(Some(place));
        numbers(scene, paper, place, rule - DIGITS, para);
    }
    paper.clip(Some(area));
    if let (Some(foot), Some((track, thumb))) = (foot, grid.track(high, sheet.side)) {
        paper.fill(foot, STRIP[tone]);
        paper.round(track, look.line, THICK / 2);
        paper.round(thumb, look.accent, THICK / 2);
    }
    paper.clip(None);
}
/// Буквы, выделение и курсор.
fn letters(scene: &mut Scene, paper: &mut Paper, area: Rect, row: Option<Rect>, tone: usize) {
    let (sheet, doc, flow) = (scene.sheet, scene.doc, scene.flow);
    let view = paint::View { paper: PAPER[tone], ..sheet::view(scene) };
    let chosen = scene.select.map(|(from, to)| doc.chosen(from, to));
    let across = area.w as usize;
    let most = (sheet::DOTS / across).max(1);
    let mut dots = vec![0u16; across * most.min(area.h as usize)];
    let mut top = area.y;
    while top < area.bottom() {
        let high = most.min((area.bottom() - top) as usize);
        let mut band = Band { pixels: &mut dots[..across * high], width: across, height: high, left: area.x, top };
        band.fill(area.x, top, area.right(), top + high as i32, point(PAPER[tone]));
        if let Some(row) = row {
            band.fill(row.x, row.y, row.right(), row.bottom(), point(ROW[tone]));
        }
        paint::tape(&mut band, doc, flow, scene.book, scene.cache, &view, sheet.text(&doc.page), sheet.y(0.0), chosen.as_ref());
        // Справа от последней клетки есть место только для курсора: от следующей буквы там был бы виден один краешек.
        if let Some(grid) = sheet.grid {
            band.fill(grid.to, top, grid.to + CARET, top + high as i32, point(PAPER[tone]));
            if let Some(row) = row {
                band.fill(grid.to, row.y, grid.to + CARET, row.bottom(), point(ROW[tone]));
            }
        }
        if let Some(caret) = scene.caret {
            band.fill(caret.x, caret.y, caret.right(), caret.bottom(), point(scene.look.accent));
        }
        let place = Rect::new(area.x, top, area.w, high as i32);
        paper.room(Steps::dots(place));
        paper.rows(place, dots[..across * high].chunks_exact(across).map(bytes_of));
        top += high as i32;
    }
}
/// Номера строк. У продолжения перенесённой строки номера нет: строка в файле одна.
fn numbers(scene: &Scene, paper: &mut Paper, area: Rect, right: i32, current: usize) {
    let (sheet, flow, screen) = (scene.sheet, scene.flow, scene.screen);
    let Some(grid) = sheet.grid else { return };
    let y_of = |para: usize| floor(sheet.y(flow.line_top(para, 0))) as i32;
    // Абзацы идут сверху вниз: первый видимый ищем делением пополам, а не перебором всего файла.
    let (mut low, mut high) = (0, flow.laid.len());
    while low < high {
        let middle = (low + high) / 2;
        if y_of(middle) + grid.line <= area.y { low = middle + 1 } else { high = middle }
    }
    for para in low..flow.laid.len() {
        let y = y_of(para);
        if y >= area.bottom() {
            return;
        }
        let text = format!("{}", para + 1);
        let color = if para == current { scene.look.accent } else { scene.look.dim };
        paper.text(SMALL, right - screen.width(SMALL, &text), y + (grid.line - screen.line(SMALL)) / 2, &text, color);
    }
}
