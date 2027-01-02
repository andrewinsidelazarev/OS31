//! Возврат из другой программы на страницу, где список появляется позже основного документа.
use std::{cell::{Cell, RefCell}, rc::Rc};
use web::{css::sheet::View, net::Answer, shared::Shared, tab::Tab, world::System};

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

fn idle(tab: &mut Tab, ms: f64) {
    NOW.with(|now| now.set(ms));
    for _ in 0..200 {
        let wait = tab.step();
        if !tab.frame() && wait != Some(0.0) {
            return;
        }
    }
    panic!("страница не остановилась");
}

fn deliver(tab: &mut Tab, body: &str) {
    let requests = tab.requests();
    assert_eq!(requests.len(), 1);
    let kind = if requests[0].page { "text/html" } else { "text/plain" };
    tab.answer(requests[0].id, Answer {
        status: 200,
        headers: vec![("Content-Type".into(), kind.into())],
        body: body.into(),
        ..Answer::default()
    });
}

fn position(tab: &mut Tab) -> f32 {
    tab.page.as_mut().unwrap().world().layout.scroll.1
}

fn resume() -> Tab {
    NOW.with(|now| now.set(0.0));
    let view = View { width: 1280.0, height: 720.0, dark: false, bar: Default::default() };
    let mut tab = Tab::new(Rc::new(RefCell::new(Shared::default())), SYSTEM, view, 12 << 20, 1 << 20);
    assert!(tab.open("https://test.example/list"));
    deliver(&mut tab, "<!doctype html><body style='margin:0'><div style='height:3000px'></div>");
    idle(&mut tab, 0.0);
    tab.page.as_mut().unwrap().key(true, "PageDown", "PageDown", 34, 0, false);
    idle(&mut tab, 10.0);
    assert_eq!(position(&mut tab), 630.0);
    assert!(tab.rest());
    tab.wake();
    tab
}

const LATE: &str = r#"<!doctype html><body style="margin:0"><div id="list"></div>
<script>fetch('/items').then(() => {document.getElementById('list').style.height='3000px'});</script>"#;

#[test]
fn list_after_fifty_seconds() {
    let mut tab = resume();
    deliver(&mut tab, LATE);
    idle(&mut tab, 100.0);
    idle(&mut tab, 49000.0);
    assert_eq!(position(&mut tab), 0.0);
    deliver(&mut tab, "ready");
    idle(&mut tab, 50000.0);
    assert_eq!(position(&mut tab), 630.0);
}

#[test]
fn list_rebuilt_after_first_layout() {
    let mut tab = resume();
    deliver(&mut tab, &LATE.replace("id=\"list\"", "id=\"list\" style=\"height:3000px\"")
        .replace("fetch(", "setTimeout(()=>{document.getElementById('list').style.height='20px'},100);fetch("));
    idle(&mut tab, 50.0);
    idle(&mut tab, 300.0);
    assert_eq!(position(&mut tab), 0.0);
    deliver(&mut tab, "ready");
    idle(&mut tab, 800.0);
    assert_eq!(position(&mut tab), 630.0);
}

#[test]
fn home_cancels_the_return() {
    let mut tab = resume();
    deliver(&mut tab, LATE);
    idle(&mut tab, 50.0);
    tab.page.as_mut().unwrap().key(true, "Home", "Home", 36, 0, false);
    deliver(&mut tab, "ready");
    idle(&mut tab, 800.0);
    assert_eq!(position(&mut tab), 0.0);
}

#[test]
fn second_rest_preserves_the_original_target() {
    let mut tab = resume();
    deliver(&mut tab, LATE);
    idle(&mut tab, 100.0);
    let stale = tab.requests().pop().unwrap();
    tab.can_travel(-1);
    assert!(tab.rest());
    tab.wake();
    deliver(&mut tab, LATE);
    idle(&mut tab, 200.0);
    tab.answer(stale.id, Answer::default());
    deliver(&mut tab, "ready");
    idle(&mut tab, 1000.0);
    assert_eq!(position(&mut tab), 630.0);
    idle(&mut tab, 2100.0);
    idle(&mut tab, 3200.0);
    assert!(tab.page.as_mut().unwrap().world().want_scroll.is_none());
}

#[test]
fn wheel_overrides_partial_layout() {
    let mut tab = resume();
    deliver(&mut tab, &LATE.replace("id=\"list\"", "id=\"list\" style=\"height:1050px\""));
    idle(&mut tab, 100.0);
    assert_eq!(position(&mut tab), 330.0);
    tab.page.as_mut().unwrap().wheel(300.0, 400.0, 0.0, -80.0, 0);
    let chosen = position(&mut tab);
    assert!(chosen < 330.0);
    deliver(&mut tab, "ready");
    idle(&mut tab, 1500.0);
    assert_eq!(position(&mut tab), chosen);
}

#[test]
fn shorter_page_eventually_stops_waiting() {
    let mut tab = resume();
    deliver(&mut tab, "<!doctype html><body style='margin:0'><div style='height:1040px'></div>");
    idle(&mut tab, 100.0);
    idle(&mut tab, 200.0);
    idle(&mut tab, 20000.0);
    assert_eq!(position(&mut tab), 320.0);
    assert!(tab.page.as_mut().unwrap().world().want_scroll.is_none());
}

