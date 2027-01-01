//! Сжатый поток GZIP, который можно читать кусками и с любого места.
//!
//! Перескочить вперёд в сжатом нельзя: чтобы узнать миллионный байт, нужно распаковать все, что стоят раньше. Поэтому поток помнит, где остановился:
//! следующий файл из `игры.tar.gz` обычно лежит сразу за прошлым, и начинать заново не приходится. А просят то, что уже прошло, — начинаем сначала.
//!
//! В одном файле бывает несколько потоков подряд: так дописывают журналы. Они читаются как один.
use crate::{
    codes::{Bits, Code, Feed},
    inflate::{BACK, SIZE, SIZE_MORE, codes, usual},
};
use os::{Error, Result, alloc::vec::Vec, codec::Source, codec::room, crc32::crc32};

const WINDOW: usize = 32768;
/// Кусок сжатого файла в памяти; заполняем снова, когда осталось меньше `LOW`. Столько не займёт ни один знак и ни одна таблица кодов, так что посреди
/// них байты не кончатся.
const CHUNK: usize = 16384;
const LOW: usize = 1024;

/// Сжатые байты, которые уже в памяти.
struct Chunk {
    data: Vec<u8>,
    at: usize,
    /// С какого места файла читать дальше.
    next: u64,
    over: bool,
}
impl Feed for Chunk {
    #[inline]
    fn byte(&mut self) -> Option<u8> {
        let byte = self.data.get(self.at).copied();
        self.at += usize::from(byte.is_some());
        byte
    }
}
impl Chunk {
    fn fill(&mut self, source: &mut Source) -> Result {
        if self.data.len() - self.at >= LOW || self.over {
            return Ok(());
        }
        self.data.drain(..self.at);
        self.at = 0;
        let have = self.data.len();
        self.data.resize(CHUNK, 0);
        source.seek(self.next);
        let got = source.read(&mut self.data[have..]);
        source.health()?;
        self.data.truncate(have + got);
        self.next += got as u64;
        self.over = have + got < CHUNK;
        Ok(())
    }
}

/// Что сейчас идёт в потоке.
enum Now {
    /// Заголовок потока. `true` — первого: дальше может идти и не поток, а то, чем файл дополнили.
    Head(bool),
    /// Начало очередной части.
    Part,
    /// Несжатое: сколько байтов осталось.
    Plain(u32),
    /// Знаки, сжатые кодами.
    Signs,
    /// Повтор того, что уже было: сколько осталось и на сколько назад.
    Again(u32, usize),
    /// Все части прошли, впереди сумма.
    Tail,
    End,
}
pub struct Flow {
    bits: Bits<Chunk>,
    window: Vec<u8>,
    /// Сколько байтов уже отдано.
    at: u64,
    now: Now,
    last: bool,
    letters: Code,
    ways: Code,
    /// Сумма и размер того потока, который идёт.
    sum: u32,
    long: u32,
    /// Как звался сжатый файл и когда менялся: из заголовка первого потока. Не записано — пусто и 0.
    pub name: Vec<u8>,
    pub time: u32,
}

