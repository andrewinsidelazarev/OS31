//! Запрос файла, реальная распаковка и img.decode() имеют разные сроки.
use std::{cell::{Cell, RefCell}, rc::Rc, sync::Arc};
use web::{css::sheet::View, net::Answer, paint::{image::Wish, ink::Dots}, pictures::State, shared::Shared, tab::Tab, world::System};

thread_local! { static NOW: Cell<f64> = const { Cell::new(0.0) }; }
const SYSTEM: System = System {
    now: || NOW.with(Cell::get),
    zone: |_| 0,
    random: |bytes| bytes.fill(1),
    poll: || true,
    wanted: || false,
    room: || 64 << 20,
    kept: |_, _, _| false,
};

fn idle(tab: &mut Tab, ms: f64) -> Option<f64> {
    NOW.with(|now| now.set(ms));
    for _ in 0..200 {
        let wait = tab.step();
        if !tab.frame() && wait != Some(0.0) { return wait }
    }
    panic!("страница не остановилась");
}

fn deliver(tab: &mut Tab, status: u16, kind: &str, body: &[u8]) {
    let requests = tab.requests();
    assert_eq!(requests.len(), 1);
    tab.answer(requests[0].id, Answer {
        status,
        headers: vec![("Content-Type".into(), kind.into())],
        body: body.to_vec(),
        ..Answer::default()
    });
    idle(tab, 0.0);
}

fn open(script: &str) -> Tab {
    NOW.with(|now| now.set(0.0));
    let view = View { width: 1280.0, height: 720.0, dark: false, bar: Default::default() };
    let mut tab = Tab::new(Rc::new(RefCell::new(Shared::default())), SYSTEM, view, 12 << 20, 1 << 20);
    assert!(tab.open("https://test.example/picture"));
    let html = format!("<!doctype html><title>wait</title><body><script>const img = new Image(); img.src='/pic'; {script}</script>");
    deliver(&mut tab, 200, "text/html", html.as_bytes());
    tab
}

fn title(tab: &mut Tab) -> String { tab.page.as_mut().unwrap().title() }
fn take(tab: &mut Tab) -> Wish { tab.page.as_mut().unwrap().wish().expect("ожидалась распаковка").0 }
fn pixels(tab: &mut Tab, n: usize) -> Arc<Dots> {
    let mut dots = tab.page.as_mut().unwrap().world().stock.pool.block::<u16>(n*n).unwrap();
    dots.fill_zero(n*n);
    Arc::new(Dots { serial:n as u32, width:n, height:n, stride:n, dots, solid:None })
}

// Одного заголовка достаточно для раскладки. Декодер подменён ответом теста.
const GIF: &[u8] = b"GIF89a\x08\x00\x08\x00";
const SCRIPT: &str = "img.decode().then(() => document.title='ok', e => document.title=e.name)";

#[test]
fn broken_is_complete_but_not_decoded() {
    let mut tab = open("img.onerror = () => { if (img.complete) img.decode().then(() => document.title='wrong', e => document.title=e.name); };");
    deliver(&mut tab, 404, "image/gif", GIF);
    assert_eq!(title(&mut tab), "EncodingError");
    assert!(tab.page.as_mut().unwrap().wish().is_none());
}

#[test]
fn detached_image_and_concurrent_promises_require_real_pixels() {
    let mut tab = open("Promise.all([img.decode(),img.decode()]).then(() => document.title='ok', e => document.title=e.name)");
    deliver(&mut tab, 200, "image/gif", GIF);
    assert_eq!(title(&mut tab), "wait");
    tab.page.as_mut().unwrap().paint(&mut |_, _| {});
    let wish = take(&mut tab);
    assert!(tab.page.as_mut().unwrap().wish().is_none());
    let dots = pixels(&mut tab, 8);
    tab.page.as_mut().unwrap().unpacked(wish, Some(dots));
    idle(&mut tab, 50.0);
    assert_eq!(title(&mut tab), "ok");
    assert!(tab.page.as_mut().unwrap().wish().is_none());
}

