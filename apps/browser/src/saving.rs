//! Скачивание файлов: то, что показать нельзя, браузер кладёт на диск.
//!
//! Файл сначала лежит под именем `~1.part` и своё имя получает, только когда пришёл целиком: половину файла за целый никто не примет.
//! О ходе дела знают двое: виджет передач на рабочем столе — его ведёт сама ОС — и плашка внизу страницы.
use crate::disk;
use os::{
    Mutex, Result,
    alloc::{format, string::String, vec::Vec},
    files::{File, Files},
    net::{Address, Net, Transfer},
    settings::Settings,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Runs,
    Done,
    /// Человек передумал.
    Cancelled,
    /// На диске кончилось место; диск не пишет; связь с сайтом оборвалась.
    Full,
    Disk,
    Net,
}
/// Что рассказать человеку об одном файле.
#[derive(Clone, PartialEq, Debug)]
pub struct Tale {
    pub number: u32,
    pub name: String,
    pub done: u64,
    /// `None` — сервер не сказал.
    pub total: Option<u64>,
    pub phase: Phase,
    /// Папка, куда файл лёг, и как её диск зовут для человека.
    pub folder: String,
}
static TALES: Mutex<(Vec<Tale>, u32)> = Mutex::new((Vec::new(), 0));
pub fn tales() -> Vec<Tale> {
    TALES.lock().0.clone()
}
/// Человек передумал скачивать. Плашка узнаёт об этом сразу, а сам файл исчезнет, как только из сети придёт следующий кусок.
pub fn cancel(number: u32) {
    if let Some(tale) = TALES.lock().0.iter_mut().find(|tale| tale.number == number && tale.phase == Phase::Runs) {
        tale.phase = Phase::Cancelled;
    }
}
fn cancelled(number: u32) -> bool {
    TALES.lock().0.iter().find(|tale| tale.number == number).is_none_or(|tale| tale.phase == Phase::Cancelled)
}
pub fn forget(number: u32) {
    TALES.lock().0.retain(|tale| tale.number != number || tale.phase == Phase::Runs);
}

pub struct Saving {
    files: &'static Files,
    file: Option<File<'static>>,
    part: String,
    folder: String,
    name: String,
    number: u32,
    done: u64,
    total: Option<u64>,
    transfer: Option<Transfer>,
    /// Диск отказался писать.
    trouble: Option<os::Error>,
}
/// Папка для скачанного: её выбрал человек (`browser.folder`), а если нет — «Downloads» на карте Tang, флешке или карте Evo.
pub fn folder(files: &Files) -> Result<String> {
    if let Some(own) = Settings::open().and_then(|settings| settings.get("browser.folder")).ok().filter(|path| path.starts_with('/')) {
        return Ok(own);
    }
    let mut disks = files.disks()?;
    disks.retain(|disk| !disk.read_only && disk.name != "sys");
    let rank = |name: &str| ["tang", "usb", "evo"].iter().position(|start| name.starts_with(start)).unwrap_or(3);
    let best = disks.iter().min_by_key(|disk| rank(&disk.name)).ok_or(os::Error::NO_MEDIA)?;
    Ok(format!("/{}/Downloads", best.name))
}
impl Saving {
    pub fn begin(name: &str, host: &str, total: Option<u64>) -> Result<Saving> {
        let files = disk::files()?;
        let folder = folder(files)?;
        if files.info(&folder).is_err() {
            files.create_folder(&folder)?;
        }
        let (file, part) = files.fresh(&format!("{folder}/{name}"))?;
        let transfer = Net::open().ok().map(|net| {
            let mut one = Transfer::new(&net, true, Address::default(), name, total.unwrap_or(0));
            one.host(host);
            one
        });
        let mut tales = TALES.lock();
        tales.1 += 1;
        let number = tales.1;
        tales.0.retain(|tale| tale.phase == Phase::Runs);
        tales.0.push(Tale { number, name: name.into(), done: 0, total, phase: Phase::Runs, folder: folder.clone() });
        Ok(Saving { files, file: Some(file), part, folder, name: name.into(), number, done: 0, total, transfer, trouble: None })
    }
    pub fn write(&mut self, data: &[u8]) -> Result {
        let Some(file) = &self.file else { return Err(os::Error::IO) };
        if cancelled(self.number) {
            return Err(os::Error::STOPPED);
        }
        if let Err(why) = file.write_at(self.done, data) {
            self.trouble = Some(why);
            return Err(why);
        }
        self.done += data.len() as u64;
        if let Some(transfer) = &mut self.transfer {
            transfer.moved(data.len() as u64);
        }
        self.tell(Phase::Runs);
        Ok(())
    }
    fn tell(&self, phase: Phase) {
        if let Some(tale) = TALES.lock().0.iter_mut().find(|tale| tale.number == self.number && tale.phase == Phase::Runs) {
            (tale.done, tale.phase) = (self.done, phase);
            tale.name.clone_from(&self.name);
        }
    }
    /// Файл кончился: целиком — получает своё имя, оборвался — исчезает.
    pub fn end(mut self, taken: Result) {
        let whole = self.total.is_none_or(|total| total == self.done);
        let closed = self.file.take().map_or(Ok(()), File::close);
        let came = taken.and(if whole { Ok(()) } else { Err(os::Error::IO) });
        let done = came.and(closed).and_then(|()| if cancelled(self.number) { Err(os::Error::STOPPED) } else { self.name_it() });
        if let Err(why) = done {
            os::warn!("{} is not saved: {:?}", self.name, why);
            let _ = self.files.remove(&self.part);
        }
        if let Some(transfer) = self.transfer.take() {
            transfer.end(done.is_ok());
        }
        // Кто виноват: диск — он отказался писать или дать файлу имя, — или сеть.
        let trouble = self.trouble.or(came.is_ok().then_some(done).and_then(Result::err));
        self.tell(match (done, trouble) {
            (Ok(()), _) => Phase::Done,
            (_, Some(os::Error::NO_SPACE)) => Phase::Full,
            (_, Some(_)) => Phase::Disk,
            _ => Phase::Net,
        });
    }
    /// Дать файлу его имя. Такой уже есть — рядом встанет «имя (2)».
    fn name_it(&mut self) -> Result {
        let (stem, tail) = match self.name.rsplit_once('.') {
            Some((stem, tail)) if !stem.is_empty() => (String::from(stem), format!(".{tail}")),
            _ => (self.name.clone(), String::new()),
        };
        for number in 1..1000 {
            let name = if number == 1 { self.name.clone() } else { format!("{stem} ({number}){tail}") };
            let path = format!("{}/{name}", self.folder);
            if self.files.info_itself(&path).is_err() {
                self.name = name;
                return self.files.replace(&self.part, &path);
            }
        }
        Err(os::Error::EXISTS)
    }
}
/// Сохранить готовые байты: файл, который страница сделала сама.
pub fn keep(name: &str, body: &[u8]) {
    let done = Saving::begin(name, "", Some(body.len() as u64)).map(|mut saving| {
        let written = body.chunks(16 << 10).try_for_each(|part| saving.write(part));
        saving.end(written);
    });
    if let Err(why) = done {
        os::warn!("{} is not saved: {:?}", name, why);
    }
}