impl Flow {
    pub fn new() -> Result<Flow> {
        let chunk = Chunk { data: room(0)?, at: 0, next: 0, over: false };
        Ok(Flow {
            bits: Bits::new(chunk),
            window: room(WINDOW)?,
            at: 0,
            now: Now::Head(true),
            last: false,
            letters: Code::default(),
            ways: Code::default(),
            sum: 0,
            long: 0,
            name: Vec::new(),
            time: 0,
        })
    }
    /// Байты с места `from`. Меньше просимого — поток кончился, и сумма сошлась; не сошлась или файл оборван — `BAD_VALUE`.
    pub fn read(&mut self, source: &mut Source, from: u64, to: &mut [u8]) -> Result<usize> {
        if from < self.at {
            *self = Flow::new()?;
        }
        let mut waste = room::<u8>(if from > self.at { 16384 } else { 0 })?;
        while self.at < from {
            let part = (from - self.at).min(waste.len() as u64) as usize;
            if self.go(source, &mut waste[..part])? < part {
                return Ok(0);
            }
        }
        self.go(source, to)
    }
    /// Следующие байты потока.
    fn go(&mut self, source: &mut Source, to: &mut [u8]) -> Result<usize> {
        // `summed` — досюда байты уже вошли в сумму: посреди куска один поток может кончиться и начаться другой.
        let (mut done, mut summed) = (0, 0);
        loop {
            self.bits.feed.fill(source)?;
            match self.now {
                Now::End => break,
                Now::Head(first) => {
                    if !self.head(source, first)? {
                        self.now = Now::End;
                        break;
                    }
                    self.now = Now::Part;
                }
                Now::Tail => {
                    self.sum = crc32(self.sum, &to[summed..done]);
                    self.long = self.long.wrapping_add((done - summed) as u32);
                    summed = done;
                    self.bits.align();
                    let (sum, long) = (self.word(), self.word());
                    if self.bits.over() || (sum, long) != (self.sum, self.long) {
                        return Err(Error::BAD_VALUE);
                    }
                    (self.now, self.sum, self.long) = (Now::Head(false), 0, 0);
                }
                Now::Part if self.last => (self.now, self.last) = (Now::Tail, false),
                Now::Part => self.part()?,
                // Места больше нет. Заголовки и сумму выше читаем и без места: так конец потока виден сразу, как отдан последний байт.
                _ if done == to.len() => break,
                Now::Plain(0) => self.now = Now::Part,
                Now::Plain(left) => {
                    let part = left.min((to.len() - done) as u32).min(LOW as u32 / 2);
                    for _ in 0..part {
                        let value = self.bits.take(8) as u8;
                        self.put(value, to, &mut done);
                    }
                    self.now = Now::Plain(left - part);
                }
                Now::Signs => {
                    let sign = self.letters.sign(&mut self.bits).ok_or(Error::BAD_VALUE)?;
                    match sign {
                        0..256 => self.put(sign as u8, to, &mut done),
                        256 => self.now = Now::Part,
                        _ => {
                            let size = u32::from(*SIZE.get(sign - 257).ok_or(Error::BAD_VALUE)?) + self.bits.take(u32::from(SIZE_MORE[sign - 257]));
                            let way = self.ways.sign(&mut self.bits).filter(|way| *way < 30).ok_or(Error::BAD_VALUE)?;
                            let back = usize::from(BACK[way]) + self.bits.take((way as u32 / 2).saturating_sub(1)) as usize;
                            if back as u64 > self.at {
                                return Err(Error::BAD_VALUE);
                            }
                            self.now = Now::Again(size, back);
                        }
                    }
                }
                Now::Again(left, back) => {
                    let part = (left as usize).min(to.len() - done);
                    for _ in 0..part {
                        let value = self.window[(self.at as usize).wrapping_sub(back) & (WINDOW - 1)];
                        self.put(value, to, &mut done);
                    }
                    self.now = if part < left as usize { Now::Again(left - part as u32, back) } else { Now::Signs };
                }
            }
            if self.bits.over() {
                return Err(Error::BAD_VALUE); // файл оборван
            }
        }
        self.sum = crc32(self.sum, &to[summed..done]);
        self.long = self.long.wrapping_add((done - summed) as u32);
        Ok(done)
    }
    #[inline]
    fn put(&mut self, value: u8, to: &mut [u8], done: &mut usize) {
        self.window[self.at as usize & (WINDOW - 1)] = value;
        self.at += 1;
        to[*done] = value;
        *done += 1;
    }
    fn word(&mut self) -> u32 {
        self.bits.take(16) | self.bits.take(16) << 16
    }
    /// Заголовок потока. `false` — его здесь нет, и это уже не первый: файл кончился.
    fn head(&mut self, source: &mut Source, first: bool) -> Result<bool> {
        let mut byte = |flow: &mut Flow| flow.bits.feed.fill(source).map(|()| flow.bits.take(8) as u8);
        if (byte(self)?, byte(self)?, byte(self)?) != (0x1F, 0x8B, 8) {
            // За последним потоком — конец файла или дополнение нулями.
            return if first { Err(Error::BAD_VALUE) } else { Ok(false) };
        }
        let marks = byte(self)?;
        let time = u32::from_le_bytes([byte(self)?, byte(self)?, byte(self)?, byte(self)?]);
        (byte(self)?, byte(self)?);
        if marks & 4 != 0 {
            let long = u16::from_le_bytes([byte(self)?, byte(self)?]);
            for _ in 0..long {
                byte(self)?;
            }
        }
        let mut name = Vec::new();
        // Имя и примечание кончаются нулём. Нуля нет — файл оборван: дальше пошли бы одни нули, и круг кончится сам.
        for (mark, keep) in [(8, true), (16, false)] {
            while marks & mark != 0 {
                match byte(self)? {
                    0 => break,
                    sign if keep && name.len() < 1024 => name.push(sign),
                    _ => {}
                }
            }
        }
        if marks & 2 != 0 {
            (byte(self)?, byte(self)?);
        }
        if first {
            (self.name, self.time) = (name, time);
        }
        Ok(true)
    }
    /// Начало части: как она сжата.
    fn part(&mut self) -> Result {
        self.last = self.bits.take(1) == 1;
        self.now = match self.bits.take(2) {
            0 => {
                self.bits.align();
                let long = self.bits.take(16);
                if self.bits.take(16) != long ^ 0xFFFF {
                    return Err(Error::BAD_VALUE);
                }
                Now::Plain(long)
            }
            1 => {
                (self.letters, self.ways) = usual()?;
                Now::Signs
            }
            2 => {
                (self.letters, self.ways) = codes(&mut self.bits).ok_or(Error::BAD_VALUE)?;
                Now::Signs
            }
            _ => return Err(Error::BAD_VALUE),
        };
        Ok(())
    }
}
