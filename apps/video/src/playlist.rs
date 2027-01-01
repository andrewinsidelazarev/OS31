//! Выбор следующего ролика. За папкой и библиотекой ходим в фоне, чтобы с медленного
//! диска можно было сразу вернуться к фильму. Запоздалый ответ другой вкладки не нужен.
use core::sync::atomic::{AtomicU32, Ordering};
use os::{
    Error, Result, abi::*, alloc::{format, string::String, vec::Vec},
    files::Files, icons, library::{Library, Wish}, screen::*, worker::Worker,
};
use crate::{Action, BAR, Player, play};

const ROW: i32 = 44;
const HEAD: i32 = 100;
const FOOT: i32 = 44;

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Tab(bool),
    Close,
    Row(usize),
}

#[derive(Default)]
pub struct Playlist {
    library: bool,
    rows: Vec<String>,
    selected: usize,
    first: usize,
    hover: Option<Hit>,
    resume: bool,
    error: bool,
    loading: bool,
    refresh: u64,
}

struct Query {
    id: u32,
    library: bool,
    path: String,
}

struct Found {
    id: u32,
    result: Result<(Vec<String>, bool)>,
}

static JOB: AtomicU32 = AtomicU32::new(0);
static SCAN: Worker<Query, Found> = Worker::new();

pub fn start() -> Result {
    SCAN.start(|job, tell| {
        if job.active() {
            tell(Found { id: job.id, result: job.movies() });
        }
    })
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn name_key(path: &str) -> impl Iterator<Item = u32> + '_ {
    split(path).1.chars().flat_map(char::to_lowercase).map(|c| {
        if c == 'ё' { 'е' as u32 * 2 + 1 } else { c as u32 * 2 }
    })
}

