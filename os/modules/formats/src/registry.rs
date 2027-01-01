//! Реестр: какие форматы есть на дисках и как узнать, что за файл перед нами.
//!
//! Модули форматов лежат в папках `SYSTEM31/FORMATS` на любых дисках (`abi/formats.h`). Здесь читаются их описания `format.txt`:
//! сами программы при этом не запускаются.
use os::{
    Error, Result,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    files::Files,
};

/// Примета формата в содержимом файла.
enum Mark {
    /// С этого места — такие байты; `None` — любой байт.
    At(usize, Vec<Option<u8>>),
    /// Текст XML, и этот тег встречается в нём раньше, чем `<html`: иначе это страница, а не файл такого формата.
    Xml(String),
}
impl Mark {
    fn fits(&self, head: &[u8]) -> bool {
        match self {
            Mark::At(from, bytes) => {
                head.len() >= from + bytes.len() && bytes.iter().zip(&head[*from..]).all(|(want, have)| want.is_none_or(|want| want == *have))
            }
            Mark::Xml(tag) => {
                let head = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head).trim_ascii_start(); // метка UTF-8
                if head.first() != Some(&b'<') {
                    return false;
                }
                let open = format!("<{tag}");
                let ours = |at: usize| head[at..].starts_with(open.as_bytes());
                let page = |at: usize| head[at..].len() >= 5 && head[at..at + 5].eq_ignore_ascii_case(b"<html");
                (0..head.len()).find(|&at| ours(at) || page(at)).is_some_and(ours)
            }
        }
    }
    /// Чем больше байтов названо точно, тем примета надёжнее.
    fn weight(&self) -> usize {
        match self {
            Mark::At(_, bytes) => bytes.iter().flatten().count(),
            Mark::Xml(tag) => tag.len(),
        }
    }
}

pub struct Format {
    pub kind: u32,
    /// Короткое имя: `jpeg`.
    pub id: String,
    /// Имя для человека: `JPEG`.
    pub name: String,
    pub mime: String,
    /// Другие его имена у серверов.
    mimes: Vec<String>,
    /// Умеет играть прямой эфир: поток, у которого не видно конца.
    pub live: bool,
    /// Расширения имён файлов, строчными буквами.
    pub names: Vec<String>,
    /// Приметы. Внутри одного набора подойти должны все, а наборов может быть несколько: хватит любого.
    marks: Vec<Vec<Mark>>,
    /// Верить расширению, даже если приметы в содержимом нет.
    trust: bool,
    /// Берёт любой файл, похожий на текст.
    any_text: bool,
    /// Свои файлы модуля, которые лежат не рядом с ним: как он их зовёт, какая папка `SYSTEM31` и какие там имена.
    files: Vec<(String, String, String)>,
    /// Расширения файлов, которые лежат рядом с тем, что открывают: набор звуков песни.
    beside: Vec<String>,
    /// Папка модуля: в ней `program.elf`.
    pub module: String,
    /// Модуль самой ОС. Остальные принесли на картах.
    ours: bool,
}
impl Format {
    /// Ещё одна примета в последний набор.
    fn mark(&mut self, mark: Mark) {
        match self.marks.last_mut() {
            Some(set) => set.push(mark),
            None => self.marks.push(os::alloc::vec![mark]),
        }
    }
    /// Насколько содержимое похоже на этот формат: сколько байтов приметы совпало. `None` — не похоже.
    fn alike(&self, head: &[u8]) -> Option<usize> {
        let fitting = self.marks.iter().filter(|set| !set.is_empty() && set.iter().all(|mark| mark.fits(head)));
        fitting.map(|set| set.iter().map(Mark::weight).sum()).max()
    }
    pub fn about(&self, number: usize) -> formats_about {
        let mut about = formats_about { number: number as u32, kind: self.kind, ..Default::default() };
        let put = |to: &mut [u8], text: &str| {
            let size = text.floor_char_boundary(to.len() - 1); // букву пополам не режем; последний байт — нуль
            to[..size].copy_from_slice(&text.as_bytes()[..size]);
        };
        put(&mut about.id, &self.id);
        put(&mut about.name, &self.name);
        put(&mut about.mime, &self.mime);
        put(&mut about.names, &self.names.join(" "));
        about
    }
}

