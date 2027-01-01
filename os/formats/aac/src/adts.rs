//! AAC потоком: так его передают радиостанции и хранят файлы `.aac`. Перед каждым кадром стоит заголовок — он называется ADTS.
use crate::tables::RATES;
use os::codec::Source;

#[derive(Clone, Copy)]
pub struct Header {
    /// Номер частоты в `RATES`.
    pub rate: usize,
    /// Байтов в кадре вместе с заголовком и сколько из них занимает сам заголовок.
    pub size: usize,
    pub head: usize,
    channels: u8,
}
impl Header {
    pub fn read(bytes: &[u8]) -> Option<Header> {
        let &[a, b, c, d, e, f, g, ..] = bytes else { return None };
        // Двенадцать единиц подряд, вид «MPEG-4 AAC» и основной профиль: других в музыке не бывает.
        if a != 0xFF || b & 0xF6 != 0xF0 || c >> 6 != 1 {
            return None;
        }
        let rate = usize::from(c >> 2 & 15);
        let size = usize::from(d & 3) << 11 | usize::from(e) << 3 | usize::from(f >> 5);
        let head = if b & 1 != 0 { 7 } else { 9 };
        // В одном кадре потока бывает и несколько блоков звука, но так никто не делает.
        (rate < RATES.len() && size > head && g & 3 == 0).then_some(Header { rate, size, head, channels: (c & 1) << 2 | d >> 6 })
    }
    pub fn same(&self, other: &Header) -> bool {
        (self.rate, self.channels) == (other.rate, other.channels)
    }
}

/// Найти ближайший кадр. Одному заголовку верить нельзя: такие же байты бывают и внутри данных, поэтому следом за кадром должен стоять ещё
/// один. `source` остаётся на начале кадра.
pub fn find(source: &mut Source, like: Option<&Header>, end: u64) -> Option<Header> {
    let fits = |bytes: &[u8]| Header::read(bytes).filter(|header| like.is_none_or(|like| like.same(header)));
    let mut seven = [0; 7];
    if source.read(&mut seven) < 7 {
        return None;
    }
    loop {
        let here = source.at() - 7;
        if here + 7 > end {
            return None;
        }
        if let Some(header) = fits(&seven) {
            let next = here + header.size as u64;
            let mut after = [0; 7];
            source.seek(next);
            // Последний кадр файла: за ним уже ничего нет.
            if next + 7 > end || (source.read(&mut after) == 7 && Header::read(&after).is_some_and(|after| after.same(&header))) {
                source.seek(here);
                return Some(header);
            }
            source.seek(here + 7);
        }
        seven.rotate_left(1);
        seven[6] = source.get()?;
    }
}
/// Кадр, который стоит прямо здесь. Обычно следующий идёт сразу за прежним; если нет — между ними мусор: ищем дальше.
pub fn near(source: &mut Source, like: &Header, end: u64) -> Option<Header> {
    let here = source.at();
    let mut seven = [0; 7];
    let whole = here + 7 <= end && source.read(&mut seven) == 7;
    source.seek(here);
    Header::read(&seven).filter(|header| whole && header.same(like)).or_else(|| find(source, Some(like), end))
}
