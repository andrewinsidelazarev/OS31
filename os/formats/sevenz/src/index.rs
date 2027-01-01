//! Оглавление 7z.
//!
//! В начале файла — короткий заголовок: где оглавление, какой оно длины и его сумма. Само оглавление — в конце, и обычно оно тоже сжато: тогда
//! вместо него лежит описание связки, из которой оно распаковывается.
//!
//! Все числа и длины назвал чужой файл. Поэтому прежде чем взять под что-то память, сверяем количество с тем, сколько байтов осталось: на каждую
//! запись в оглавлении уходит хотя бы один.
use crate::flow::{Flow, Way};
use os::{
    Error, Result,
    alloc::{string::String, vec::Vec},
    codec::{Source, add, room},
    crc32::crc32,
};

const MARK: [u8; 6] = [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C];
/// Оглавление длиннее не читаем: сто тысяч файлов — это единицы мегабайт.
const MOST: u64 = 12 << 20;

/// Преобразование: чем сделано и сколько потоков в него входит. Выходит всегда один.
pub struct Coder {
    pub way: Way,
    pub inputs: usize,
}
/// Связка: преобразования и как они соединены.
#[derive(Default)]
pub struct Bundle {
    pub coders: Vec<Coder>,
    /// Вход номер такой-то берёт из преобразования номер такого-то.
    pub joints: Vec<(usize, usize)>,
    /// Входы, которые читают прямо из файла: номер входа, место и размер.
    pub packed: Vec<(usize, u64, u64)>,
    /// Сколько байтов выходит из каждого преобразования.
    pub sizes: Vec<u64>,
    sum: Option<u32>,
}
impl Bundle {
    pub fn locked(&self) -> bool {
        self.coders.iter().any(|coder| matches!(coder.way, Way::Locked))
    }
    /// Все ли способы нам известны. О запароленном говорит `locked`.
    pub fn known(&self) -> bool {
        !self.coders.iter().any(|coder| matches!(coder.way, Way::Unknown))
    }
    /// Преобразование, из которого никто не берёт: оно последнее, из него и выходят файлы.
    pub fn last(&self) -> Result<usize> {
        (0..self.coders.len()).find(|&number| !self.joints.iter().any(|joint| joint.1 == number)).ok_or(Error::BAD_VALUE)
    }
    pub fn size(&self) -> Result<u64> {
        self.sizes.get(self.last()?).copied().ok_or(Error::BAD_VALUE)
    }
    pub fn flow(&self) -> Result<Flow> {
        Flow::new(self, self.last()?, 0)
    }
}

#[derive(Default, Clone)]
pub struct File {
    pub name: String,
    pub folder: bool,
    /// Ссылка, как в Linux: внутри неё не данные, а путь.
    pub link: bool,
    pub when: Option<u32>,
    /// В какой связке, с какого её байта и сколько. Пустой файл и папка — ни в какой.
    pub bundle: Option<u32>,
    pub from: u64,
    pub size: u64,
    pub sum: Option<u32>,
}

#[derive(Default)]
pub struct Index {
    pub bundles: Vec<Bundle>,
    pub files: Vec<File>,
    /// Хоть в одной связке файлов несколько.
    pub whole: bool,
}

/// Файл внутри связки: какой, с какого байта, сколько и сумма.
type Part = (u32, u64, u64, Option<u32>);

impl Index {
    pub fn read(source: &mut Source) -> Result<Index> {
        let mut head = [0; 32];
        source.seek(0);
        source.exact(&mut head)?;
        let four = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        let eight = |at: usize| u64::from(four(at)) | u64::from(four(at + 4)) << 32;
        if head[..6] != MARK || crc32(0, &head[12..32]) != four(8) {
            return Err(Error::BAD_VALUE);
        }
        let (from, size, sum) = (eight(12), eight(20), four(28));
        if size == 0 {
            return Ok(Index::default()); // архив без единого файла
        }
        let from = from.checked_add(32).ok_or(Error::BAD_VALUE)?;
        if from.checked_add(size).is_none_or(|end| end > source.size()) {
            return Err(Error::BAD_VALUE);
        }
        if size > MOST {
            return Err(Error::TOO_BIG);
        }
        let mut data = room::<u8>(size as usize)?;
        source.seek(from);
        source.exact(&mut data)?;
        if crc32(0, &data) != sum {
            return Err(Error::BAD_VALUE);
        }
        // Сжатое оглавление внутри сжатого оглавления — такое возможно, но не без конца.
        for _ in 0..4 {
            let mut bytes = Bytes { data: &data, at: 0 };
            match bytes.number()? {
                1 => return Index::parse(&mut bytes),
                0x17 => {
                    let (bundles, _) = streams(&mut bytes)?;
                    let bundle = bundles.first().ok_or(Error::BAD_VALUE)?;
                    if bundle.locked() {
                        return Err(Error::DENIED); // паролем закрыты и сами имена
                    }
                    let size = bundle.size()?;
                    if size > MOST {
                        return Err(Error::TOO_BIG);
                    }
                    let mut next = room::<u8>(size as usize)?;
                    let (mut flow, mut have) = (bundle.flow()?, 0);
                    while have < next.len() {
                        match flow.read(source, &mut next[have..])? {
                            0 => return Err(Error::BAD_VALUE),
                            got => have += got,
                        }
                    }
                    if bundle.sum.is_some_and(|sum| sum != crc32(0, &next)) {
                        return Err(Error::BAD_VALUE);
                    }
                    data = next;
                }
                _ => return Err(Error::BAD_VALUE),
            }
        }
        Err(Error::BAD_VALUE)
    }

