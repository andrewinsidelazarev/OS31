//! Окно выбора файла: «Открыть» и «Сохранить как». Форма одна: сверху путь, под ним диски и папка, ниже — имя, вид файла и
//! кодировка.
//!
//! КЛАВИШИ. Tab — следующее поле. В списке: стрелки, Enter — войти или открыть, Backspace — папка выше, буква — к файлу
//! на эту букву. «Вид» и «Кодировка» раскрываются пробелом или стрелкой вниз: Enter там, как и в имени, — «Сохранить».
//! Сами списки показывает ОС (`os::menu`), в них клавиши те же, что в любом её меню.
//! Esc — отмена. Мышью — как везде: щелчок выбирает, двойной открывает.
//!
//! Файл окно само не читает и не пишет: оно отвечает, что выбрал человек (`Answer`), остальное делает программа.
use crate::{
    disk::Format,
    menu::Do,
    over::{self, Aim, Button, Env, Hit},
    places::{self, DISKS, Disk, Done, Item, Job},
};
use engine::plain::Encoding;
use os::{
    Error,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    files::Volume,
    icons,
    menu::Menu,
    screen::*,
    time::Date,
    ui::{Canvas, Field, Line, Zone},
};

const SIZE: (i32, i32) = (820, 518);
/// Список: верх, высота, ширина левой части с дисками.
const LIST: (i32, i32, i32) = (120, 208, 184);
/// Строк в списке и шаг между ними.
const ROWS: usize = 5;
const ROW: i32 = 38;
/// Пустое место над первой строкой — такое же, как под последней.
const PAD: i32 = (LIST.1 - ROWS as i32 * ROW) / 2;

/// Чем кончилось нажатие.
pub enum Answer {
    Nothing,
    Cancel,
    /// Открыть файл; кодировка `None` — угадать.
    Read(String, Option<Encoding>),
    /// Сохранить; `true` — файл с таким именем уже есть.
    Write(String, Format, bool),
    /// Спросить имя новой папки в этой.
    Folder(String),
    /// Показать список под этим полем; что в нём выберут, скажут через `Chooser::set`.
    List(Menu<Do>, Rect),
}
#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Rows,
    Name,
    Kind,
    Codec,
    Cancel,
    Go,
    Disks,
}
/// Виды файлов в списке «Вид файла», когда сохраняют: по порядку.
const DOCX: usize = 0;
const RTF: usize = 1;
const TXT: usize = 2;
const ORDER: [Focus; 7] = [Focus::Rows, Focus::Name, Focus::Kind, Focus::Codec, Focus::Go, Focus::Cancel, Focus::Disks];

pub struct Chooser {
    pub saving: bool,
    volumes: Vec<Volume>,
    boot: u32,
    disks: Vec<Disk>,
    /// Какая папка показана. Пусто — диски ещё не прочитаны.
    pub folder: String,
    /// Папка читается, и вот с какого времени: быстрое чтение словом «Читаю» не мелькает.
    reading: Option<u64>,
    slow: bool,
    /// Папку выше открыли из этой: она и будет выбрана.
    from: String,
    all: Vec<Item>,
    /// Номера тех, что подходят под выбранный вид файлов.
    shown: Vec<usize>,
    pick: Option<usize>,
    top: usize,
    disk_top: usize,
    /// Имя, которое предложила программа, выделено: первая же буква заменит его целиком, расширение останется.
    name: Line,
    focus: Focus,
    kind: usize,
    codecs: Vec<Option<Encoding>>,
    codec: usize,
    /// Список открыли мышью: выбрали — и клавиши снова там, где их ждут.
    by_mouse: bool,
    /// Что не так — слова из словаря.
    pub trouble: Option<&'static str>,
    aim: Aim,
    zones: Vec<Zone<Hit>>,
    /// Полосу прокрутки ведут мышью.
    pulling: bool,
    /// Когда последний раз спрашивали про диски: вставленная флешка появится сама.
    looked: u64,
    /// Местное время минус Гринвич, секунды: файлы помнят время по Гринвичу.
    pub zone: i32,
    pub dirty: bool,
}
impl Chooser {
    /// `format` — в каком виде сохранять; окно «Открыть» — без него.
    pub fn new(folder: String, name: &str, format: Option<Format>) -> Chooser {
        let saving = format.is_some();
        let codec = match format {
            Some(Format::Text(codec)) => Some(codec),
            Some(_) => Some(Encoding::Utf8),
            None => None,
        };
        let mut codecs = vec![Some(Encoding::Utf8), Some(Encoding::Cp1251), Some(Encoding::Cp866), Some(Encoding::Koi8r)];
        if !saving {
            codecs.insert(0, None);
        } else if !codecs.contains(&codec) {
            codecs.push(codec); // файл был в UTF-16: пусть таким и остаётся, пока не выберут другое
        }
        let mut it = Chooser {
            saving,
            volumes: Vec::new(),
            boot: EVO_SD,
            disks: Vec::new(),
            folder,
            reading: None,
            slow: false,
            from: String::new(),
            all: Vec::new(),
            shown: Vec::new(),
            pick: None,
            top: 0,
            disk_top: 0,
            name: if saving { Line::offered(name, stem(name).len()) } else { Line::new(name) },
            focus: if saving { Focus::Name } else { Focus::Rows },
            kind: match format {
                Some(Format::Text(_)) => TXT,
                Some(Format::Rtf) => RTF,
                _ => DOCX,
            },
            codec: codecs.iter().position(|one| *one == codec).unwrap_or(0),
            codecs,
            by_mouse: false,
            trouble: None,
            aim: Aim::default(),
            zones: Vec::new(),
            pulling: false,
            looked: os::clock_us(),
            zone: 0,
            dirty: true,
        };
        it.name.at = stem(name).len();
        DISKS.give(Job::Disks);
        if !it.folder.is_empty() {
            it.go(it.folder.clone());
        }
        it
    }

