//! GIF: первый кадр. Остальные кадры — движение, а здесь нужна одна картинка.
//!
//! Точки кадра — номера цветов из палитры, сжатые LZW. Код — номер слова в словаре: первые слова — сами цвета, а каждое новое — это
//! прежнее слово и первая буква следующего. Словарь растёт одинаково у того, кто сжимал, и у нас, поэтому в файле его нет.
use crate::codes::{Bits, Feed};
use os::codec::{Fit, Source, room};
use os::{Error, Result};

/// Коды лежат кусками до 255 байтов: длина, байты; ноль — конец.
struct Pieces<'s, 'f> {
    source: &'s mut Source<'f>,
    left: u8,
    ended: bool,
}
impl Feed for Pieces<'_, '_> {
    fn byte(&mut self) -> Option<u8> {
        if self.left == 0 && !self.ended {
            self.left = self.source.get().unwrap_or(0);
            self.ended = self.left == 0;
        }
        self.left = self.left.checked_sub(1)?;
        self.source.get()
    }
}

/// Точки кадра — в `to`, строка за строкой. Файл оборвался — сколько успели: ответ — сколько точек распаковано.
fn unpack(source: &mut Source, depth: u32, to: &mut [u8], width: usize, woven: bool) -> Result<usize> {
    let height = to.len() / width;
    let mut bits = Bits::new(Pieces { source, left: 0, ended: false });
    let (mut before, mut last, mut stack) = (room::<u16>(4096)?, room::<u8>(4096)?, room::<u8>(4096)?);
    let clear = 1usize << depth;
    (0..clear).for_each(|i| last[i] = i as u8);
    let (mut size, mut next, mut previous, mut first) = (depth + 1, clear + 2, None, 0);
    // В чересстрочном кадре сначала каждая восьмая строка, потом — те, что между ними.
    let passes: &[(usize, usize)] = if woven { &[(0, 8), (4, 8), (2, 4), (1, 2)] } else { &[(0, 1)] };
    let mut rows = passes.iter().flat_map(|&(start, step)| (start..height).step_by(step));
    let (mut row, mut x, mut done) = (rows.next(), 0, 0);
    loop {
        let code = bits.take(size) as usize;
        if bits.over() || code == clear + 1 {
            return Ok(done);
        }
        if code == clear {
            (size, next, previous) = (depth + 1, clear + 2, None);
            continue;
        }
        let (mut word, mut count) = (code, 0);
        match previous {
            None if code > clear => return Ok(done),
            Some(_) if code > next || code >= 4096 => return Ok(done),
            Some(old) if code == next => {
                stack[0] = first; // слово, которого ещё нет: прежнее и его же первая буква
                (word, count) = (old, 1);
            }
            _ => {}
        }
        while word >= clear {
            let Some(place) = stack.get_mut(count) else { return Ok(done) };
            *place = last[word];
            count += 1;
            word = before[word].into();
        }
        first = word as u8;
        if let (Some(old), true) = (previous, next < 4096) {
            (before[next], last[next]) = (old as u16, first);
            next += 1;
            if next == 1 << size && size < 12 {
                size += 1;
            }
        }
        previous = Some(code);
        for &dot in core::iter::once(&first).chain(stack[..count].iter().rev()) {
            let Some(y) = row else { return Ok(done) };
            to[y * width + x] = dot;
            (x, done) = (x + 1, done + 1);
            if x == width {
                (row, x) = (rows.next(), 0);
            }
        }
    }
}

pub fn read(source: &mut Source, fit: &mut Fit) -> Result {
    let two = |p: &[u8], at: usize| usize::from(u16::from_le_bytes([p[at], p[at + 1]]));
    let mut palette = [0; 768];
    let mut colors = |source: &mut Source, marks: u8| {
        if marks & 0x80 == 0 { Ok(()) } else { source.exact(&mut palette[..6 << (marks & 7)]) }
    };
    let mut head = [0; 13];
    source.exact(&mut head)?;
    let (width, height) = (two(&head, 6), two(&head, 8));
    if width == 0 || height == 0 {
        return Err(Error::BAD_VALUE);
    }
    colors(source, head[10])?;
    let mut hole = None; // номер прозрачного цвета
    loop {
        match source.get() {
            Some(b',') => break,
            Some(b'!') => {}
            _ => return Err(Error::BAD_VALUE),
        }
        let about = source.get() == Some(0xF9); // сведения о кадре: среди них — прозрачный цвет
        loop {
            let size = usize::from(source.get().ok_or(Error::BAD_VALUE)?);
            if size == 0 {
                break;
            }
            let mut part = [0; 255];
            source.exact(&mut part[..size])?;
            if about && size >= 4 && part[0] & 1 != 0 {
                hole = Some(part[3]);
            }
        }
    }
    let mut place = [0; 9]; // где кадр на картинке, его размер, свойства
    source.exact(&mut place)?;
    let (left, top, wide, high) = (two(&place, 0), two(&place, 2), two(&place, 4), two(&place, 6));
    if wide == 0 || high == 0 {
        return Err(Error::BAD_VALUE);
    }
    colors(source, place[8])?;
    let depth = source.get().filter(|depth| (2..=8).contains(depth)).ok_or(Error::BAD_VALUE)?;
    let mut points = room::<u8>(wide.checked_mul(high).ok_or(Error::TOO_BIG)?)?;
    let mut line = room::<u8>(width * 3)?;
    fit.size(width, height, false)?;
    fit.begin(width, height)?;
    points.fill(hole.unwrap_or(0));
    match unpack(source, depth.into(), &mut points, wide, place[8] & 0x40 != 0)? {
        0 => return Err(Error::BAD_VALUE), // ни одной точки: показывать нечего
        done if done < points.len() => fit.torn(),
        _ => {}
    }
    for y in 0..height {
        let row = y.checked_sub(top).and_then(|y| points.chunks_exact(wide).nth(y));
        for (x, to) in line.chunks_exact_mut(3).enumerate() {
            let dot = row.and_then(|row| row.get(x.checked_sub(left)?)).copied().filter(|&dot| Some(dot) != hole);
            let color = dot.map_or([0; 3], |dot| core::array::from_fn(|k| palette[usize::from(dot) * 3 + k]));
            to.copy_from_slice(&fit.blend(color, if dot.is_some() { 255 } else { 0 }));
        }
        fit.row(&line);
    }
    Ok(())
}
