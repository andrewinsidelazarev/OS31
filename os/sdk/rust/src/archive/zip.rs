//! Упаковать файлы и папки в ZIP.
//!
//! Внутри ZIP файлы стоят один за другим, перед каждым — его имя, размеры и сумма, а в конце — оглавление с теми же сведениями. Размер сжатого и
//! сумма известны, только когда файл уже записан, поэтому место под них оставляем и потом возвращаемся.
//!
//! НА ДИСКЕ архив растёт под чужим именем (`Files::fresh`) и получает своё, когда готов весь: прервали — половины архива нигде не осталось.
//!
//! ССЫЛКИ. В архив идёт то, на что ссылка указывает: на другом компьютере её цели нет. Папка, которая ссылкой ведёт внутрь самой себя, второй раз не
//! пойдёт — иначе упаковке не было бы конца.
use super::{
    deflate::{Deflate, PIECE},
    unpack::Trouble,
};
use crate::{
    Error, Result,
    abi::*,
    codec::{add, room},
    crc32::crc32,
    files::{File, Files, Info},
    time::Clock,
};
use alloc::{format, string::String, vec::Vec};

/// Больше файлов в оглавление не запишешь, и больше четырёх гигабайтов архив не бывает: числа в нём такой длины.
const MOST: usize = 0xFFFF;
/// Пишем на диск такими кусками: на картах Evo каждая мелкая запись дорога.
const BLOCK: usize = 64 * 1024;
/// Имена в архиве — UTF-8. Иначе русские имена на другом компьютере стали бы кашей.
const UTF8: u16 = 0x800;

struct Item {
    /// Где лежит и как называется в архиве. У папки имя кончается чертой.
    path: String,
    name: String,
    folder: bool,
    size: u64,
    /// Время и дата, как их пишут в ZIP.
    when: [u16; 2],
    // Это узнаём, когда запишем.
    squeezed: bool,
    sum: u32,
    packed: u32,
    whole: u32,
    place: u32,
}
/// Что упаковать. Пока не позвали `run`, на диске ничего не меняется.
pub struct Pack {
    items: Vec<Item>,
    /// На сколько секунд местное время впереди Гринвича: в ZIP пишут местное.
    zone: i32,
}
impl Pack {
    /// Обойти папки и записать, что пойдёт в архив. `from` — из одной папки, имена у них разные. `FULL` — файлов больше, чем бывает в ZIP.
    pub fn new(files: &Files, from: &[String]) -> Result<Pack, Trouble> {
        let zone = Clock::open().ok().and_then(|clock| clock.now()).map_or(0, |now| now.zone);
        let mut it = Pack { items: Vec::new(), zone };
        for path in from {
            let trouble = |why: Error| (why, String::from(last(path)));
            let info = files.info(path).map_err(trouble)?;
            it.take(files, path, last(path).into(), &info, &mut Vec::new())?;
        }
        Ok(it)
    }
    /// `above` — настоящие пути папок, внутри которых мы сейчас.
    fn take(&mut self, files: &Files, path: &str, mut name: String, info: &Info, above: &mut Vec<String>) -> Result<(), Trouble> {
        let trouble = |why: Error| (why, String::from(last(path)));
        if self.items.len() >= MOST {
            return Err(trouble(Error::FULL));
        }
        let real = if info.folder { files.real(path).map_err(trouble)? } else { String::new() };
        if above.contains(&real) && info.folder {
            return Ok(());
        }
        if info.folder {
            name.push('/');
        }
        let size = if info.folder { 0 } else { info.size };
        let when = when(info.modified.saturating_add_signed(self.zone));
        let item = Item { path: path.into(), name: name.clone(), folder: info.folder, size, when, squeezed: false, sum: 0, packed: 0, whole: 0, place: 0 };
        add(&mut self.items, item).map_err(trouble)?;
        if !info.folder {
            return Ok(());
        }
        above.push(real);
        for (inner, _) in files.list(path).map_err(trouble)? {
            let path = format!("{path}/{inner}");
            // Ссылка может вести в никуда: её цель удалили или вынули диск.
            let info = match files.info(&path) {
                Err(Error::NOT_FOUND | Error::ABSENT | Error::NO_MEDIA) if files.info_itself(&path).is_ok_and(|info| info.link) => continue,
                info => info.map_err(|why| (why, inner.clone()))?,
            };
            self.take(files, &path, format!("{name}{inner}"), &info, above)?;
        }
        above.pop();
        Ok(())
    }
    /// Сколько байтов предстоит прочитать.
    pub fn size(&self) -> u64 {
        self.items.iter().map(|item| item.size).sum()
    }
    /// Упаковать в файл `to`. Он встанет на место прежнего с этим именем, если такой был. `step` зовётся перед каждым шагом: имя файла и сколько
    /// байтов прибавилось с прошлого раза; `false` — бросить дело. `TOO_BIG` — архив вышел бы больше четырёх гигабайтов.
    pub fn run(mut self, files: &Files, to: &str, step: &mut dyn FnMut(&str, u64) -> bool) -> Result<(), Trouble> {
        let trouble = |why: Error| (why, String::from(last(to)));
        let (file, part) = files.fresh(to).map_err(trouble)?;
        let write = || {
            let mut out = Out { file: &file, start: 0, kept: Vec::new() };
            out.kept.try_reserve_exact(BLOCK + 2 * PIECE).map_err(|_| trouble(Error::NO_MEMORY))?;
            let (mut squeeze, mut piece) = (Deflate::new().map_err(trouble)?, room::<u8>(PIECE).map_err(trouble)?);
            for item in &mut self.items {
                if !step(last(&item.path), 0) {
                    return Err((Error::STOPPED, last(&item.path).into()));
                }
                item.put(files, &mut out, &mut squeeze, &mut piece, to, step)?;
            }
            let start = out.at();
            for item in &self.items {
                out.put(&item.about(true)).and_then(|()| out.put(item.name.as_bytes())).map_err(trouble)?;
            }
            let (count, size) = (self.items.len() as u16, out.at() - start);
            let mut end = Vec::from(*b"PK\x05\x06\0\0\0\0");
            end.extend([count, count].iter().flat_map(|count| count.to_le_bytes()));
            end.extend([size, start].iter().flat_map(|number| (*number as u32).to_le_bytes()));
            end.extend([0; 2]);
            out.put(&end).and_then(|()| out.flush()).map_err(trouble)?;
            if out.start > u64::from(u32::MAX) {
                return Err(trouble(Error::TOO_BIG));
            }
            file.close().map_err(trouble)?;
            files.replace(&part, to).map_err(trouble)
        };
        let done = write();
        if done.is_err() {
            let _ = files.remove(&part);
        }
        done
    }
}

