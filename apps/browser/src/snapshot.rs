//! Копия одной открытой вкладки. HTML и данные лежат на Tang, указатель и каталог — только
//! у создавшей их вкладки. Переход на другой документ, очистка кэша и выход снимают копию.
use crate::{cache, disk::files, engine::room};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use os::{abi::*, alloc::{boxed::Box, format, string::String, sync::Arc, vec, vec::Vec}, files::File};
use web::{net::{Answer, Kind}, layout::Natural, pictures::{File as Image, Format, Raster, State}, tab::{Outgoing, Tab}};

const DIR: &str = "/tang/SYSTEM31/CACHE/HTML";
const MAX: usize = 6 << 20;
static GENERATION: AtomicU32 = AtomicU32::new(0);

pub fn clear() {
    GENERATION.fetch_add(1, Relaxed);
}
pub fn available() -> bool {
    files().is_ok_and(|fs| fs.info("/tang/SYSTEM31").is_ok_and(|v| v.folder))
}

struct Temp(Arc<str>);
impl Temp {
    fn create(name: String) -> Option<(Self, File<'static>)> {
        let f = files().ok()?.file(&name, FILES_FOR_WRITE | FILES_CREATE | FILES_NEW).ok()?;
        Some((Self(name.into()), f))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        if let Ok(fs) = files() { let _ = fs.remove(&self.0); }
    }
}

