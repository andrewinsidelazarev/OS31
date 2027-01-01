//! LHA (LZH): архивы Amiga, MSX, X68000 и старых DOS. Файлы лежат один за другим, перед каждым — его заголовок; общего оглавления нет.
//!
//! Повторы ищутся в окне последних 4–64 КБ, а то, что осталось, записано кодами Хаффмана. В самом старом способе, lh1, коды меняются
//! после каждого знака и нигде не записаны: распаковщик строит то же дерево, что и упаковщик.
use os::{
    Error, Result,
    alloc::{string::String, vec::Vec},
    codec::room,
};

/// Откуда берутся байты сжатого файла. `None` — кончились.
pub trait Feed {
    fn byte(&mut self) -> Option<u8>;
}

/// Файл архива, каким его описывает заголовок.
pub struct Head {
    pub method: [u8; 5],
    /// Имя с папками, байтами: в какой оно кодировке, заголовок обычно не говорит.
    pub name: Vec<u8>,
    /// Имя уже в Юникоде: так пишут новые программы для Windows.
    pub wide: Option<String>,
    pub packed: u64,
    pub size: u64,
    pub time: Time,
    pub crc: u16,
    /// Сделан на Amiga: имена там в Latin-1.
    pub amiga: bool,
    pub folder: bool,
}
pub enum Time {
    /// Дата и время DOS, местные.
    Dos(u32),
    /// Секунды с 1970 года.
    Unix(u32),
}

fn half(data: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?)))
}
fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// Больше этого заголовок не бывает.
const HEAD_MOST: usize = 65536;

/// Добавки к заголовку: имя, папка, точный размер. Размер каждой следующей записан в конце предыдущей. Возвращает, сколько они заняли.
/// `more` дочитывает их из файла: у первого уровня они стоят за заголовком, у остальных уже прочитаны вместе с ним.
fn extras(
    head: &mut Head,
    data: &mut Vec<u8>,
    mut at: usize,
    mut size: usize,
    wide: usize,
    more: &mut dyn FnMut(&mut Vec<u8>, usize) -> Result,
) -> Result<usize> {
    let (bad, start) = (Error::BAD_VALUE, at);
    let (mut folder, mut file, mut wide_folder, mut wide_file) = (Vec::new(), Vec::new(), String::new(), String::new());
    while size != 0 {
        if at + size > data.len() {
            more(data, at + size)?;
        }
        let part = data.get(at..at + size).filter(|part| part.len() > wide).ok_or(bad)?;
        at += size;
        let (body, next) = (&part[1..size - wide], &part[size - wide..]);
        let text =
            || String::from_utf16_lossy(&body.chunks_exact(2).map(|two| u16::from_le_bytes([two[0], two[1]])).collect::<Vec<_>>()).replace('\u{FFFF}', "/");
        match part[0] {
            0x01 => file = body.to_vec(),
            0x02 => folder = body.iter().map(|&byte| if byte == 0xFF { b'/' } else { byte }).collect(),
            0x44 => wide_file = text(),
            0x45 => wide_folder = text(),
            0x42 if body.len() >= 16 => {
                head.packed = u64::from_le_bytes(body[..8].try_into().unwrap_or_default());
                head.size = u64::from_le_bytes(body[8..16].try_into().unwrap_or_default());
            }
            0x54 => head.time = Time::Unix(word(body, 0).ok_or(bad)?),
            _ => {}
        }
        size = if wide == 4 { word(next, 0).ok_or(bad)? as usize } else { half(next, 0).ok_or(bad)? };
    }
    if !folder.is_empty() && !folder.ends_with(b"/") {
        folder.push(b'/');
    }
    if !file.is_empty() {
        head.name = file;
    }
    head.name.splice(..0, folder);
    if !wide_file.is_empty() {
        head.wide = Some(wide_folder + &wide_file);
    }
    Ok(at - start)
}