impl Item {
    fn put(
        &mut self,
        files: &Files,
        out: &mut Out,
        squeeze: &mut Deflate,
        piece: &mut [u8],
        to: &str,
        step: &mut dyn FnMut(&str, u64) -> bool,
    ) -> Result<(), Trouble> {
        let name = String::from(last(&self.path));
        // Не прочитался файл — называем его, не записался архив — называем архив.
        let (ours, theirs) = (|why: Error| (why, name.clone()), |why: Error| (why, String::from(last(to))));
        let head = out.at();
        self.place = u32::try_from(head).map_err(|_| theirs(Error::TOO_BIG))?;
        out.put(&self.about(false)).and_then(|()| out.put(self.name.as_bytes())).map_err(theirs)?;
        if self.folder {
            return Ok(());
        }
        let file = files.file(&self.path, FILES_FOR_READ).map_err(ours)?;
        squeeze.restart();
        let (size, start, mut done) = (file.size(), out.at(), 0);
        while done < size {
            let mut have = 0;
            while have < piece.len() && done + (have as u64) < size {
                match file.read_at(done + have as u64, &mut piece[have..]).map_err(ours)? {
                    0 => return Err(ours(Error::IO)), // файл короче, чем был только что
                    got => have += got,
                }
            }
            let have = (size - done).min(have as u64) as usize;
            let (data, last) = (&piece[..have], done + have as u64 == size);
            self.sum = crc32(self.sum, data);
            self.squeezed = true;
            let before = out.kept.len();
            squeeze.piece(data, last, &mut out.kept);
            if done == 0 && last && out.kept.len() - before >= have {
                // Маленький и не сжался: кладём как есть, так его и распаковывать быстрее.
                out.kept.truncate(before);
                out.kept.extend_from_slice(data);
                self.squeezed = false;
            }
            out.settle().map_err(theirs)?;
            done += have as u64;
            if out.at() > u64::from(u32::MAX) {
                return Err(theirs(Error::TOO_BIG));
            }
            if !step(&name, have as u64) {
                return Err(ours(Error::STOPPED));
            }
        }
        (self.whole, self.packed) = (done as u32, (out.at() - start) as u32);
        out.patch(head, &self.about(false)).map_err(theirs)
    }
    /// Сведения о файле: перед ним самим или, если `list`, в оглавлении. Имя идёт следом.
    fn about(&self, list: bool) -> Vec<u8> {
        let mut head = Vec::from(if list { *b"PK\x01\x02" } else { *b"PK\x03\x04" });
        let flags = if self.name.is_ascii() { 0 } else { UTF8 };
        let mut two = |values: &[u16]| values.iter().for_each(|value| head.extend(value.to_le_bytes()));
        if list {
            two(&[20]); // кто упаковал: версия 2.0, признаки файлов — как в DOS
        }
        two(&[20, flags, if self.squeezed { 8 } else { 0 }, self.when[0], self.when[1]]);
        [self.sum, self.packed, self.whole].iter().for_each(|value| head.extend(value.to_le_bytes()));
        let mut two = |values: &[u16]| values.iter().for_each(|value| head.extend(value.to_le_bytes()));
        two(&[self.name.len() as u16, 0]);
        if list {
            two(&[0, 0, 0]);
            let marks: u32 = if self.folder { 0x10 } else { 0x20 };
            [marks, self.place].iter().for_each(|value| head.extend(value.to_le_bytes()));
        }
        head
    }
}

