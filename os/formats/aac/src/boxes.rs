//! Кадры в файлах M4A (контейнер MP4, ISO/IEC 14496-12): внутри бывает AAC, а бывает ALAC — звук без потерь.
//!
//! ФАЙЛ — ящики в ящиках: размер, четыре буквы названия, а внутри — данные или снова ящики. Сам звук лежит в одном большом ящике сплошь, без
//! единой пометки, где кончается кадр. Пометки — отдельно, в таблицах: размер каждого кадра, где начинается каждая связка кадров и по
//! сколько кадров в связках. У книги на десять часов в таблице размеров полтора миллиона чисел, поэтому целиком она в память не читается:
//! берём по странице, а страницы хватает на полминуты звука.
use crate::{pieces::Pieces, tags};
use os::{
    Error, Result,
    alloc::{string::String, vec::Vec},
    codec::{Cover, Song, Source, room},
};

pub fn number(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |sum, byte| sum << 8 | u64::from(*byte))
}

/// Таблица чисел где-то в файле.
#[derive(Default)]
struct Table {
    from: u64,
    count: u64,
    /// Байтов в одном числе.
    wide: u64,
    page: Vec<u8>,
    first: u64,
}
impl Table {
    const PAGE: u64 = 4096;
    /// Число номер `at`. Своего места в `source` не держит: кто читал звук, вернётся сам.
    fn get(&mut self, source: &mut Source, at: u64) -> Option<u64> {
        if at >= self.count {
            return None;
        }
        let place = at * self.wide;
        if self.page.is_empty() || !(self.first..self.first + self.page.len() as u64).contains(&place) {
            self.first = place - place % Self::PAGE;
            self.page.clear();
            self.page.resize(Self::PAGE.min(self.count * self.wide - self.first) as usize, 0);
            source.seek(self.from + self.first);
            if source.read(&mut self.page) < self.page.len() {
                self.page.clear();
                return None;
            }
        }
        let from = (place - self.first) as usize;
        self.page.get(from..from + self.wide as usize).map(number)
    }
}

#[derive(Default)]
pub struct Boxes {
    /// Описание кодера: частота и вид AAC или всё, что нужно ALAC.
    pub config: Vec<u8>,
    /// Звук без потерь: внутри ALAC, а не AAC.
    pub lossless: bool,
    pub bitrate: u32,
    /// В каких долях секунды файл считает время, и сколько в нём всего.
    pub clock: u32,
    pub time: u64,
    /// Сколько в начале лишнего и сколько потом играть; второго может не быть.
    pub lead: u64,
    pub play: Option<u64>,
    /// Размер всех кадров, если он один.
    same: u64,
    sizes: Table,
    places: Table,
    /// Связки: с какой по счёту и по сколько в них кадров.
    runs: Vec<(u64, u64)>,
    /// Следующий кадр: номер, связка, сколько в ней ещё осталось, и где он в файле.
    frame: u64,
    chunk: u64,
    left: u64,
    at: u64,
    /// Кадры, разложенные по кускам файла: тогда в таблицах выше пусто.
    pieces: Pieces,
}

/// Обойти ящики, лежащие в файле от `from` до `to`.
pub fn walk(source: &mut Source, from: u64, to: u64, look: &mut dyn FnMut(&mut Source, [u8; 4], u64, u64) -> Result) -> Result {
    let mut at = from;
    while at + 8 <= to {
        source.seek(at);
        let mut head = [0; 16];
        source.exact(&mut head[..8])?;
        let mut size = number(&head[..4]);
        let mut inside = at + 8;
        if size == 1 {
            source.exact(&mut head[8..])?;
            size = number(&head[8..]);
            inside += 8;
        }
        let end = if size == 0 { to } else { at.saturating_add(size).min(to) };
        if end < inside {
            return Err(Error::BAD_VALUE);
        }
        let name = [head[4], head[5], head[6], head[7]];
        look(source, name, inside, end)?;
        at = end;
    }
    Ok(())
}
/// Начало ящика, не больше `most` байтов.
pub fn some(source: &mut Source, from: u64, to: u64, most: u64) -> Result<Vec<u8>> {
    let mut data = room((to - from).min(most) as usize)?;
    source.seek(from);
    source.exact(&mut data)?;
    Ok(data)
}