/// Байты из шестнадцатеричной записи: `FF D8 ??`. `??` — любой байт.
fn bytes(words: &[&str]) -> Option<Vec<Option<u8>>> {
    if words.is_empty() || words.len() > 64 {
        return None;
    }
    words.iter().map(|word| if *word == "??" { Some(None) } else { u8::from_str_radix(word, 16).ok().filter(|_| word.len() == 2).map(Some) }).collect()
}

/// Разобрать `format.txt`. `None` — в нём ошибка: такой модуль не берём целиком, чтобы не работать с половиной описания.
/// Незнакомые строки пропускаем: их может знать более новая ОС.
pub fn parse(text: &str, module: &str) -> Option<Vec<Format>> {
    let mut kind = 0;
    let mut formats: Vec<Format> = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        let (key, rest) = (words[0], &words[1..]);
        if key == "kind" {
            kind = match rest {
                ["picture"] => FORMATS_PICTURE,
                ["text"] => FORMATS_TEXT,
                ["sound"] => FORMATS_SOUND,
                ["video"] => FORMATS_VIDEO,
                ["archive"] => FORMATS_ARCHIVE,
                _ => return None,
            };
            continue;
        }
        if key == "format" {
            let id = *rest.first()?;
            let good = !id.is_empty() && id.len() < 16 && id.bytes().all(|sign| sign.is_ascii_lowercase() || sign.is_ascii_digit() || sign == b'-');
            if !good || kind == 0 || rest.len() < 2 {
                return None;
            }
            let name = line[line.find(id)? + id.len()..].trim();
            formats.push(Format {
                kind,
                id: id.into(),
                name: name.into(),
                mime: String::new(),
                mimes: Vec::new(),
                live: false,
                names: Vec::new(),
                marks: Vec::new(),
                trust: false,
                any_text: false,
                files: Vec::new(),
                beside: Vec::new(),
                module: module.into(),
                ours: module.starts_with("/sys/"),
            });
            continue;
        }
        let now = formats.last_mut()?; // остальные строки — о формате, а он ещё не назван
        match (key, rest) {
            ("mime", [mime, others @ ..]) => {
                now.mime = (*mime).into();
                now.mimes = others.iter().map(|other| (*other).into()).collect();
            }
            ("plays", ["live"]) => now.live = true,
            ("names", names) if !names.is_empty() => now.names.extend(names.iter().map(|name| name.to_ascii_lowercase())),
            ("starts", words) => now.mark(Mark::At(0, bytes(words)?)),
            ("at", [from, words @ ..]) => now.mark(Mark::At(from.parse().ok().filter(|from| *from < FORMATS_HEAD as usize)?, bytes(words)?)),
            ("xml", [tag]) if tag.bytes().all(|sign| sign.is_ascii_alphanumeric()) => now.mark(Mark::Xml((*tag).into())),
            ("or", []) if now.marks.last().is_some_and(|set| !set.is_empty()) => now.marks.push(Vec::new()),
            ("trust", ["name"]) => now.trust = true,
            ("any", ["text"]) => now.any_text = true,
            // Только внутри SYSTEM31: модуль не вправе просить чужие файлы.
            ("file", [name, path]) => {
                let (folder, names) =
                    path.strip_prefix("SYSTEM31/")?.split_once('/').filter(|(folder, names)| !folder.starts_with('.') && !names.contains('/'))?;
                now.files.push(((*name).into(), folder.into(), names.to_ascii_lowercase()));
            }
            ("beside", extensions) if !extensions.is_empty() => now.beside.extend(extensions.iter().map(|one| one.to_ascii_lowercase())),
            ("mime" | "names" | "at" | "xml" | "any" | "or" | "trust" | "file" | "beside", _) => return None,
            _ => {}
        }
    }
    (!formats.is_empty()).then_some(formats)
}