struct Part {
    address: String,
    kind: Kind,
    section: Section,
    raster: Option<(Format, Natural)>,
}
#[derive(Clone, Copy)]
struct Section {
    at: usize,
    size: usize,
    stamp: u64,
}
impl Section {
    fn read(self, path: &str) -> Option<Vec<u8>> {
        if room() < self.size + js::LAST { return None }
        os::fits(self.size).ok()?;
        let file = files().ok()?.file(path, FILES_FOR_READ).ok()?;
        let mut bytes = vec![0; self.size];
        if file.read_at(self.at as u64, &mut bytes).ok()? != self.size || cache::sum(&bytes) != self.stamp { return None }
        Some(bytes)
    }
}
pub struct Copy {
    html: Temp,
    assets: Temp,
    address: String,
    len: usize,
    stamp: u64,
    parts: Arc<Vec<Part>>,
    total: usize,
    generation: u32,
    pub round: u32,
    started: Option<u64>,
    hits: usize,
    misses: usize,
    decoded: usize,
}
impl Copy {
    pub fn valid(&self, round: u32) -> bool {
        self.generation == GENERATION.load(Relaxed) && self.round == round
    }
    pub fn save(tab: &mut Tab) -> Option<Self> {
        let start = os::clock_us();
        let generation = GENERATION.load(Relaxed);
        let fs = files().ok()?;
        if room() < 2 << 20 { os::warn!("HTML: low memory"); return None }
        let (all, free) = fs.space("/tang").ok().or_else(|| { os::warn!("HTML: no volume"); None })?;
        if free < all / 10 + (MAX >> 10) as u32 + 1024 { os::warn!("HTML: low disk space"); return None }
        for folder in ["/tang/SYSTEM31/CACHE", DIR] {
            if !fs.info(folder).is_ok_and(|v| v.folder) { fs.create_folder(folder).ok()?; }
        }
        let address = tab.address();
        let round = tab.round();
        let page = tab.page.as_mut()?;
        let body = page.reading_html().or_else(|| { os::warn!("HTML: cannot save this DOM"); None })?;
        let mut bytes = [0; 8];
        os::random(&mut bytes).ok()?;
        let id = u64::from_le_bytes(bytes);
        let (html, output) = Temp::create(format!("{DIR}/{id:016x}.html"))?;
        output.write_at(0, body.as_bytes()).ok()?;
        output.close().ok()?;
        let stamp = cache::sum(body.as_bytes());
        let len = body.len();
        drop(body);
        let (assets, pack) = Temp::create(format!("{DIR}/{id:016x}.res"))?;
        let mut copy = Self { html, assets, address, len, stamp, parts: Arc::new(Vec::new()), total: 0, generation, round,
            started: None, hits: 0, misses: 0, decoded: 0 };
        page.each_style(|url, data| copy.put(&pack, url, Kind::Style, data, None))
            .or_else(|| { os::warn!("HTML: cannot save styles"); None })?;
        let styles = copy.parts.len();
        for picture in &page.world().pictures.list {
            if picture.state != State::Ready || picture.url.scheme == "data" { continue }
            let url = picture.url.text();
            let raster = (picture.format != Format::Svg).then_some((picture.format, picture.natural));
            match &picture.file {
                Image::Section(_) => return None, // копия не переснимается
                Image::Here(data) => copy.put(&pack, &url, Kind::Picture, data, raster)?,
                Image::Kept(key) => {
                    let bytes = cache::body(*key).or_else(|| { os::warn!("HTML: missing picture"); None })?;
                    copy.put(&pack, &url, Kind::Picture, &bytes, raster)?;
                }
            }
        }
        pack.close().ok()?;
        if !copy.valid(round) { return None }
        os::info!("HTML saved on Tang: {} bytes, {} CSS, {} pictures, {} asset bytes, {} ms",
            len, styles, copy.parts.len() - styles, copy.total, (os::clock_us() - start) / 1000);
        Some(copy)
    }
    fn put(&mut self, file: &File<'_>, url: &str, kind: Kind, data: &[u8], raster: Option<(Format, Natural)>) -> Option<()> {
        if self.parts.iter().any(|entry| entry.address == url && entry.kind == kind) { return Some(()) }
        if self.parts.len() >= 512 || data.len() > MAX - self.total || room() < js::LAST { return None }
        file.write_at(self.total as u64, data).ok()?;
        let section = Section { at: self.total, size: data.len(), stamp: cache::sum(data) };
        Arc::get_mut(&mut self.parts)?.push(Part { address: url.into(), kind, section, raster });
        self.total += data.len();
        Some(())
    }
    pub fn restore(&mut self, tab: &mut Tab) -> Option<()> {
        let start = os::clock_us();
        let fs = files().ok()?;
        if !self.valid(tab.round()) || fs.info(&self.assets.0).ok()?.size != self.total as u64 { return None }
        let body = fs.read_most(&self.html.0, self.len).ok()?;
        if body.len() != self.len || cache::sum(&body) != self.stamp || !tab.restore_html(&self.address, &body) { return None }
        // Размеры известны до первой раскладки, включая loading=lazy. Картинку увидит
        // только поток декодера, если её место действительно попадёт на экран.
        let parts = self.parts.clone();
        let path = self.assets.0.clone();
        tab.page.as_mut()?.world().pictures.catalogue = Some(Box::new(move |address| {
            let part = parts.iter().find(|p| p.raster.is_some() && p.address == address)?;
            let (format, natural) = part.raster?;
            let path = path.clone();
            let section = part.section;
            let read = Arc::new(move || section.read(&path).or_else(|| {
                os::warn!("HTML: picture unavailable at {} ({} bytes)", section.at, section.size);
                None
            }));
            Some(Raster { format, natural, read })
        }));
        self.round = tab.round();
        self.started = Some(start);
        (self.hits, self.misses, self.decoded) = (0, 0, 0);
        os::info!("HTML read from Tang: {} bytes in {} ms, site scripts disabled", body.len(), (os::clock_us() - start) / 1000);
        Some(())
    }
    fn read(&self, request: &Outgoing) -> Option<Answer> {
        let address = request.url.text();
        let part = self.parts.iter().find(|entry| entry.kind == request.kind && entry.address == address)?;
        let body = part.section.read(&self.assets.0)?;
        let mut answer = Answer { status: 200, body, ..Answer::default() };
        if part.kind == Kind::Style {
            answer.headers.push(("Content-Type".into(), "text/css; charset=utf-8".into()));
        }
        Some(answer)
    }
    pub fn answer(&mut self, request: &Outgoing) -> Answer {
        if let Some(answer) = self.read(request) {
            self.hits += 1;
            answer
        } else {
            self.misses += 1;
            Answer::default()
        }
    }
    /// При явной очистке удаляем оба файла, не лишая открытую страницу её картинок.
    pub fn detach(&self, tab: &mut Tab) {
        if tab.round() != self.round || !tab.is_snapshot() { return }
        let Some(page) = &mut tab.page else { return };
        let pictures = &mut page.world().pictures;
        pictures.catalogue = None;
        for picture in &mut pictures.list {
            if let Image::Section(read) = &picture.file && let Some(data) = read() {
                picture.file = Image::Here(Arc::new(data));
            }
        }
    }
    pub fn decoded(&mut self) { self.decoded += 1; }
    pub fn report(&mut self, tab: &mut Tab) {
        let Some(start) = self.started else { return };
        let Some(page) = tab.page.as_mut() else { return };
        if !page.is_loaded() { return }
        let w = page.world();
        if w.redraw || !w.sent.is_empty() || !w.tasks.is_empty() || w.stock.is_waiting() || w.pictures_wait()
            || w.saved_scroll() != w.layout.scroll { return }
        let (all, cold, raw, packed) = w.layout.window_stats();
        let ready = w.pictures.list.iter().filter(|p| matches!(p.file, Image::Section(_)) && p.state == State::Ready).count();
        let failed = w.pictures.list.iter().filter(|p| matches!(p.file, Image::Section(_)) && p.state == State::Broken).count();
        let sections = self.parts.iter().filter(|p| p.raster.is_some()).map(|p| p.section.size).sum::<usize>();
        os::info!("HTML window: {} of {} paragraphs cold, {} to {} bytes, {} raster bytes on Tang",
            cold, all, raw, packed, sections);
        os::info!("HTML ready: {} ms, scroll {}, site JS {}, hits {}, misses {}, images {}, {} KB free",
            (os::clock_us() - start) / 1000, w.layout.scroll.1 as i32, w.site_scripts,
            self.hits + ready, self.misses + failed, self.decoded, room() >> 10);
        self.started = None;
    }
}
