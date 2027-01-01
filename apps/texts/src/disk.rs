//! Диск: шрифты и документы.
//!
//! ШРИФТЫ лежат в папке `SYSTEM31/FONTS` любого диска. Целиком файл в память не берётся: ядро читает из него таблицы, а
//! рисунок каждой буквы — когда она впервые понадобится (`engine::ttf`). Файлов при этом бывает много, а держать открытыми
//! ОС разрешает программе только 48. Поэтому открыты те `OPEN_MOST`, что были нужны последними, а остальные открываются сами,
//! когда до них дойдёт дело.
//!
//! СОХРАНЕНИЕ. Новый текст пишется в соседний файл, и только когда он лёг на диск целиком, занимает место прежнего. Evo
//! могут сбросить в любой миг: тогда на диске останется либо старый документ, либо новый, но не половина.
use crate::places;
use engine::{
    catalog::Catalog,
    doc::{Doc, Object},
    docx,
    fonts::Book,
    plain::{self, Encoding, Ends, Plain},
    rich::{self, Lost, Trouble},
    rtf,
    ttf::{self, Face, Source},
};
use os::{
    Mutex, Result,
    abi::*,
    alloc::{boxed::Box, format, string::String, vec::Vec},
    files::{File, Files},
};

/// Файл шрифта для ядра: оно просит у него байты с нужного места.
struct FontFile {
    files: &'static Files,
    path: String,
}
/// Открытые сейчас файлы шрифтов: путь, файл и когда он был нужен в последний раз; второе число — счётчик обращений.
static OPEN: Mutex<(Vec<(String, File<'static>, u32)>, u32)> = Mutex::new((Vec::new(), 0));
const OPEN_MOST: usize = 16;
impl Source for FontFile {
    fn read(&mut self, at: u32, to: &mut [u8]) -> bool {
        let mut guard = OPEN.lock();
        let (list, clock) = &mut *guard;
        // Два захода: карту могли вынуть и вставить снова, и тогда прежний открытый файл мёртв, а новый — жив.
        for _ in 0..2 {
            *clock += 1;
            let found = list.iter().position(|(path, ..)| *path == self.path);
            let number = found.unwrap_or(list.len());
            if found.is_none() {
                let Ok(file) = self.files.file(&self.path, FILES_FOR_READ) else { return false };
                list.push((self.path.clone(), file, *clock));
            }
            list[number].2 = *clock;
            if whole(&list[number].1, at, to) {
                if list.len() > OPEN_MOST
                    && let Some(old) = (0..list.len()).min_by_key(|&one| list[one].2)
                {
                    list.swap_remove(old);
                }
                return true;
            }
            list.swap_remove(number);
        }
        false
    }
}
fn whole(file: &File, at: u32, to: &mut [u8]) -> bool {
    let mut done = 0;
    while done < to.len() {
        match file.read_at(u64::from(at) + done as u64, &mut to[done..]) {
            Ok(got) if got > 0 => done += got,
            _ => return false, // файл кончился раньше или диск отказал
        }
    }
    true
}
/// Столько памяти может занять в куче один шрифт: таблицы знаков, ширин и мест глифов.
const FONT_ROOM: usize = 256 << 10;

/// Прочитать все шрифты. Негодный файл пропускаем: из-за одного испорченного шрифта программа не должна остаться без
/// остальных. Одинаковые начертания с разных дисков берём один раз — с того, что нашёлся первым (диск ОС).
pub fn fonts(files: &'static Files) -> Book {
    let mut book = Book::new();
    for folder in files.system_folders("FONTS") {
        let mut names: Vec<String> = files.list(&folder).unwrap_or_default().into_iter().filter(|(_, info)| !info.folder).map(|(name, _)| name).collect();
        names.retain(|name| name.to_lowercase().ends_with(".ttf"));
        names.sort();
        for name in names {
            match font(files, &mut book, format!("{folder}/{name}")) {
                Err(Error::Memory) => {
                    os::warn!("texts: no memory for more fonts, {} skipped", name);
                    return book;
                }
                Err(Error::Bad(why)) => os::warn!("texts: {} is not a font for us: {:?}", name, why),
                Ok(()) => {}
            }
        }
    }
    book
}
/// Почему шрифт не взяли.
pub enum Error {
    Memory,
    Bad(ttf::Error),
}
/// Прибавить к набору один файл.
pub fn font(files: &'static Files, book: &mut Book, path: String) -> Result<(), Error> {
    os::fits(FONT_ROOM).map_err(|_| Error::Memory)?;
    let face = Face::open(Box::new(FontFile { files, path }), 0).map_err(Error::Bad)?;
    if !book.holds(&face) {
        book.add(face);
    }
    Ok(())
}
/// Каталог шрифтов, которые можно скачать: тот, что собран вместе с программой, или с карты, если там новее.
pub fn catalog(files: &Files) -> Catalog {
    let own = Catalog::parse(include_str!("../fonts.txt"));
    let found = files.system_folders("FONTS").into_iter().filter_map(|folder| files.read(&format!("{folder}/catalog.txt")).ok());
    found.map(|bytes| Catalog::parse(&String::from_utf8_lossy(&bytes))).filter(|one| one.version > own.version).max_by_key(|one| one.version).unwrap_or(own)
}

pub fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

/// Чем записан документ.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format {
    Text(Encoding),
    Rtf,
    Docx,
}
impl Format {
    /// Расширение имени.
    pub fn tail(self) -> &'static str {
        match self {
            Format::Text(_) => "txt",
            Format::Rtf => "rtf",
            Format::Docx => "docx",
        }
    }
}
/// Как был записан файл: вид, метка в его начале, концы строк. Таким же он и сохранится.
#[derive(Clone, Copy)]
pub struct Like {
    pub format: Format,
    pub mark: bool,
    pub ends: Ends,
}
impl Like {
    pub const NEW: Like = Like { format: Format::Text(Encoding::Utf8), mark: false, ends: Ends::CrLf };
}
/// Открытый файл.
pub struct Opened {
    pub doc: Doc,
    pub like: Like,
    /// Чего из файла не взяли.
    pub lost: Lost,
}