/// Прочитать заголовок. `None` — архив кончился. Чтение после этого стоит на первом байте упакованного файла.
pub fn head(mut read: impl FnMut(&mut [u8]) -> usize) -> Result<Option<Head>> {
    let mut data = room::<u8>(24)?;
    let got = read(&mut data);
    if got == 0 || data[0] == 0 && got < 24 {
        return Ok(None);
    }
    let level = data[20];
    // Одинокий нуль — конец архива, но у второго уровня это могла бы быть младшая половина размера.
    if data[0] == 0 && !(level == 2 && data[2] == b'-') {
        return Ok(None);
    }
    if got < 24 || data[2] != b'-' || data[6] != b'-' {
        return Err(Error::BAD_VALUE);
    }
    let mut more = |data: &mut Vec<u8>, to: usize| -> Result {
        let from = data.len();
        if to > HEAD_MOST || to < from {
            return Err(Error::BAD_VALUE);
        }
        data.resize(to, 0);
        if read(&mut data[from..]) == to - from { Ok(()) } else { Err(Error::BAD_VALUE) }
    };
    let bad = Error::BAD_VALUE;
    let mut head = Head {
        method: data[2..7].try_into().unwrap_or_default(),
        name: Vec::new(),
        wide: None,
        packed: u64::from(word(&data, 7).ok_or(bad)?),
        size: u64::from(word(&data, 11).ok_or(bad)?),
        time: Time::Dos(word(&data, 15).ok_or(bad)?),
        crc: 0,
        amiga: false,
        folder: false,
    };
    match level {
        0 | 1 => {
            let size = usize::from(data[0]) + 2;
            if size < 24 {
                return Err(bad);
            }
            more(&mut data, size)?;
            let sum = data[2..].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
            let long = usize::from(data[21]);
            let name = data.get(22..22 + long).ok_or(bad)?;
            // У Amiga за именем через нуль стоит примечание к файлу.
            let name = name.split(|byte| *byte == 0).next().unwrap_or(name);
            let name: Vec<u8> = name.iter().map(|&byte| if byte == b'\\' { b'/' } else { byte }).collect();
            if sum != data[1] {
                return Err(bad);
            }
            let (crc, system) = (half(&data, 22 + long).ok_or(bad)? as u16, data.get(24 + long).copied().unwrap_or(0));
            head.name = name;
            if level == 1 {
                let first = half(&data, size - 2).ok_or(bad)?;
                let used = extras(&mut head, &mut data, size, first, 2, &mut more)? as u64;
                head.packed = head.packed.checked_sub(used).ok_or(bad)?; // у первого уровня добавки посчитаны вместе с файлом
            }
            (head.crc, head.amiga) = (crc, system == b'A' || system == b'a');
        }
        2 | 3 => {
            let wide = if level == 3 { 4 } else { 2 };
            let whole = if level == 3 {
                more(&mut data, 32)?;
                word(&data, 24).ok_or(bad)? as usize
            } else {
                more(&mut data, 26)?;
                half(&data, 0).ok_or(bad)?
            };
            let least = data.len();
            more(&mut data, whole.max(least))?;
            let first = if level == 3 { word(&data, 28).ok_or(bad)? as usize } else { half(&data, 24).ok_or(bad)? };
            head.time = Time::Unix(word(&data, 15).ok_or(bad)?);
            (head.crc, head.amiga) = (half(&data, 21).ok_or(bad)? as u16, data[23] == b'A' || data[23] == b'a');
            extras(&mut head, &mut data, least, first, wide, &mut |_, _| Err(bad))?;
        }
        _ => return Err(bad),
    }
    head.folder = &head.method == b"-lhd-";
    Ok(Some(head))
}

/// Контрольная сумма файла: CRC-16 с многочленом 0xA001.
pub fn crc16(sum: u16, data: &[u8]) -> u16 {
    data.iter().fold(sum, |sum, byte| (0..8).fold(sum ^ u16::from(*byte), |sum, _| if sum & 1 != 0 { sum >> 1 ^ 0xA001 } else { sum >> 1 }))
}

/// Разряды старшим вперёд.
struct Bits<F> {
    feed: F,
    hold: u32,
    held: u32,
    past: u32,
}
impl<F: Feed> Bits<F> {
    fn new(feed: F) -> Bits<F> {
        Bits { feed, hold: 0, held: 0, past: 0 }
    }
    fn fill(&mut self) {
        while self.held <= 24 {
            let byte = self.feed.byte().unwrap_or_else(|| {
                self.past = self.past.saturating_add(1);
                0
            });
            self.hold |= u32::from(byte) << (24 - self.held);
            self.held += 8;
        }
    }
    /// Следующие 16 разрядов, не забирая их.
    #[inline]
    fn look(&mut self) -> usize {
        if self.held < 16 {
            self.fill();
        }
        (self.hold >> 16) as usize
    }
    #[inline]
    fn drop(&mut self, count: u32) {
        self.hold <<= count;
        self.held -= count;
    }
    fn take(&mut self, count: u32) -> usize {
        if count == 0 {
            return 0;
        }
        let value = self.look() >> (16 - count);
        self.drop(count);
        value
    }
    fn over(&self) -> bool {
        self.past * 8 > self.held
    }
}