#[test]
fn changing_src_rejects_the_previous_decode() {
    let mut tab = open(&format!("{SCRIPT}; img.src='/other';"));
    assert_eq!(title(&mut tab), "EncodingError");
}

#[test]
fn bad_pixels_are_a_permanent_error() {
    let mut tab = open(SCRIPT);
    deliver(&mut tab, 200, "image/gif", GIF);
    let wish = take(&mut tab);
    tab.page.as_mut().unwrap().unpacked(wish, None);
    idle(&mut tab, 50.0);
    assert_eq!(title(&mut tab), "EncodingError");
    assert_eq!(tab.page.as_mut().unwrap().world().pictures.get(1).unwrap().state, State::Broken);
}

#[test]
fn retry_recovers_without_fetching_file_or_losing_preview() {
    let mut tab = open(&format!("document.body.appendChild(img); {SCRIPT};"));
    deliver(&mut tab, 200, "image/gif", GIF);
    let wish = take(&mut tab);
    tab.page.as_mut().unwrap().unavailable(wish, None);
    assert_eq!(idle(&mut tab, 10.0), Some(340.0));
    assert_eq!(title(&mut tab), "wait");
    assert!(tab.page.as_mut().unwrap().wish().is_none());
    idle(&mut tab, 350.0);
    assert_eq!(take(&mut tab), wish);
    let dots = pixels(&mut tab, 4);
    tab.page.as_mut().unwrap().unavailable(wish, Some(dots));
    idle(&mut tab, 400.0);
    assert_eq!(title(&mut tab), "ok");
    let page = tab.page.as_mut().unwrap();
    let w = page.world();
    assert_eq!(w.stock.dots(&w.pictures, 1, 8, 8, &mut w.layout.fonts).unwrap().width, 4);
    assert!(page.wish().is_none());
    idle(&mut tab, 1850.0);
    assert_eq!(take(&mut tab), wish);
    let dots = pixels(&mut tab, 8);
    tab.page.as_mut().unwrap().unpacked(wish, Some(dots));
    idle(&mut tab, 2000.0);
    let w = tab.page.as_mut().unwrap().world();
    assert_eq!(w.stock.dots(&w.pictures, 1, 8, 8, &mut w.layout.fonts).unwrap().width, 8);
    assert!(tab.requests().is_empty());
}

#[test]
fn retries_are_bounded_and_do_not_poison_the_url() {
    let mut tab = open(SCRIPT);
    deliver(&mut tab, 200, "image/gif", GIF);
    for now in [0.0, 350.0, 1850.0, 6850.0] {
        idle(&mut tab, now);
        let wish = take(&mut tab);
        tab.page.as_mut().unwrap().unavailable(wish, None);
    }
    idle(&mut tab, 10_000.0);
    assert_eq!(title(&mut tab), "EncodingError");
    let page = tab.page.as_mut().unwrap();
    assert_eq!(page.world().pictures.get(1).unwrap().state, State::Ready);
    assert!(page.wish().is_none());
    assert!(tab.requests().is_empty());
}

#[test]
fn returning_after_an_absent_frame_resets_the_retry_budget() {
    let mut tab = open("");
    deliver(&mut tab, 200, "image/gif", GIF);
    let page = tab.page.as_mut().unwrap();
    let w = page.world();
    w.stock.begin();
    assert!(w.stock.dots(&w.pictures, 1, 8, 8, &mut w.layout.fonts).is_none());
    let wish = take(&mut tab);
    let dots = pixels(&mut tab, 4);
    let page = tab.page.as_mut().unwrap();
    page.unavailable(wish, Some(dots));
    page.world().stock.begin();
    idle(&mut tab, 350.0);
    let page = tab.page.as_mut().unwrap();
    assert!(page.wish().is_none());
    let w = page.world();
    w.stock.begin();
    w.stock.dots(&w.pictures, 1, 8, 8, &mut w.layout.fonts);
    assert_eq!(take(&mut tab), wish);
    assert!(tab.requests().is_empty());
}
