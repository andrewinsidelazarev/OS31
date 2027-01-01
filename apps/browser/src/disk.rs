//! Диск: шрифты, свои записи браузера и папка для скачанного.
//!
//! ШРИФТЫ лежат в папке `SYSTEM31/FONTS` любого диска. Целиком файл в память не берётся: из него читают таблицы, а рисунок буквы — когда она
//! впервые понадобится.
//!
//! СВОИ ЗАПИСИ — печенье сайтов, их записки, закладки и где человек был — лежат в `/data`: это папка программы, и чужим её не видно.
use os::{
    Mutex, Result,
    abi::*,
    alloc::{boxed::Box, format, string::String, vec::Vec},
    files::{File, Files},
};
use web::{
    font::{Fonts, ttf::{Face, Source}},
    shared::{Cookie, Shared, Store},
};

/// Связь со службой файлов. Она одна и живёт до конца программы: из неё читают шрифты.
static FILES: Mutex<Option<&'static Files>> = Mutex::new(None);
pub fn files() -> Result<&'static Files> {
    let mut place = FILES.lock();
    if let Some(files) = *place {
        return Ok(files);
    }
    let files: &'static Files = Box::leak(Box::new(Files::open()?));
    *place = Some(files);
    Ok(files)
}

struct FontFile(File<'static>);
impl Source for FontFile {
    fn read(&mut self, at: u32, to: &mut [u8]) -> bool {
        let mut done = 0;
        while done < to.len() {
            match self.0.read_at(u64::from(at) + done as u64, &mut to[done..]) {
                Ok(got) if got > 0 => done += got,
                _ => return false,
            }
        }
        true
    }
}
/// Столько начертаний берём самое большее: у каждого в памяти лежат таблицы.
const FACES: usize = 12;
/// Прибавить к набору шрифты дисков. Первыми — те, что похожи на обычные шрифты сайтов: без засечек, с засечками, печатной машинки.
pub fn fonts(fonts: &mut Fonts) -> usize {
    let Ok(files) = files() else { return 0 };
    let mut found: Vec<(usize, String)> = Vec::new();
    for folder in files.system_folders("FONTS") {
        for (name, info) in files.list(&folder).unwrap_or_default() {
            let small = name.to_lowercase();
            if info.folder || !small.ends_with(".ttf") {
                continue;
            }
            let known = ["liberationsans-", "liberationserif-", "liberationmono-"].iter().position(|start| small.starts_with(start));
            if !found.iter().any(|(_, path)| path.ends_with(&format!("/{name}"))) {
                found.push((known.unwrap_or(9), format!("{folder}/{name}")));
            }
        }
    }
    found.sort();
    let mut count = 0;
    for (_, path) in found {
        if count == FACES {
            break;
        }
        let Ok(file) = files.file(&path, FILES_FOR_READ) else { continue };
        match Face::open(Box::new(FontFile(file)), 0) {
            Ok(face) => {
                fonts.add(face);
                count += 1;
            }
            Err(why) => os::warn!("{} is not a font for us: {:?}", path, why),
        }
    }
    web::font::signs().into_iter().for_each(|face| fonts.add(face));
    count
}

// ---- Свои записи ----

/// Прочитать свою запись целиком.
pub fn read(name: &str) -> Option<String> {
    let data = files().ok()?.read(&format!("/data/{name}")).ok()?;
    String::from_utf8(data).ok()
}
/// Записать: рядом, под другим именем, и только потом на место прежней — выключат питание посередине, и прежняя цела.
pub fn write(name: &str, text: &str) -> Result {
    let files = files()?;
    let path = format!("/data/{name}");
    let (file, part) = files.fresh(&path)?;
    let done = file.write_at(0, text.as_bytes()).and_then(|()| file.close()).and_then(|()| files.replace(&part, &path));
    if done.is_err() {
        let _ = files.remove(&part);
    }
    done
}
/// Знаки, которые в записях разделяют поля и строки, внутри слов пишем иначе.
fn quoted(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}
fn plain(text: &str) -> String {
    let (mut out, mut letters) = (String::with_capacity(text.len()), text.chars());
    while let Some(letter) = letters.next() {
        out.push(match letter {
            '\\' => match letters.next() {
                Some('t') => '\t',
                Some('n') => '\n',
                Some('r') => '\r',
                Some(other) => other,
                None => break,
            },
            letter => letter,
        });
    }
    out
}
pub fn row(parts: &[&str]) -> String {
    parts.iter().map(|part| quoted(part)).collect::<Vec<_>>().join("\t") + "\n"
}
pub fn rows(text: &str) -> impl Iterator<Item = Vec<String>> + '_ {
    text.lines().map(|line| line.split('\t').map(plain).collect())
}
/// Печенье и записки сайтов — текстом. Печенье без срока живёт, пока открыт браузер: его не пишем.
pub fn sites(shared: &Shared, now: f64) -> String {
    let mut out = String::new();
    for cookie in shared.cookies.iter().filter(|cookie| cookie.until > now) {
        let marks: String = [(cookie.wide, 'w'), (cookie.secure, 's'), (cookie.hidden, 'h')].iter().filter(|(on, _)| *on).map(|(_, mark)| mark).collect();
        out += &row(&["cookie", &cookie.host, &cookie.path, &cookie.name, &cookie.value, &marks, &format!("{}", cookie.until as u64)]);
    }
    for (site, store) in &shared.local {
        for name in store.names() {
            out += &row(&["note", site, &name, store.get(&name).unwrap_or("")]);
        }
    }
    out
}
pub fn take_sites(shared: &mut Shared, text: &str) {
    for parts in rows(text) {
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        match parts[..] {
            ["cookie", host, path, name, value, marks, until] => shared.cookies.push(Cookie {
                name: name.into(),
                value: value.into(),
                host: host.into(),
                wide: marks.contains('w'),
                path: path.into(),
                secure: marks.contains('s'),
                hidden: marks.contains('h'),
                until: until.parse::<u64>().unwrap_or(0) as f64,
            }),
            ["note", site, name, value] => {
                shared.local.entry(site.into()).or_insert_with(Store::default).set(name, value);
            }
            _ => {}
        }
    }
}
