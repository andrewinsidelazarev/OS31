//! Форматы файлов (`abi/formats.h`, `abi/text.h`): что это за файл и текст из него. Картинки — в [`crate::picture`].
//!
//! Программа сама форматов не знает: она спрашивает службу `formats`, а та — модули форматов, которые лежат на дисках.
//! В описании модуля нужно `needs formats 1.0`, для текста — `needs text 1.0` и `right files`.
use crate::{Call, Result, Service, abi::*, exchange::word};
use alloc::{string::String, vec, vec::Vec};
use core::time::Duration;

/// Что служба знает об одном формате.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct About {
    /// `FORMATS_PICTURE`, `FORMATS_TEXT`, `FORMATS_SOUND` или `FORMATS_VIDEO`.
    pub kind: u32,
    /// Короткое имя: `jpeg`.
    pub id: String,
    /// Имя для человека: `JPEG`.
    pub name: String,
    pub mime: String,
    /// Расширения имён файлов.
    pub names: Vec<String>,
}
impl From<formats_about> for About {
    fn from(about: formats_about) -> About {
        let names = word(&about.names).split(' ').filter(|name| !name.is_empty()).map(String::from).collect();
        About { kind: about.kind, id: word(&about.id).into(), name: word(&about.name).into(), mime: word(&about.mime).into(), names }
    }
}

pub struct Formats(Service);
impl Formats {
    pub fn open() -> Result<Formats> {
        Service::open("formats").map(Formats)
    }
    /// Все форматы, которые ОС сейчас понимает.
    pub fn list(&self) -> Result<Vec<About>> {
        Ok(self.0.all::<formats_about>(FORMATS_LIST)?.into_iter().map(About::from).collect())
    }
    /// Что за файл лежит по этому пути. `NOT_FOUND` — такого формата ОС не знает. Нужно право `files`.
    pub fn of_file(&self, path: &str) -> Result<About> {
        self.0.read::<formats_about>(Call::new(FORMATS_OF_FILE).send(path.as_bytes())).map(About::from)
    }
    /// То же для файла, который не на диске, а в памяти: его имя (можно пустое) и начало — хватит `FORMATS_HEAD` байтов.
    pub fn of_data(&self, name: &str, head: &[u8]) -> Result<About> {
        let head = &head[..head.len().min(FORMATS_HEAD as usize)];
        let data = [name.as_bytes(), &[0], head].concat();
        self.0.read::<formats_about>(Call::new(FORMATS_OF_DATA).send(&data)).map(About::from)
    }
}

/// Текст из файла, уже в UTF-8.
pub struct Text {
    pub text: String,
    /// В какой кодировке он был в файле: `TEXT_UTF8` и другие.
    pub encoding: u32,
    /// Файл длиннее предела: это только его начало.
    pub more: bool,
}
impl Text {
    /// Прочитать текст. `encoding` — `TEXT_AUTO`: кодировку определит модуль формата; иначе — читать в этой. Большой файл с
    /// медленного диска — это секунды: звать из отдельного потока. `BAD_VALUE` — это не текст.
    pub fn open(path: &str, encoding: u32) -> Result<Text> {
        let service = Service::open("text")?;
        let call = Call::new(TEXT_OPEN).args([encoding, 0, 0, 0]).send(path.as_bytes());
        let [number, size, encoding, more] = service.call(call.timeout(Duration::from_secs(120)))?.ret;
        let mut bytes = vec![0; size as usize];
        let mut read = || -> Result<usize> {
            let mut done = 0;
            while done < bytes.len() {
                let got = service.call(Call::new(TEXT_READ).args([number, done as u32, 0, 0]).receive(&mut bytes[done..]))?.ret[0] as usize;
                if got == 0 {
                    break;
                }
                done += got;
            }
            Ok(done)
        };
        // Прочитали или нет — текст у службы закрываем: открытых разом у программы может быть лишь несколько.
        let read = read();
        service.call(Call::new(TEXT_CLOSE).args([number, 0, 0, 0]))?;
        bytes.truncate(read?);
        // Служба отдаёт UTF-8; если это не так, испорченное заменится знаком вопроса в ромбе, а программа не упадёт.
        let text = String::from_utf8(bytes).unwrap_or_else(|wrong| String::from_utf8_lossy(wrong.as_bytes()).into_owned());
        Ok(Text { text, encoding, more: more != 0 })
    }
}