/// Прочитать документ или простой текст: что это, видно по самому файлу, а не по имени. Кодировку текста назвал человек, а
/// `None` — угадать. Отказ — ключ слов, которые его объясняют.
pub fn open(files: &Files, path: &str, encoding: Option<Encoding>, tell: &mut dyn FnMut(usize, usize)) -> Result<Opened, &'static str> {
    let mut read = || {
        // Байты файла и текст в UTF-8 какое-то время лежат в памяти вместе, а русский текст в UTF-8 вдвое длиннее.
        let size = files.info(path)?.size as usize;
        os::fits(size * 3)?;
        let (file, mut bytes) = (files.file(path, FILES_FOR_READ)?, Vec::with_capacity(size));
        loop {
            let from = bytes.len();
            bytes.resize(from + PIECE.min(size.max(from + 1) - from), 0);
            let got = file.read_at(from as u64, &mut bytes[from..])?;
            bytes.truncate(from + got);
            if got == 0 {
                return Ok(bytes);
            }
            tell(bytes.len(), size);
        }
    };
    let bytes = read().map_err(|why| if why == os::Error::NOT_FOUND { "no.file" } else { places::reason(why) })?;
    let rich = |format: Format, read: fn(&[u8]) -> Result<rich::Opened, Trouble>| match read(&bytes) {
        Ok(rich::Opened { doc, lost }) => Ok(Opened { doc, like: Like { format, ..Like::NEW }, lost }),
        Err(Trouble::Locked) => Err("file.locked"),
        Err(Trouble::Broken) => Err("file.broken"),
        Err(Trouble::Alien) => Err("kind.other"),
    };
    if rtf::is(&bytes) {
        return rich(Format::Rtf, rtf::read);
    }
    if docx::is_old(&bytes) {
        return Err("kind.doc");
    }
    if docx::is(&bytes) || docx::is_compound(&bytes) {
        os::fits(docx::room(&bytes)).map_err(places::reason)?;
        return rich(Format::Docx, docx::read);
    }
    // Нулевой байт в тексте бывает только у UTF-16, а её выдаёт метка в начале. Значит, это программа или картинка.
    let wide = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    if !wide && bytes[..bytes.len().min(65536)].contains(&0) {
        return Err("not.text");
    }
    let Plain { text, encoding, mark, ends } = plain::decode(&bytes, encoding.filter(|_| !wide));
    Ok(Opened { doc: Doc::from_plain(text), like: Like { format: Format::Text(encoding), mark, ends }, lost: Lost::default() })
}
/// Байты документа с оформлением. `None` — не хватит памяти: файл собирается в ней целиком.
pub fn rich(doc: &Doc, format: Format) -> Option<Vec<u8>> {
    let text: usize = (0..doc.paras.len()).map(|para| doc.text(para).len() + 200).sum();
    let pictures: usize = doc.objects.iter().map(|object| if let Object::Picture { data, .. } = object { data.len() } else { 0 }).sum();
    // В RTF каждый байт картинки — две буквы, а русская буква — четыре; пока файл растёт, прежний его кусок лежит рядом с новым.
    os::fits((text * 4 + pictures * if format == Format::Rtf { 2 } else { 1 }) * 2).ok()?;
    Some(if format == Format::Rtf { rtf::write(doc) } else { docx::write(doc) })
}
/// Диск принимает вызов не длиннее своего предела; куски по 32 КБ подходят любому.
const PIECE: usize = 32768;

/// Записать файл целиком: сначала рядом, потом на место прежнего. Открыли его через ярлык — пишем туда, куда ярлык ведёт: иначе новый файл встал бы
/// на место ярлыка, а сам документ остался бы прежним.
pub fn save(files: &Files, path: &str, bytes: &[u8], tell: &mut dyn FnMut(usize, usize)) -> Result {
    let path = &match files.real(path) {
        Err(os::Error::NOT_FOUND) => path.into(), // такого файла ещё нет — он и появится
        place => place?,
    };
    let fresh = format!("{path}.new");
    let mut write = || {
        let file = files.file(&fresh, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY)?;
        for (number, piece) in bytes.chunks(PIECE).enumerate() {
            file.write_at((number * PIECE) as u64, piece)?;
            tell(number * PIECE + piece.len(), bytes.len());
        }
        file.sync()?;
        file.close()?;
        files.rename(&fresh, path)
    };
    let done: Result = write();
    if done.is_err() {
        let _ = files.remove(&fresh); // недописанному файлу на диске не место
    }
    done
}