impl Boxes {
    /// Файл начинается так, как начинаются все MP4.
    pub fn here(source: &mut Source) -> bool {
        source.look().get(4..8) == Some(b"ftyp")
    }
    pub fn open(source: &mut Source, song: &mut Song) -> Result<Boxes> {
        let size = source.size();
        let mut found: Option<Boxes> = None;
        walk(source, 0, size, &mut |source, name, from, to| {
            if &name == b"moof" {
                // Песня кусками: у каждого — своё оглавление.
                found.as_mut().map_or(Ok(()), |track| track.pieces.add(source, from, to))?;
            }
            if &name == b"moov" {
                let (mut clock, mut edit) = (0, None);
                walk(source, from, to, &mut |source, name, from, to| {
                    match &name {
                        b"mvhd" => clock = clock_of(source, from, to)?.0,
                        b"trak" if found.is_none() => {
                            let mut track = Boxes::default();
                            let mut range = None;
                            track.track(source, from, to, &mut range)?;
                            if !track.config.is_empty() {
                                (found, edit) = (Some(track), range);
                            }
                        }
                        b"mvex" => {
                            let list = some(source, from, to, 4096)?;
                            // Перед каждым описанием — восемь байтов заголовка его ящика.
                            for one in list.windows(28).filter(|one| &one[4..8] == b"trex") {
                                if let Some(track) = found.as_mut().filter(|track| u64::from(track.pieces.track) == number(&one[12..16])) {
                                    track.pieces.usual = number(&one[24..28]) as u32;
                                }
                            }
                        }
                        b"udta" => names(source, from, to, song, &mut found)?,
                        _ => {}
                    }
                    Ok(())
                })?;
                if let (Some(track), Some((lead, play))) = (&mut found, edit) {
                    // Начало — в долях дорожки, а длина — почему-то в долях всего файла.
                    track.lead = lead;
                    track.play = (play > 0 && clock > 0).then(|| play * u64::from(track.clock) / u64::from(clock));
                }
            }
            Ok(())
        })?;
        let mut boxes = found.filter(|track| track.frames() > 0).ok_or(Error::NO_OPERATION)?;
        boxes.go(source, 0)?;
        Ok(boxes)
    }
    /// Дорожка: их в файле бывает несколько — звук, картинки, текст.
    fn track(&mut self, source: &mut Source, from: u64, to: u64, edit: &mut Option<(u64, u64)>) -> Result {
        walk(source, from, to, &mut |source, name, from, to| {
            match &name {
                b"mdia" | b"minf" | b"stbl" | b"edts" => self.track(source, from, to, edit)?,
                b"tkhd" => {
                    let head = some(source, from, to, 32)?;
                    let at = if head.first() == Some(&1) { 20 } else { 12 };
                    self.pieces.track = head.get(at..at + 4).map_or(0, number) as u32;
                }
                b"mdhd" => (self.clock, self.time) = clock_of(source, from, to)?,
                b"elst" => {
                    // Список «с какого места сколько играть». Пустые места (начало -1) пропускаем, берём первое настоящее.
                    let list = some(source, from, to, 4096)?;
                    let wide = if list.first() == Some(&1) { 8 } else { 4 };
                    let entry = list.get(8..).unwrap_or(&[]).chunks_exact(2 * wide + 4).find(|entry| entry[wide] & 0x80 == 0);
                    *edit = entry.map(|entry| (number(&entry[wide..2 * wide]), number(&entry[..wide])));
                }
                b"stsd" => self.describe(&some(source, from, to, 1 << 16)?),
                b"stsz" => {
                    let head = some(source, from, to, 12)?;
                    if let [_, _, _, _, one @ .., a, b, c, d] = &head[..] {
                        self.same = number(one);
                        self.sizes = Table { from: from + 12, count: number(&[*a, *b, *c, *d]), wide: 4, ..Table::default() };
                    }
                }
                b"stco" | b"co64" => {
                    let count = number(some(source, from, to, 8)?.get(4..).unwrap_or(&[]));
                    self.places = Table { from: from + 8, count, wide: if &name == b"co64" { 8 } else { 4 }, ..Table::default() };
                }
                b"stsc" => {
                    let list = some(source, from, to, 1 << 20)?;
                    self.runs = list.get(8..).unwrap_or(&[]).chunks_exact(12).map(|run| (number(&run[..4]).saturating_sub(1), number(&run[4..8]))).collect();
                }
                _ => {}
            }
            Ok(())
        })
    }
    /// Чем записан звук. Нужное лежит в глубине, в `esds`: описания, вложенные одно в другое, у каждого — номер вида и размер.
    /// У ALAC всё проще: ящик `alac` внутри описания, тоже названного `alac`, — а перед данными четыре байта версии.
    fn describe(&mut self, list: &[u8]) {
        if list.get(12..16) == Some(b"alac") {
            let place = list.windows(4).rposition(|name| name == b"alac").unwrap_or(0);
            self.config = list.get(place + 8..).unwrap_or(&[]).into();
            self.lossless = true;
            return;
        }
        let Some(place) = list.windows(4).position(|name| name == b"esds") else { return };
        let mut rest = list.get(place + 8..).unwrap_or(&[]); // файл может оборваться и здесь
        while let Some((&kind, after)) = rest.split_first() {
            // Размер — по семь битов в байте, пока старший бит — единица.
            let bytes = after.iter().take(4).take_while(|byte| **byte & 0x80 != 0).count() + 1;
            let size = after.iter().take(bytes).fold(0, |sum, byte| sum << 7 | usize::from(byte & 0x7F));
            let data = after.get(bytes..).unwrap_or(&[]);
            let skip = match kind {
                3 => {
                    let flags = data.get(2).copied().unwrap_or(0);
                    3 + if flags & 0x80 != 0 { 2 } else { 0 } + if flags & 0x20 != 0 { 2 } else { 0 }
                }
                4 if matches!(data.first(), Some(0x40 | 0x66..=0x68)) => {
                    self.bitrate = data.get(9..13).map_or(0, number) as u32 / 1000;
                    13
                }
                5 => {
                    self.config = data[..size.min(data.len())].to_vec();
                    return;
                }
                _ => return,
            };
            rest = data.get(skip..).unwrap_or(&[]);
        }
    }
    pub fn frames(&self) -> u64 {
        if self.pieces.is_empty() { self.sizes.count } else { self.pieces.frames() }
    }
    /// Перейти к кадру.
    pub fn go(&mut self, source: &mut Source, frame: u64) -> Result {
        (self.frame, self.chunk) = (frame, 0);
        if !self.pieces.is_empty() {
            return Ok(());
        }
        let mut before = 0; // кадров в прежних связках
        for (number, &(first, count)) in self.runs.iter().enumerate() {
            let next = self.runs.get(number + 1).map_or(self.places.count, |run| run.0);
            let whole = next.saturating_sub(first).saturating_mul(count);
            if count > 0 && frame < before + whole {
                let inside = frame - before;
                self.chunk = first + inside / count;
                self.left = count - inside % count;
                self.at = self.places.get(source, self.chunk).ok_or(Error::BAD_VALUE)?;
                for earlier in frame - inside % count..frame {
                    self.at += self.size(source, earlier).ok_or(Error::BAD_VALUE)?;
                }
                return Ok(());
            }
            before += whole;
        }
        self.frame = self.frames(); // дальше кадров нет
        Ok(())
    }
    fn size(&mut self, source: &mut Source, frame: u64) -> Option<u64> {
        if self.same > 0 { Some(self.same) } else { self.sizes.get(source, frame) }
    }
    /// Следующий кадр. `false` — кончились.
    pub fn next(&mut self, source: &mut Source, frame: &mut Vec<u8>) -> Result<bool> {
        if self.frame >= self.frames() {
            return Ok(false);
        }
        let size = if self.pieces.is_empty() {
            self.size(source, self.frame).ok_or(Error::BAD_VALUE)?
        } else {
            let (at, size) = self.pieces.find(source, self.frame)?;
            self.at = at;
            size
        };
        if size > 1 << 19 {
            return Err(Error::BAD_VALUE);
        }
        frame.clear();
        frame.resize(size as usize, 0);
        source.seek(self.at);
        if source.read(frame) < frame.len() {
            return source.health().map(|()| false); // файл оборван
        }
        (self.at, self.frame, self.left) = (self.at + size, self.frame + 1, self.left.saturating_sub(1));
        if self.left == 0 && self.pieces.is_empty() {
            self.go(source, self.frame)?;
        }
        Ok(true)
    }
}
/// Доли секунды и длина в них: из `mvhd` или `mdhd`.
fn clock_of(source: &mut Source, from: u64, to: u64) -> Result<(u32, u64)> {
    let head = some(source, from, to, 32)?;
    let long = head.first() == Some(&1);
    let (clock, size) = if long { (20, 8) } else { (12, 4) };
    let part = |at: usize, size: usize| head.get(at..at + size).map_or(0, number);
    Ok((part(clock, 4) as u32, part(clock + 4, size)))
}

