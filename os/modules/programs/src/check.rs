//! «Проверить»: скачать программу оттуда, где её выложил автор, и сверить с той, что лежит на диске.
//!
//! Сеть нужна только здесь и только по просьбе человека. Адрес берётся из памяти ОС (`origin.rs`), а не из самой программы; из неё — лишь пока ОС её ещё не
//! запускала. По адресу лежит сам `program.elf` или архив ZIP с папкой приложения. Скачанное на диск не пишем.
use crate::{app, archive::Stream, hex::Mark, origin::field, sha256::sha256};
use core::time::Duration;
use os::{
    Request, Result,
    abi::*,
    alloc::{format, string::String},
    files::Files,
    http::{self, Url},
    worker::Worker,
};

pub struct Job {
    pub request: Request,
    pub files: &'static Files,
    pub bundle: String,
    pub link: String,
    /// Адрес помнит ОС; иначе его назвала сама программа, которую и проверяют.
    pub known: bool,
}
pub static CHECKS: Worker<Job, ()> = Worker::new();

/// Отказ с этим числом — о самой программе: её не прочесть с диска. До сервера дело не дошло.
pub const HERE: u32 = 1;

/// Столько сервер может молчать.
const SILENCE: Duration = Duration::from_secs(30);

/// Можно ли верить ответу с этого адреса. Без защиты его мог бы подменить любой на пути; своя домашняя сеть — исключение.
fn trusted(url: &Url) -> bool {
    url.secure || url.host.ends_with(".local")
}

fn address(link: &str) -> Option<Url> {
    Url::parse(link).filter(trusted)
}
/// С каким сервером будет сверка; `None` — ни с каким: адреса, которому можно верить, нет.
pub fn host(link: &str) -> Option<String> {
    address(link).map(|url| url.host)
}

pub fn serve(job: Job, _: &dyn Fn(())) {
    let Job { request, files, bundle, link, known } = job;
    let Some(url) = address(&link) else {
        let _ = request.reply(0, [PROGRAMS_CHECK_NO_LINK, known.into(), 0, 0], &[]);
        return;
    };
    // Свой файл прочитан и отпущен раньше, чем придёт чужой: оба сразу в памяти не лежат.
    let ours = app::papers(files, &bundle).and_then(|papers| Ok((papers, sha256(&[&app::read(files, &bundle)?]))));
    let _ = match ours {
        Err(why) => request.refuse_with(why, [HERE, 0, 0, 0], &[]),
        Ok((papers, mark)) => match check(&request, &url, &papers, &mark) {
            Ok((verdict, text)) => request.reply(0, [verdict, known.into(), 0, 0], text.as_bytes()),
            Err(why) => request.refuse(why),
        },
    };
}
fn check(request: &Request, url: &Url, papers: &str, mark: &Mark) -> Result<(u32, String)> {
    let reply = http::get(url, &[], SILENCE, |_| ())?;
    let host = format!("host {}\n", url.host);
    // Сервер вправе отослать нас на другой адрес, но не с защищённого на открытый: там ответ мог бы подменить любой.
    if reply.status != 200 || !trusted(&reply.url) || (url.secure && !reply.url.secure) {
        return Ok((PROGRAMS_CHECK_NOTHING, format!("{host}status {}\n", reply.status)));
    }
    let mut stream = Stream::new(reply, request, SILENCE);
    let found = if stream.starts(b"PK\x03\x04")? {
        loop {
            let Some(image) = stream.program()? else { break None };
            if let Some(found) = compare(&image, mark, papers) {
                break Some(found);
            }
        }
    } else {
        stream.rest()?.and_then(|image| compare(&image, mark, papers))
    };
    Ok(found.map_or((PROGRAMS_CHECK_NOTHING, host.clone()), |(verdict, text)| (verdict, host + &text)))
}
/// Сверить скачанное с нашим. `None` — это вообще не та программа.
fn compare(image: &[u8], mark: &Mark, papers: &str) -> Option<(u32, String)> {
    let there = app::papers_of(image).ok()?;
    let same = |keys: &[&str]| keys.iter().all(|key| field(&there, key) == field(papers, key));
    if !same(&["name"]) {
        return None;
    }
    // Файл другой. Другая версия — в порядке вещей; та же самая — нет.
    let verdict = match () {
        _ if sha256(&[image]) == *mark => PROGRAMS_CHECK_SAME,
        _ if same(&["version", "build"]) => PROGRAMS_CHECK_DIFFERS,
        _ => PROGRAMS_CHECK_OTHER,
    };
    Some((verdict, format!("version {}\nbuild {}\n", field(&there, "version"), field(&there, "build"))))
}