/// Коды Хаффмана не длиннее 16 разрядов: первые двенадцать — сразу по таблице, остальные — по длинам.
struct Code {
    quick: Vec<u16>,
    signs: Vec<u16>,
    /// Для каждой длины: первый код, выровненный влево до 16 разрядов, и место его знака.
    first: [(u32, usize); 18],
    only: Option<u16>,
}
const QUICK: u32 = 12;
impl Code {
    fn new(lengths: &[u8]) -> Result<Code> {
        let mut count = [0u32; 17];
        lengths.iter().for_each(|&n| count[usize::from(n)] += 1);
        count[0] = 0;
        let mut code = Code { quick: room(1 << QUICK)?, signs: room(lengths.len())?, first: [(0, 0); 18], only: None };
        let (mut start, mut place) = (0u32, 0usize);
        for n in 1..17 {
            code.first[n] = (start, place);
            start += count[n] << (16 - n);
            place += count[n] as usize;
        }
        code.first[17] = (start, place);
        if start != 1 << 16 {
            return Err(Error::BAD_VALUE); // кодов больше или меньше, чем нужно
        }
        let mut next = code.first;
        for (sign, &n) in lengths.iter().enumerate().filter(|(_, n)| **n != 0) {
            let n = usize::from(n);
            let (from, place) = next[n];
            code.signs[place] = sign as u16;
            if n as u32 <= QUICK {
                let at = (from >> (16 - QUICK)) as usize;
                code.quick[at..at + (1 << (QUICK - n as u32))].fill((n << 12 | sign) as u16);
            }
            next[n] = (from + (1 << (16 - n)), place + 1);
        }
        Ok(code)
    }
    fn only(sign: usize) -> Code {
        Code { quick: Vec::new(), signs: Vec::new(), first: [(0, 0); 18], only: Some(sign as u16) }
    }
    #[inline]
    fn sign<F: Feed>(&self, bits: &mut Bits<F>) -> usize {
        if let Some(only) = self.only {
            return usize::from(only);
        }
        let look = bits.look();
        let quick = self.quick[look >> (16 - QUICK)];
        if quick != 0 {
            bits.drop(u32::from(quick >> 12));
            return usize::from(quick & 0xFFF);
        }
        let n = (QUICK as usize + 1..16).find(|&n| (look as u32) < self.first[n + 1].0).unwrap_or(16);
        bits.drop(n as u32);
        let (from, place) = self.first[n];
        usize::from(self.signs[place + ((look as u32 - from) >> (16 - n)) as usize])
    }
}