    // ---- Папки ----

    /// Показать папку. Содержимое придёт из рабочего потока.
    pub fn go(&mut self, path: String) {
        self.from = core::mem::replace(&mut self.folder, path.clone());
        (self.all, self.shown, self.pick, self.top) = (Vec::new(), Vec::new(), None, 0);
        (self.reading, self.slow, self.trouble, self.dirty) = (Some(os::clock_us()), false, None, true);
        if !self.saving {
            self.name = Line::default(); // файл с таким именем остался в прежней папке
        }
        DISKS.give(Job::List(path));
    }
    fn up(&mut self) {
        if let Some((parent, _)) = self.folder.rsplit_once('/').filter(|(parent, _)| !parent.is_empty()) {
            self.go(parent.into());
        }
    }
    /// Забрать сделанное рабочим потоком.
    pub fn take(&mut self, env: &Env, done: Done) {
        // О дисках спрашиваем каждые две секунды: ничего не переменилось — рисовать нечего.
        self.dirty |= !matches!(done, Done::Disks(..));
        match done {
            Done::Disks(volumes, boot) => {
                (self.volumes, self.boot) = (volumes, boot);
                let disks = places::disks(env.words, &self.volumes, boot, self.saving);
                let gone = !self.folder.is_empty() && !disks.iter().any(|disk| self.under(disk));
                if self.disks != disks {
                    (self.disks, self.dirty) = (disks, true);
                }
                // Диска, на котором мы стояли, больше нет — или папку ещё не выбирали.
                if gone || self.folder.is_empty() {
                    match self.disks.first() {
                        Some(disk) => self.go(disk.path.clone()),
                        None => {
                            self.dirty |= self.trouble != Some("no.disks");
                            (self.folder, self.all, self.shown, self.pick) = (String::new(), Vec::new(), Vec::new(), None);
                            (self.reading, self.trouble) = (None, Some("no.disks"));
                        }
                    }
                }
            }
            Done::Listed(path, _) if path != self.folder => {} // уже ушли в другую папку
            Done::Listed(_, Ok(items)) => {
                (self.all, self.reading) = (items, None);
                self.sift();
                // Поднялись на уровень выше — выбрана папка, из которой вышли.
                if let Some(name) = self.from.strip_prefix(&format!("{}/", self.folder)).map(String::from) {
                    self.pick = self.shown.iter().position(|at| self.all[*at].name == name);
                    self.reach();
                }
            }
            Done::Listed(_, Err(Error::NOT_FOUND)) if self.folder.matches('/').count() > 1 => self.up(), // папку удалили: покажем ту, где она была
            Done::Listed(_, Err(why)) => (self.reading, self.trouble) = (None, Some(places::reason(why))),
            Done::Made(path, Ok(())) => self.go(path),
            Done::Made(_, Err(why)) => self.trouble = Some(places::reason(why)),
        }
    }
    fn under(&self, disk: &Disk) -> bool {
        self.folder.strip_prefix(&disk.path).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }
    fn locked(&self) -> bool {
        self.disks.iter().any(|disk| disk.locked && self.under(disk))
    }
    /// Отобрать то, что подходит под вид файлов. Папки видны всегда.
    fn sift(&mut self) {
        let every = !self.saving && self.kind == 1;
        self.shown = (0..self.all.len()).filter(|at| every || self.all[*at].info.folder || places::is_ours(&self.all[*at].name)).collect();
        (self.pick, self.top) = (None, 0);
    }
    fn picked(&self) -> Option<&Item> {
        self.pick.map(|row| &self.all[self.shown[row]])
    }
    /// Выбрать строку. Имя файла попадает в поле.
    fn choose(&mut self, row: usize) {
        if self.shown.is_empty() {
            return;
        }
        self.pick = Some(row.min(self.shown.len() - 1));
        if let Some(name) = self.picked().filter(|item| !item.info.folder).map(|item| item.name.clone()) {
            self.name = Line::new(&name);
            self.sense();
        }
        self.reach();
    }
    /// Вид файла — тот, который назван в самом имени: набрали «письмо.rtf» — это RTF, что бы ни стояло в списке.
    fn sense(&mut self) {
        let kind = match tail(&self.name.text) {
            _ if !self.saving => return,
            Some(tail) if tail.eq_ignore_ascii_case("docx") => DOCX,
            Some(tail) if tail.eq_ignore_ascii_case("rtf") => RTF,
            Some(_) if places::is_text(&self.name.text) => TXT,
            _ => return,
        };
        self.kind = kind;
    }
    /// Нужна ли кодировка: у документа с оформлением её выбирать не из чего.
    fn coded(&self) -> bool {
        !self.saving || self.kind == TXT
    }
    /// Сохранить не простым текстом, а документом: имя остаётся, расширение меняется.
    pub fn as_document(&mut self) {
        self.kind = DOCX;
        self.rename();
        self.name.mark = Some(0);
        (self.focus, self.dirty) = (Focus::Name, true);
    }
    /// Поставить имени расширение выбранного вида.
    fn rename(&mut self) {
        let end = [Format::Docx, Format::Rtf, Format::Text(Encoding::Utf8)][self.kind].tail();
        let name = &self.name.text;
        let base = if tail(name).is_some() { stem(name) } else { name.trim() };
        let name = format!("{base}.{end}");
        self.name = Line { at: base.len(), mark: self.name.mark, ..Line::new(&name) };
    }
    /// Прокрутить так, чтобы выбранное было видно.
    fn reach(&mut self) {
        if let Some(row) = self.pick {
            self.top = self.top.clamp((row + 1).saturating_sub(ROWS), row);
        }
    }
    fn scroll(&mut self, top: i32) {
        self.top = top.clamp(0, (self.shown.len() as i32 - ROWS as i32).max(0)) as usize;
    }