    fn parse(bytes: &mut Bytes) -> Result<Index> {
        let (mut index, mut parts) = (Index::default(), Vec::new());
        loop {
            match bytes.number()? {
                0 => return Ok(index),
                // Свойства архива: никто их не пишет, но обойти их просто.
                2 => {
                    while bytes.number()? != 0 {
                        let size = bytes.count()?;
                        bytes.skip(size)?;
                    }
                }
                4 => (index.bundles, parts) = streams(bytes)?,
                5 => index.files = files(bytes, &parts)?,
                _ => return Err(Error::BAD_VALUE),
            }
            index.whole = parts.windows(2).any(|pair| pair[0].0 == pair[1].0);
        }
    }
}

/// Байты оглавления по порядку.
struct Bytes<'d> {
    data: &'d [u8],
    at: usize,
}
impl<'d> Bytes<'d> {
    fn left(&self) -> usize {
        self.data.len() - self.at
    }
    fn some(&mut self, count: usize) -> Result<&'d [u8]> {
        let part = self.data[self.at..].get(..count).ok_or(Error::BAD_VALUE)?;
        self.at += count;
        Ok(part)
    }
    fn skip(&mut self, count: usize) -> Result {
        self.some(count).map(drop)
    }
    fn byte(&mut self) -> Result<u8> {
        self.some(1).map(|part| part[0])
    }
    fn four(&mut self) -> Result<u32> {
        self.some(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// Число 7z: сколько единиц в начале первого байта, столько байтов идёт следом. Младшие — первыми.
    fn number(&mut self) -> Result<u64> {
        let first = self.byte()?;
        let more = first.leading_ones() as usize;
        let mut value = 0;
        for i in 0..more {
            value |= u64::from(self.byte()?) << (8 * i);
        }
        // Что осталось в первом байте — самые старшие разряды.
        let rest = if more < 7 { u64::from(first & (0x7F >> more)) << (8 * more) } else { 0 };
        Ok(value | rest)
    }
    /// Сколько чего-то дальше: на каждое уйдёт не меньше байта, так что больше остатка их не бывает.
    fn count(&mut self) -> Result<usize> {
        let count = self.number()?;
        if count <= self.left() as u64 { Ok(count as usize) } else { Err(Error::BAD_VALUE) }
    }
    /// Признаки по разряду на каждый, старший — первый.
    fn bits(&mut self, count: usize) -> Result<Vec<bool>> {
        let part = self.some(count.div_ceil(8))?;
        let mut bits = room::<bool>(count)?;
        bits.iter_mut().enumerate().for_each(|(i, bit)| *bit = part[i / 8] & (0x80 >> (i % 8)) != 0);
        Ok(bits)
    }
    /// То же, но если признак есть у всех, вместо них записана единица.
    fn known(&mut self, count: usize) -> Result<Vec<bool>> {
        if self.byte()? == 0 {
            return self.bits(count);
        }
        let mut all = room::<bool>(count)?;
        all.fill(true);
        Ok(all)
    }
    fn sums(&mut self, count: usize) -> Result<Vec<Option<u32>>> {
        let mut sums = room::<Option<u32>>(count)?;
        for (sum, known) in sums.iter_mut().zip(self.known(count)?) {
            if known {
                *sum = Some(self.four()?);
            }
        }
        Ok(sums)
    }
}

/// Связки и файлы в них.
fn streams(bytes: &mut Bytes) -> Result<(Vec<Bundle>, Vec<Part>)> {
    let (mut start, mut packed, mut bundles, mut parts) = (0u64, Vec::new(), Vec::new(), None);
    loop {
        match bytes.number()? {
            0 => break,
            6 => {
                start = bytes.number()?.checked_add(32).ok_or(Error::BAD_VALUE)?;
                let count = bytes.count()?;
                loop {
                    match bytes.number()? {
                        0 => break,
                        9 => {
                            for _ in 0..count {
                                add(&mut packed, bytes.number()?)?;
                            }
                        }
                        10 => drop(bytes.sums(count)?), // суммы сжатого: хватает сумм самих файлов
                        _ => return Err(Error::BAD_VALUE),
                    }
                }
            }
            7 => bundles = described(bytes, start, &packed)?,
            8 => parts = Some(divided(bytes, &bundles)?),
            _ => return Err(Error::BAD_VALUE),
        }
    }
    let parts = match parts {
        Some(parts) => parts,
        // О делении не сказано ничего: в каждой связке один файл.
        None => {
            let mut parts = Vec::new();
            for (number, bundle) in bundles.iter().enumerate() {
                add(&mut parts, (number as u32, 0, bundle.size()?, bundle.sum))?;
            }
            parts
        }
    };
    Ok((bundles, parts))
}

/// Описания связок. `start` — где в файле первый сжатый кусок, `packed` — размеры кусков: они лежат подряд.
fn described(bytes: &mut Bytes, start: u64, packed: &[u64]) -> Result<Vec<Bundle>> {
    if bytes.number()? != 11 {
        return Err(Error::BAD_VALUE);
    }
    let count = bytes.count()?;
    if bytes.byte()? != 0 {
        return Err(Error::BAD_VALUE); // описание лежит где-то ещё: так не пишет никто
    }
    let (mut bundles, mut at, mut packed) = (Vec::new(), start, packed.iter());
    for _ in 0..count {
        let mut bundle = coders(bytes)?;
        for (_, from, size) in &mut bundle.packed {
            (*from, *size) = (at, *packed.next().ok_or(Error::BAD_VALUE)?);
            at = at.checked_add(*size).ok_or(Error::BAD_VALUE)?;
        }
        add(&mut bundles, bundle)?;
        os::spare(256)?; // мелкие списки внутри связки
    }
    loop {
        match bytes.number()? {
            0 => return Ok(bundles),
            12 => {
                for bundle in &mut bundles {
                    for _ in 0..bundle.coders.len() {
                        bundle.sizes.push(bytes.number()?);
                    }
                }
            }
            10 => {
                let sums = bytes.sums(bundles.len())?;
                bundles.iter_mut().zip(sums).for_each(|(bundle, sum)| bundle.sum = sum);
            }
            _ => return Err(Error::BAD_VALUE),
        }
    }
}

/// Преобразования одной связки.
fn coders(bytes: &mut Bytes) -> Result<Bundle> {
    let count = bytes.number()?;
    if !(1..=8).contains(&count) {
        return Err(Error::BAD_VALUE);
    }
    let (mut bundle, mut inputs) = (Bundle::default(), 0);
    for _ in 0..count {
        let how = bytes.byte()?;
        let id = bytes.some(usize::from(how & 15))?.iter().fold(0u64, |id, &byte| id << 8 | u64::from(byte));
        let (come, go) = if how & 0x10 != 0 { (bytes.number()?, bytes.number()?) } else { (1, 1) };
        let size = if how & 0x20 != 0 { bytes.count()? } else { 0 };
        let about = bytes.some(size)?;
        if go != 1 || !(1..=4).contains(&come) || how & 0xC0 != 0 {
            return Err(Error::BAD_VALUE);
        }
        bundle.coders.push(Coder { way: Way::of(id, about, come as usize), inputs: come as usize });
        inputs += come as usize;
    }
    for _ in 1..count {
        let joint = (bytes.count()?, bytes.count()?);
        if joint.0 >= inputs || joint.1 >= bundle.coders.len() || bundle.joints.iter().any(|old| old.0 == joint.0 || old.1 == joint.1) {
            return Err(Error::BAD_VALUE);
        }
        bundle.joints.push(joint);
    }
    // Остальные входы читают из файла. Если такой один, он не назван: и так ясно какой.
    let free = inputs.checked_sub(bundle.joints.len()).filter(|&free| free > 0).ok_or(Error::BAD_VALUE)?;
    for _ in 0..free {
        let input =
            if free > 1 { bytes.count()? } else { (0..inputs).find(|input| !bundle.joints.iter().any(|joint| joint.0 == *input)).ok_or(Error::BAD_VALUE)? };
        if input >= inputs {
            return Err(Error::BAD_VALUE);
        }
        bundle.packed.push((input, 0, 0));
    }
    Ok(bundle)
}

/// Как связки делятся на файлы.
fn divided(bytes: &mut Bytes, bundles: &[Bundle]) -> Result<Vec<Part>> {
    let mut counts = room::<usize>(bundles.len())?;
    counts.fill(1);
    let mut what = bytes.number()?;
    if what == 13 {
        for count in &mut counts {
            *count = bytes.count()?;
        }
        what = bytes.number()?;
    }
    // Размер последнего файла не пишут: это всё, что осталось.
    let mut parts: Vec<Part> = Vec::new();
    for (number, (bundle, &count)) in bundles.iter().zip(&counts).enumerate() {
        let (size, mut from) = (bundle.size()?, 0u64);
        for i in 0..count {
            let left = size.checked_sub(from).ok_or(Error::BAD_VALUE)?;
            let part = if i + 1 == count {
                left
            } else if what == 9 {
                bytes.number()?
            } else {
                return Err(Error::BAD_VALUE);
            };
            if part > left {
                return Err(Error::BAD_VALUE);
            }
            add(&mut parts, (number as u32, from, part, if count == 1 { bundle.sum } else { None }))?;
            from += part;
        }
    }
    if what == 9 {
        what = bytes.number()?;
    }
    loop {
        match what {
            0 => return Ok(parts),
            10 => {
                // Записаны суммы только тех файлов, о которых ещё ничего не известно.
                let sums = bytes.sums(parts.iter().filter(|part| part.3.is_none()).count())?;
                parts.iter_mut().filter(|part| part.3.is_none()).zip(sums).for_each(|(part, sum)| part.3 = sum);
            }
            _ => return Err(Error::BAD_VALUE),
        }
        what = bytes.number()?;
    }
}

/// Имена, время и признаки файлов.
fn files(bytes: &mut Bytes, parts: &[Part]) -> Result<Vec<File>> {
    let count = bytes.count()?;
    let mut files = room::<File>(count)?;
    let (mut hollow, mut empty, mut gone) = (room::<bool>(count)?, Vec::new(), Vec::new());
    loop {
        let what = bytes.number()?;
        if what == 0 {
            break;
        }
        let size = bytes.count()?;
        let mut part = Bytes { data: bytes.some(size)?, at: 0 };
        match what {
            14 => hollow = part.bits(count)?,
            15 => empty = part.bits(hollow.iter().filter(|&&yes| yes).count())?,
            16 => gone = part.bits(hollow.iter().filter(|&&yes| yes).count())?,
            17 => {
                inside(&mut part)?;
                for file in &mut files {
                    file.name = word(&mut part)?;
                    os::spare(file.name.len() + 16)?;
                }
            }
            20 => {
                let known = part.known(count)?;
                inside(&mut part)?;
                for (file, _) in files.iter_mut().zip(known).filter(|(_, known)| *known) {
                    // Время Windows: стомиллионные доли секунды с 1601 года.
                    let ticks = u64::from(part.four()?) | u64::from(part.four()?) << 32;
                    file.when = (ticks / 10_000_000).checked_sub(11_644_473_600).and_then(|seconds| u32::try_from(seconds).ok()).filter(|&seconds| seconds > 0);
                }
            }
            21 => {
                let known = part.known(count)?;
                inside(&mut part)?;
                for (file, _) in files.iter_mut().zip(known).filter(|(_, known)| *known) {
                    let marks = part.four()?;
                    file.folder = marks & 0x10 != 0;
                    // Архиватор из Linux кладёт в старшую половину свои права файла; четыре первых разряда — его вид.
                    file.link = marks & 0x8000 != 0 && marks >> 28 == 0o12;
                }
            }
            _ => {}
        }
    }
    let (mut parts, mut number) = (parts.iter(), 0);
    for (file, hollow) in files.iter_mut().zip(hollow) {
        if hollow {
            // Данных нет: это папка, пустой файл или пометка «такой файл надо удалить» — её пишут архивы-обновления.
            file.folder = !empty.get(number).copied().unwrap_or(false);
            if gone.get(number).copied().unwrap_or(false) {
                file.name.clear();
            }
            number += 1;
            continue;
        }
        let &(bundle, from, size, sum) = parts.next().ok_or(Error::BAD_VALUE)?;
        (file.bundle, file.from, file.size, file.sum, file.folder) = (Some(bundle), from, size, sum, false);
    }
    Ok(files)
}
/// Данные записаны тут же, а не где-то ещё.
fn inside(part: &mut Bytes) -> Result {
    if part.byte()? == 0 { Ok(()) } else { Err(Error::BAD_VALUE) }
}
/// Имя: UTF-16 до нуля.
fn word(part: &mut Bytes) -> Result<String> {
    let rest = &part.data[part.at..];
    let size = rest.chunks_exact(2).position(|pair| pair == [0, 0]).ok_or(Error::BAD_VALUE)?;
    let letters = rest[..size * 2].chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
    let name = char::decode_utf16(letters).map(|letter| letter.unwrap_or('_')).collect();
    part.at += size * 2 + 2;
    Ok(name)
}
