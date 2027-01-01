//! Порядок прихода сетевых ответов не определяет, какой адрес выбрал человек.
use std::{cell::RefCell, rc::Rc};
use web::{css::sheet::View, net::Answer, shared::Shared, tab::Tab, world::System};

const A: &str = "https://test.example/first";
const B: &str = "https://test.example/second";

fn tab() -> Tab {
    let system = System {
        now: || 0.0, zone: |_| 0, random: |b| b.fill(1), poll: || true,
        wanted: || false, room: || 64 << 20, kept: |_, _, _| false,
    };
    let view = View { width: 1280.0, height: 720.0, dark: false, bar: Default::default() };
    Tab::new(Rc::new(RefCell::new(Shared::default())), system, view, 12 << 20, 1 << 20)
}

fn send(tab: &mut Tab, url: &str) -> u32 {
    assert!(tab.open(url));
    let reqs = tab.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].url.text(), url);
    reqs[0].id
}

fn html(text: &str) -> Answer {
    Answer {
        status: 200, headers: vec![("Content-Type".into(), "text/html".into())],
        body: text.into(), ..Answer::default()
    }
}

fn settle(tab: &mut Tab) {
    for _ in 0..100 {
        let wait = tab.step();
        if !tab.frame() && wait != Some(0.0) { return }
    }
    panic!("документ не готов");
}

#[test]
fn latest_navigation_wins_both_reply_orders() {
    for old_first in [true, false] {
        let mut tab = tab();
        let a = send(&mut tab, A);
        let b = send(&mut tab, B);
        assert_ne!(a, b);
        assert_eq!(tab.dropped(), [a]);
        if old_first {
            tab.answer(a, html("<title>Old</title>"));
            assert!(tab.is_loading());
            assert!(tab.page.is_none());
        }
        tab.answer(b, html("<title>New</title>"));
        if !old_first { tab.answer(a, html("<title>Old</title>")) }
        settle(&mut tab);
        assert_eq!(tab.address(), B);
        assert_eq!(tab.title(), "New");
    }
}

#[test]
fn stop_and_late_download_do_not_cancel_the_next_request() {
    let mut tab = tab();
    let a = send(&mut tab, A);
    tab.stop();
    assert!(!tab.is_loading());
    assert_eq!(tab.dropped(), [a]);
    assert!(tab.dropped().is_empty());
    tab.save(A);
    let save = tab.requests().pop().unwrap().id;
    tab.kept(save);
    let b = send(&mut tab, B);
    tab.kept(save);
    tab.answer(a, html("<title>Old</title>"));
    assert!(tab.is_loading());
    tab.answer(b, html("<title>New</title>"));
    settle(&mut tab);
    assert_eq!(tab.title(), "New");
    assert!(tab.dropped().is_empty());
}

#[test]
fn redirect_gets_a_new_attempt() {
    let mut tab = tab();
    let a = send(&mut tab, A);
    tab.answer(a, Answer { status: 302, headers: vec![("Location".into(), B.into())], ..Answer::default() });
    let b = tab.requests().pop().unwrap();
    assert_ne!(a, b.id);
    assert_eq!(b.url.text(), B);
    tab.kept(a);
    tab.answer(a, html("<title>Old</title>"));
    tab.answer(b.id, html("<title>New</title>"));
    settle(&mut tab);
    assert_eq!(tab.title(), "New");
}

#[test]
fn parking_invalidates_pending_navigation() {
    let mut tab = tab();
    let a = send(&mut tab, A);
    assert!(tab.rest());
    assert!(tab.requests().is_empty());
    assert_eq!(tab.dropped(), [a]);
    tab.wake();
    let fresh = tab.requests().pop().unwrap().id;
    assert_ne!(a, fresh);
    tab.answer(a, html("<title>Old</title>"));
    tab.answer(fresh, html("<title>New</title>"));
    settle(&mut tab);
    assert_eq!(tab.title(), "New");
}

#[test]
fn discarding_the_document_cancels_only_its_resources() {
    let mut tab = tab();
    let doc = html("<!doctype html><body><img src='/cover.png'>");
    let a = send(&mut tab, A);
    tab.answer(a, doc);
    settle(&mut tab);
    let first = tab.requests().pop().unwrap();
    assert!(!first.page);
    let b = send(&mut tab, B);
    assert!(tab.dropped().is_empty());
    tab.answer(b, html("<!doctype html><body><img src='/cover.png'>"));
    assert_eq!(tab.dropped(), [first.id]);
    settle(&mut tab);
    let second = tab.requests().pop().unwrap();
    assert_ne!(first.id, second.id);
    tab.answer(first.id, Answer::default());
    assert_eq!(tab.page.as_mut().unwrap().world().waiting.len(), 1);
    tab.answer(second.id, Answer::default());
    assert!(tab.page.as_mut().unwrap().world().waiting.is_empty());
}