/// Подписи: `udta` → `meta` → `ilst`, а там на каждую подпись — ящик, и в нём ящик с самим текстом или картинкой.
fn names(source: &mut Source, from: u64, to: u64, song: &mut Song, track: &mut Option<Boxes>) -> Result {
    walk(source, from, to, &mut |source, name, from, to| {
        match &name {
            b"meta" => {
                // Перед вложенными ящиками обычно стоят четыре байта версии, но не у всех.
                let plain = some(source, from, to, 8)?.get(4..) == Some(b"hdlr");
                names(source, if plain { from } else { from + 4 }, to, song, track)?;
            }
            b"ilst" => walk(source, from, to, &mut |source, name, from, to| {
                let mut own = String::new();
                walk(source, from, to, &mut |source, kind, from, to| {
                    match &kind {
                        b"name" => own = String::from_utf8_lossy(some(source, from, to, 64)?.get(4..).unwrap_or(&[])).into(),
                        b"data" if to > from + 8 => {
                            let from = from + 8;
                            if &name == b"covr" {
                                if matches!(song.cover, Cover::None) {
                                    song.cover = Cover::Place(from, (to - from) as usize);
                                }
                                return Ok(());
                            }
                            let to_field = match &name {
                                b"\xA9nam" => &mut song.title,
                                b"\xA9ART" => &mut song.artist,
                                b"\xA9alb" => &mut song.album,
                                b"\xA9day" => &mut song.year,
                                b"----" if own == "iTunSMPB" => {
                                    if let Some(track) = track {
                                        track.trim(&some(source, from, to, 256)?);
                                    }
                                    return Ok(());
                                }
                                _ => return Ok(()),
                            };
                            let text = tags::unknown(&some(source, from, to, 2048)?);
                            if to_field.is_empty() {
                                *to_field = if &name == b"\xA9day" { text.chars().take(4).collect() } else { text };
                            }
                        }
                        _ => {}
                    }
                    Ok(())
                })
            })?,
            _ => {}
        }
        Ok(())
    })
}
impl Boxes {
    /// Запись iTunes о лишнем: шестнадцатеричные числа через пробел — ноль, сколько в начале, сколько в конце, сколько самой песни.
    fn trim(&mut self, text: &[u8]) {
        let text = core::str::from_utf8(text).unwrap_or("");
        let mut numbers = text.split_whitespace().map_while(|word| u64::from_str_radix(word, 16).ok());
        if let (Some(_), Some(lead), Some(_), Some(play)) = (numbers.next(), numbers.next(), numbers.next(), numbers.next()) {
            self.lead = lead;
            self.play = (play > 0).then_some(play);
        }
    }
}