/// Архив, который пишется. Байты копятся в `kept` и уходят на диск большими кусками.
struct Out<'f> {
    file: &'f File<'f>,
    /// Место первого из них в файле.
    start: u64,
    kept: Vec<u8>,
}
impl Out<'_> {
    fn at(&self) -> u64 {
        self.start + self.kept.len() as u64
    }
    fn put(&mut self, data: &[u8]) -> Result {
        self.kept.extend_from_slice(data);
        self.settle()
    }
    /// Набралось достаточно — записать целыми кусками, остаток придержать.
    fn settle(&mut self) -> Result {
        let ready = self.kept.len() / BLOCK * BLOCK;
        if ready != 0 {
            self.write(ready)?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result {
        self.write(self.kept.len())
    }
    fn write(&mut self, size: usize) -> Result {
        self.file.write_at(self.start, &self.kept[..size])?;
        self.kept.drain(..size);
        self.start += size as u64;
        Ok(())
    }
    /// Исправить уже отданное: оно ещё у нас или давно на диске.
    fn patch(&mut self, at: u64, data: &[u8]) -> Result {
        // Сколько из этого уже на диске.
        let gone = self.start.saturating_sub(at).min(data.len() as u64) as usize;
        if gone != 0 {
            self.file.write_at(at, &data[..gone])?;
        }
        if gone < data.len() {
            let from = (at + gone as u64 - self.start) as usize;
            self.kept[from..from + data.len() - gone].copy_from_slice(&data[gone..]);
        }
        Ok(())
    }
}

/// Время файла так, как его пишут в ZIP: часы, минуты и пары секунд; год от 1980, месяц и день.
fn when(modified: u32) -> [u16; 2] {
    let (days, second) = (modified / 86400, modified % 86400);
    // Год считаем с марта: тогда лишний день високосного года приходится на самый конец.
    let days = days + 719_468;
    let (age, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let date = day - (153 * month + 2) / 5 + 1;
    let (month, year) = if month < 10 { (month + 3, age * 400 + year) } else { (month - 9, age * 400 + year + 1) };
    if !(1980..=2107).contains(&year) {
        return [0, 1 << 5 | 1]; // раньше 1980 года в ZIP не запишешь
    }
    [(second / 3600 << 11 | second / 60 % 60 << 5 | second % 60 / 2) as u16, ((year - 1980) << 9 | month << 5 | date) as u16]
}
fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}
