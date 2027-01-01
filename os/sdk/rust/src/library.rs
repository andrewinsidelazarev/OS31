//! Библиотека: музыка, картинки, видео, документы и программы со всех дисков (`abi/library.h`). В описании модуля нужно
//! `needs library 1.0` и `right files`.
use crate::{Call, Error, Port, Result, Service, abi::*};
use alloc::{string::String, sync::Arc, vec, vec::Vec};

/// Что найти.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Wish {
    /// `LIBRARY_MUSIC` и другие.
    pub kind: u32,
    /// `LIBRARY_ITEMS`, `LIBRARY_ARTISTS`, `LIBRARY_ALBUMS`, `LIBRARY_FOLDERS`.
    pub what: u32,
    /// `LIBRARY_BY_NAME` или `LIBRARY_BY_TIME`.
    pub order: u32,
    /// Слова поиска; пусто — всё.
    pub words: String,
    /// Внутри какой группы: её вид и ключ её строки.
    pub inside: Option<(u32, String)>,
}
/// Файл или группа файлов.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Row {
    pub kind: u32,
    /// Подписи этой песни ещё не прочитаны.
    pub unread: bool,
    /// Сколько файлов в группе; у файла — 1.
    pub count: u32,
    /// Сколько идёт, секунды; 0 — неизвестно.
    pub length: u32,
    pub modified: u32,
    pub size: u64,
    /// Путь файла, а у группы — первого файла в ней.
    pub path: String,
    pub key: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct State {
    pub count: u32,
    /// `LIBRARY_LOOKING`, `LIBRARY_READING` или 0.
    pub doing: u32,
    pub change: u32,
    pub unread: u32,
}

#[derive(Clone)]
pub struct Library(Arc<Service>);
impl Library {
    pub fn open() -> Result<Library> {
        Service::open("library").map(|service| Library(Arc::new(service)))
    }
    pub fn state(&self, kind: u32) -> Result<State> {
        let [count, doing, change, unread] = self.0.call(Call::new(LIBRARY_STATE).args([kind, 0, 0, 0]))?.ret;
        Ok(State { count, doing, change, unread })
    }
    /// В порт придёт `LIBRARY_EV_CHANGED`, когда список станет другим. Служба перезапустилась — подписаться заново.
    pub fn watch(&self, port: &Port) -> Result {
        self.0.watch(LIBRARY_WATCH, &[], port)
    }
    /// Обойти диски заново.
    pub fn refresh(&self) -> Result {
        self.0.call(Call::new(LIBRARY_REFRESH)).map(drop)
    }
    /// Файл или папку удалили: пусть пропадёт из списка сразу.
    pub fn gone(&self, path: &str) -> Result {
        self.0.call(Call::new(LIBRARY_GONE).send(path.as_bytes())).map(drop)
    }
    /// Сказать, что это за программа или чем полна папка: «games/strategy». Пусто — забыть, что о ней говорили. `all` — у папки: и для тех программ
    /// в ней, о которых уже что-то известно. Нужно и право `files.write`.
    pub fn theme(&self, path: &str, theme: &str, all: bool) -> Result {
        self.0.call(Call::new(LIBRARY_THEME).args([all.into(), 0, 0, 0]).send([path, theme].join("\0").as_bytes())).map(drop)
    }
    /// Категория программы, «games/strategy»: что сказал о ней человек, а не сказал — `own`, что она говорит о себе сама. Диски при этом не обходятся.
    pub fn theme_of(&self, path: &str, own: &str) -> Result<String> {
        let mut theme = [0; 64];
        let answer = self.0.call(Call::new(LIBRARY_THEME_OF).send([path, own].join("\0").as_bytes()).receive(&mut theme))?;
        String::from_utf8(theme[..answer.size].to_vec()).map_err(|_| Error::IO)
    }
    pub fn find(&self, wish: &Wish) -> Result<List> {
        let (inside, key) = wish.inside.as_ref().map_or((0, ""), |(what, key)| (*what, key));
        let text = [&*wish.words, key].join("\0");
        let answer = self.0.call(Call::new(LIBRARY_FIND).args([wish.kind, wish.what, wish.order, inside]).send(text.as_bytes()))?;
        Ok(List { service: self.0.clone(), number: answer.ret[0], count: answer.ret[1] as usize, change: answer.ret[2] })
    }
}

/// Найденное. Пока список открыт, он не меняется.
pub struct List {
    service: Arc<Service>,
    number: u32,
    pub count: usize,
    pub change: u32,
}
impl List {
    /// Строки, начиная с этой: сколько поместилось в `size` байтов ответа. Пусто — дальше ничего нет.
    pub fn rows(&self, from: usize, size: usize) -> Result<Vec<Row>> {
        let mut data = vec![0; size];
        let answer = self.service.call(Call::new(LIBRARY_ROWS).args([self.number, from as u32, 0, 0]).receive(&mut data))?;
        let (mut rest, mut rows) = (&data[..answer.size], Vec::new());
        while let Some((head, _)) = rest.split_first_chunk::<24>() {
            let whole = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
            let (row, next) = rest.split_at_checked(usize::from(u16::from_le_bytes([head[0], head[1]])).max(24)).ok_or(crate::Error::IO)?;
            rest = next;
            let mut texts = row[24..].split(|&byte| byte == 0).map(|text| String::from_utf8_lossy(text).into_owned());
            let mut text = || texts.next().unwrap_or_default();
            rows.push(Row {
                kind: head[2].into(),
                unread: u32::from(head[3]) & LIBRARY_UNREAD != 0,
                count: whole(4),
                length: whole(8),
                modified: whole(12),
                size: u64::from(whole(20)) << 32 | u64::from(whole(16)),
                path: text(),
                key: text(),
                title: text(),
                artist: text(),
                album: text(),
                year: text(),
            });
        }
        Ok(rows)
    }
    pub fn all(&self) -> Result<Vec<Row>> {
        let mut rows = Vec::with_capacity(self.count);
        while rows.len() < self.count {
            let mut more = self.rows(rows.len(), 65536)?;
            if more.is_empty() {
                break;
            }
            rows.append(&mut more);
        }
        Ok(rows)
    }
}
impl Drop for List {
    fn drop(&mut self) {
        let _ = self.service.call(Call::new(LIBRARY_CLOSE).args([self.number, 0, 0, 0]));
    }
}