#[derive(Default)]
pub struct Registry {
    pub formats: Vec<Format>,
    /// Какие диски были готовы, когда мы смотрели в последний раз, и когда это было.
    disks: Vec<String>,
    looked: u64,
    /// Когда описания читали в последний раз; 0 — ещё ни разу.
    scanned: u64,
    /// Сколько папок `SYSTEM31/FORMATS` нашлось на дисках. Ни одной — модулей форматов нет вовсе, и положить их некуда.
    pub folders: usize,
}
impl Registry {
    /// Прочитать описания всех модулей со всех дисков. Диск самой ОС — первым, и формат с уже занятым коротким именем не берём:
    /// что лежит в ОС, главнее того, что на картах.
    pub fn scan(&mut self, files: &Files) {
        let mut formats: Vec<Format> = Vec::new();
        let folders = files.system_folders("FORMATS");
        self.folders = folders.len();
        for folder in folders {
            let Ok(list) = files.list(&folder) else { continue };
            let mut names: Vec<String> =
                list.into_iter().filter(|(name, info)| info.folder && name.to_ascii_lowercase().ends_with(".format")).map(|(name, _)| name).collect();
            names.sort();
            for name in names {
                let module = format!("{folder}/{name}");
                let path = format!("{module}/format.txt");
                // Описание — несколько строк. Большой файл на этом месте — не описание.
                let text = files.info(&path).ok().filter(|info| info.size <= 4096).and_then(|_| files.read(&path).ok());
                match text.as_deref().and_then(|text| core::str::from_utf8(text).ok()).and_then(|text| parse(text, &module)) {
                    Some(found) => found.into_iter().for_each(|one| {
                        if formats.iter().all(|taken| taken.id != one.id) {
                            formats.push(one);
                        }
                    }),
                    None => os::warn!("format module {module} skipped: no good format.txt"),
                }
            }
        }
        self.formats = formats;
    }
    /// Диски могли смениться: тогда читаем описания заново. На диски смотрим не чаще раза в две секунды: спросить их — тоже работа.
    /// `anyway` — читать заново, даже если диски те же: формата не нашлось, а модуль могли только что положить. И это — не чаще
    /// раза в две секунды: иначе папка с сотней незнакомых файлов заставила бы перечитывать диски сто раз подряд.
    /// Ответ — читали ли заново.
    pub fn refresh(&mut self, files: &Files, anyway: bool) -> bool {
        const PAUSE: u64 = 2_000_000;
        let now = os::clock_us().max(1);
        if anyway {
            if self.scanned != 0 && now < self.scanned + PAUSE {
                return false;
            }
        } else {
            if self.looked != 0 && now < self.looked + PAUSE {
                return false;
            }
            self.looked = now;
            let disks: Vec<String> = files.disks().unwrap_or_default().into_iter().map(|volume| volume.name).collect();
            if disks == self.disks && self.scanned != 0 {
                return false;
            }
            self.disks = disks;
        }
        self.scanned = now;
        self.scan(files);
        true
    }
    /// Где лежит свой файл модуля, который он зовёт `name`: рядом с ним, а если так сказано в описании — в папке `SYSTEM31` любого диска или
    /// рядом с файлом `opened`, который модуль сейчас читает.
    pub fn own_file(&self, files: &Files, module: &str, format: &str, opened: &str, name: &str) -> Result<String> {
        if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\', '\0']) {
            return Err(Error::BAD_VALUE);
        }
        let ours = self.formats.iter().find(|one| one.module == module && one.id == format);
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension).to_ascii_lowercase();
        if ours.is_some_and(|format| format.beside.contains(&extension)) {
            // Песню могли открыть по ссылке или из библиотеки, а соседи у неё — там, где она лежит на самом деле.
            let real = files.real(opened).unwrap_or_else(|_| opened.into());
            let folder = real.rsplit_once('/').map(|(folder, _)| folder).filter(|folder| !folder.is_empty()).ok_or(Error::NOT_FOUND)?;
            // На чужих дисках большие и маленькие буквы бывают разными: сравниваем без них.
            let same = files.list(folder)?.into_iter().find(|(one, info)| !info.folder && one.eq_ignore_ascii_case(name));
            return same.map(|(one, _)| format!("{folder}/{one}")).ok_or(Error::NOT_FOUND);
        }
        let Some((_, folder, names)) = ours.and_then(|format| format.files.iter().find(|file| file.0 == name)) else {
            return Ok(format!("{module}/{name}"));
        };
        let fits = |name: &str| match names.split_once('*') {
            Some((start, end)) => name.len() >= start.len() + end.len() && name.starts_with(start) && name.ends_with(end),
            None => name == names,
        };
        let first = |folder: String| {
            let list = files.list(&folder).ok()?;
            let mut names: Vec<(String, String)> =
                list.into_iter().filter(|(name, info)| !info.folder && !name.starts_with('.')).map(|(name, _)| (name.to_ascii_lowercase(), name)).collect();
            names.sort();
            names.into_iter().find(|(small, _)| fits(small)).map(|(_, name)| format!("{folder}/{name}"))
        };
        files.system_folders(folder).into_iter().find_map(first).ok_or(Error::NOT_FOUND)
    }
    /// Кто сыграет прямой эфир с таким именем вида данных: «audio/mpeg; charset=utf-8». Начало потока формата не выдаст: слушать станцию
    /// начинают с середины, и первый байт может быть любым.
    pub fn live(&self, mime: &str) -> Option<usize> {
        let mime = mime.split(';').next().unwrap_or("").trim();
        let named = |format: &Format| core::iter::once(&format.mime).chain(&format.mimes).any(|name| !name.is_empty() && name.eq_ignore_ascii_case(mime));
        self.formats.iter().position(|format| format.live && format.kind == FORMATS_SOUND && named(format))
    }
    /// Что это за файл: `name` — его имя (можно пустое), `head` — начало содержимого. `kind` — искать только среди этого вида.
    ///
    /// Модули самой ОС спрашиваем первыми. Модуль с карты берёт только те файлы, которых не взял ни один из них: иначе он назвал бы себе примету подлиннее,
    /// и песни с картинками, которые ОС играла сама, уходили бы к нему. Текст — последним: на него похоже почти всё.
    pub fn find(&self, name: &str, head: &[u8], kind: Option<u32>) -> Option<usize> {
        let extension = name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default();
        let known = |ours: bool| {
            let mine = || self.formats.iter().enumerate().filter(move |(_, format)| format.ours == ours);
            // 1. По содержимому: имя могло соврать. Из подошедших — тот, чья примета длиннее, а среди равных — первый.
            let by_content =
                mine().filter_map(|(number, format)| Some((format.alike(head)?, usize::MAX - number))).max().map(|(_, number)| usize::MAX - number);
            // 2. По расширению — те форматы, у которых примет в содержимом нет, и те, что велели ему верить.
            let named = |format: &Format| (format.marks.is_empty() || format.trust) && !extension.is_empty() && format.names.contains(&extension);
            by_content.or_else(|| mine().find(|(_, format)| named(format)).map(|(number, _)| number))
        };
        // 3. Всё, что похоже на текст: нулевых байтов в тексте не бывает.
        let by_guess = || self.formats.iter().position(|format| format.any_text && !head.contains(&0));
        known(true).or_else(|| known(false)).or_else(by_guess).filter(|&number| kind.is_none_or(|kind| kind == self.formats[number].kind))
    }
}