/// Окно: последние распакованные байты. Готовое уходит дальше половинами окна.
struct Window<'p> {
    data: Vec<u8>,
    at: usize,
    sent: usize,
    left: u64,
    put: &'p mut dyn FnMut(&[u8]) -> Result<bool>,
}
impl Window<'_> {
    #[inline]
    fn push(&mut self, byte: u8) -> Result<bool> {
        self.data[self.at] = byte;
        self.at += 1;
        self.left -= 1;
        if self.at == self.data.len() || self.at == self.data.len() / 2 || self.left == 0 { self.flush() } else { Ok(true) }
    }
    fn flush(&mut self) -> Result<bool> {
        let more = (self.put)(&self.data[self.sent..self.at])?;
        self.at &= self.data.len() - 1;
        self.sent = self.at;
        Ok(more && self.left > 0)
    }
    /// Повторить `count` байтов, которые были `back` байтов назад.
    fn copy(&mut self, back: usize, count: usize) -> Result<bool> {
        let mask = self.data.len() - 1;
        for _ in 0..count {
            let byte = self.data[self.at.wrapping_sub(back) & mask];
            if !self.push(byte)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Распаковать один файл. `put` получает куски по порядку и отвечает, нужны ли ещё. `NO_OPERATION` — такого способа мы не знаем.
pub fn unpack<F: Feed>(head: &Head, mut feed: F, put: &mut dyn FnMut(&[u8]) -> Result<bool>) -> Result {
    let bits = match &head.method {
        b"-lh0-" | b"-lz4-" => 14,
        b"-lh1-" | b"-lh4-" => 12,
        b"-lh5-" => 13,
        b"-lh6-" => 15,
        b"-lh7-" => 16,
        _ => return Err(Error::NO_OPERATION),
    };
    if head.size == 0 {
        return Ok(());
    }
    let mut data = room::<u8>(1 << bits)?;
    data.fill(b' '); // повтор может указать и туда, где ещё ничего не было: там пробелы
    let mut window = Window { data, at: 0, sent: 0, left: head.size, put };
    match &head.method {
        b"-lh0-" | b"-lz4-" => loop {
            if !window.push(feed.byte().ok_or(Error::BAD_VALUE)?)? {
                return Ok(());
            }
        },
        b"-lh1-" => adaptive(Bits::new(feed), &mut window),
        _ => fixed(Bits::new(feed), &mut window, bits),
    }
}

/// lh4–lh7: файл разбит на блоки, перед каждым — его коды.
fn fixed<F: Feed>(mut bits: Bits<F>, window: &mut Window, dictionary: u32) -> Result {
    let (ways, ways_bits) = if dictionary <= 13 { (dictionary as usize + 1, 4) } else { (dictionary as usize + 1, 5) };
    loop {
        let count = match bits.take(16) {
            0 => 65536,
            count => count,
        };
        let short = lengths(&mut bits, 19, 5, true)?;
        let letters = letters(&mut bits, &short)?;
        let distances = lengths(&mut bits, ways, ways_bits, false)?;
        for _ in 0..count {
            let sign = letters.sign(&mut bits);
            if bits.over() {
                return Err(Error::BAD_VALUE);
            }
            let more = if sign < 256 {
                window.push(sign as u8)?
            } else {
                let way = distances.sign(&mut bits) as u32;
                let back = if way < 2 { way as usize } else { (1 << (way - 1)) + bits.take(way - 1) };
                window.copy(back + 1, sign - 253)?
            };
            if !more {
                return Ok(());
            }
        }
    }
}
/// Длины кодов, записанные почти без сжатия: по три разряда, а длиннее семи — единицами до нуля.
fn lengths<F: Feed>(bits: &mut Bits<F>, most: usize, wide: u32, gap: bool) -> Result<Code> {
    let count = bits.take(wide);
    if count == 0 {
        let only = bits.take(wide);
        return if only < most { Ok(Code::only(only)) } else { Err(Error::BAD_VALUE) };
    }
    if count > most {
        return Err(Error::BAD_VALUE);
    }
    let (mut length, mut i) = ([0u8; 32], 0);
    while i < count {
        let mut n = bits.take(3);
        if n == 7 {
            while bits.take(1) == 1 {
                n += 1;
                if n > 16 {
                    return Err(Error::BAD_VALUE);
                }
            }
        }
        length[i] = n as u8;
        i += 1;
        if gap && i == 3 {
            i += bits.take(2); // после третьей — сколько следующих длин равны нулю
        }
    }
    Code::new(&length[..most])
}
fn letters<F: Feed>(bits: &mut Bits<F>, short: &Code) -> Result<Code> {
    const MOST: usize = 510;
    let count = bits.take(9);
    if count == 0 {
        let only = bits.take(9);
        return if only < MOST { Ok(Code::only(only)) } else { Err(Error::BAD_VALUE) };
    }
    if count > MOST {
        return Err(Error::BAD_VALUE);
    }
    let (mut length, mut i) = ([0u8; MOST], 0);
    while i < count {
        if bits.over() {
            return Err(Error::BAD_VALUE);
        }
        match short.sign(bits) {
            0 => i += 1,
            1 => i += 3 + bits.take(4),
            2 => i += 20 + bits.take(9),
            n => {
                length[i] = (n - 2) as u8;
                i += 1;
            }
        }
    }
    if i > MOST { Err(Error::BAD_VALUE) } else { Code::new(&length) }
}

/// lh1: дерево Хаффмана перестраивается после каждого знака — частый поднимается ближе к корню. Расстояние записано отдельно: старшие
/// шесть разрядов — постоянным кодом, младшие шесть — как есть.
fn adaptive<F: Feed>(mut bits: Bits<F>, window: &mut Window) -> Result {
    let mut tree = Tree::new()?;
    // Постоянный код старших разрядов расстояния: сколько знаков у каждой длины, с трёх разрядов до восьми.
    let mut length = [0u8; 64];
    let mut at = 0;
    for (n, count) in [(3u8, 1), (4, 3), (5, 8), (6, 12), (7, 24), (8, 16)] {
        length[at..at + count].fill(n);
        at += count;
    }
    let ways = Code::new(&length)?;
    loop {
        let sign = tree.sign(&mut bits)?;
        if bits.over() {
            return Err(Error::BAD_VALUE);
        }
        let more = if sign < 256 {
            window.push(sign as u8)?
        } else {
            let back = ways.sign(&mut bits) << 6 | bits.take(6);
            window.copy(back + 1, sign - 253)?
        };
        if !more {
            return Ok(());
        }
    }
}
/// Узлы дерева лежат по возрастанию частоты, корень — последний; два соседних узла — ветви одного родителя.
struct Tree {
    /// Частота узла. За корнем — самая большая: дальше неё узел не поднимется.
    weight: Vec<u16>,
    /// Левая ветвь узла; у листа — знак плюс `NODES`.
    child: Vec<u16>,
    /// Родитель узла, а за узлами — где лист каждого знака.
    parent: Vec<u16>,
}
const SIGNS: usize = 314;
const NODES: usize = SIGNS * 2 - 1;
const ROOT: usize = NODES - 1;
impl Tree {
    fn new() -> Result<Tree> {
        let mut tree = Tree { weight: room(NODES + 1)?, child: room(NODES)?, parent: room(NODES + SIGNS)? };
        for sign in 0..SIGNS {
            (tree.weight[sign], tree.child[sign], tree.parent[sign + NODES]) = (1, (sign + NODES) as u16, sign as u16);
        }
        let mut from = 0;
        for node in SIGNS..NODES {
            tree.weight[node] = tree.weight[from] + tree.weight[from + 1];
            tree.child[node] = from as u16;
            (tree.parent[from], tree.parent[from + 1]) = (node as u16, node as u16);
            from += 2;
        }
        tree.weight[NODES] = u16::MAX;
        Ok(tree)
    }
    fn sign<F: Feed>(&mut self, bits: &mut Bits<F>) -> Result<usize> {
        let mut node = usize::from(self.child[ROOT]);
        while node < NODES {
            node = usize::from(self.child[node + bits.take(1)]);
        }
        self.update(node - NODES);
        Ok(node - NODES)
    }
    fn update(&mut self, sign: usize) {
        if self.weight[ROOT] == 0x8000 {
            self.halve();
        }
        let mut node = usize::from(self.parent[sign + NODES]);
        loop {
            self.weight[node] += 1;
            let weight = self.weight[node];
            if weight > self.weight[node + 1] {
                // Порядок нарушен: меняемся местами с последним из тех, кто теперь легче.
                let mut to = node + 1;
                while weight > self.weight[to + 1] {
                    to += 1;
                }
                (self.weight[node], self.weight[to]) = (self.weight[to], weight);
                self.child.swap(node, to);
                for place in [node, to] {
                    let child = usize::from(self.child[place]);
                    self.parent[child] = place as u16;
                    if child < NODES {
                        self.parent[child + 1] = place as u16;
                    }
                }
                node = to;
            }
            if node == ROOT {
                return;
            }
            node = usize::from(self.parent[node]);
        }
    }
    /// Частоты подошли к пределу: делим их пополам и строим дерево заново.
    fn halve(&mut self) {
        let mut leaf = 0;
        for node in 0..NODES {
            if usize::from(self.child[node]) >= NODES {
                (self.weight[leaf], self.child[leaf]) = (self.weight[node].div_ceil(2), self.child[node]);
                leaf += 1;
            }
        }
        let mut from = 0;
        for node in SIGNS..NODES {
            let weight = self.weight[from] + self.weight[from + 1];
            let mut place = node;
            while place > 0 && weight < self.weight[place - 1] {
                place -= 1;
            }
            self.weight.copy_within(place..node, place + 1);
            self.child.copy_within(place..node, place + 1);
            (self.weight[place], self.child[place]) = (weight, from as u16);
            from += 2;
        }
        for node in 0..NODES {
            let child = usize::from(self.child[node]);
            self.parent[child] = node as u16;
            if child < NODES {
                self.parent[child + 1] = node as u16;
            }
        }
    }
}