    // ---- Решение ----

    /// «Открыть» или «Сохранить»: проверить, что выбрано.
    fn decide(&mut self, env: &Env) -> Answer {
        if self.focus == Focus::Rows
            && let Some(name) = self.picked().filter(|item| item.info.folder).map(|item| item.name.clone())
        {
            self.go(format!("{}/{name}", self.folder));
            return Answer::Nothing;
        }
        let name: String = self.name.text.trim().into();
        if name.is_empty() {
            return self.stop(if self.saving { "name.empty" } else { "file.empty" });
        }
        if self.folder.is_empty() {
            return self.stop("no.disks");
        }
        let mut path = if name.starts_with('/') { String::from(name.trim_end_matches('/')) } else { format!("{}/{name}", self.folder) };
        if let Ok(info) = env.files.info(&path)
            && info.folder
        {
            self.name = Line::default(); // набрали имя папки — заходим в неё
            self.go(path);
            return Answer::Nothing;
        }
        let last = path.rsplit('/').next().unwrap_or("");
        let tail = tail(last);
        if !self.saving {
            // Расширение можно не набирать.
            if env.files.info(&path) == Err(Error::NOT_FOUND) && tail.is_none() {
                let end = ["docx", "rtf", "txt"].into_iter().find(|end| env.files.info(&format!("{path}.{end}")).is_ok());
                path = format!("{path}.{}", end.unwrap_or("txt"));
            }
            return match env.files.info(&path) {
                Ok(_) => Answer::Read(env.files.from_shelf(path), self.codecs[self.codec]),
                Err(Error::NOT_FOUND) => self.stop("no.file"),
                Err(why) => self.stop(places::reason(why)),
            };
        }
        if self.locked() {
            return self.stop("disk.locked");
        }
        if last.chars().any(|sign| sign.is_control() || "\\:*?\"<>|".contains(sign)) {
            return self.stop("name.bad");
        }
        let codec = self.codecs[self.codec].unwrap_or(Encoding::Utf8);
        let format = match tail {
            Some(tail) if tail.eq_ignore_ascii_case("docx") => Format::Docx,
            Some(tail) if tail.eq_ignore_ascii_case("rtf") => Format::Rtf,
            // Под этими именами другие программы ждали бы не то, что мы запишем.
            Some(tail) if ["doc", "odt", "pdf"].iter().any(|kind| tail.eq_ignore_ascii_case(kind)) => return self.stop("kind.other"),
            Some(_) => Format::Text(codec),
            None => {
                let format = [Format::Docx, Format::Rtf, Format::Text(codec)][self.kind];
                path = format!("{path}.{}", format.tail());
                format
            }
        };
        let there = env.files.info(&path).is_ok();
        Answer::Write(path, format, there)
    }
    fn stop(&mut self, why: &'static str) -> Answer {
        self.trouble = Some(why);
        Answer::Nothing
    }

