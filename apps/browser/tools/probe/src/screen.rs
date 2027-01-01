//! Экран на ПК: собирает нарисованные куски и сохраняет их файлом PNG.
use crate::memory;
use std::{
    io::Write,
    sync::mpsc::{Receiver, Sender, channel},
    time::Instant,
};
use web::{
    page::Page,
    paint::{self, image::Wish, ink::Dots},
    url::Url,
};

pub struct Screen {
    wide: usize,
    high: usize,
    dots: Vec<u16>,
    to: Sender<(Wish, Option<Dots>)>,
    from: Receiver<(Wish, Option<Dots>)>,
    waiting: usize,
    draws: u32,
    last: f64,
    worst: f64,
}
impl Screen {
    pub fn new(wide: usize, high: usize) -> Screen {
        let (to, from) = channel();
        Screen { wide, high, dots: vec![0; wide * high], to, from, waiting: 0, draws: 0, last: 0.0, worst: 0.0 }
    }
    pub fn draw(&mut self, page: &mut Page) {
        let start = Instant::now();
        let (dots, wide) = (&mut self.dots, self.wide);
        page.paint(&mut |area, from| {
            let row = (area[2] - area[0]) as usize;
            for (line, part) in from.chunks_exact(row).enumerate() {
                let at = (area[1] as usize + line) * wide + area[0] as usize;
                dots[at..at + row].copy_from_slice(part);
            }
        });
        self.last = start.elapsed().as_secs_f64() * 1e3;
        self.worst = self.worst.max(self.last);
        self.draws += 1;
    }
    /// Распаковать то, что просит страница. Ответ — есть ли ещё чего ждать.
    pub fn pictures(&mut self, page: &mut Page, port: u16) -> bool {
        while let Some((wish, file)) = page.wish() {
            let pool = page.world().stock.pool.clone();
            let to = self.to.clone();
            self.waiting += 1;
            std::thread::spawn(move || {
                let dots = crate::net::DESK.pass(|| {
                    // То же правило, что в photos.rs программы: лучше не показать картинку, чем уронить всё.
                    let mut size = wish;
                    while !crate::net::spare(size.need(true)) {
                        eprintln!("no memory for a picture {}x{}", size.width, size.height);
                        size = size.half()?;
                    }
                    match file {
                        web::pictures::File::Section(read) => unpack(&pool, port, size, &read()?),
                        web::pictures::File::Here(file) => unpack(&pool, port, size, &file),
                        web::pictures::File::Kept(number) => unpack(&pool, port, size, &crate::net::body(number)),
                    }
                });
                let _ = to.send((wish, dots));
            });
        }
        while let Ok((wish, dots)) = self.from.try_recv() {
            self.waiting -= 1;
            page.unpacked(wish, dots.map(std::sync::Arc::new));
        }
        self.waiting > 0 || page.world().redraw
    }
    pub fn report(&self, page: &mut Page) {
        println!("painted {} times, last whole screen {:.1} ms, worst {:.1} ms, pictures {} KB", self.draws, self.last, self.worst, page.world().stock.bytes() >> 10);
    }
    pub fn save(&self, path: &str) {
        let mut rows = Vec::with_capacity(self.high * (self.wide * 3 + 1));
        for row in self.dots.chunks_exact(self.wide) {
            rows.push(0);
            for dot in row {
                rows.extend_from_slice(&paint::ink::unpacked(*dot).to_le_bytes()[..3]);
            }
        }
        // PNG без сжатия: сжимать на ПК незачем.
        let mut packed = vec![0x78, 0x01];
        let mut parts = rows.chunks(65535).peekable();
        while let Some(part) = parts.next() {
            packed.push(parts.peek().is_none() as u8);
            packed.extend_from_slice(&(part.len() as u16).to_le_bytes());
            packed.extend_from_slice(&(!(part.len() as u16)).to_le_bytes());
            packed.extend_from_slice(part);
        }
        let (mut a, mut b) = (1u32, 0u32);
        for byte in &rows {
            a = (a + *byte as u32) % 65521;
            b = (b + a) % 65521;
        }
        packed.extend_from_slice(&(b << 16 | a).to_be_bytes());
        let mut head = Vec::new();
        head.extend_from_slice(&(self.wide as u32).to_be_bytes());
        head.extend_from_slice(&(self.high as u32).to_be_bytes());
        head.extend_from_slice(&[8, 2, 0, 0, 0]);
        let mut file = b"\x89PNG\r\n\x1A\n".to_vec();
        for (kind, data) in [(b"IHDR", &head), (b"IDAT", &packed), (b"IEND", &Vec::new())] {
            file.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let from = file.len();
            file.extend_from_slice(kind);
            file.extend_from_slice(data);
            let sum = !file[from..].iter().fold(!0u32, |sum, byte| (0..8).fold(sum ^ *byte as u32, |sum, _| sum >> 1 ^ (sum & 1) * 0xEDB8_8320));
            file.extend_from_slice(&sum.to_be_bytes());
        }
        let done = std::fs::File::create(path).and_then(|mut to| to.write_all(&file));
        if let Err(error) = done {
            eprintln!("{path}: {error}");
        }
    }
}
/// Точки приходят от посредника по сети — у платы такого обмена нет, поэтому в счёт страницы идёт только готовая картинка.
fn unpack(pool: &paint::pool::Pool, port: u16, wish: Wish, file: &[u8]) -> Option<Dots> {
    let (dots, solid) = memory::quietly(|| fetched(port, wish, file))?;
    let (width, height) = (wish.width as usize, wish.height as usize);
    let mut rgb = pool.block::<u16>(dots.len())?;
    for &v in &dots { rgb.push(v) }
    let alpha = if let Some(data) = &solid {
        let mut a = pool.block::<u8>(data.len())?;
        for &v in data { a.push(v) }
        Some(a)
    } else { None };
    let ready = Dots { serial: paint::serial(), width, height, stride: width, dots: rgb, solid: alpha };
    memory::quietly(|| drop((dots, solid)));
    Some(ready)
}
fn fetched(port: u16, wish: Wish, file: &[u8]) -> Option<(Vec<u16>, Option<Vec<u8>>)> {
    let url = Url::parse(&format!("http://pixels/{}x{}", wish.width, wish.height), None)?;
    let answer = crate::net::fetch(port, &url, "POST", &[], file, web::net::Kind::Other).filter(|answer| answer.status == 200)?;
    let (mut dots, mut solid) = (Vec::new(), Vec::new());
    for dot in answer.body.chunks_exact(4) {
        let near = |value: u8, most: u32| ((value as u32 * most * 2 + 255) / 510) as u16;
        dots.push(near(dot[0], 31) << 11 | near(dot[1], 63) << 5 | near(dot[2], 31));
        solid.push(dot[3]);
    }
    let full = solid.iter().all(|one| *one == 255);
    (dots.len() == wish.width as usize * wish.height as usize).then(|| (dots, (!full).then_some(solid)))
}
