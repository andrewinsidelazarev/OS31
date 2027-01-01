//! Память на пике построения большого списка.
use std::{cell::RefCell, rc::Rc};
use web::{css::sheet::View, dom::Space, names::n, net::Answer, shared::Shared, tab::Tab, world::System};

fn page() -> Tab {
    let system = System {
        now: || 0.0, zone: |_| 0, random: |b| b.fill(1), poll: || true,
        wanted: || false, room: || 64 << 20, kept: |_, _, _| false,
    };
    let view = View { width: 1280.0, height: 720.0, dark: false, bar: Default::default() };
    let mut tab = Tab::new(Rc::new(RefCell::new(Shared::default())), system, view, 12 << 20, 1 << 20);
    assert!(tab.open("https://test.example/list"));
    let id = tab.requests()[0].id;
    let text = format!("<!doctype html><body><script>window.rows=[]</script>{}", "<div style='height:20px'>a</div>".repeat(400));
    tab.answer(id, Answer {
        status: 200, headers: vec![("Content-Type".into(), "text/html".into())],
        body: text.into_bytes(), ..Answer::default()
    });
    for _ in 0..100 {
        let wait = tab.step();
        if !tab.frame() && wait != Some(0.0) { break; }
    }
    tab
}

#[test]
fn pressure_rebuilds_at_top_and_retains_geometry_while_reading() {
    check_geometry(0.0);
    check_geometry(900.0);
}

fn check_geometry(y: f32) {
    let mut tab = page();
    let page = tab.page.as_mut().unwrap();
    let w = page.world();
    let body = w.dom.body();
    let html = w.dom.html();
    if y > 0.0 { assert!(w.scroll_to(html, 0.0, y)); }
    let rect = w.screen_rect(body);
    assert!(rect.is_some() && w.layout.boxes.len() > 300);
    let count = w.layout.boxes.len();
    assert!(w.dom[body].style.is_some());
    for _ in 0..1000 {
        let child = w.dom.comment(String::new());
        w.dom.append(body, child);
    }
    w.system.room = || 400 << 10;
    assert!(!w.scripts_off);
    assert!(!w.reading);
    assert!(w.dom.nodes.len().saturating_sub(w.laid) > 256);
    assert!((w.system.room)() < 2 * js::LAST);
    page.save_memory();
    let w = page.world();
    if y == 0.0 {
        assert_eq!(w.layout.root, 0);
        assert_eq!(w.layout.boxes.len(), 1);
        assert!(w.dom.nodes.iter().all(|node| node.layout == 0));
        assert!(w.dom[body].style.is_none());
    } else {
        assert_ne!(w.layout.root, 0);
        assert_eq!(w.layout.boxes.len(), count);
        assert_ne!(w.dom[body].layout, 0);
        assert!(w.dom[body].style.is_some());
    }
    w.system.room = || 64 << 20;
    assert_eq!(w.screen_rect(body), rect);
    assert!(w.dom[body].style.is_some());
    assert_eq!(w.layout.scroll.1, y);
    assert_eq!(w.layout.boxes.len(), count);
    assert_ne!(w.layout.root, 0);
    assert_ne!(w.dom[body].layout, 0);
}

#[test]
fn comments_do_not_need_boxes_but_blocks_still_do() {
    let mut tab = page();
    let w = tab.page.as_mut().unwrap().world();
    let body = w.dom.body();
    let count = w.layout.boxes.len();
    for _ in 0..1000 {
        let child = w.dom.comment(String::new());
        w.dom.append(body, child);
    }
    w.system.room = || 400 << 10;
    w.fresh();
    assert!(!w.too_big);
    assert_eq!(w.layout.boxes.len(), count);
    for _ in 0..1000 {
        let child = w.dom.element(n::div, Space::Html);
        w.dom.append(body, child);
    }
    w.fresh();
    assert!(w.too_big);
    assert_eq!(w.layout.boxes.len(), count);
}

#[test]
fn truncate_keeps_first_and_accepts_new_blocks() {
    let mut list = js::Chunks::new();
    for n in 0..32768 { list.push(n); }
    for n in [32769, 16384, 8192, 8191, 256, 1, 0] {
        list.truncate(n);
        assert!(list.iter().copied().eq(0..n.min(32768)));
        list.push(42);
        assert_eq!(list[list.len()-1], 42);
    }
}

#[test]
fn pressure_keeps_scrolled_dom_without_navigation() {
    let mut tab = page();
    let round = tab.round();
    let w = tab.page.as_mut().unwrap().world();
    let body = w.dom.body();
    assert!(w.scroll_to(w.dom.html(), 0.0, 980.0));
    let before = w.layout.boxes.len();
    for _ in 0..1115 {
        let child = w.dom.element(n::div, Space::Html);
        w.dom.append(body, child);
    }
    let count = w.dom.nodes.len();
    w.system.room = || 388 << 10;
    w.fresh();
    assert!(w.too_big);
    assert_eq!(w.layout.boxes.len(), before);
    w.system.room = || 64 << 20;
    assert_eq!(tab.step_observed(|p| assert_eq!(p.pressure().0, "layout")), Some(0.0));
    assert!(tab.is_reading() && !tab.is_snapshot());
    tab.wake();
    for _ in 0..8 { tab.step(); tab.frame(); }
    assert_eq!(tab.round(), round);
    assert!(tab.requests().is_empty());
    let p = tab.page.as_mut().unwrap();
    assert!(p.scripts_off() && !p.is_short());
    let w = p.world();
    assert_eq!(w.layout.scroll.1, 980.0);
    assert_eq!(w.dom.nodes.len(), count);
    assert_eq!(w.laid, count);
    assert!(w.layout.boxes.len() > before);
    assert!(w.scroll_to(w.dom.html(), 0.0, 1200.0));
    tab.reload();
    assert_eq!(tab.requests().len(), 1);
}

#[test]
fn queued_arrow_after_js_pressure_uses_retained_geometry() {
    let mut tab = page();
    let p = tab.page.as_mut().unwrap();
    let w = p.world();
    let body = w.dom.body();
    assert!(w.scroll_to(w.dom.html(), 0.0, 940.0));
    let before = w.layout.boxes.len();
    for _ in 0..1115 {
        let child = w.dom.element(n::div, Space::Html);
        w.dom.append(body, child);
    }
    w.system.room = || 390 << 10;
    p.save_memory();
    let w = p.world();
    assert_eq!(w.layout.boxes.len(), before);
    assert!(w.window_scroll().0);
    w.fresh();
    assert!(w.too_big);
    w.system.room = || 64 << 20;
    assert_eq!(tab.step(), Some(0.0));
    assert!(tab.is_reading());
    let p = tab.page.as_mut().unwrap();
    p.key(true, "ArrowUp", "ArrowUp", 38, 0, false);
    p.key(false, "ArrowUp", "ArrowUp", 38, 0, false);
    for _ in 0..8 { tab.step(); tab.frame(); }
    assert_eq!(tab.page.as_mut().unwrap().world().layout.scroll.1, 900.0);
}

#[test]
fn pressure_does_not_freeze_initial_load_at_top() {
    let mut tab = page();
    let round = tab.round();
    tab.page.as_mut().unwrap().world().too_big = true;
    tab.step();
    assert!(!tab.is_reading());
    assert_ne!(tab.round(), round);
    assert_eq!(tab.requests().len(), 1);
}
