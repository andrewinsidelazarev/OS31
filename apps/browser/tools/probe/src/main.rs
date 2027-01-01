//! Открыть страницу на ПК: `probe [-p порт] [-t секунд] [-d дерево.html] [-e "выражение"] [-a "дело"]… [-o картинка.png] [-v] адрес`.
//! Нужен работающий посредник: `python tools/webcache.py папка`.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use web::{
    css::sheet::View,
    font::ttf::Face,
    page::Page,
    shared::Shared,
    tab::Tab,
    world::System,
};

mod crash;
#[path = "../../run/src/memory.rs"]
mod memory;
mod net;
mod screen;

#[global_allocator]
static MEMORY: memory::Counter = memory::Counter;

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |time| time.as_secs_f64() * 1000.0)
}
thread_local! {
    static UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
}
thread_local! {
    /// Куда записать держателей памяти в миг, когда её почти не осталось: в конце их уже не увидеть.
    static TIGHT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}
fn room() -> usize {
    let room = memory::room().unwrap_or(32 << 20);
    if room < js::LAST
        && let Some(path) = TIGHT.with_borrow_mut(|path| path.take())
    {
        write_holders(&path);
    }
    room
}
fn write_holders(path: &str) {
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> usize;
    }
    // SAFETY: вопрос о самой программе, менять он ничего не может.
    memory::write_book(path, unsafe { GetModuleHandleW(std::ptr::null()) });
}
const SYSTEM: System = System {
    now,
    zone: |_| 60,
    random: |bytes| {
        // Проверкам нужна одинаковая «случайность».
        let mut seed = 0x1234_5678_9ABC_DEFFu64;
        for byte in bytes {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *byte = (seed >> 33) as u8;
        }
    },
    poll: || UNTIL.get().is_none_or(|until| Instant::now() < until),
    wanted: || false,
    // Немного меньше двух мегабайтов: так проверяется и чтение текстов с диска.
    room,
    kept: net::kept,
};
struct Options {
    port: u16,
    seconds: f64,
    tree: Option<String>,
    run: Vec<String>,
    /// Что сделать после загрузки: `tap .menu a`, `click 100 200`, `wheel 300`, `key Enter`, `type текст`, `back`, `shot имя.png`, `dark`.
    deeds: Vec<String>,
    verbose: bool,
    eager: usize,
    memory: usize,
    /// Куда положить картинку экрана.
    shot: Option<String>,
    size: (f32, f32),
    /// Куда записать, кто сколько памяти держит в конце.
    holders: Option<String>,
    url: String,
}
fn options() -> Options {
    // Предел памяти — как у программы на плате без её кода; `-r` ставит другой, а `-r 0` убирает совсем.
    memory::LIMIT.store(11720 << 10, std::sync::atomic::Ordering::Relaxed);
    let mut options = Options { port: 8737, seconds: 20.0, tree: None, run: Vec::new(), deeds: Vec::new(), verbose: false, eager: 0, memory: 32, shot: None, size: (1280.0, 720.0), holders: None, url: String::new() };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut next = || args.next().unwrap_or_default();
        match arg.as_str() {
            "-p" => options.port = next().parse().unwrap_or(8737),
            "-t" => options.seconds = next().parse().unwrap_or(20.0),
            "-d" => options.tree = Some(next()),
            "-e" => options.run.push(next()),
            "-a" => options.deeds.push(next()),
            "-l" => options.memory = next().parse().unwrap_or(32),
            "-r" => memory::LIMIT.store((next().parse::<f64>().unwrap_or(0.0) * 1048576.0) as usize, std::sync::atomic::Ordering::Relaxed),
            "-o" => options.shot = Some(next()),
            "-w" => options.size = next().split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).unwrap_or((1280.0, 720.0)),
            "-m" => options.holders = Some(next()),
            "-v" => options.verbose = true,
            "-g" => options.eager = next().parse().unwrap_or(1),
            _ => options.url = arg,
        }
    }
    options
}
fn main() {
    crash::watch();
    let thread = std::thread::Builder::new().stack_size(64 << 20).spawn(work);
    std::process::exit(thread.expect("thread").join().unwrap_or(101));
}
fn work() -> i32 {
    let options = options();
    if options.holders.is_some() {
        memory::watch();
        TIGHT.set(options.holders.as_ref().map(|path| format!("{path}.tight")));
    }
    let start = Instant::now();
    UNTIL.set(Some(start + Duration::from_secs_f64(options.seconds + 5.0)));
    let shared = Rc::new(RefCell::new(Shared { agent: "Mozilla/5.0 (OS31; rv:1.0) TSafari/1.0".into(), language: "en-US".into(), ..Shared::default() }));
    for name in ["Sans-Regular", "Sans-Bold", "Sans-Italic", "Sans-BoldItalic", "Serif-Regular", "Serif-Bold", "Serif-Italic", "Serif-BoldItalic", "Mono-Regular", "Mono-Bold", "Mono-Italic", "Mono-BoldItalic"] {
        let file = std::fs::read(format!("C:/Windows/Fonts/Liberation{name}.ttf")).unwrap_or_default();
        match Face::open(Box::new(file), 0) {
            Ok(face) => shared.borrow_mut().fonts.add(face),
            Err(_) => eprintln!("no font Liberation{name}"),
        }
    }
    web::font::signs().into_iter().for_each(|face| shared.borrow_mut().fonts.add(face));
    let view = View { width: options.size.0, height: options.size.1, dark: true, bar: Default::default() };
    let mut tab = Tab::new(shared, SYSTEM, view, options.memory << 20, 40 << 20);
    if !tab.open(&options.url) {
        eprintln!("bad address {}", options.url);
        return 2;
    }
    let mut desk = Desk { tab, screen: screen::Screen::new(view.width as usize, view.height as usize), port: options.port, start, verbose: options.verbose, eager: options.eager, waiting: 0, until: start + Duration::from_secs_f64(options.seconds) };
    memory::set_aside();
    desk.settle();
    for deed in &options.deeds {
        let begin = Instant::now();
        desk.act(deed);
        desk.settle();
        println!("{:>6.0} ms  did \"{deed}\" in {:.0} ms, now at {}", start.elapsed().as_secs_f64() * 1e3, begin.elapsed().as_secs_f64() * 1e3, desk.tab.address());
    }
    UNTIL.set(Some(Instant::now() + Duration::from_secs(20)));
    println!("{:>6.0} ms  last: {}", start.elapsed().as_secs_f64() * 1e3, memory::report());
    memory::stop();
    let Desk { mut tab, mut screen, .. } = desk;
    let Some(mut page) = tab.page.take() else {
        eprintln!("no page");
        return 1;
    };
    page.frame();
    for text in &options.run {
        println!("> {text}\n{}", evaluate(&mut page, text));
    }
    if let Some(path) = &options.tree {
        let dom = &page.world().dom;
        let _ = std::fs::write(path, dom.inner_html(web::dom::DOCUMENT));
    }
    if let Some(path) = &options.shot {
        page.world().brush.forget();
        screen.draw(&mut page);
        screen.report(&mut page);
        screen.save(path);
    }
    #[cfg(feature = "tally")]
    page.enter(|vm| {
        let sum: u64 = vm.tally.ops.iter().map(|one| *one as u64).sum();
        println!("tally: {sum} commands");
        let mut ops: Vec<_> = vm.tally.ops.iter().enumerate().filter(|one| *one.1 > 0).map(|(op, count)| (*count, op as u8)).collect();
        ops.sort_unstable_by(|one, two| two.cmp(one));
        for (count, op) in ops.iter().take(45) {
            // SAFETY: номера команд взяты из самих команд.
            println!("tally op {count:>9} {:5.1}%  {:?}", *count as f64 * 100.0 / sum as f64, unsafe { core::mem::transmute::<u8, js::code::O>(*op) });
        }
        let mut pairs: Vec<_> = vm.tally.pairs.iter().enumerate().map(|(pair, count)| (*count, pair)).collect();
        pairs.sort_unstable_by(|one, two| two.cmp(one));
        for (count, pair) in pairs.iter().take(70) {
            // SAFETY: см. выше.
            let name = |op: usize| unsafe { core::mem::transmute::<u8, js::code::O>(op as u8) };
            println!("tally pair {count:>9} {:5.1}%  {:?} {:?}", *count as f64 * 100.0 / sum as f64, name(pair >> 8), name(pair & 255));
        }
        let mut events: Vec<_> = vm.tally.events.iter().map(|(name, count)| (*count, name.clone())).collect();
        events.sort_unstable_by(|one, two| two.cmp(one));
        events.iter().take(60).for_each(|(count, name)| println!("tally event {count:>9} {name}"));
        let mut functions: Vec<_> = vm.tally.functions.iter().enumerate().map(|(id, count)| (*count, id as u32)).collect();
        functions.sort_unstable_by(|one, two| two.cmp(one));
        for (count, id) in functions.iter().take(70) {
            let meta = *vm.meta(*id);
            let end = vm.text_end(*id);
            let info = &vm.scripts[vm.functions[*id as usize].script as usize];
            let text = info.script.text.part(&mut vm.shelf, meta.from as usize, (end as usize).min(meta.from as usize + 150));
            println!("tally fn {count:>9} {:5.1}%  {}", *count as f64 * 100.0 / sum as f64, String::from_utf8_lossy(&text).replace('\n', " "));
        }
    });
    if let Some(path) = &options.holders {
        write_holders(path);
    }
    let heap = page.enter(|vm| (vm.heap.used() >> 10, vm.code_bytes >> 10));
    println!("{:>6.0} ms  end; nodes {}, JS heap {} KB, code {} KB, registers {}, {}", start.elapsed().as_secs_f64() * 1e3, page.world().dom.nodes.len(), heap.0, heap.1, page.enter(|vm| vm.registers_used()), memory::report());
    0
}
fn evaluate(page: &mut Page, text: &str) -> String {
    page.enter(|vm| match vm.eval(text, "probe") {
        Ok(value) => vm.string_of(value).unwrap_or_else(|thrown| vm.describe(thrown)),
        Err(thrown) => vm.describe(thrown),
    })
}
/// Маленькая программа браузера: сеть, экран и руки человека.
struct Desk {
    tab: Tab,
    screen: screen::Screen,
    port: u16,
    start: Instant,
    verbose: bool,
    eager: usize,
    waiting: usize,
    until: Instant,
}
impl Desk {
    fn say(&self, text: &str) {
        println!("{:>6.0} ms  {text}", self.start.elapsed().as_secs_f64() * 1e3);
    }
    /// Работать, пока странице есть что делать.
    fn settle(&mut self) {
        let (to, from) = mpsc::channel();
        let mut quiet = Instant::now();
        // Мигающий курсор и часы на странице не дают ей затихнуть никогда: через три секунды после последнего дела с сетью не ждём.
        let mut busy = Instant::now();
        let mut last_frame = Instant::now();
        let mut loading = self.tab.is_loading();
        while Instant::now() < self.until {
            if let Some(page) = &mut self.tab.page {
                let eager = self.eager;
                page.enter(|vm| {
                    vm.eager = eager;
                });
            }
            let wait = self.tab.step();
            for one in self.tab.requests() {
                if self.verbose {
                    self.say(&format!("{} {}", one.method, one.url.text()));
                }
                self.waiting += 1;
                net::send(self.port, one, to.clone());
                quiet = Instant::now();
            }
            self.tab.dropped();
            if net::NEED.swap(false, std::sync::atomic::Ordering::AcqRel)
                && let Some(page) = &mut self.tab.page
            {
                page.save_memory();
            }
            while let Ok((id, answer)) = from.try_recv() {
                self.waiting -= 1;
                self.tab.answer(id, answer);
            }
            for file in std::mem::take(&mut self.tab.downloads) {
                self.say(&format!("saves {} ({} bytes) from {}", file.name, file.body.len(), file.url));
            }
            if let Some(page) = &mut self.tab.page {
                for (level, text) in std::mem::take(&mut page.world().log) {
                    println!("{:>6.0} ms  [{level}] {text}", self.start.elapsed().as_secs_f64() * 1e3);
                }
            }
            if loading && !self.tab.is_loading() {
                self.say("loaded");
            }
            loading = self.tab.is_loading();
            if last_frame.elapsed().as_millis() >= 16 {
                last_frame = Instant::now();
                self.tab.frame();
                if let Some(page) = &mut self.tab.page {
                    if page.world().redraw {
                        self.screen.draw(page);
                    }
                    if self.screen.pictures(page, self.port) {
                        quiet = Instant::now();
                    }
                }
            }
            if self.waiting > 0 || loading || wait.is_some_and(|wait| wait < 500.0) {
                quiet = Instant::now();
            }
            if self.waiting > 0 || loading {
                busy = Instant::now();
            }
            if quiet.elapsed().as_millis() > 400 || busy.elapsed().as_millis() > 3000 {
                break;
            }
            if wait != Some(0.0) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
    fn click(&mut self, x: f32, y: f32) {
        let Some(page) = &mut self.tab.page else { return };
        page.point(x, y, 0, 0);
        page.press(true, x, y, 0, 1, 0);
        page.press(false, x, y, 0, 0, 0);
    }
    fn act(&mut self, deed: &str) {
        let (name, rest) = deed.split_once(' ').unwrap_or((deed, ""));
        let numbers: Vec<f32> = rest.split_whitespace().filter_map(|text| text.parse().ok()).collect();
        if name == "wake" {
            self.tab.wake();
        }
        let Some(page) = &mut self.tab.page else { return };
        match (name, &numbers[..]) {
            ("click", [x, y, ..]) => self.click(*x, *y),
            ("move", [x, y, ..]) => {
                let shape = page.point(*x, *y, 0, 0);
                self.say(&format!("pointer {shape:?}"));
            }
            ("wheel", [dy, ..]) => page.wheel(640.0, 400.0, 0.0, *dy, 0),
            // Щёлкнуть по элементу, найденному по селектору или по тексту.
            ("tap", _) => {
                let find = format!(
                    "(() => {{ const want = {rest:?}; let one = null; try {{ one = document.querySelector(want); }} catch {{}} one ??= [...document.querySelectorAll('a,button,summary,label,span,div')].reverse().find(e => e.textContent.trim() === want); if (!one) return ''; one.scrollIntoView({{ block: 'nearest' }}); const r = one.getBoundingClientRect(); return (r.x + r.width / 2) + ' ' + (r.y + r.height / 2); }})()"
                );
                let place = evaluate(page, &find);
                match place.split_once(' ').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))) {
                    Some((x, y)) => {
                        self.say(&format!("tap at {x} {y}"));
                        self.click(x, y);
                    }
                    None => self.say(&format!("nothing like {rest} ({place})")),
                }
            }
            ("key", _) => {
                let number = match rest {
                    "Enter" => 13,
                    "Escape" => 27,
                    "Tab" => 9,
                    "Backspace" => 8,
                    "PageDown" => 34,
                    "ArrowDown" => 40,
                    _ => 0,
                };
                page.key(true, rest, rest, number, 0, false);
                page.key(false, rest, rest, number, 0, false);
            }
            ("type", _) => {
                for letter in rest.chars() {
                    page.key(true, &letter.to_string(), "", letter.to_ascii_uppercase() as i32, 0, false);
                    page.key(false, &letter.to_string(), "", letter.to_ascii_uppercase() as i32, 0, false);
                }
            }
            ("back", _) => self.tab.travel(-1),
            ("forward", _) => self.tab.travel(1),
            ("reload", _) => self.tab.reload(),
            ("open", _) => {
                self.tab.open(rest);
            }
            // Отдать лишнее по просьбе; закрыть страницу ради другой программы; открыть её снова.
            ("save", _) => {
                let before = room() >> 10;
                if let Some(page) = &mut self.tab.page {
                    page.save_memory();
                }
                self.say(&format!("free {before} KB, then {} KB", room() >> 10));
            }
            ("rest", _) => {
                let (before, done) = (room() >> 10, self.tab.rest());
                self.say(&format!("rest {done}: free {before} KB, then {} KB", room() >> 10));
            }
            ("shot", _) => self.screen.save(rest),
            ("run", _) => {
                let answer = evaluate(page, rest);
                self.say(&answer);
            }
            _ => self.say(&format!("no such deed: {deed}")),
        }
    }
}