fn candidate(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| ["avi", "mjpg", "mjpeg", "tgv", "v31"].iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

// Как в WC, отсеиваем AVI с чужим кодеком по первому сектору. Разбор индекса — уже при открытии.
fn movie(files: &Files, path: &str) -> bool {
    let mut head = [0; 512];
    let Ok(n) = files.file(path, FILES_FOR_READ).and_then(|f| f.read_at(0, &mut head)) else { return false };
    let head = &head[..n];
    head.starts_with(b"V31\x1a") || head.starts_with(b"TGA Video") || head.starts_with(b"RIFF") && head.get(8..12) == Some(b"AVI ")
        && head.windows(8).any(|s| s == b"vidsMJPG")
}

impl Query {
    fn active(&self) -> bool {
        JOB.load(Ordering::Relaxed) == self.id
    }

    fn movies(&self) -> Result<(Vec<String>, bool)> {
        let files = Files::open()?;
        let mut paths = Vec::new();
        let mut again = false;
        if self.library {
            let library = Library::open()?;
            let list = library.find(&Wish { kind: LIBRARY_VIDEO, ..Wish::default() })?;
            let mut at = 0;
            while at < list.count && self.active() {
                let rows = list.rows(at, 16384)?;
                if rows.is_empty() {
                    return Err(Error::IO);
                }
                at += rows.len();
                paths.extend(rows.into_iter().map(|r| r.path).filter(|p| candidate(p)));
            }
            let state = library.state(LIBRARY_VIDEO)?;
            again = state.doing == LIBRARY_LOOKING || list.change != state.change;
        } else {
            let folder = split(&self.path).0;
            files.each(folder, |name, info| {
                if !info.folder && info.marks & (FILES_HIDDEN | FILES_SYSTEM) == 0 && candidate(name) {
                    paths.push(format!("{folder}/{name}"));
                }
            })?;
        }
        paths.retain(|p| self.active() && (p == &self.path || movie(&files, p)));
        paths.sort_unstable_by(|a, b| name_key(a).cmp(name_key(b)).then_with(|| a.cmp(b)));
        Ok((paths, again))
    }
}

impl Playlist {
    fn ask(&mut self, path: &str) {
        let id = JOB.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        self.refresh = 0;
        self.loading = true;
        SCAN.give(Query { id, library: self.library, path: path.into() });
    }

    fn select(&mut self, index: usize, page: usize) {
        self.selected = index.min(self.rows.len().saturating_sub(1));
        self.first = self.first.min(self.selected).max((self.selected + 1).saturating_sub(page))
            .min(self.rows.len().saturating_sub(page));
    }

    fn hit(&self, area: Rect, x: i32, y: i32) -> Option<Hit> {
        if !area.has(x, y) {
            return None;
        }
        let (x, y) = (x - area.x, y - area.y);
        if y < 48 && x >= area.w - 56 {
            return Some(Hit::Close);
        }
        if (48..90).contains(&y) {
            return Some(Hit::Tab(x >= area.w / 2));
        }
        if (HEAD..area.h - FOOT).contains(&y) {
            let index = self.first + ((y - HEAD) / ROW) as usize;
            return (index < self.rows.len()).then_some(Hit::Row(index));
        }
        None
    }
}

impl Player {
    fn layout(&self) -> (Rect, usize) {
        let (width, height) = (self.size.0, self.size.1 - BAR);
        let page = ((height - HEAD - FOOT - 28) / ROW).clamp(1, 12);
        let (w, h) = ((width - 40).min(668), HEAD + page * ROW + FOOT);
        (Rect::new((width - w) / 2, (height - h) / 2, w, h), page as usize)
    }

    pub fn browse(&mut self) {
        let resume = !self.path.is_empty() && !self.status.ended && !self.status.paused && self.status.error.is_none();
        if resume {
            play::pause(true);
        }
        self.drag = None;
        self.hover = None;
        let mut list = Playlist { resume, library: self.path.is_empty(), ..Playlist::default() };
        list.ask(&self.path);
        self.list = Some(list);
        self.controls = true;
    }

    pub fn dismiss(&mut self, resume: bool) {
        if let Some(list) = self.list.take() {
            JOB.fetch_add(1, Ordering::Relaxed);
            if resume && list.resume {
                play::pause(false);
            }
            self.repaint = true;
            self.wake();
            let _ = self.screen.pointer(self.window, SCREEN_ARROW);
        }
    }

    pub fn refresh_list(&mut self) {
        let (_, page) = self.layout();
        let done = SCAN.take();
        let Some(list) = &mut self.list else { return };
        for found in done {
            if found.id != JOB.load(Ordering::Relaxed) {
                continue;
            }
            list.loading = false;
            list.error = found.result.is_err();
            let (rows, again) = found.result.unwrap_or_default();
            if again {
                list.refresh = os::clock_us() + 500_000;
            }
            let target = list.rows.get(list.selected).unwrap_or(&self.path);
            let selected = rows.iter().position(|p| p.eq_ignore_ascii_case(target)).unwrap_or(0);
            list.rows = rows;
            list.hover = None;
            list.select(selected, page);
            self.controls = true;
        }
        if list.refresh != 0 && os::clock_us() >= list.refresh {
            list.ask(&self.path);
        }
        list.select(list.selected, page);
    }

    fn choose(&mut self, hit: Hit) {
        let Some(list) = &mut self.list else { return };
        match hit {
            Hit::Close => self.dismiss(true),
            Hit::Tab(library) if library != list.library || list.error => {
                *list = Playlist { library, resume: list.resume, ..Playlist::default() };
                list.ask(&self.path);
            }
            Hit::Tab(_) => {}
            Hit::Row(index) => if let Some(path) = list.rows.get(index).cloned() {
                self.open(path);
            },
        }
        self.controls = true;
    }

    pub fn list_key(&mut self, key: Key) {
        let (_, page) = self.layout();
        let Some(list) = &mut self.list else { return };
        let (here, library) = (list.selected, list.library);
        let index = match key.code {
            INPUT_KEY_UP => here.saturating_sub(1),
            INPUT_KEY_DOWN => here + 1,
            INPUT_KEY_PAGE_UP => here.saturating_sub(page),
            INPUT_KEY_PAGE_DOWN => here + page,
            INPUT_KEY_HOME => 0,
            INPUT_KEY_END => usize::MAX,
            INPUT_KEY_LEFT => return self.choose(Hit::Tab(false)),
            INPUT_KEY_RIGHT => return self.choose(Hit::Tab(true)),
            INPUT_KEY_TAB if !key.again => return self.choose(Hit::Tab(!library)),
            INPUT_KEY_ESC if !key.again => return self.dismiss(true),
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER if !key.again => return self.choose(Hit::Row(here)),
            INPUT_KEY_SPACE if !key.again => {
                self.dismiss(true);
                if self.status.ended {
                    play::toggle();
                }
                return;
            }
            _ => return,
        };
        list.select(index, page);
        list.hover = None;
        self.controls = true;
    }

    pub fn list_mouse(&mut self, mouse: Mouse) -> Result {
        let (area, page) = self.layout();
        let action = self.hit(mouse.x, mouse.y);
        let Some(list) = &mut self.list else { return Ok(()) };
        let hit = list.hit(area, mouse.x, mouse.y);
        if mouse.wheel != 0 {
            list.select(list.selected.saturating_add_signed(-mouse.wheel as isize * 3), page);
            self.controls = true;
        }
        if list.hover != hit {
            list.hover = hit;
            let _ = self.screen.pointer(self.window, if hit.is_some() { SCREEN_HAND } else { SCREEN_ARROW });
            self.controls = true;
        }
        if mouse.pressed(1) {
            if let Some(hit) = hit {
                self.choose(hit);
            } else if !area.has(mouse.x, mouse.y) {
                if action == Some(Action::Full) {
                    self.act(Action::Full, 0)?;
                } else {
                    self.dismiss(true);
                }
            }
        }
        Ok(())
    }

    pub fn draw_list(&self, paper: &mut Paper, list: &Playlist) {
        let (area, page) = self.layout();
        let (x, y, w, look) = (area.x, area.y, area.w, self.look);
        paper.room(12000);
        paper.round(area, look.panel, 16);
        paper.border(area, look.edge, 16);
        let text = |p: &mut Steps, x, y, font, word: &str, color| {
            p.text(font, x, y - self.screen.line(font) / 2, word, color);
        };
        text(paper, x + 24, y + 24, LABEL, self.words.say("playlist"), look.ink);
        if list.hover == Some(Hit::Close) {
            paper.round(Rect::new(area.right() - 48, y + 6, 36, 36), look.hover, 12);
        }
        paper.icon(icons::CLOSE, area.right() - 40, y + 14, 20, look, Some(look.soft));
        let half = (w - 32) / 2;
        paper.round(Rect::new(x + 16, y + 48, 2 * half, 42), look.field, 12);
        for (library, word) in [(false, "folder"), (true, "library")] {
            let left = x + 16 + if library { half } else { 0 };
            let selected = library == list.library;
            if selected || list.hover == Some(Hit::Tab(library)) {
                let color = if selected { look.accent } else { look.hover };
                paper.round(Rect::new(left + 3, y + 51, half - 6, 36), color, 10);
            }
            let label = self.words.say(word);
            text(paper, left + (half - self.screen.width(BODY, label)) / 2, y + 69, BODY, label,
                 if selected { look.deep } else { look.soft });
        }
        if list.rows.is_empty() {
            let key = if list.error { "absent" } else if list.loading || list.refresh != 0 { "looking" } else { "none" };
            let label = self.words.say(key);
            text(paper, x + (w - self.screen.width(BODY, label)) / 2, y + HEAD + page as i32 * ROW / 2, BODY, label, look.dim);
        }
        for (index, path) in list.rows.iter().enumerate().skip(list.first).take(page) {
            paper.room(4096);
            let mid = y + HEAD + (index - list.first) as i32 * ROW + ROW / 2;
            let here = index == list.selected;
            let current = path.eq_ignore_ascii_case(&self.path);
            let row = Rect::new(x + 16, mid - 21, w - 32, 42);
            if current || here || list.hover == Some(Hit::Row(index)) {
                if look.light {
                    use crate::depth::{stack, ROW_HOT, ROW_NOW, ROW_PICK};
                    stack(paper, row, if current { &ROW_NOW } else if here { &ROW_PICK } else { &ROW_HOT });
                } else {
                    paper.round(row, if current { 0x203839 } else if here { look.lift } else { look.hover }, 10);
                }
            }
            let color = if current { if look.light { 0x007964 } else { 0x5CE2C6 } } else if here { look.accent } else { look.ink };
            paper.icon(if here { icons::PLAY } else { icons::MOVIE }, x + 28, mid - 10, 20, look, Some(color));
            let (folder, name) = split(path);
            let right = if list.library { self.screen.fit(SMALL, folder, w / 3) } else { String::new() };
            let edge = area.right() - 34 - self.screen.width(SMALL, &right);
            let name = self.screen.fit_file(BODY, name, edge - x - 76);
            text(paper, x + 60, mid, BODY, &name, color);
            text(paper, edge, mid, SMALL, &right, look.dim);
        }
        if list.rows.len() > page {
            let total = page as i32 * ROW;
            let height = (total * page as i32 / list.rows.len() as i32).max(12);
            let offset = (total - height) * list.first as i32 / (list.rows.len() - page) as i32;
            paper.round(Rect::new(area.right() - 11, y + HEAD + offset, 4, height), look.edge, 2);
        }
        let bottom = area.bottom() - FOOT / 2;
        let counter = if list.rows.is_empty() { String::new() } else { format!("{} / {}", list.selected + 1, list.rows.len()) };
        let start = area.right() - 26 - self.screen.width(SMALL, &counter);
        let hint = self.screen.fit(SMALL, self.words.say("keys"), start - x - 40);
        text(paper, x + 24, bottom, SMALL, &hint, look.dim);
        text(paper, start, bottom, SMALL, &counter, look.soft);
    }
}