    // ---- Клавиши и мышь ----

    pub fn key(&mut self, env: &Env, key: &Key) -> Answer {
        (self.dirty, self.trouble, self.aim.tip) = (true, None, false);
        let sign = key.sign.map(|sign| sign.to_ascii_lowercase());
        match key.code {
            INPUT_KEY_ESC => return Answer::Cancel,
            INPUT_KEY_TAB => {
                let now = ORDER.iter().position(|one| *one == self.focus).unwrap_or(0);
                let step = if key.shift { ORDER.len() - 1 } else { 1 };
                self.focus = ORDER[(now + step) % ORDER.len()];
                if self.focus == Focus::Codec && !self.coded() {
                    self.focus = ORDER[(now + 2 * step) % ORDER.len()];
                }
                return Answer::Nothing;
            }
            INPUT_KEY_UP if key.alt => {
                self.up();
                return Answer::Nothing;
            }
            _ if key.ctrl && key.shift && sign == Some('n') => return self.fresh(),
            _ => {}
        }
        match self.focus {
            Focus::Kind | Focus::Codec if matches!(key.code, INPUT_KEY_SPACE | INPUT_KEY_DOWN) => {
                self.by_mouse = false;
                return self.unfold(env);
            }
            Focus::Cancel if over::enter(key) || key.code == INPUT_KEY_SPACE => return Answer::Cancel,
            Focus::Cancel if key.code == INPUT_KEY_LEFT => self.focus = Focus::Go,
            Focus::Go if key.code == INPUT_KEY_RIGHT => self.focus = Focus::Cancel,
            Focus::Go if key.code == INPUT_KEY_SPACE => return self.decide(env),
            Focus::Disks => {
                let now = self.disks.iter().position(|disk| self.under(disk)).unwrap_or(0);
                let to = match key.code {
                    INPUT_KEY_UP => now.saturating_sub(1),
                    INPUT_KEY_DOWN => (now + 1).min(self.disks.len().saturating_sub(1)),
                    INPUT_KEY_RIGHT => {
                        self.focus = Focus::Rows;
                        now
                    }
                    _ if over::enter(key) => {
                        self.focus = Focus::Rows;
                        now
                    }
                    _ => now,
                };
                if to != now {
                    self.go(self.disks[to].path.clone());
                    self.disk_top = self.disk_top.clamp((to + 1).saturating_sub(ROWS), to);
                }
            }
            _ if over::enter(key) => return self.decide(env),
            Focus::Name => self.write(key),
            Focus::Rows => {
                let now = self.pick.unwrap_or(0);
                match key.code {
                    INPUT_KEY_UP => self.choose(now.saturating_sub(1)),
                    INPUT_KEY_DOWN => self.choose(if self.pick.is_some() { now + 1 } else { 0 }),
                    INPUT_KEY_PAGE_UP => self.choose(now.saturating_sub(ROWS)),
                    INPUT_KEY_PAGE_DOWN => self.choose(now + ROWS),
                    INPUT_KEY_HOME => self.choose(0),
                    INPUT_KEY_END => self.choose(usize::MAX),
                    INPUT_KEY_BACKSPACE => self.up(),
                    INPUT_KEY_LEFT => self.focus = Focus::Disks,
                    _ => {
                        // Буква — к следующему имени на эту букву, по кругу.
                        if let Some(sign) = key.sign.filter(|_| !key.ctrl && !key.alt) {
                            let count = self.shown.len();
                            let from = self.pick.map_or(0, |row| row + 1);
                            let begins = |row: &usize| self.all[self.shown[*row]].name.chars().next().is_some_and(|first| first.to_lowercase().eq(sign.to_lowercase()));
                            if let Some(row) = (0..count).map(|step| (from + step) % count).find(begins) {
                                self.choose(row);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        Answer::Nothing
    }
    /// Правка имени.
    fn write(&mut self, key: &Key) {
        self.name.key(key);
        self.sense();
    }
    fn fresh(&mut self) -> Answer {
        if self.locked() || places::on_shelf(&self.folder) {
            return self.stop("disk.locked");
        }
        if self.folder.is_empty() { self.stop("no.disks") } else { Answer::Folder(self.folder.clone()) }
    }
    pub fn mouse(&mut self, env: &Env, mouse: &Mouse) -> Answer {
        self.dirty |= self.aim.at(&self.zones, mouse.x, mouse.y);
        let at = over::middle(env.size, SIZE.0, SIZE.1);
        if self.pulling {
            if mouse.down & 1 != 0 {
                self.pull(mouse.y - at.y);
            } else {
                self.pulling = false;
            }
            return Answer::Nothing;
        }
        if mouse.lines != 0 {
            let (by, before) = (-mouse.lines.signum() * 3, (self.top, self.disk_top));
            if mouse.x < at.x + 24 + LIST.2 {
                self.disk_top = (self.disk_top as i32 + by).clamp(0, (self.disks.len() as i32 - ROWS as i32).max(0)) as usize;
            } else {
                self.scroll(self.top as i32 + by);
            }
            self.dirty |= before != (self.top, self.disk_top);
        }
        if mouse.pressed(1) {
            (self.dirty, self.trouble) = (true, None);
            match self.aim.hot {
                Some(Hit::Row(row)) => {
                    self.focus = Focus::Rows;
                    self.choose(row);
                    if mouse.twice {
                        self.aim = Aim::default();
                        return self.decide(env);
                    }
                }
                Some(Hit::Track) => {
                    self.pulling = true;
                    self.pull(mouse.y - at.y);
                }
                Some(Hit::Name) => {
                    self.focus = Focus::Name;
                    let place = self.name.field(name_field(at), true).place(env.screen, mouse.x);
                    self.name.put(place);
                }
                _ => {}
            }
        }
        let Some(hit) = self.aim.click(mouse) else { return Answer::Nothing };
        self.dirty = true;
        match hit {
            Hit::Close => return Answer::Cancel,
            Hit::Up => self.up(),
            Hit::Fresh => return self.fresh(),
            Hit::Crumb(depth) => {
                let path: Vec<&str> = self.folder.split('/').take(depth + 2).collect();
                self.go(path.join("/"));
            }
            Hit::Disk(number) => {
                self.focus = Focus::Disks;
                self.go(self.disks[number].path.clone());
            }
            Hit::Kind | Hit::Codec => {
                (self.focus, self.by_mouse) = (if hit == Hit::Kind { Focus::Kind } else { Focus::Codec }, true);
                return self.unfold(env);
            }
            Hit::Button(1) => return Answer::Cancel,
            Hit::Button(_) => {
                // Кнопкой решают то, что в поле имени; а если выбрана папка — входят в неё, как по Enter.
                return self.decide(env);
            }
            _ => {}
        }
        Answer::Nothing
    }
    /// Список ведут за полосу прокрутки.
    fn pull(&mut self, y: i32) {
        let count = self.shown.len() as i32;
        let part = (y - LIST.0 - PAD).clamp(0, ROWS as i32 * ROW);
        self.scroll(part * count / (ROWS as i32 * ROW) - ROWS as i32 / 2);
        self.dirty = true;
    }
    /// Прошло время: подсказка, новые диски, долгое чтение.
    pub fn tick(&mut self) {
        self.dirty |= self.aim.ripe();
        let now = os::clock_us();
        if now >= self.looked + 2_000_000 && !DISKS.busy() {
            self.looked = now;
            DISKS.give(Job::Disks);
        }
        if !self.slow && self.reading.is_some_and(|since| now >= since + 300_000) {
            (self.slow, self.dirty) = (true, true);
        }
    }
    pub fn waits(&self) -> bool {
        self.aim.waits() || self.reading.is_some()
    }

    // ---- Списки «Вид файла» и «Кодировка» ----

    /// Строки списка.
    fn choices(&self, env: &Env, which: Hit) -> Vec<&'static str> {
        match which {
            Hit::Codec => self.codecs.iter().map(|one| codec_name(env, *one)).collect(),
            _ if self.saving => vec![env.say("kind.docx"), env.say("kind.rtf"), env.say("kind.txt")],
            _ => vec![env.say("kind.docs"), env.say("kind.all")],
        }
    }
    /// Раскрыть то из двух полей, на котором стоим.
    fn unfold(&mut self, env: &Env) -> Answer {
        self.aim = Aim::default();
        let ((kind, codec), coding) = (self.fields(env), self.focus == Focus::Codec);
        let (which, field, now) = if coding { (Hit::Codec, codec, self.codec) } else { (Hit::Kind, kind, self.kind) };
        let mut list = Menu::new("", "");
        for (row, text) in self.choices(env, which).into_iter().enumerate() {
            list.add(if coding { Do::Codec(row) } else { Do::Kind(row) }, "", text, "").now(row == now);
        }
        Answer::List(list, field)
    }
    /// В списке выбрали строку.
    pub fn set(&mut self, what: Do) {
        match what {
            Do::Codec(row) => self.codec = row,
            Do::Kind(row) if self.kind != row => {
                self.kind = row;
                if self.saving { self.rename() } else { self.sift() }
            }
            Do::Kind(_) => {}
            _ => return,
        }
        if self.by_mouse {
            self.focus = if self.saving { Focus::Name } else { Focus::Rows };
        }
        self.dirty = true;
    }
    /// Где стоят поля «Вид файла» и «Кодировка».
    fn fields(&self, env: &Env) -> (Rect, Rect) {
        let at = over::middle(env.size, SIZE.0, SIZE.1);
        let codec = Rect::new(at.right() - 214, at.y + 388, 190, 44);
        (Rect::new(at.x + 140, codec.y, at.w - 164 - if self.coded() { 204 } else { 0 }, 44), codec)
    }

    // ---- Вид ----

    pub fn draw(&mut self, env: &Env, c: &mut Canvas<Hit>, fresh: bool) {
        let (look, at) = (env.look, over::middle(env.size, SIZE.0, SIZE.1));
        c.zones.clear();
        let (icon, title) = if self.saving { (icons::FLOPPY, "tip.saveas") } else { (icons::FOLDER, "tip.open") };
        over::frame(c, at, fresh, icon, env.say(title), self.aim.hot);
        self.draw_path(env, c, Rect::new(at.x + 24, at.y + 70, at.w - 48, 42));
        self.draw_lists(env, c, Rect::new(at.x + 24, at.y + LIST.0, at.w - 48, LIST.1));
        // Имя, вид, кодировка.
        for (key, y) in [("name", 358), ("kind", 410)] {
            c.short(BODY, Rect::new(at.x + 24, at.y + y - 22, 112, 44), env.say(key), look.soft);
        }
        let field = name_field(at);
        let focus = self.focus == Focus::Name;
        c.field(Field { hint: env.say(if self.saving { "name.hint" } else { "file.empty" }), ..self.name.field(field, focus) });
        c.zones.push(Zone { at: field, act: Hit::Name });
        let (kind, codec) = self.fields(env);
        for (place, which, row) in [(kind, Hit::Kind, self.kind), (codec, Hit::Codec, self.codec)].into_iter().take(1 + usize::from(self.coded())) {
            let text = self.choices(env, which)[row];
            let lit = self.focus == if which == Hit::Kind { Focus::Kind } else { Focus::Codec };
            c.steps.round(place, look.field, 9);
            c.steps.border(place, if lit || self.aim.hot == Some(which) { look.accent } else { look.edge }, 9);
            if lit {
                c.steps.border(place.inside(1), look.accent, 8);
            }
            c.short(BODY, Rect::new(place.x + 12, place.y, place.w - 48, 44), text, look.ink);
            c.icon(icons::DOWN, place.right() - 20 - 9, place.y + 13, 18, Some(look.dim));
            c.zones.push(Zone { at: place, act: which });
        }
        // Внизу: слева — что не так, справа — кнопки.
        let row = [
            Button { text: env.say(if self.saving { "tip.save" } else { "tip.open" }), main: true, off: self.saving && self.locked() },
            Button { text: env.say("cancel"), main: false, off: false },
        ];
        let focus = match self.focus {
            Focus::Go => Some(0),
            Focus::Cancel => Some(1),
            _ => None,
        };
        let left = over::buttons(c, at, &row, self.aim.hot, focus);
        let note = self.trouble.map(|why| (why, look.red)).or_else(|| (self.saving && self.locked()).then_some(("disk.locked", look.yellow)));
        if let Some((why, color)) = note {
            c.short(BODY, Rect::new(at.x + 24, at.bottom() - 64, left - at.x - 40, 40), env.say(why), color);
        }
        c.steps.clip(Some(at.inside(1)));
        self.draw_tip(env, c, at);
        c.steps.clip(None);
        self.zones = core::mem::take(&mut c.zones);
        self.dirty = false;
    }
    fn draw_path(&self, env: &Env, c: &mut Canvas<Hit>, at: Rect) {
        let look = env.look;
        c.steps.round(at, look.field, 9);
        c.steps.border(at, look.line, 9);
        let (up, fresh) = (Rect::new(at.x + 6, at.y + 5, 32, 32), Rect::new(at.right() - 39, at.y + 5, 32, 32));
        let root = self.folder.matches('/').count() < 2;
        for (place, act, icon, off) in [(up, Hit::Up, icons::PARENT, root), (fresh, Hit::Fresh, icons::FOLDERPLUS, self.folder.is_empty() || self.locked())] {
            let lit = self.aim.hot == Some(act) && !off;
            if lit {
                c.steps.round(place, look.lift, 8);
            }
            c.icon(icon, place.x + 5, place.y + 5, 22, Some(if off { look.muted } else if lit { look.accent } else { look.ink }));
            c.zones.push(Zone { at: place, act });
        }
        c.steps.fill(Rect::new(at.x + 43, at.y + 8, 1, at.h - 16), look.line);
        // Путь: диск и папки. Не помещается — прячем начало: важнее, где мы сейчас.
        let disk = self.disks.iter().find(|disk| self.under(disk));
        let mut path = String::new();
        let mut crumbs: Vec<(usize, String)> = Vec::new();
        for (depth, name) in self.folder.split('/').skip(1).enumerate() {
            let title = if depth == 0 { disk.map_or("", |disk| disk.title.as_str()) } else { places::folder_title(env.words, &path, name) };
            path = format!("{path}/{name}");
            crumbs.push((depth, env.screen.fit(BODY, title, 300)));
        }
        const GAP: i32 = 12;
        let slash = env.screen.width(BODY, "/");
        let (left, room) = (at.x + 58, fresh.x - 12 - at.x - 58);
        let wide = |crumbs: &[(usize, String)]| crumbs.iter().map(|(_, title)| env.screen.width(BODY, title) + 2 * GAP + slash).sum::<i32>() - 2 * GAP - slash;
        let mut cut = false;
        while crumbs.len() > 1 && wide(&crumbs) + if cut { 30 } else { 0 } > room {
            crumbs.remove(0);
            cut = true;
        }
        let mut x = left;
        if cut {
            c.text(BODY, x, at.y, at.h, "…  /", look.dim);
            x += env.screen.width(BODY, "…  /") + GAP;
        }
        let last = crumbs.len().saturating_sub(1);
        for (number, (depth, title)) in crumbs.iter().enumerate() {
            let w = env.screen.width(BODY, title);
            let lit = self.aim.hot == Some(Hit::Crumb(*depth)) && number != last;
            c.text(BODY, x, at.y, at.h, title, if lit { look.accent } else { look.ink });
            c.zones.push(Zone { at: Rect::new(x - 6, at.y + 5, w + 12, at.h - 10), act: Hit::Crumb(*depth) });
            x += w + GAP;
            if number != last {
                c.text(BODY, x, at.y, at.h, "/", look.dim);
                x += slash + GAP;
            }
        }
    }
    fn draw_lists(&self, env: &Env, c: &mut Canvas<Hit>, at: Rect) {
        let look = env.look;
        c.steps.round(at, look.panel, 10);
        c.steps.border(at, look.edge, 10);
        c.steps.fill(Rect::new(at.x + LIST.2, at.y + 1, 1, at.h - 2), look.line);
        // Плитка строки: на две точки ниже шага, чтобы соседние не слипались.
        let plate = |left: i32, right: i32, row: usize| Rect::new(left + 8, at.y + PAD + row as i32 * ROW + 1, right - left - 16, ROW - 2);
        let tile = |c: &mut Canvas<Hit>, place: Rect, act: Hit, chosen: bool, focus: bool| {
            let hot = self.aim.hot == Some(act);
            if chosen || hot {
                c.steps.round(place, if chosen { look.lift } else { look.hover }, 8);
            }
            if chosen && focus {
                c.steps.border(place, look.accent, 8);
            }
            c.zones.push(Zone { at: place, act });
            if chosen { look.accent } else { look.ink }
        };
        for (row, disk) in self.disks.iter().enumerate().skip(self.disk_top).take(ROWS) {
            let place = plate(at.x, at.x + LIST.2, row - self.disk_top);
            let chosen = self.under(disk);
            let ink = tile(c, place, Hit::Disk(row), chosen, self.focus == Focus::Disks);
            c.icon(places::icon(&disk.path), place.x + 12, place.y + 8, 20, chosen.then_some(look.accent));
            let room = place.w - 44 - if disk.locked { 30 } else { 8 };
            c.short(BODY, Rect::new(place.x + 44, place.y, room, place.h), &disk.title, ink);
            if disk.locked {
                c.icon(icons::LOCK, place.right() - 24, place.y + 10, 16, Some(look.dim));
            }
        }
        let left = at.x + LIST.2;
        let slow = self.reading.is_some() && self.slow;
        if self.shown.is_empty() && (slow || self.reading.is_none() && !self.folder.is_empty()) {
            let text = env.say(if slow { "folder.reading" } else { "folder.empty" });
            c.center(BODY, Rect::new(left, at.y, at.right() - left, at.h), text, look.dim);
        }
        for row in self.top..self.shown.len().min(self.top + ROWS) {
            let item = &self.all[self.shown[row]];
            let place = plate(left, at.right(), row - self.top);
            let chosen = self.pick == Some(row);
            let ink = tile(c, place, Hit::Row(row), chosen, self.focus == Focus::Rows);
            c.icon(icon_of(&item.name, item.info.folder), place.x + 12, place.y + 8, 20, (chosen && !item.info.folder).then_some(look.accent));
            let name = places::folder_title(env.words, &self.folder, &item.name);
            let name = env.screen.fit_file(BODY, name, at.right() - 220 - place.x - 44);
            c.text(BODY, place.x + 44, place.y, place.h, &name, ink);
            if !item.info.folder && !item.info.link {
                c.right(SMALL, at.right() - 140, place.y, place.h, &size(env, item.info.size), look.dim);
            }
            if item.info.modified != 0 {
                let date = Date::of(item.info.modified.wrapping_add_signed(self.zone));
                c.right(SMALL, at.right() - 16, place.y, place.h, &format!("{:02}.{:02}.{}", date.day, date.month, date.year), look.dim);
            }
        }
        if self.shown.len() > ROWS {
            let (count, high) = (self.shown.len() as i32, ROWS as i32 * ROW);
            let thumb = (high * ROWS as i32 / count).max(24);
            let y = at.y + PAD + (high - thumb) * self.top as i32 / (count - ROWS as i32);
            c.steps.round(Rect::new(at.right() - 6, y, 4, thumb), if self.pulling || self.aim.hot == Some(Hit::Track) { look.accent } else { look.edge }, 2);
            c.zones.push(Zone { at: Rect::new(at.right() - 8, at.y + PAD, 8, high), act: Hit::Track });
        }
    }
    fn draw_tip(&self, env: &Env, c: &mut Canvas<Hit>, at: Rect) {
        let Some(hot) = self.aim.hot.filter(|_| self.aim.tip) else { return };
        let row = |row: usize| self.shown.get(row).map(|at| self.all[*at].name.as_str());
        let short = |name: &str| env.screen.width(BODY, name) > 772 - LIST.2 - 220 - 52;
        let (text, keys): (String, &str) = match hot {
            Hit::Close | Hit::Button(1) => (env.say("cancel").into(), "Esc"),
            Hit::Up => (env.say("tip.up").into(), "Alt+↑"),
            Hit::Fresh => (env.say("tip.folder").into(), "Ctrl+Shift+N"),
            Hit::Codec => (env.say(if self.saving { "tip.codec.save" } else { "tip.codec.open" }).into(), ""),
            Hit::Kind => (env.say(if self.saving { "tip.kind.save" } else { "tip.kind" }).into(), ""),
            Hit::Button(_) if self.saving && self.locked() => (env.say("disk.locked").into(), ""),
            Hit::Button(_) => (env.say(if self.saving { "tip.save" } else { "tip.open" }).into(), "Enter"),
            // Имя не поместилось в строку — показываем целиком.
            Hit::Row(number) => match row(number).filter(|name| short(name)) {
                Some(name) => (name.into(), ""),
                None => return,
            },
            _ => return,
        };
        if let Some(near) = c.zones.iter().rev().find(|zone| zone.act == hot).map(|zone| zone.at) {
            over::tip(c, near, at, &text, keys);
        }
    }
}
/// Поле имени в окне, которое стоит здесь.
fn name_field(at: Rect) -> Rect {
    Rect::new(at.x + 140, at.y + 336, at.w - 164, 44)
}
/// Расширение имени. «Отчёт за 30.12» — это не расширение «12».
fn tail(name: &str) -> Option<&str> {
    let (_, tail) = name.rsplit_once('.')?;
    ((1..=5).contains(&tail.len()) && tail.bytes().all(|sign| sign.is_ascii_alphanumeric()) && tail.bytes().any(|sign| sign.is_ascii_alphabetic())).then_some(tail)
}
/// Имя без расширения.
fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}
pub fn codec_name(env: &Env, codec: Option<Encoding>) -> &'static str {
    match codec {
        None => env.say("codec.guess"),
        Some(Encoding::Utf8) => "UTF-8",
        Some(Encoding::Cp1251) => "Windows-1251",
        Some(Encoding::Cp866) => "DOS 866",
        Some(Encoding::Koi8r) => "KOI8-R",
        Some(Encoding::Utf16Le | Encoding::Utf16Be) => "UTF-16",
    }
}
/// Размер файла словами: «208 КБ». Меньше килобайта — тоже «1 КБ»: ноль выглядел бы как пустой файл.
pub fn size(env: &Env, bytes: u64) -> String {
    match bytes {
        0 => format!("0 {}", env.say("unit.kb")),
        1..=1_048_575 => format!("{} {}", bytes.div_ceil(1024), env.say("unit.kb")),
        _ => format!("{} {}", bytes.div_ceil(1 << 20), env.say("unit.mb")),
    }
}