#[test]
fn keep_scrolled_list_until_the_other_window_closes() {
    let mut tab = resume();
    let body = format!(r#"<!doctype html><body style="margin:0">
        <div id="list"></div><script>
        document.getElementById('list').style.height='3000px';
        history.replaceState({{row:7}}, '', location.href);
        </script><noscript>extra</noscript>{}"#, "test ".repeat(30));
    deliver(&mut tab, &body);
    idle(&mut tab, 200.0);
    idle(&mut tab, 2200.0);
    assert_eq!(position(&mut tab), 630.0);
    assert!(tab.keep_for_reading(1 << 20));
    tab.system.room = || 400 << 10;
    tab.wake();
    idle(&mut tab, 2500.0);
    assert!(tab.requests().is_empty());
    assert!(tab.page.as_ref().unwrap().scripts_off());
    assert_eq!(position(&mut tab), 630.0);
    tab.page.as_mut().unwrap().key(true, "ArrowDown", "ArrowDown", 40, 0, false);
    idle(&mut tab, 2600.0);
    assert_eq!(position(&mut tab), 670.0);
    tab.system.room = SYSTEM.room;
    tab.wake();
    assert_eq!(tab.entries[tab.at].state, r#"{"row":7}"#);
    deliver(&mut tab, &body);
    idle(&mut tab, 3000.0);
    assert!(!tab.page.as_ref().unwrap().scripts_off());
    assert_eq!(position(&mut tab), 670.0);
}

#[test]
fn linked_responsive_image_shrinks_to_its_column() {
    let mut tab = resume();
    deliver(&mut tab, r#"<!doctype html><body style="margin:0">
        <div style="width:620px;text-align:center"><a style="display:inline-block">
        <img id="photo" width="900" height="900" style="display:inline-block;max-width:100%;height:auto;aspect-ratio:1">
        </a></div>
        <script>
        var img = document.getElementById('photo');
        document.title = [img.offsetWidth,img.offsetHeight,img.parentElement.offsetWidth].join('/');
        </script>"#);
    idle(&mut tab, 100.0);
    assert_eq!(tab.title(), "620/620/620");
}

fn picture_request() -> (Tab, u32) {
    let mut tab = resume();
    deliver(&mut tab, "<!doctype html><body style='margin:0'><img src='/cover.png'><div style='height:3000px'></div>");
    idle(&mut tab, 100.0);
    let list = tab.requests();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].kind, web::net::Kind::Picture);
    (tab, list[0].id)
}

fn shortage() -> Answer {
    Answer { no_memory: true, reason: "fail.memory".into(), ..Answer::default() }
}

#[test]
fn retries_only_temporary_picture_failures() {
    let (mut tab, id) = picture_request();
    tab.answer(id, shortage());
    idle(&mut tab, 700.0);
    assert!(tab.requests().is_empty());
    idle(&mut tab, 900.0);
    assert_eq!(tab.requests().pop().unwrap().id, id);
    tab.answer(id, shortage());
    idle(&mut tab, 3800.0);
    assert!(tab.requests().is_empty());
    idle(&mut tab, 4100.0);
    assert_eq!(tab.requests().pop().unwrap().id, id);
    tab.answer(id, shortage());
    idle(&mut tab, 10000.0);
    assert!(tab.requests().is_empty());
    assert!(tab.page.as_mut().unwrap().world().sent.is_empty());
    let (mut tab, id) = picture_request();
    tab.answer(id, Answer { reason: "fail.memory".into(), ..Answer::default() });
    idle(&mut tab, 15000.0);
    assert!(tab.requests().is_empty());
    assert!(tab.page.as_mut().unwrap().world().sent.is_empty());
}

#[test]
fn discarded_page_does_not_repeat_the_request() {
    let (mut tab, id) = picture_request();
    tab.answer(id, shortage());
    assert!(tab.rest());
    idle(&mut tab, 4000.0);
    assert!(tab.requests().is_empty());
}

#[test]
fn short_caption_does_not_make_a_scrolled_gallery_empty() {
    let mut tab = resume();
    deliver(&mut tab, "<!doctype html><body style='margin:0'><div style='height:3000px'>Gallery</div>");
    idle(&mut tab, 100.0);
    assert!(tab.keep_for_reading(1 << 20));
    tab.system.room = || 400 << 10;
    tab.wake();
    idle(&mut tab, 1000.0);
    assert_eq!(position(&mut tab), 630.0);
    assert!(tab.page.as_ref().unwrap().scripts_off());
}

#[test]
fn picture_recovers_on_second_attempt() {
    let (mut tab, id) = picture_request();
    tab.answer(id, shortage());
    idle(&mut tab, 1500.0);
    assert_eq!(tab.requests().pop().unwrap().id, id);
    tab.answer(id, Answer {
        status: 200,
        headers: vec![("Content-Type".into(), "image/svg+xml".into())],
        body: br#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32"/></svg>"#.to_vec(),
        ..Answer::default()
    });
    idle(&mut tab, 2200.0);
    assert!(tab.page.as_mut().unwrap().world().sent.is_empty());
    assert!(tab.requests().is_empty());
    assert!(tab.page.as_ref().unwrap().is_loaded());
    assert_eq!(position(&mut tab), 630.0);
}

#[test]
fn site_language_is_scoped_and_redirects_do_not_duplicate_headers() {
    let tab = resume();
    let mut shared = tab.shared.borrow_mut();
    shared.language = "ru-RU".into();
    shared.site_language = Some(("https://test.example".into(), "it".into()));
    let mut req = web::net::Request::new(web::url::Url::parse("https://test.example/", None).unwrap(), web::net::Purpose::Page);
    shared.prepare(&mut req, None, 0.0);
    assert_eq!(req.header("accept-language"), Some("it,en;q=0.7"));
    req.url = web::url::Url::parse("https://other.example/", None).unwrap();
    shared.prepare(&mut req, None, 0.0);
    assert_eq!(req.header("accept-language"), Some("ru-RU,ru;q=0.9,en;q=0.7"));
    assert_eq!(req.headers.iter().filter(|(k,_)| k.eq_ignore_ascii_case("accept-language")).count(), 1);
}

#[test]
fn app_can_remove_its_head_links_after_startup() {
    let mut tab = resume();
    deliver(&mut tab, r#"<!doctype html><html><head>
        <link rel="alternate" hreflang="it" href="/it/"></head>
        <body style="height:1900px"><script>setTimeout(function() {
            document.querySelector("link").remove();
        }, 20);</script></body></html>"#);
    idle(&mut tab, 100.0);
    idle(&mut tab, 200.0);
    let world = tab.page.as_mut().unwrap().world();
    assert_eq!(world.dom.elements(world.dom.head()).count(), 0);
    assert!(tab.prepare_reading(1 << 20, true));
    let html = tab.page.as_mut().unwrap().reading_html().unwrap();
    assert!(tab.rest());
    assert!(tab.restore_html("https://test.example/list", html.as_bytes()));
    idle(&mut tab, 600.0);
    let world = tab.page.as_mut().unwrap().world();
    assert_eq!(world.languages.as_ref().unwrap()[0].1, "https://test.example/it/");
    assert_eq!(world.site_scripts, 0);
}

#[test]
fn language_links_work_before_and_after_rest() {
    let mut tab = resume();
    deliver(&mut tab, r#"<!doctype html><html><head><base href="/site/">
        <link rel="alternate" hreflang="ru" href="ru/">
        <link rel="ALTERNATE" hreflang="EN-US" href="/en/">
        <link rel="alternate" hreflang="es" href="/en/">
        <link rel="alternate" hreflang="x-default" href="/default/">
        <link rel="alternate" hreflang="xx" href="javascript:alert(1)">
        <link rel="alternate" hreflang="yy" href="file:///test">
        <link rel="alternate" hreflang="ZZ" href="https://a:b@example.org">
        <link rel="canonical" hreflang="de" href="/de/"></head>
        <body><p style="height:1900px">List</p></body></html>"#);
    idle(&mut tab, 200.0);
    let links = tab.page.as_mut().unwrap().world().languages.clone().unwrap();
    assert_eq!(&**links, &[("ru".into(), "https://test.example/site/ru/".into()),
                           ("en-us".into(), "https://test.example/en/".into())]);
    assert!(tab.prepare_reading(1 << 20, true));
    let html = tab.page.as_mut().unwrap().reading_html().unwrap();
    assert!(tab.rest());
    assert!(tab.restore_html("https://test.example/list", html.as_bytes()));
    idle(&mut tab, 600.0);
    assert_eq!(tab.page.as_mut().unwrap().world().languages.as_ref(), Some(&links));
    assert!(tab.requests().is_empty());
}

#[test]
fn rendered_html_keeps_dynamic_list_and_scroll_without_scripts() {
    let mut tab = resume();
    deliver(&mut tab, r#"<!doctype html><html><head><title>Arts</title>
        <style>body{margin:0} section{height:1700px}</style>
        </head><body onload="window.hook=123"><main></main><noscript>unwanted</noscript>
        <script>document.querySelector("main").innerHTML='<section>Moon &amp; Sun</section><section>Ocean</section>';</script>
        </body></html>"#);
    idle(&mut tab, 200.0);
    assert_eq!(position(&mut tab), 630.0);
    assert!(tab.page.as_mut().unwrap().world().site_scripts > 0);
    assert!(tab.prepare_reading(1 << 20, true));
    let html = tab.page.as_mut().unwrap().reading_html().unwrap();
    assert!(html.contains("Moon &amp; Sun") && html.contains("Ocean"));
    assert!(!html.contains("<script") && !html.contains("onload") && !html.contains("unwanted"));
    assert!(tab.rest());
    assert!(tab.page.is_none());
    assert!(!tab.restore_html("https://other.invalid/", html.as_bytes()));
    assert!(tab.restore_html("https://test.example/list", html.as_bytes()));
    idle(&mut tab, 600.0);
    assert_eq!(position(&mut tab), 630.0);
    assert!(tab.requests().is_empty());
    assert!(tab.is_snapshot());
    assert!(tab.page.as_ref().unwrap().scripts_off());
    assert_eq!(tab.page.as_mut().unwrap().world().site_scripts, 0);
    tab.wake();
    assert!(tab.requests().is_empty());
    tab.reload();
    deliver(&mut tab, "<!doctype html><script>document.title='again'</script><div style='height:2000px'></div>");
    idle(&mut tab, 900.0);
    assert_eq!(tab.title(), "again");
    assert!(!tab.is_snapshot());
    assert_eq!(position(&mut tab), 630.0);
}

#[test]
fn no_store_and_private_are_not_recorded() {
    for rule in ["private, max-age=100", "max-age=20, No-Store"] {
        let mut tab = resume();
        let id = tab.requests()[0].id;
        tab.answer(id, Answer { status: 200, headers: vec![("Content-Type".into(), "text/html".into()),
            ("Cache-Control".into(), rule.into())], body: b"<body>do not store</body>".to_vec(), ..Answer::default() });
        idle(&mut tab, 100.0);
        assert!(tab.page.as_mut().unwrap().reading_html().is_none());
    }
}

#[test]
fn foreign_styles_and_picture_resolve_against_original_url() {
    let mut tab = resume();
    deliver(&mut tab, "<!doctype html><base href='/gallery/'><link rel='stylesheet' href='a.css'><body><article>List</article><img src='item.png'>");
    idle(&mut tab, 200.0);
    let list = tab.requests();
    assert_eq!(list.len(), 2);
    for one in list {
        let mut response = Answer { status: 200, ..Answer::default() };
        match one.kind {
            web::net::Kind::Style => {
                response.body = b"article{height:2000px}".to_vec();
                response.headers.push(("Content-Type".into(), "text/css".into()));
            }
            web::net::Kind::Picture => {
                response.body = br#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"/>"#.to_vec();
            }
            _ => panic!("unexpected request"),
        }
        tab.answer(one.id, response);
    }
    idle(&mut tab, 300.0);
    let page = tab.page.as_mut().unwrap();
    let html = page.reading_html().unwrap();
    let mut styles = Vec::new();
    page.each_style(|address, data| {styles.push((address.to_owned(),data.to_vec()));Some(())}).unwrap();
    assert_eq!(styles, vec![("https://test.example/gallery/a.css".to_owned(), b"article{height:2000px}".to_vec())]);
    assert!(tab.rest());
    assert!(tab.restore_html("https://test.example/list",html.as_bytes()));
    idle(&mut tab, 800.0);
    let mut urls:Vec<_> = tab.requests().iter().map(|one| one.url.text()).collect();
    urls.sort();
    assert_eq!(urls, ["https://test.example/gallery/a.css", "https://test.example/gallery/item.png"]);
}

#[test]
fn leaving_window_closes_script_preview_before_snapshot() {
    let mut tab = resume();
    deliver(&mut tab, r#"<!doctype html><body style="margin:0"><div id="box" style="height:3000px">book</div>
        <script>
        let b = document.getElementById('box');
        b.addEventListener('mouseenter', () => b.textContent = 'preview');
        b.addEventListener('mouseleave', e => {
            if (e.relatedTarget === null) b.textContent = 'closed';
        });
        </script>"#);
    idle(&mut tab, 200.0);
    let page = tab.page.as_mut().unwrap();
    page.point(90.0, 80.0, 0, 0);
    assert!(page.reading_html().unwrap().contains(">preview<"));
    page.leave();
    page.leave();
    assert!(page.reading_html().unwrap().contains(">closed<"));
}

#[test]
fn restored_dom_preserves_nested_links_and_first_newline() {
    let mut tab = resume();
    deliver(&mut tab, r#"<!doctype html><body><a href="/outer"><span id="item">before</span></a><pre></pre>
        <script>
        let item = document.getElementById('item');
        let link = document.createElement('a');
        link.href = '/inner';
        link.textContent = 'inner';
        item.appendChild(link);
        item.appendChild(document.createTextNode('after'));
        document.querySelector('pre').textContent = '\nsecond line';
        </script>"#);
    idle(&mut tab, 200.0);
    let html = tab.page.as_mut().unwrap().reading_html().unwrap();
    assert!(html.contains("before<a href=\"/inner\">inner</a>after</span></a>"));
    assert!(html.contains("<pre>\nsecond line</pre>"));
    assert!(tab.rest());
    assert!(tab.restore_html("https://test.example/list", html.as_bytes()));
    idle(&mut tab, 300.0);
    let dom = &tab.page.as_mut().unwrap().world().dom;
    assert!(dom.text_of(dom.body()).starts_with("beforeinnerafter\nsecond line"));
    let outer = dom.below(dom.body()).find(|id| dom.text_of(*id) == "beforeinnerafter").unwrap();
    assert_eq!(dom.text_of(dom[outer].first), "beforeinnerafter");
    assert_eq!(dom.text_of(dom[outer].next), "\nsecond line");
}

#[test]
fn no_private_resources_in_snapshot() {
    for (tag, kind, body) in [
        ("<link rel=stylesheet href='/local.css'><body>page", "text/css", "body{color: red}"),
        ("<body><img src='/local.svg'>", "image/svg+xml", "<svg xmlns='http://www.w3.org/2000/svg' width='32' height='32'/>"),
    ] {
        let mut tab = resume();
        deliver(&mut tab, tag);
        idle(&mut tab, 200.0);
        let pending = tab.requests();
        assert_eq!(pending.len(), 1);
        tab.answer(pending[0].id, Answer { status: 200, headers: vec![("Content-Type".into(),kind.into()),
            ("Cache-Control".into(),"No-Store".into())], body: body.into(), ..Answer::default() });
        idle(&mut tab, 300.0);
        assert!(tab.page.as_mut().unwrap().reading_html().is_none());
    }
}

#[test]
fn disabled_before_parsing_first_script() {
    let mut tab = resume();
    deliver(&mut tab, "<title>Original</title><body>ok</body>");
    idle(&mut tab, 50.0);
    assert!(tab.rest());
    assert!(tab.restore_html("https://test.example/list", b"<title>Static</title><script>document.title='ran'</script><script src='more.js'></script>"));
    idle(&mut tab, 100.0);
    assert_eq!(tab.title(), "Static");
    assert!(tab.requests().is_empty());
    assert_eq!(tab.page.as_mut().unwrap().world().site_scripts, 0);
}


#[test]
fn tang_scroll_matches_fresh_frame_in_both_directions() {
    use web::{layout::Natural, pictures::{Raster, Format}, paint::{ink::Dots, MoveRows}};
    use std::{sync::Arc, cell::RefCell};
    let html = r#"<!doctype html><style>body{margin:0} header{position:fixed;top:3px;background:red}
        .card{position:fixed;right:5px;bottom:32px;width:33px;height:53px;border-radius:6px;background:green}
        img {display:block;width:360px;height:720px}</style>
        <body><header>Fixed</header><div>Hello</div><img src="/board"><div class=card></div>"#;
    let build = || {
        let mut tab = with_catalogue(html,true,Some(Box::new(|_| {
            let natural = Natural {width: Some(180.0), height: Some(360.0), ratio: Some(0.5), base:None};
            Some(Raster { format:Format::WebP, natural, read:Arc::new(||None) })
        })));
        frame(&mut tab,0.0);
        let page = tab.page.as_mut().unwrap();
        let (wish,_) = page.wish().unwrap();
        let mut dots = page.world().stock.pool.block::<u16>(180*360).unwrap();
        for n in 0..180*360 { dots.push((n*91) as u16) }
        page.unpacked(wish,Some(Arc::new(Dots {serial:3, width:180, height:360, stride:180, dots, solid:None})));
        page.world().brush.forget();
        tab
    };
    let (mut reference,mut fast) = (build(),build());
    let panel = RefCell::new(vec![0u16;360*240]);
    let mut copies = 0;
    for (i,y) in [0,40,80,120,80,40,0,13,53,173,53,13,0].into_iter().enumerate() {
        let expected = frame(&mut reference,y as f32);
        let page = fast.page.as_mut().unwrap();
        let w = page.world();
        w.scroll_to(w.dom.html(),0.0,y as f32);
        if i == 4 { w.brush.forget_in([60,55,120,80]); }
        let mut shift = |src:i32,dst:i32,count:i32| {
            assert!(src.min(dst) >= 48 && src.max(dst) + count <= 240);
            if i == 3 { return false }
            panel.borrow_mut().copy_within(src as usize*360..(src+count) as usize*360,dst as usize*360);
            copies += 1;
            true
        };
        let mut sent = 0;
        page.paint_moving(&mut |[left, top, right, _], dots| {
            sent += dots.len();
            let span = (right - left) as usize;
            for (j, row) in dots.chunks_exact(span).enumerate() {
                let at = (top as usize + j) * 360 + left as usize;
                panel.borrow_mut()[at..at + span].copy_from_slice(row);
            }
        }, Some(MoveRows {top:48,bottom:240,copy:&mut shift}));
        let mismatch = panel.borrow().iter().zip(&expected).position(|(a,b)|a != b);
        assert_eq!(mismatch,None,"step {i} y {y} sent {sent}");
        if i==1 { assert!(sent < 360*200, "sent {sent}"); }
    }
    assert!(copies>=4,"copies {copies}");
}

#[test]
fn sticky_band_reuses_the_frame_under_memory_pressure() {
    use web::paint::MoveRows;
    let build = || {
        let mut shared = Shared::default();
        for font in web::font::signs() { shared.fonts.add(font) }
        let view = View { width:1280.0, height:720.0, dark:false, bar:Default::default() };
        let mut tab = Tab::new(Rc::new(RefCell::new(shared)), SYSTEM, view, 12 << 20, 1 << 20);
        assert!(tab.open("https://test.example/list"));
        let html = format!("<!doctype html><style>body{{margin:0}}header{{position:sticky;top:0;height:96px;background:white;z-index:2}}
            section{{height:96px;background:#48638a;border-radius:11px;margin:12px;box-shadow:0 2px 6px black}}</style>
            <header>Menu</header>{}", "<section>Row</section>".repeat(40));
        deliver(&mut tab,&html);
        idle(&mut tab,20.0);
        tab
    };
    let (mut reference,mut fast) = (build(),build());
    let screen = RefCell::new(vec![0u16;1280*720]);
    for (i,y) in [0,40,80,67,66,73,113,73,33,0].into_iter().enumerate() {
        let w = reference.page.as_mut().unwrap().world();
        w.scroll_to(w.dom.html(),0.0,y as f32);
        w.bar_seen = false;
        let expected = frame(&mut reference,y as f32);
        let w = fast.page.as_mut().unwrap().world();
        w.system.room = || 304 << 10;
        w.scroll_to(w.dom.html(),0.0,y as f32);
        w.bar_seen = false;
        let mut sent = 0;
        let mut copied = false;
        let mut shift = |src:i32,dst:i32,count:i32| {
            assert!(src.min(dst) >= 96 && src.max(dst)+count<=720);
            assert!(!copied);
            if i==4 { return false }
            screen.borrow_mut().copy_within(src as usize*1280..(src+count) as usize*1280,dst as usize*1280);
            copied = true;
            true
        };
        if i==1 {
            assert_eq!(w.brush.pan_top(),Some(96));
            let mut preview = None;
            screen.borrow_mut().copy_within(136*1280..720*1280,96*1280);
            for row in (720..760).step_by(8) {
                w.pan_rows(&mut preview,row,8,&mut |dots| {
                    let p = (row-40) as usize*1280;
                    screen.borrow_mut()[p..p+dots.len()].copy_from_slice(dots);
                });
            }
            w.brush.shifted_below(96);
            // Первую область успели приготовить, но не послали в Tang.
            // Отмена не должна инвалидировать отпечатки прежнего экрана.
            let mut draft = web::paint::Draft::new(&w.brush);
            let mut calls = 0;
            let page = fast.page.as_mut().unwrap();
            page.paint_while(&mut |area,dots| {
                calls += 1;
                assert!(draft.push(area,dots));
                false
            },Some(MoveRows {top:48,bottom:720,copy:&mut shift}));
            assert_eq!(calls,1);
            draft.cancel(&mut page.world().brush);
            assert!(page.world().brush.after_pan());
        }
        let w = fast.page.as_mut().unwrap().world();
        w.paint_moving(&mut |[l,t,r,_], dots| {
            sent += dots.len();
            for (j,chunk) in dots.chunks_exact((r-l) as usize).enumerate() {
                let p = (t as usize+j)*1280+l as usize;
                screen.borrow_mut()[p..p+chunk.len()].copy_from_slice(chunk);
            }
        }, Some(MoveRows {top:48,bottom:720,copy:&mut shift}));
        assert_eq!(screen.borrow().iter().zip(expected).position(|(&a,b)|a!=b),None,"step {i}");
        if i==1 { assert!(!copied && sent < 1280*624, "after cancel sent {sent}") }
        if i==2 || i==7 { assert!(copied && sent < 1280*400,"step {i} sent {sent}"); }
    }
}

#[test]
fn sticky_sidebar_and_floating_button_leave_continuous_pan_regions() {
    use web::paint::MoveRows;
    let view = View { width:1280.0, height:720.0, dark:false, bar:Default::default() };
    let mut tab = Tab::new(Rc::new(RefCell::new(Shared::default())), SYSTEM, view, 12 << 20, 1 << 20);
    assert!(tab.open("https://test.example/columns"));
    deliver(&mut tab,"<!doctype html><style>body{margin:0;height:3800px}
       aside{position:sticky;top:10px;margin-left:940px;width:300px;height:660px;background:green}
       nav{position:fixed;left:8px;bottom:15px;width:50px;height:53px;background:red;z-index:3}
       </style><aside></aside><nav></nav>");
    idle(&mut tab,20.0);
    let w=tab.page.as_mut().unwrap().world();
    w.paint_moving(&mut |_,_|{},Some(MoveRows {top:48,bottom:720,copy:&mut |_,_,_|false}));
    let (parts,side,pins)=w.brush.moving_regions().unwrap();
    assert_eq!(side,Some([940,0,1280,720]));
    assert_eq!(pins,vec![[8,652,58,705]]);
    for y in 0..720 {
        for x in 0..1280 {
            let hits=parts.chunks_exact(4).filter(|p|x>=p[0]&&y>=p[1]&&x<p[2]&&y<p[3]).count();
            assert_eq!(hits,usize::from(x<940 && !((8..58).contains(&x)&&(652..705).contains(&y))));
        }
    }
}

#[test]
fn pan_rail_tracks_drag_without_becoming_document_pixels() {
    use web::paint::MoveRows;
    let mut view = View { width:1280.0, height:720.0, dark:false, bar:Default::default() };
    view.bar.track=0xff0000ff;
    view.bar.thumb=0xff00ff00;
    view.bar.drag=0xffff0000;
    let mut tab = Tab::new(Rc::new(RefCell::new(Shared::default())), SYSTEM, view, 12 << 20, 1 << 20);
    assert!(tab.open("https://test.example/thumb"));
    deliver(&mut tab,"<!doctype html><body style='margin:0;height:20260px;background:white'></body>");
    idle(&mut tab,10.0);
    let w=tab.page.as_mut().unwrap().world();
    let mut copy=|_:i32,_:i32,_:i32| false;
    w.paint_moving(&mut |_,_|{},Some(MoveRows {top:48,bottom:720,copy:&mut copy}));
    w.scroll_surface=true;
    let mut bar=w.page_bar().unwrap();
    assert_eq!(bar.rail(0,19540),[8,680,32,0xf800,0x07e0]);
    bar.shown(940);
    assert_eq!(bar.grab(1270.,56.),Some(940));
    assert_eq!(bar.drag(58.,false),Some(998));
    assert_eq!(bar.rail(940,998),[40,42,32,0xf800,31]);
    assert_eq!(bar.drag(54.,false),Some(882));
    assert_eq!(bar.rail(998,882),[42,38,32,0xf800,31]);
    assert_eq!(bar.drag(56.,true),Some(940));
    // Даже при прежнем y и неизменной странице снять весь след команды PAN.
    w.rail_changed=true;
    w.bar_seen=false;
    let mut restored=[false;720];
    w.paint_moving(&mut |[l,t,r,b],_|{
        assert!(l>=1240);
        if r==1280 { restored[t as usize..b as usize].fill(true) }
    },Some(MoveRows {top:48,bottom:720,copy:&mut copy}));
    assert!(restored.into_iter().all(|v|v));
}

#[test]
fn cold_scroll_moves_pixels_without_uploading_the_middle() {
    use web::paint::MoveRows;
    let make = || {
        let view = View { width:1280.0, height:720.0, dark:false, bar:Default::default() };
        let mut tab = Tab::new(Rc::new(RefCell::new(Shared::default())), SYSTEM, view, 12 << 20, 1 << 20);
        assert!(tab.open("https://test.example/picture"));
        let html = format!("<!doctype html><style>body{{margin:0}}section{{height:87px;background:#48638a;margin:12px}}
            aside{{position:fixed;left:8px;bottom:15px;width:50px;height:53px;background:red;z-index:3}}</style>
            <aside></aside>{}", "<section></section>".repeat(40));
        deliver(&mut tab,&html);
        idle(&mut tab,20.0);
        tab
    };
    let mut tab = make();
    let mut reference = make();
    let screen = RefCell::new(vec![0u16;1280*720]);
    let write = |[l,t,r,_]:[i32;4], dots:&[u16]| {
        for (j,chunk) in dots.chunks_exact((r-l) as usize).enumerate() {
            let p = (t as usize+j)*1280+l as usize;
            screen.borrow_mut()[p..p+chunk.len()].copy_from_slice(chunk);
        }
    };
    let w = tab.page.as_mut().unwrap().world();
    w.paint_moving(&mut |a,d| write(a,d),Some(MoveRows {top:48,bottom:720,copy:&mut |_,_,_|false}));
    w.scroll_surface = true;
    w.system.room = || 188<<10;
    let mut old = 0;
    for y in [120,240,359,237,182,65,0] {
        let html = w.dom.html();
        assert!(w.scroll_to(html,0.0,y as f32));
        assert!(!w.redraw);
        w.bar_seen = false;
        if old == 0 {
            assert!(w.slide_surface(old,MoveRows {top:48,bottom:720,copy:&mut |_,_,_|false},
                &mut |_,_|panic!("COPY refused")).is_none());
        }
        let (rows,dots) = w.slide_surface(old,MoveRows {top:48,bottom:720,copy:&mut |src,dst,n| {
            screen.borrow_mut().copy_within(src as usize*1280..(src+n) as usize*1280,dst as usize*1280);
            true
        }},&mut |a,d| {
            assert!(a[2] <= 620 || a[0]>620 || a[3] <= 350 || a[1]>350,"middle {a:?}");
            write(a,d);
        }).unwrap();
        assert_eq!(rows,672-(old-y).abs());
        assert!(dots < 1280*200);
        let expected = frame(&mut reference,y as f32);
        assert_eq!(screen.borrow().iter().zip(expected).position(|(&a,b)|a!=b),None,"y={y}");
        old = y;
    }
}

#[test]
fn interrupted_patch_keeps_confirmed_pixels_and_repairs_the_rest_after_pan() {
    use web::paint::MoveRows;
    for edge in [96i32,101,119] {
    let make = || {
        let view = View { width:1280.0, height:720.0, dark:false, bar:Default::default() };
        let mut tab = Tab::new(Rc::new(RefCell::new(Shared::default())), SYSTEM, view, 12 << 20, 1 << 20);
        assert!(tab.open("https://test.example/persistent"));
        let html = format!("<!doctype html><style>body{{margin:0}}header{{position:sticky;top:0;height:{edge}px;background:#888;z-index:2;box-shadow:0 3px 10px 3px #0003}}
            section{{height:87px;background:#48638a;margin:12px}}</style>
            <header></header>{}", "<section></section>".repeat(40));
        deliver(&mut tab,&html);
        idle(&mut tab,20.0);
        tab
    };
    let (mut tab, mut full) = (make(),make());
    let page = tab.page.as_mut().unwrap();
    let mut surface = vec![0u16;1280*720];
    let put = |dst:&mut [u16], [l,t,r,_]:[i32;4], data:&[u16]| {
        for (i,row) in data.chunks_exact((r-l) as usize).enumerate() {
            let start = (t as usize+i)*1280+l as usize;
            dst[start..start+row.len()].copy_from_slice(row);
        }
    };
    let mut calls = 0;
    let mut copy = |_:i32,_:i32,_:i32|panic!("Tang already moved the page");
    page.world().brush.check_strip(edge,true);
    page.paint_while(&mut |area,dots| {
        calls += 1;
        if calls==9 { return false }
        put(&mut surface,area,dots);
        true
    },Some(MoveRows {top:edge,bottom:720,copy:&mut copy}));
    assert_eq!(calls,9);
    let w=page.world();
    assert!(w.redraw);
    w.system.room = || 304<<10;
    w.scroll_surface=true;
    assert_eq!(w.brush.pan_top(),Some(edge));
    w.brush.begin_strip();
    w.brush.check_strip(edge,true);
    surface.copy_within((edge as usize+40)*1280..720*1280,edge as usize*1280);
    let mut preview=None;
    for row in (720..760).step_by(8) {
        w.pan_rows(&mut preview,row,8,&mut |buf| {
            put(&mut surface,[0,row-40,1280,row-32],buf);
        });
        w.brush.sent_rows(preview.as_mut().unwrap(),row,8);
    }
    w.scroll_to(w.dom.html(),0.0,40.0);
    w.bar_seen=false;
    w.brush.shifted_below(edge);
    let mut pixels=0;
    w.brush.check_strip(edge,false);
    page.paint_while(&mut |area,dots| {
        pixels+=dots.len();
        put(&mut surface,area,dots);
        true
    },Some(MoveRows {top:edge,bottom:720,copy:&mut copy}));
    page.world().brush.committed(edge+40,760);
    assert!(pixels>0 && pixels<1280*624);
    let expected=frame(&mut full,40.0);
    assert_eq!(surface.iter().zip(expected).position(|(&a,b)|a!=b),None);
    page.paint_while(&mut |_,_|panic!("no new content"),Some(MoveRows {top:edge,bottom:720,copy:&mut copy}));
    }
}

#[test]
fn late_thumbnail_reports_full_extent_and_continues_past_prepared_edge() {
    use web::{layout::Natural, pictures::{Raster,Format}, paint::ink::Dots};
    use std::sync::Arc;
    let view = View { width:1280.0, height:720.0, dark:false, bar:Default::default() };
    let mut tab = Tab::new(Rc::new(RefCell::new(Shared::default())), SYSTEM, view, 12 << 20, 1 << 20);
    assert!(tab.open("https://test.example/gallery"));
    deliver(&mut tab,"<!doctype html><body>First");
    idle(&mut tab,10.0);
    assert!(tab.rest());
    assert!(tab.restore_html("https://test.example/gallery", br#"<!doctype html><body style="margin:0">
        <div style="height:1234px"></div><img style="display:block;width:256px;height:192px" src="/thumbnail">
        <div style="height:1000px"></div>"#));
    tab.page.as_mut().unwrap().world().pictures.catalogue = Some(Box::new(|_| {
        let natural = Natural {width:Some(256.0), height:Some(192.0), ratio:None, base:None};
        Some(Raster {format:Format::Png, natural, read:Arc::new(||None)})
    }));
    idle(&mut tab,20.0);
    frame(&mut tab,590.0);
    let page = tab.page.as_mut().unwrap();
    let (wish,_) = page.wish().unwrap();
    let w = page.world();
    w.system.room=|| 416<<10;
    assert!(!w.stock.cache_cold);
    assert_eq!(w.stock.band(wish.number),Some((1234,1426)));
    let mut preview=None;
    w.pan_rows(&mut preview,1310,16,&mut |buf|assert_ne!(buf[128],0x1234));
    let mut dots=w.stock.pool.block::<u16>(256*192).unwrap();
    for _ in 0..256*192 { dots.push(0x1234) }
    page.unpacked(wish,Some(Arc::new(Dots {serial:3,width:256,height:192,stride:256,dots,solid:None})));
    let w=page.world();
    let (top,bottom)=w.stock.band(wish.number).unwrap();
    // Ушли в обратную сторону, несколько раз запросили видимую часть.
    // К моменту возврата описи старой полосы уже нет. Растр нужен целиком.
    w.scroll_surface=true;
    for y in [470.0,230.0,350.0] {
        w.scroll_to(w.dom.html(),0.0,y);
        w.request_visible();
    }
    preview=None;
    for row in (top..bottom).step_by(8) {
        if row == top+120 { preview = None; }
        w.pan_rows(&mut preview,row,8,&mut |buf| {
            assert!(buf.chunks_exact(1280).all(|line|line[128]==0x1234),"gap at {row}");
        });
    }
    // Успели показать растровые точки. После вытеснения отложенная
    // повторная распаковка не имеет права залить их цветом фона.
    w.scroll_surface=true;
    w.scroll_to(w.dom.html(),0.0,900.0);
    w.bar_seen=false;
    w.brush.forget();
    let mut copy=|_:i32,_:i32,_:i32|false;
    page.paint_while(&mut |_,_|true,Some(web::paint::MoveRows{top:120,bottom:720,copy:&mut copy}));
    let w=page.world();
    w.brush.committed(1020,1620);
    w.stock.drop_drawn();
    // Уже показанные строки нельзя затирать фоном при наполнении
    // обратного запаса. Пока нет старых строк, заполнение обязательно.
    let mut cached=None;
    assert!(!w.update_rows(&mut cached,1310,16,true,&mut |_|panic!("overwrote a retained thumbnail")));
    assert!(w.update_rows(&mut cached,1310,16,false,&mut |_|{}));
    w.brush.shifted_below(120);
    page.paint_while(&mut |[l,t,_,b],_| {
        assert!(l>=256 || t>=526 || b<=334,"erased previously shown thumbnail at {l},{t}..{b}");
        true
    },Some(web::paint::MoveRows{top:120,bottom:720,copy:&mut copy}));
    assert!(page.wish().is_some(),"missing bitmap was not requested again");
}

#[test]
fn tang_separates_a_new_image_from_a_redecode_of_the_same_file() {
    use web::{layout::Natural, paint::{MoveRows,ink::Dots}, pictures::{Raster,Format}};
    use std::sync::Arc;
    let view=View {width:1280.0,height:720.0,dark:false,bar:Default::default()};
    let mut tab=Tab::new(Rc::new(RefCell::new(Shared::default())),SYSTEM,view,12<<20,1<<20);
    assert!(tab.open("https://test.example/news"));
    deliver(&mut tab,"<!doctype html><body>First");
    idle(&mut tab,10.0);
    assert!(tab.rest());
    assert!(tab.restore_html("https://test.example/news",br#"<!doctype html><body style="margin:0">
        <header style="position:sticky;top:0;height:96px;background:white;z-index:5"></header>
        <div style="height:600px"></div><img style="display:block;width:256px;height:192px" src="/thumbnail">
        <div style="height:1400px"></div>"#));
    tab.page.as_mut().unwrap().world().pictures.catalogue = Some(Box::new(|_| {
        let natural=Natural {width:Some(256.0),height:Some(192.0),ratio:None,base:None};
        Some(Raster {format:Format::Png,natural,read:Arc::new(||None)})
    }));
    idle(&mut tab,20.0);
    let page=tab.page.as_mut().unwrap();
    let w=page.world();
    w.brush.tang=true;
    w.scroll_to(w.dom.html(),0.0,352.0);
    w.bar_seen=false;
    let mut copy=|_:i32,_:i32,_:i32|false;
    page.paint_while(&mut |_,_|true,Some(MoveRows {top:48,bottom:720,copy:&mut copy}));
    let (wish,_)=page.wish().unwrap();
    let w=page.world();
    w.scroll_surface=true;
    w.brush.begin_strip();
    w.brush.committed(448,1072);
    for (serial,width,height) in [(1,128,96),(2,256,192),(3,256,192)] {
        let w=page.world();
        if serial==3 {
            // По тому же URL получена новая версия файла, такого же размера.
            w.stock.drop_drawn();
            w.stock.memory_released();
            let mut png=b"\x89PNG\r\n\x1A\n\0\0\0\rIHDR".to_vec();
            png.extend(256u32.to_be_bytes());
            png.extend(192u32.to_be_bytes());
            w.picture_arrived(wish.number,Some(png),0);
        }
        let mut dots=w.stock.pool.block::<u16>(width*height).unwrap();
        for _ in 0..width*height { dots.push(0x1234+serial as u16) }
        page.unpacked(wish,Some(Arc::new(Dots {serial,width,height,stride:width,dots,solid:None})));
        let w=page.world();
        w.brush.shifted_below(96);
        w.brush.check_strip(96,true);
        let mut pixels=0;
        page.paint_while(&mut |_,dots|{pixels+=dots.len();true},Some(MoveRows {top:96,bottom:720,copy:&mut copy}));
        let w=page.world();
        w.brush.committed(448,1072);
        if serial==1 {
            assert!(pixels>=256*192,"late image was lost");
            w.stock.drop_drawn();
            w.stock.memory_released();
        } else if serial==2 {
            assert_eq!(pixels,0,"same file sent twice");
        } else {
            assert!(pixels>=256*192,"new version of the same URL was lost");
        }
    }
}

#[test]
fn tang_retains_all_rows_below_a_shadowed_header_on_vm_release() {
    use web::paint::MoveRows;
    fn setup()->Tab {
        let view=View { width:1280.0, height:720.0, dark:false, bar:Default::default() };
        let mut tab=Tab::new(Rc::new(RefCell::new(Shared::default())),SYSTEM,view,12<<20,1<<20);
        assert!(tab.open("https://test.example/pan"));
        let html=format!("<!doctype html><style>body{{margin:0}}header{{position:sticky;top:0;height:96px;
            background:white;z-index:2;box-shadow:0 3px 10px 3px #0007}}
            section{{height:87px;background:#48638a;margin:12px;border-radius:4px;box-shadow:0 2px 6px #0005}}</style>
            <header></header>{}","<section></section>".repeat(36));
        deliver(&mut tab,&html);
        idle(&mut tab,20.0);
        tab.page.as_mut().unwrap().world().brush.tang=true;
        tab
    }
    let mut tab=setup();
    let mut reference=setup();
    let mut surface=vec![0u16;1280*720];
    let put=|dst:&mut [u16],[l,t,r,_]:[i32;4],data:&[u16]|{
        for (i,pixels) in data.chunks_exact((r-l) as usize).enumerate() {
            let p=(t as usize+i)*1280+l as usize;
            dst[p..p+pixels.len()].copy_from_slice(pixels);
        }
    };
    let mut copy=|_:i32,_:i32,_:i32|panic!("PAN already moved the surface");
    let page=tab.page.as_mut().unwrap();
    page.paint_while(&mut |area,dots|{put(&mut surface,area,dots);true},
        Some(MoveRows {top:48,bottom:720,copy:&mut copy}));
    let w=page.world();
    w.scroll_surface=true;
    assert_eq!(w.brush.pan_top(),Some(96));
    w.brush.begin_strip();
    w.brush.committed(96,720);
    w.brush.check_strip(96,true);
    let mut preview=None;
    let mut tape=vec![0;1280*1440];
    tape[..1280*720].copy_from_slice(&surface);
    for row in (720..1440).step_by(24) {
        w.pan_rows(&mut preview,row,24,&mut |buf| {
            tape[1280*row as usize..1280*(row as usize+24)].copy_from_slice(buf)
        });
        w.brush.sent_rows(preview.as_mut().unwrap(),row,24);
    }
    drop(preview);
    for y in [630,590,550,551,552,553,554,555,556,557,558,518] {
        let page=tab.page.as_mut().unwrap();
        let w=page.world();
        w.scroll_to(w.dom.html(),0.0,y as f32);
        w.bar_seen=false;
        w.rail_changed=true;
        w.brush.shifted_below(96);
        if y==590 {
            page.enter(|vm|vm.over=true);
            tab.step();
            assert!(tab.is_reading());
        }
        let page=tab.page.as_mut().unwrap();
        page.world().brush.check_strip(96,false);
        let mut sent=Vec::new();
        surface[96*1280..].copy_from_slice(&tape[(y+96)*1280..(y+720)*1280]);
        page.paint_while(&mut |area,dots|{sent.push(area);put(&mut surface,area,dots);true},
            Some(MoveRows {top:96,bottom:720,copy:&mut copy}));
        page.world().brush.committed(y as i32+96,y as i32+720);
        let expected=frame(&mut reference,y as f32);
        assert_eq!(surface.iter().zip(expected).position(|(&a,b)|a!=b),None,"bad pixel at y={y}");
        assert!(sent.is_empty(),"unnecessary writes at y={y}: {sent:?}");
    }
    // Указатель пришёл к краю экрана и ушёл. Полоса меняется отдельно.
    let w=tab.page.as_mut().unwrap().world();
    for visible in [true,false] {
        w.bar_seen=visible;
        w.rail_changed=true;
        let target=MoveRows {top:0,bottom:720,copy:&mut copy};
        let changed=w.slide_surface(518,target,&mut |area,dots| {
            assert_eq!((area[0],area[2]),(1266,1272));
            put(&mut surface,area,dots);
        });
        assert_eq!(changed,Some((0,6*720)));
        assert!(!w.rail_changed);
        assert_eq!(surface==frame(&mut reference,518.0),!visible);
    }
}

#[test]
fn prepared_document_rows_survive_long_pan_and_vm_release() {
    use web::paint::MoveRows;
    let make = || {
        let view = View { width:1280.0, height:720.0, dark:false, bar:Default::default() };
        let mut tab = Tab::new(Rc::new(RefCell::new(Shared::default())), SYSTEM, view, 12 << 20, 1 << 20);
        assert!(tab.open("https://test.example/list"));
        let html = format!("<!doctype html><style>body{{margin:0}}header{{position:sticky;top:0;height:96px;background:white;z-index:2}}
            section{{height:87px;background:#48638a;margin:12px}}</style>
            <header></header>{}", "<section></section>".repeat(40));
        deliver(&mut tab,&html);
        idle(&mut tab,20.0);
        tab
    };
    let mut tab = make();
    let mut reference = make();
    let mut screen = vec![0u16;1280*720];
    let mut copy = |_:i32,_:i32,_:i32| false;
    let mut paint = |tab:&mut Tab, screen:&mut [u16]| {
        let mut sent = 0;
        tab.page.as_mut().unwrap().world().paint_moving(&mut |[l,t,r,_], dots| {
            sent += dots.len();
            for (j,chunk) in dots.chunks_exact((r-l) as usize).enumerate() {
                let p = (t as usize+j)*1280+l as usize;
                screen[p..p+chunk.len()].copy_from_slice(chunk);
            }
        },Some(MoveRows {top:48,bottom:720,copy:&mut copy}));
        sent
    };
    paint(&mut tab,&mut screen);
    let w = tab.page.as_mut().unwrap().world();
    let y = 707;
    w.brush.begin_strip();
    w.brush.check_strip(96,true);
    let mut preview = None;
    for row in (y+96..y+720).step_by(8) {
        w.pan_rows(&mut preview,row,8,&mut |buf| {
            let p = (row-y) as usize*1280;
            screen[p..p+buf.len()].copy_from_slice(buf);
        });
        w.brush.sent_rows(preview.as_mut().unwrap(),row,8);
    }
    w.scroll_to(w.dom.html(),0.0,y as f32);
    w.bar_seen = false;
    w.brush.shifted_below(96);
    tab.page.as_mut().unwrap().enter(|vm|vm.over=true);
    tab.step();
    assert!(tab.is_reading());
    let sent = paint(&mut tab,&mut screen);
    let w = reference.page.as_mut().unwrap().world();
    w.scroll_to(w.dom.html(),0.0,y as f32);
    w.bar_seen = false;
    let expected = frame(&mut reference,y as f32);
    assert_eq!(screen.iter().zip(expected).position(|(&a,b)|a!=b),None);
    assert!(sent < 1280*96,"sent {sent} pixels even though the preview matched");
}

#[test]
fn page_thumb_keeps_capture_until_left_release() {
    for cached in [false,true] {
        let mut tab = album("<!doctype html><body style='margin:0'><div style='height:2160px'></div>", cached);
        let page = tab.page.as_mut().unwrap();
        page.paint(&mut |_,_| {});
        let mut bar = page.world().page_bar().unwrap();
        assert_eq!(bar.grab(350.0,12.0),Some(0));
        assert!(!page.press(true,350.0,12.0,0,1,0));
        assert!(page.world().holds_page());
        page.point(42.0,60.0,1,0);
        let y = page.world().layout.scroll.1 as i32;
        assert!(y > 0);
        assert_eq!(bar.drag(60.0,false),Some(y));
        assert!(!page.press(false,18.0,103.0,0,0,0));
        let end = page.world().layout.scroll.1 as i32;
        assert!(end > y);
        assert_eq!(bar.drag(103.0,true),Some(end));
        assert!(!page.world().holds_page());
        page.point(17.0,190.0,0,0);
        assert_eq!(page.world().layout.scroll.1 as i32,end);
        assert!(!page.press(true,350.0,230.0,0,1,0));
        page.point(20.0,300.0,1,0);
        assert_eq!(page.world().layout.scroll.1,1920.0);
        page.press(false,20.0,-40.0,0,0,0);
        assert_eq!(page.world().layout.scroll.1,0.0);
    }
    let mut tab = album("<!doctype html><style>html {scrollbar-width:none}</style><div style='height:2160px'></div>",false);
    let page = tab.page.as_mut().unwrap();
    page.paint(&mut |_,_| {});
    assert!(page.world().page_bar().is_none());
}

fn album(html: &str, cached: bool) -> Tab {
    with_catalogue(html, cached, None)
}

fn with_catalogue(html: &str, cached: bool, catalogue: Option<web::pictures::Catalogue>) -> Tab {
    NOW.with(|now| now.set(0.0));
    let view = View { width: 360.0, height: 240.0, dark: false, bar: Default::default() };
    let mut shared = Shared::default();
    for path in ["C:/Windows/Fonts/LiberationSans-Regular.ttf", "/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf"] {
        if let Ok(data) = std::fs::read(path) {
            shared.fonts.add(web::font::ttf::Face::open(Box::new(data), 0).unwrap());
            break;
        }
    }
    web::font::signs().into_iter().for_each(|f| shared.fonts.add(f));
    let mut tab = Tab::new(Rc::new(RefCell::new(shared)), SYSTEM, view, 12 << 20, 1 << 20);
    assert!(tab.open("https://test.example/article"));
    deliver(&mut tab, if cached { "<!doctype html><body>First" } else { html });
    idle(&mut tab, 0.0);
    if cached {
        assert!(tab.rest());
        assert!(tab.restore_html("https://test.example/article", html.as_bytes()));
        tab.page.as_mut().unwrap().world().pictures.catalogue = catalogue;
        idle(&mut tab, 10.0);
    }
    tab
}

fn frame(tab: &mut Tab, y: f32) -> Vec<u16> {
    let page = tab.page.as_mut().unwrap();
    let w = page.world();
    w.scroll_to(w.dom.html(), 0.0, y);
    let width = w.view.width as usize;
    let mut pixels = vec![0; width * w.view.height as usize];
    w.brush.forget();
    page.paint(&mut |[left, top, right, _], dots| {
        let span = (right - left) as usize;
        for (i, row) in dots.chunks_exact(span).enumerate() {
            let at = (top as usize + i) * width + left as usize;
            pixels[at..at + span].copy_from_slice(row);
        }
    });
    pixels
}

#[test]
fn fixed_overlay_and_pan_match_complete_frame() {
    let mut tab = resume();
    deliver(&mut tab, "<!doctype html><body style='margin:0'><div style='height:3000px;background:#ffe000'></div><div style='position:fixed;left:16px;bottom:20px;width:64px;height:64px;background:#0000ff'></div>");
    idle(&mut tab,20.0);
    // Вне режима ввода бегунок убран, как и в предпросмотре ленты.
    let plain = |tab: &mut Tab, y:f32| {
        let w = tab.page.as_mut().unwrap().world();
        w.scroll_to(w.dom.html(),0.0,y);
        w.bar_seen = false;
        frame(tab,y)
    };
    let mut strip = plain(&mut tab,0.0);
    let w = tab.page.as_mut().unwrap().world();
    let pin = w.pan_layer().unwrap().unwrap();
    assert_eq!(pin.area,[16,636,80,700]);
    assert!(pin.dots.iter().all(|c| *c==0xff0000ff));
    for (row,n) in [(636,24),(660,24),(684,16),(720,24),(744,16)] {
        w.pan_rows(&mut None,row,n,&mut |p| {
            let from = row as usize*1280;
            if from==strip.len() {strip.extend_from_slice(p)}
            else {strip[from..from+p.len()].copy_from_slice(p)}
        });
    }
    // При снятии дополнительной плоскости уже самый первый пакет
    // обязан содержать значок целиком. Весь экран выводить не нужно.
    let mut resumed = strip[40*1280..].to_vec();
    let w = tab.page.as_mut().unwrap().world();
    w.scroll_to(w.dom.html(),0.0,40.0);
    w.bar_seen = false;
    w.brush.shifted();
    let mut sent = 0;
    w.paint_moving(&mut |[l,t,r,b], dots| {
        if sent == 0 { assert!(l<=16 && t<=636 && r>=80 && b>=700) }
        assert!(dots.len()<=1280*24);
        sent += dots.len();
        let stride = (r-l) as usize;
        for (i,line) in dots.chunks_exact(stride).enumerate() {
            let at = (t as usize+i)*1280+l as usize;
            resumed[at..at+stride].copy_from_slice(line);
        }
    }, Some(web::paint::MoveRows {top:48,bottom:720,copy:&mut |_,_,_| panic!("duplicate scroll")}));
    assert!(sent>0 && resumed==plain(&mut tab,40.0));
    for y in [0,10,20,30,40,20,0] {
        let mut shown = strip[y*1280..(y+720)*1280].to_vec();
        assert!(!shown.contains(&0x001f));
        for row in 636..700 {shown[1280*row+16..1280*row+80].fill(0x001f)}
        let full = plain(&mut tab,y as f32);
        assert!(shown==full, "first mismatch at {:?} y={y}", shown.iter().zip(full).position(|(&a,b)|a!=b));
    }
}

#[test]
fn reading_bands_match_live_after_jumps_and_reflow() {
    let mut html = String::from(r#"<!doctype html><style>body{margin:0}p{margin:4px;line-height:20px}
      .bar{position:fixed;right:2px;top:3px}.cut{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
      </style><body><div class=bar>Fixed</div><div style="overflow:auto;height:44px"><div style="height:600px">Inner</div></div>"#);
    for i in 0..96 {
        html += &format!("<p><a id='id{i}' href='/more/{i}'>Строка {i} с <b>текстом</b> и длинной ссылкой из нескольких слов</a> — конец</p><p class=cut>abcdefghijklmnopqrstuvwxyz 0123456789 ещё несколько слов</p>");
    }
    let mut live = album(&html, false);
    let mut copy = album(&html, true);
    for width in [360.0, 264.0, 360.0] {
        let view = View { width, height: 240.0, dark: false, bar: Default::default() };
        for tab in [&mut live, &mut copy] { tab.resize(view); }
        for y in [0.0, 9050.0, 1741.0, 540.0, 20000.0, 0.0] {
            let expected = frame(&mut live, y);
            let actual = frame(&mut copy, y);
            assert!(actual == expected, "width {width}, y {y}, {} pixels", actual.iter().zip(&expected).filter(|(a,b)| a!=b).count());
            let w = copy.page.as_mut().unwrap().world();
            let (all, cold, raw, packed) = w.layout.window_stats();
            assert!(cold > all / 2 && packed < raw && raw > 4096, "{all} {cold} {raw} {packed}");
            let other = live.page.as_mut().unwrap().world();
            assert_eq!(other.layout.window_stats(), (0,0,0,0));
            assert_eq!(w.layout.scroll_room(w.layout.root), other.layout.scroll_room(other.layout.root));
            let ids = |world: &mut web::world::World| world.dom.by_id(world.dom.body(), "id65");
            let (link, original) = (ids(w), ids(other));
            assert_ne!(link, 0);
            assert_eq!(w.screen_rects(link), other.screen_rects(original));
            assert_eq!(w.site_scripts, 0);
        }
        let w = copy.page.as_mut().unwrap().world();
        let link = w.dom.by_id(w.dom.body(), "id65");
        let rect = w.screen_rects(link)[0];
        w.scroll_to(w.dom.html(), 0.0, rect[1] - 25.0);
        // Проверка мыши идёт перед первой отрисовкой новой позиции.
        let rect = w.screen_rects(link)[0];
        assert_eq!(w.hit(rect[0] + 3.0, rect[1] + 5.0), link);
    }
}

#[test]
fn snapshot_reads_only_visible_rasters_and_evicts_distant_pixels() {
    use web::{layout::Natural, pictures::{Raster, Format, File}, paint::ink::Dots};
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering::SeqCst}};
    let reads = Arc::new(AtomicUsize::new(0));
    let calls = reads.clone();
    let catalogue: web::pictures::Catalogue = Box::new(move |url| {
        assert!(url.ends_with("/a") || url.ends_with("/b"));
        let count = calls.clone();
        let read = Arc::new(move || { count.fetch_add(1, SeqCst); Some(vec![7]) });
        let natural = Natural { width: Some(64.0), height: Some(64.0), ratio: Some(1.0), base: None };
        Some(Raster { format: Format::Png, natural, read })
    });
    let mut tab = with_catalogue("<!doctype html><body><img src='/a'><div style='height:2000px'></div><img loading='lazy' src='/b'>", true, Some(catalogue));
    assert!(tab.requests().is_empty());
    assert_eq!(tab.page.as_mut().unwrap().world().pictures.get(2).unwrap().size, (64.0, 64.0));
    for (n, y) in [0.0, 3000.0, 0.0].into_iter().enumerate() {
        frame(&mut tab, y);
        let page = tab.page.as_mut().unwrap();
        assert_eq!(page.world().stock.bytes(), 0);
        assert_eq!(reads.load(SeqCst), n);
        let Some((wish, File::Section(read))) = page.wish() else { panic!("нет участка") };
        assert_eq!(wish.number, if n==1 {2} else {1});
        assert_eq!(read().unwrap(), vec![7]);
        assert!(page.wish().is_none());
        let mut dots = page.world().stock.pool.block::<u16>(4096).unwrap();
        dots.fill_zero(4096);
        page.unpacked(wish, Some(Arc::new(Dots { serial:1, width:64, height:64, stride:64, dots, solid:None })));
        frame(&mut tab, y);
        assert_eq!(tab.page.as_mut().unwrap().world().stock.bytes(), 8192);
    }
    assert!(tab.requests().is_empty());
}

#[test]
fn cold_link_navigates_without_site_script() {
    let mut tab = album("<!doctype html><body>First<div style='height:2000px'></div><a id='go' href='/via-snapshot'>Открыть</a><div style='height:700px'></div>", true);
    frame(&mut tab, 0.0);
    let page = tab.page.as_mut().unwrap();
    let w = page.world();
    assert!(w.layout.window_stats().1 > 0);
    let id = w.dom.by_id(w.dom.body(), "go");
    let y = w.screen_rect(id).unwrap()[1];
    w.scroll_to(w.dom.html(), 0.0, y - 40.0);
    let rect = w.screen_rect(id).unwrap();
    let (x, y) = (rect[0] + 3.0, rect[1] + 3.0);
    page.press(true, x, y, 0, 1, 0);
    page.press(false, x, y, 0, 0, 0);
    idle(&mut tab, 100.0);
    let requests = tab.requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].page);
    assert_eq!(requests[0].url.text(), "https://test.example/via-snapshot");
    assert_eq!(tab.page.as_mut().unwrap().world().site_scripts, 0);
}

#[test]
fn missing_section_keeps_extent_and_never_uses_network() {
    use web::{layout::Natural, pictures::{Raster, Format, State, File}};
    let catalogue: web::pictures::Catalogue = Box::new(|_| {
        let natural = Natural { width: Some(110.0), height: Some(270.0), ratio: None, base: None };
        Some(Raster { format: Format::Png, natural, read: std::sync::Arc::new(|| None) })
    });
    let mut tab = with_catalogue("<!doctype html><body><img alt='Missing' src='/gone'><p>Next</p>", true, Some(catalogue));
    let before = frame(&mut tab, 0.0);
    let page = tab.page.as_mut().unwrap();
    let w = page.world();
    let room = w.layout.scroll_room(w.layout.root);
    let Some((wish, File::Section(read))) = page.wish() else { panic!("нет участка") };
    assert!(read().is_none());
    page.unpacked(wish, None);
    assert!(frame(&mut tab, 0.0) != before);
    let page = tab.page.as_mut().unwrap();
    let w = page.world();
    assert_eq!(w.pictures.get(1).unwrap().state, State::Broken);
    assert_eq!(w.layout.scroll_room(w.layout.root), room);
    assert!(page.wish().is_none());
    assert!(tab.requests().is_empty());
}

#[test]
fn first_snapshot_frame_skips_images_above_saved_position() {
    use web::{layout::Natural, pictures::{Raster, Format}};
    let mut tab = album("<!doctype html><body><div style='height:3000px'></div>", false);
    frame(&mut tab, 2000.0);
    assert!(tab.rest());
    let html = format!("<!doctype html><body style='margin:0'><img src='/top'>{}<img src='/target'><div style='height:500px'></div>", "<div style='height:1px'></div>".repeat(1970));
    assert!(tab.restore_html("https://test.example/article", html.as_bytes()));
    tab.page.as_mut().unwrap().world().pictures.catalogue = Some(Box::new(|_| {
        Some(Raster { format: Format::Png, natural: Natural { width:Some(64.0), height:Some(64.0), ratio:None, base:None }, read:std::sync::Arc::new(|| None) })
    }));
    for _ in 0..500 {
        tab.step();
        tab.frame();
        let page = tab.page.as_mut().unwrap();
        if !page.is_ready() { continue }
        assert!(page.is_loaded());
        assert_eq!(page.world().layout.scroll.1, 2000.0);
        page.paint(&mut |_, _| {});
        let (wish, _) = page.wish().unwrap();
        assert_eq!(wish.number, 2);
        assert!(page.wish().is_none());
        return;
    }
    panic!("снимок не готов");
}

#[test]
fn vm_pressure_keeps_script_layout_and_cancels_pending_fetch() {
    let mut tab = resume();
    deliver(&mut tab, r#"<!doctype html><body style="margin:0"><noscript>
          <div style="height:600px"></div></noscript><div id="list"></div>
          <script>document.getElementById('list').style.height='3000px';fetch('/later')</script>"#);
    idle(&mut tab, 200.0);
    idle(&mut tab, 2200.0);
    assert_eq!(position(&mut tab), 630.0);
    let req = tab.requests();
    assert_eq!(req.len(), 1);
    let round = tab.round();
    let page = tab.page.as_mut().unwrap();
    let w = page.world();
    let body = w.dom.body();
    let rect = w.screen_rect(body);
    page.enter(|vm| vm.over = true);
    assert_eq!(tab.step_observed(|p| assert_eq!(p.pressure().0, "VM")), Some(0.0));
    let w = tab.page.as_mut().unwrap().world();
    assert!(w.waiting.is_empty() && w.sent.is_empty());
    tab.answer(req[0].id, Answer::default());
    assert_eq!(tab.dropped(), vec![req[0].id]);
    idle(&mut tab, 2600.0);
    assert!(tab.is_reading() && tab.requests().is_empty());
    assert_eq!(tab.round(), round);
    assert_eq!(position(&mut tab), 630.0);
    assert_eq!(tab.page.as_mut().unwrap().world().screen_rect(body), rect);
}
