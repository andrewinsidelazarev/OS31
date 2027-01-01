//! Окно: таймеры, запросы, история, скрипты страницы — и действия `$`, на которых стоит prelude.js.
use super::*;
use crate::{
    charset::{Charset, decode},
    css::{sheet, token::{Token, Tokens}},
    net::{Purpose, Request},
    url::{self, Url},
    world::{CALLS, Leave, Loading, Order, ScrollTarget, Task, Timer, Visit},
};
use js::{packed::Packed, std::typed::bytes, strings::Chars};

// `PRELUDE` — сжатый prelude.js: его готовит build.rs.
include!(concat!(env!("OUT_DIR"), "/prelude.rs"));

/// Позвать функцию из prelude.js; её собственные ошибки уже разобраны внутри.
pub fn call(vm: &mut Vm, function: Value, args: &[Value]) -> Value {
    match vm.call(function, Value::UNDEF, args) {
        Ok(value) => value,
        Err(thrown) => {
            report(vm, thrown);
            Value::UNDEF
        }
    }
}
/// Ошибка в скрипте: сказать странице (`window.onerror`) и журналу.
pub fn report(vm: &mut Vm, thrown: js::Thrown) {
    let run = world(vm).calls.report;
    if thrown == js::STOP || !vm.is_callable(run) || vm.call(run, Value::UNDEF, &[thrown.0]).is_err() {
        let text = vm.describe(thrown);
        world(vm).say("error", text);
    }
}

// ───────── Скрипты страницы ─────────

/// Разобраться с узлами, которые вошли в документ и вышли из него.
pub fn arrivals(vm: &mut Vm) -> Res<()> {
    loop {
        let world = world(vm);
        if world.dom.arrived.is_empty() && world.dom.left.is_empty() {
            return Ok(());
        }
        // Узел мог войти и сразу выйти: смотрим, где он сейчас. Номера берём по одному: остальные пусть держит список.
        if !world.dom.left.is_empty() {
            let id = world.dom.left.remove(0);
            let node = &world.dom[id];
            if node.is(n::style) || node.is(n::link) {
                world.sheets_changed = true;
            } else if node.is_element() && node.flags & flag::UPGRADED != 0 {
                let (run, node) = (world.calls.leave, wrap(vm, id));
                call(vm, run, &[node]);
            }
            continue;
        }
        let id = world.dom.arrived.remove(0);
        let node = &world.dom[id];
        if !node.is_element() {
            continue;
        }
        match node.tag {
            n::script if node.space == Space::Html || node.space == Space::Svg => {
                if node.connected() && node.flags & (flag::PARSED | flag::STARTED) == 0 {
                    start_script(vm, id, false)?;
                }
            }
            n::style | n::link | n::base | n::meta if node.space == Space::Html => {
                world.sheets_changed = true;
                let rel = node.attr(n::rel).unwrap_or("").to_ascii_lowercase();
                // Заранее ничего не грузим, но страница часто ждёт, что «загрузка заранее» закончится.
                if node.tag == n::link && rel.split_ascii_whitespace().any(|word| matches!(word, "preload" | "modulepreload" | "prefetch")) && node.has_attr(n::href) {
                    world.tasks.push_back(Task::Fire(id, "load"));
                }
            }
            n::img => world.load_picture(id),
            n::source => {
                let up = node.parent;
                let image = world.dom.children(up).find(|child| world.dom[*child].is(n::img));
                if let Some(image) = image {
                    world.load_picture(image);
                }
            }
            tag if world.dom.names.text(tag).contains('-') && node.connected() && world.custom.iter().any(|one| one.0 == tag) => {
                let (run, node) = (world.calls.arrive, wrap(vm, id));
                call(vm, run, &[node]);
            }
            _ => {}
        }
    }
}
/// Копия дерева: среди узлов бывают свои элементы страницы.
pub fn upgrade_below(_: &mut Vm, _: Id) -> Res<()> {
    // Копия вне документа ждёт своего часа: класс для неё запустится, когда она попадёт на страницу.
    Ok(())
}
/// Что за скрипт: обычный, модуль или вовсе не для нас (`type="application/json"`).
fn script_kind(world: &World, id: Id) -> Option<bool> {
    let node = &world.dom[id];
    let kind = node.attr(n::r#type).unwrap_or("").trim().to_ascii_lowercase();
    match kind.as_str() {
        "module" => Some(true),
        "" | "text/javascript" | "application/javascript" | "application/x-javascript" | "text/ecmascript" | "application/ecmascript" | "text/javascript1.5" | "text/jscript" => if node.has_attr(n::nomodule) { None } else { Some(false) },
        _ => None,
    }
}
/// Запустить скрипт, который стоит в документе. Ответ `true` — разбору страницы надо его дождаться.
pub fn start_script(vm: &mut Vm, id: Id, parsed: bool) -> Res<bool> {
    let world = world(vm);
    if world.scripts_off {
        return Ok(false);
    }
    let node = &world.dom[id];
    if node.attr(n::r#type).is_some_and(|kind| kind.trim().eq_ignore_ascii_case("importmap")) {
        world.dom[id].flags |= flag::STARTED;
        let text = world.dom.text_of(id);
        crate::modules::read_map(vm, &text)?;
        return Ok(false);
    }
    let Some(module) = script_kind(world, id) else { return Ok(false) };
    let node = &world.dom[id];
    let source = node.attr(n::src).or(node.attr(n::xlink_href)).map(String::from);
    let text = if source.is_none() { world.dom.text_of(id) } else { String::new() };
    if source.is_none() && text.trim().is_empty() {
        return Ok(false);
    }
    let node = &mut world.dom[id];
    node.flags |= flag::STARTED;
    let (wants_async, wants_defer) = (node.has_attr(n::r#async), node.has_attr(n::defer));
    let order = match parsed {
        true if wants_async => Order::Any,
        true if wants_defer && source.is_some() || module => Order::After,
        true => Order::Now,
        false if !wants_async && node.flags & flag::IN_ORDER != 0 => Order::Queue,
        false => Order::Any,
    };
    let Some(source) = source else {
        let url = world.url.text();
        // Скрипт прямо в странице исполняется сразу; модуль и такой ждёт конца разбора.
        if module {
            let root = crate::modules::inline(vm, text);
            let gathered = crate::modules::gathered(vm, root);
            world.scripts.push(Loading { node: id, module: Some(root), gathered, order, url, text: None, kept: 0, failed: false });
            return Ok(false);
        }
        if parsed && world.sheets_wait() {
            world.scripts.push(Loading { node: id, module: None, gathered: false, order: Order::Now, url, text: Some(js::packed::Store::Whole(text.into_bytes())), kept: 0, failed: false });
            return Ok(true);
        }
        run_script(vm, id, text.into_bytes(), 0, &url);
        return Ok(false);
    };
    let url = world.full_url(source.trim()).filter(|_| !source.trim().is_empty());
    let Some(url) = url else {
        world.tasks.push_back(Task::Fire(id, "error"));
        return Ok(false);
    };
    let mut script = Loading { node: id, module: None, gathered: false, order, url: url.text(), text: None, kept: 0, failed: false };
    if module {
        let root = crate::modules::file(world, url);
        (script.module, script.gathered) = (Some(root), crate::modules::gathered(vm, root));
        world.scripts.push(script);
    } else {
        world.scripts.push(script);
        world.send(Request::new(url, Purpose::Script(id)));
    }
    Ok(order == Order::Now)
}
/// `kept` — номер, под которым такой же текст лежит на диске; 0 — его там нет.
pub fn run_script(vm: &mut Vm, id: Id, text: Vec<u8>, kept: u64, url: &str) {
    let world = world(vm);
    if world.scripts_off { return }
    world.site_scripts += 1;
    let outer = core::mem::replace(&mut world.current_script, id);
    let result = vm.load(text, url).and_then(|script| {
        if let Some(info) = vm.scripts.last_mut() {
            info.kept = kept;
        }
        let function = vm.closure(script, Value(0), Value::UNDEF);
        vm.call(function, Value::UNDEF, &[])
    });
    if let Err(thrown) = result {
        report(vm, thrown);
    }
    world.current_script = outer;
}

// ───────── Действия `$` ─────────

fn flag_of(vm: &mut Vm, call: &Call, index: usize) -> bool {
    vm.truth(call.at(index))
}
fn string(vm: &mut Vm, call: &Call, index: usize) -> Res<String> {
    vm.string_of(call.at(index))
}
fn array_text(vm: &mut Vm, parts: &[&str]) -> Value {
    let array = vm.new_array();
    for part in parts {
        let part = vm.text(part);
        vm.push(array, part);
    }
    array
}
fn array_numbers(vm: &mut Vm, numbers: &[f32]) -> Value {
    let array = vm.new_array();
    for number in numbers {
        let number = vm.number(*number as f64);
        vm.push(array, number);
    }
    array
}
pub fn new_bytes(vm: &mut Vm, from: &[u8]) -> Res<Value> {
    let buffer = vm.new_buffer(from.len() as u32)?;
    if let Some(to) = bytes(buffer) {
        to.copy_from_slice(from);
    }
    Ok(buffer)
}
/// Скрытое свойство: `hide(object, key, value)`; отвечает самим значением.
fn hide(vm: &mut Vm, call: &Call) -> Res<Value> {
    let key = vm.to_key(call.at(1))?;
    vm.define(call.at(0), key, js::Desc::data(call.at(2), HIDDEN))?;
    Ok(call.at(2))
}
/// Показать класс странице: имя в `window`, а его функции видны перебором, как положено объектам браузера.
fn expose(vm: &mut Vm, call: &Call) -> Res<Value> {
    let class = call.at(1);
    let proto = vm.get_text(class, "prototype")?;
    visible(vm, proto);
    if call.at(0).is_string() {
        let name = string(vm, call, 0)?;
        vm.hidden(vm.global, &name, class);
        vm.tag(proto, &name);
    }
    Ok(class)
}
pub fn visible(vm: &mut Vm, proto: Value) {
    let maker = vm.name("constructor");
    let list: Vec<(Value, u32)> = js::objects::keys_of(shape_of(proto.0)).collect();
    for (key, _) in list {
        if key.is_symbol() || key == maker {
            continue;
        }
        if let Some(own) = vm.own(proto.0, key) {
            vm.put(proto, key, own.value, own.flags | E);
        }
    }
}
fn add_timer(vm: &mut Vm, call: &Call, repeat: bool) -> Res<Value> {
    let run = if vm.is_callable(call.at(0)) {
        call.at(0)
    } else {
        // Старый способ: `setTimeout("код", 100)`.
        let text = string(vm, call, 0)?;
        let (maker, text) = (vm.get_text(vm.global, "Function")?, vm.text(&text));
        vm.construct(maker, &[text], maker)?
    };
    let wait = vm.to_number(call.at(1))?;
    let wait = if wait > 0.0 { wait.min(2_147_483_647.0) } else { 0.0 };
    let world = world(vm);
    let id = world.new_id();
    let every = if repeat { wait.max(4.0) } else { -1.0 };
    let due = world.now() + if repeat { every } else { wait };
    world.timers.push(Timer { id, due, every, run, args: call.args().iter().skip(2).copied().collect() });
    Ok(Value::int(id as i32))
}
fn clear_timer(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = vm.to_i32(call.at(0))? as u32;
    world(vm).timers.retain(|timer| timer.id != id);
    Ok(Value::UNDEF)
}
fn next_frame(vm: &mut Vm, call: &Call) -> Res<Value> {
    let run = vm.need_function(call.at(0))?;
    let world = world(vm);
    let id = world.new_id();
    world.frames.push((id, run));
    Ok(Value::int(id as i32))
}
fn drop_frame(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = vm.to_i32(call.at(0))? as u32;
    world(vm).frames.retain(|frame| frame.0 != id);
    Ok(Value::UNDEF)
}
fn micro(vm: &mut Vm, call: &Call) -> Res<Value> {
    let run = vm.need_function(call.at(0))?;
    vm.jobs.push_back(js::Job {
        run: |vm, with| {
            if let Err(thrown) = vm.call(with[0], Value::UNDEF, &[]) {
                report(vm, thrown);
            }
            Ok(())
        },
        with: [run, Value::UNDEF, Value::UNDEF, Value::UNDEF],
    });
    Ok(Value::UNDEF)
}
fn task(vm: &mut Vm, call: &Call) -> Res<Value> {
    world(vm).tasks.push_back(Task::Call(call.at(0)));
    Ok(Value::UNDEF)
}
/// Исполнить накопившиеся обещания прямо сейчас.
pub fn rest(vm: &mut Vm) {
    while let Err(thrown) = vm.run_jobs() {
        if thrown == js::STOP {
            vm.jobs.clear();
            return;
        }
        report(vm, thrown);
    }
}
/// Ошибка по частям: коротко, адрес, строка, столбец, подробно.
fn report_parts(vm: &mut Vm, call: &Call) -> Res<Value> {
    let full = vm.describe(js::Thrown(call.at(0)));
    let mut short = String::from(full.lines().next().unwrap_or(""));
    let (mut url, mut line, mut column) = (String::new(), 0, 0);
    // Во второй строке — место: `at имя (адрес:строка:столбец)`.
    if let Some(place) = full.lines().nth(1) {
        let place = place.trim().trim_start_matches("at ").trim_end_matches(')');
        let place = place.rsplit('(').next().unwrap_or(place);
        let mut parts = place.rsplitn(3, ':');
        column = parts.next().and_then(|text| text.parse().ok()).unwrap_or(0);
        line = parts.next().and_then(|text| text.parse().ok()).unwrap_or(0);
        url = parts.next().unwrap_or("").into();
    }
    if short.is_empty() {
        short = "Script error.".into();
    }
    let array = array_text(vm, &[&short, &url]);
    vm.push(array, Value::int(line));
    vm.push(array, Value::int(column));
    let full = vm.text(&full);
    vm.push(array, full);
    Ok(array)
}
fn log(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (level, text) = (string(vm, call, 0)?, string(vm, call, 1)?);
    let level = ["error", "warn", "info", "debug"].into_iter().find(|one| *one == level).unwrap_or("log");
    world(vm).say(level, text);
    Ok(Value::UNDEF)
}
/// Значения для `console.log` одной строкой; `%s`, `%d`, `%o`, `%c` в первой заменяются следующими.
fn format(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut list = Vec::new();
    vm.for_of(call.at(0), |_, value| {
        list.push(value);
        Ok(())
    })?;
    let mark = vm.temps.len();
    vm.temps.extend(&list);
    let mut line = String::new();
    let mut rest = list.iter();
    if let Some(first) = list.first().filter(|first| first.is_string()) {
        rest.next();
        let first = vm.string_of(*first)?;
        let mut parts = first.split('%');
        line.push_str(parts.next().unwrap_or(""));
        for part in parts {
            let kind = part.chars().next().unwrap_or(' ');
            match (kind, matches!(kind, 's' | 'd' | 'i' | 'f' | 'o' | 'O' | 'c').then(|| rest.next()).flatten()) {
                ('c', Some(_)) => line.push_str(&part[1..]),
                (_, Some(value)) => {
                    line.push_str(&print(vm, *value));
                    line.push_str(&part[1..]);
                }
                _ => {
                    line.push('%');
                    line.push_str(part);
                }
            }
        }
    }
    for value in rest {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&print(vm, *value));
    }
    vm.temps.truncate(mark);
    Ok(vm.text(&line))
}
fn print(vm: &mut Vm, value: Value) -> String {
    if value.is_class(class::ERROR) {
        return vm.describe(js::Thrown(value));
    }
    if value.is_object() && !vm.is_callable(value) && node_of(value) == 0
        && let Ok(text) = js::std::json::write(vm, value)
        && text.is_string()
    {
        return vm.string_of(text).unwrap_or_default();
    }
    if node_of(value) != 0 {
        let dom = &world(vm).dom;
        return dom.outer_html(node_of(value)).chars().take(200).collect();
    }
    vm.string_of(value).unwrap_or_else(|_| vm.about(value))
}
fn url_parts(vm: &mut Vm, url: Option<Url>) -> Value {
    let Some(url) = url else { return Value::NULL };
    let parts: Vec<String> = ["href", "protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash"].iter().map(|part| url.get(part)).chain([url.origin()]).collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    array_text(vm, &parts)
}
fn parse_url(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = string(vm, call, 0)?;
    let base = if call.at(1).is_nullish() {
        None
    } else {
        let base = string(vm, call, 1)?;
        match Url::parse(&base, None) {
            Some(base) => Some(base),
            None => return Ok(Value::NULL),
        }
    };
    let url = Url::parse(&text, base.as_ref());
    Ok(url_parts(vm, url))
}
fn change_url(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (text, part, value) = (string(vm, call, 0)?, string(vm, call, 1)?, string(vm, call, 2)?);
    let url = Url::parse(&text, None).map(|mut url| {
        url.set(&part, &value);
        url
    });
    Ok(url_parts(vm, url))
}
fn address(vm: &mut Vm, _: &Call) -> Res<Value> {
    let url = world(vm).url.text();
    Ok(vm.text(&url))
}
fn encode_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = string(vm, call, 0)?;
    new_bytes(vm, text.as_bytes())
}
fn decode_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    let label = if call.at(1).is_nullish() { String::new() } else { string(vm, call, 1)? };
    let charset = Charset::find(&label).unwrap_or_default();
    // Ответ сервера бывает длинным. Не поместился — виноват, скорее всего, мусор: убираем и пробуем ещё раз, а не говорим странице, что текста нет.
    vm.make_room(bytes(call.at(0)).map_or(0, |from| from.len() * 2) + 16);
    let Some(from) = bytes(call.at(0)) else { return Ok(vm.empty) };
    let text = decode(from, charset);
    vm.text_or_error(&text)
}
fn base64(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = url::to_base64(bytes(call.at(0)).unwrap_or_default());
    Ok(vm.text(&text))
}
fn btoa(vm: &mut Vm, call: &Call) -> Res<Value> {
    let value = vm.to_string(call.at(0))?;
    let codes: Option<Vec<u8>> = match vm.chars(value) {
        Chars::Narrow(codes) => Some(codes.to_vec()),
        Chars::Wide(codes) => codes.iter().map(|code| u8::try_from(*code).ok()).collect(),
    };
    match codes {
        Some(codes) => {
            let text = url::to_base64(&codes);
            Ok(vm.text(&text))
        }
        None => Err(dom_error(vm, "InvalidCharacterError", "The string to be encoded contains characters outside of the Latin1 range.")),
    }
}
fn atob(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = string(vm, call, 0)?;
    match url::from_base64(text.as_bytes()) {
        Some(codes) => Ok(vm.chars_value(Chars::Narrow(&codes))),
        None => Err(dom_error(vm, "InvalidCharacterError", "The string to be decoded is not correctly encoded.")),
    }
}
fn keep_blob(vm: &mut Vm, call: &Call) -> Res<Value> {
    let kind = string(vm, call, 1)?;
    let world = world(vm);
    let url = alloc::format!("blob:{}/{:08x}-0000-4000-8000-{:012x}", world.url.origin(), world.new_id(), world.origin as u64);
    world.blobs.insert(url.clone(), (bytes(call.at(0)).unwrap_or_default().to_vec(), kind));
    Ok(vm.text(&url))
}
fn request(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (method, text) = (string(vm, call, 0)?, string(vm, call, 1)?);
    let mut headers = Vec::new();
    let mut name = None;
    vm.for_of(call.at(2), |vm, value| {
        let text = vm.string_of(value)?;
        match name.take() {
            None => name = Some(text),
            Some(name) => headers.push((name, text)),
        }
        Ok(())
    })?;
    let cookies = flag_of(vm, call, 4);
    let world = world(vm);
    let id = world.new_id();
    let Some(url) = Url::parse(&text, None) else { return Ok(Value::int(id as i32)) };
    let own = world.url.origin();
    let foreign = url.origin() != own;
    let forbidden = ["host", "cookie", "content-length", "connection", "origin", "referer", "user-agent", "accept-encoding", "transfer-encoding"];
    headers.retain(|header: &(String, String)| !forbidden.contains(&header.0.to_ascii_lowercase().as_str()));
    let request = Request { id, url, method, headers, body: bytes(call.at(3)).unwrap_or_default().to_vec(), purpose: Purpose::Program(call.at(5)), cookies, origin: Some(own.clone()), hops: 0, picture_retries: 0 };
    if foreign && request.needs_asking() {
        // Чужой сайт сначала спрашивают, согласен ли он принять такой запрос.
        let mut ask = Request::new(request.url.clone(), Purpose::Script(0));
        ask.id = id;
        ask.method = "OPTIONS".into();
        ask.cookies = false;
        ask.origin = Some(own);
        ask.set("Access-Control-Request-Method", &request.method);
        let names: Vec<String> = request.headers.iter().map(|header| header.0.to_ascii_lowercase()).filter(|name| !matches!(name.as_str(), "accept" | "accept-language")).collect();
        if !names.is_empty() {
            ask.set("Access-Control-Request-Headers", &names.join(","));
        }
        ask.purpose = Purpose::Ask(alloc::boxed::Box::new(request));
        world.send(ask);
    } else {
        world.send(request);
    }
    Ok(Value::int(id as i32))
}
fn abort(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = vm.to_i32(call.at(0))? as u32;
    world(vm).abort(id);
    Ok(Value::UNDEF)
}
/// Отдельный документ из текста HTML.
fn parse_html(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = string(vm, call, 0)?;
    let title = if call.at(1).is_nullish() { None } else { Some(string(vm, call, 1)?) };
    let dom = &mut world(vm).dom;
    let document = dom.new_document();
    let quirks = dom.quirks;
    let mut parser = crate::html::Parser::new(true);
    parser.document = document;
    parser.feed(&text);
    parser.close();
    // Скрипты чужого документа не исполняются.
    while let crate::html::Stop::Script(_) = parser.run(dom) {}
    dom.quirks = quirks;
    if let Some(title) = title {
        let found = dom.below(document).find(|id| dom[*id].is(n::title));
        if let Some(found) = found {
            let text = dom.text_node(title);
            dom.append(found, text);
        }
    }
    Ok(wrap(vm, document))
}
fn parse_xml(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (text, sort) = (string(vm, call, 0)?, string(vm, call, 1)?);
    let dom = &mut world(vm).dom;
    let document = dom.new_document();
    crate::xml::read(dom, document, &text);
    dom[document].text = sort; // `document.contentType`
    Ok(wrap(vm, document))
}
/// Верхний слой: `$.raise(node, true)` — поставить туда, `false` — убрать, без второго слова — там ли узел сейчас.
fn raise(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, yes) = (node_of(call.at(0)), call.at(1));
    let dom = &mut world(vm).dom;
    if !yes.is_nullish() {
        dom.raise(id, yes == Value::TRUE);
        world(vm).redraw = true;
    }
    Ok(Value::bool(world(vm).dom[id].flags & crate::dom::flag::TOP != 0))
}
/// `transform` текстом → шесть чисел матрицы. Непонятный текст — `null`.
fn matrix(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = string(vm, call, 0)?;
    let text = if text.trim().is_empty() { "none" } else { &*text };
    let Some(val) = crate::css::value::parse(text).and_then(|items| crate::css::props::check(crate::css::props::p::transform, &items)) else { return Ok(Value::NULL) };
    let list = vm.new_array();
    for number in crate::css::shape::matrix(&val, 0.0, 0.0) {
        let number = vm.number(number as f64);
        vm.push(list, number);
    }
    Ok(list)
}
fn xml_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut text = String::new();
    world(vm).dom.xml_text(node_of(call.at(0)), None, &mut text);
    vm.text_or_error(&text)
}
fn view(vm: &mut Vm, call: &Call) -> Res<Value> {
    let which = vm.to_i32(call.at(0))?;
    let world = world(vm);
    let number = match which {
        0 => world.view.width,
        1 => world.view.height,
        2 => world.layout.scroll.0,
        _ => world.layout.scroll.1,
    };
    Ok(vm.number(number as f64))
}
fn rect(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = node_of(call.at(0));
    if id == 0 || !world(vm).dom[id].is_element() {
        return Ok(Value::NULL);
    }
    let rect = world(vm).screen_rect(id);
    Ok(rect.map_or(Value::NULL, |rect| array_numbers(vm, &rect)))
}
/// Место внутри полей: сдвиг, размер содержимого и размер вместе с рамкой.
fn inner(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = node_of(call.at(0));
    let world = world(vm);
    let Some((sizes, rect)) = world.used_sizes(id).zip(world.screen_rect(id)) else { return Ok(Value::NULL) };
    Ok(array_numbers(vm, &[sizes.padding[3], sizes.padding[0], sizes.width, sizes.height, rect[2], rect[3]]))
}
fn scroll(vm: &mut Vm, call: &Call) -> Res<Value> {
    let by = flag_of(vm, call, 0);
    let now = world(vm).layout.scroll;
    let mut to = now;
    if call.at(1).is_object() {
        for (name, place) in [("left", &mut to.0), ("top", &mut to.1)] {
            let value = vm.get_text(call.at(1), name)?;
            if value != Value::UNDEF {
                *place = vm.to_number(value)? as f32 + if by { *place } else { 0.0 };
            }
        }
    } else {
        let (x, y) = (vm.to_number(call.at(1))? as f32, vm.to_number(call.at(2))? as f32);
        to = if by { (now.0 + x, now.1 + y) } else { (x, y) };
    }
    let html = world(vm).dom.html();
    world(vm).scroll_to(html, to.0, to.1);
    Ok(Value::UNDEF)
}
fn focused(vm: &mut Vm, _: &Call) -> Res<Value> {
    let id = world(vm).live.focus;
    Ok(if id != 0 && world(vm).dom[id].connected() { wrap(vm, id) } else { Value::NULL })
}
fn set_focus(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, visible) = (node_of(call.at(0)), flag_of(vm, call, 1));
    let world = world(vm);
    let old = core::mem::replace(&mut world.live.focus, id);
    let typed = id != 0 && matches!(world.dom[id].tag, n::input | n::textarea | n::select);
    world.live.focus_visible = visible || typed;
    world.restyle_mood(old, id);
    world.redraw = true;
    Ok(Value::UNDEF)
}
fn next_focus(vm: &mut Vm, call: &Call) -> Res<Value> {
    let back = flag_of(vm, call, 0);
    let id = world(vm).next_focus(back);
    Ok(wrap(vm, id))
}
fn reset_field(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = node_of(call.at(0));
    let dom = &mut world(vm).dom;
    let list: Vec<Id> = if dom[id].is(n::select) { element::options(dom, id) } else { alloc::vec![id] };
    for id in list {
        if let Some(extra) = &mut dom[id].extra {
            (extra.value, extra.checked, extra.selected) = (None, None, None);
        }
        dom.restyle(id);
    }
    Ok(Value::UNDEF)
}
fn caret_of(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = node_of(call.at(0));
    Ok(Value::int(world(vm).dom.extra(id).caret.1 as i32))
}
/// Растянуть выделение до места `at`: один его край стоит, другой ходит.
fn stretch(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, at) = (node_of(call.at(0)), vm.to_i32(call.at(1))?.max(0) as u32);
    let dom = &mut world(vm).dom;
    let caret = &mut dom.extra(id).caret;
    caret.1 = at;
    dom.changes += 1;
    Ok(Value::UNDEF)
}
fn place_caret(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, x, y) = (node_of(call.at(0)), vm.to_number(call.at(1))? as f32, vm.to_number(call.at(2))? as f32);
    world(vm).place_caret(id, x, y);
    Ok(Value::UNDEF)
}
fn visits(vm: &mut Vm, _: &Call) -> Res<Value> {
    let world = world(vm);
    Ok(Value::int((world.around.0 + world.around.1) as i32 + world.visits.len() as i32))
}
fn state(vm: &mut Vm, _: &Call) -> Res<Value> {
    let world = world(vm);
    Ok(world.visits[world.visit].state)
}
fn restore(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.argc > 0 {
        world(vm).keep_scroll = flag_of(vm, call, 0);
    }
    Ok(Value::bool(world(vm).keep_scroll))
}
/// Новое место в истории: всё, что было впереди, забывается.
fn add_visit(world: &mut World, url: Url, state: Value, replace: bool) {
    let text = url.text();
    world.visits[world.visit].scroll = world.saved_scroll();
    if replace {
        (world.visits[world.visit].url, world.visits[world.visit].state) = (text, state);
    } else {
        world.want_scroll = None;
        world.visits.truncate(world.visit + 1);
        world.visits.push(Visit { url: text, state, scroll: (0.0, 0.0) });
        world.visit += 1;
        world.around.1 = 0;
    }
    world.url = url;
}
fn remember(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (text, replace) = (string(vm, call, 1)?, flag_of(vm, call, 2));
    if let Some(url) = Url::parse(&text, None) {
        add_visit(world(vm), url, call.at(0), replace);
    }
    Ok(Value::UNDEF)
}
/// Шаг по истории. Места этой страницы меняются на ходу, остальные открывает браузер.
pub fn travel(vm: &mut Vm, steps: i32) {
    let world = world(vm);
    let to = world.visit as i32 + steps;
    if to < 0 || to >= world.visits.len() as i32 {
        world.leave = Some(Leave::Travel(if to < 0 { to } else { to - world.visits.len() as i32 + 1 }));
        return;
    }
    if steps == 0 {
        return;
    }
    world.visits[world.visit].scroll = world.saved_scroll();
    world.want_scroll = None;
    world.visit = to as usize;
    let visit = &world.visits[world.visit];
    let (fresh, state, scroll) = (visit.url.clone(), visit.state, visit.scroll);
    if world.keep_scroll {
        // Содержимое этого места ещё не построено: прокрутим, когда оно вырастет.
        world.want_scroll = Some(ScrollTarget { position: scroll, until: world.now() + 4000.0, document: false, quiet_since: None });
    }
    let old = world.url.text();
    if let Some(url) = Url::parse(&fresh, None) {
        world.url = url;
    }
    world.tasks.push_back(Task::Moved { old, fresh, state, back: true });
}
/// Перейти по адресу. Та же страница с другой решёткой не перезагружается.
fn go(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (text, replace, download) = (string(vm, call, 0)?, flag_of(vm, call, 1), flag_of(vm, call, 3));
    let (post, reload) = (if call.at(4).is_nullish() { None } else { Some((bytes(call.at(4)).unwrap_or_default().to_vec(), string(vm, call, 5)?)) }, flag_of(vm, call, 6));
    if let Some(url) = Url::parse(&text, None) {
        navigate(vm, url, replace, post, reload, download);
    }
    Ok(Value::UNDEF)
}
pub fn navigate(vm: &mut Vm, url: Url, replace: bool, post: Option<(Vec<u8>, String)>, reload: bool, download: bool) {
    let world = world(vm);
    if url.hash.is_some() && post.is_none() && !reload && url.without_hash() == world.url.without_hash() {
        let (old, fresh) = (world.url.text(), url.text());
        let same = old == fresh;
        world.want_scroll = None;
        add_visit(world, url, Value::NULL, replace || same);
        to_fragment(world);
        if !same {
            world.tasks.push_back(Task::Moved { old, fresh, state: Value::NULL, back: false });
        }
        return;
    }
    world.leave = Some(Leave::Open { url, replace, post, reload, download });
}
/// Показать место страницы, на которое указывает часть адреса после решётки.
pub fn to_fragment(world: &mut World) -> bool {
    let Some(hash) = &world.url.hash else { return false };
    let name = url::decode(hash, false);
    let mut found = world.dom.by_id(DOCUMENT, &name);
    if found == 0 {
        found = world.dom.below(DOCUMENT).find(|id| world.dom[*id].is(n::a) && world.dom[*id].attr(n::name) == Some(&name)).unwrap_or(0);
    }
    let old = core::mem::replace(&mut world.live.target, found);
    for id in [old, found] {
        if id != 0 {
            world.dom.restyle(id);
        }
    }
    if found != 0 {
        world.show(found, "start");
    } else if name.is_empty() || name.eq_ignore_ascii_case("top") {
        let html = world.dom.html();
        world.scroll_to(html, 0.0, 0.0);
    }
    found != 0
}
/// Разделить текст таблицы на правила — для `cssRules`.
fn rules(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = string(vm, call, 0)?;
    let mut list = Vec::new();
    let mut tokens = Tokens::new(&text);
    loop {
        tokens.space();
        let start = tokens.at;
        if tokens.at_end() {
            break;
        }
        tokens.until(";{");
        if tokens.eat('{') {
            tokens.inside();
        } else if tokens.next() == Token::End {
            break;
        }
        let rule = text[start..tokens.at].trim();
        if !rule.starts_with("@charset") {
            list.push(rule);
        }
        if tokens.at == start {
            break;
        }
    }
    Ok(array_text(vm, &list))
}
/// Текст таблицы, которую загрузил `<link>`; ещё не загрузил — `null`.
fn sheet_source(vm: &mut Vm, call: &Call) -> Res<Value> {
    let world = world(vm);
    let Some(sheet) = world.slots.get(&node_of(call.at(0))).and_then(|slot| slot.sheet.clone()) else { return Ok(Value::NULL) };
    let text = sheet.text(&mut world.styles.shelf);
    vm.text_or_error(&text)
}
fn sheet_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, text) = (node_of(call.at(0)), string(vm, call, 1)?);
    let world = world(vm);
    if id != 0 {
        world.sheet_texts.insert(id, text);
        world.sheets_changed = true;
    }
    Ok(Value::UNDEF)
}
fn adopt(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (tree, text) = (node_of(call.at(0)), string(vm, call, 1)?);
    let world = world(vm);
    let list: Vec<u32> = text.split(',').filter_map(|number| number.parse().ok()).collect();
    if list.is_empty() { world.adopted.remove(&tree) } else { world.adopted.insert(tree, list) };
    world.sheets_changed = true;
    Ok(Value::UNDEF)
}
/// Таблица, которую собрала программа страницы; `number` — заменить прежнюю. Ответ — её номер.
fn make_sheet(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (text, number) = (string(vm, call, 0)?, vm.to_i32(call.at(1))?);
    let world = world(vm);
    let sheet = alloc::rc::Rc::new(world.read_sheet(text, 0, ""));
    let number = match world.made.get_mut(number as usize) {
        Some(place) if number >= 0 => {
            *place = sheet;
            number
        }
        _ => {
            world.made.push(sheet);
            world.made.len() as i32 - 1
        }
    };
    world.sheets_changed = true;
    Ok(Value::int(number))
}
fn tokens(vm: &mut Vm, call: &Call) -> Res<Value> {
    let name = string(vm, call, 1)?;
    let name = world(vm).dom.names.add(&name);
    list::token_list(vm, call.at(0), name)
}
fn random(vm: &mut Vm, call: &Call) -> Res<Value> {
    let fill = world(vm).system.random;
    if let Some(to) = bytes(call.at(0)) {
        fill(to);
    }
    Ok(call.at(0))
}
/// Запустить класс для элемента, который уже стоит на странице.
fn upgrade(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = node_of(call.at(0));
    let world = world(vm);
    world.upgrading.push(id);
    let result = vm.construct(call.at(1), &[], call.at(1));
    world.upgrading.pop();
    result?;
    world.dom[id].flags |= flag::UPGRADED | flag::DEFINED;
    world.dom.restyle(id);
    Ok(Value::UNDEF)
}
fn define(vm: &mut Vm, call: &Call) -> Res<Value> {
    let name = string(vm, call, 0)?;
    let name = world(vm).dom.names.add(&name);
    world(vm).custom.push((name, call.at(1)));
    Ok(Value::UNDEF)
}
fn records(vm: &mut Vm, _: &Call) -> Res<Value> {
    node::deliver_records(vm)?;
    Ok(Value::UNDEF)
}

const ACTIONS: &Table = &[
    ("hide", 3, hide),
    ("expose", 2, expose),
    ("setTimeout", 1, |vm, call| add_timer(vm, call, false)),
    ("setInterval", 1, |vm, call| add_timer(vm, call, true)),
    ("clearTimeout", 1, clear_timer),
    ("nextFrame", 1, next_frame),
    ("dropFrame", 1, drop_frame),
    ("queueMicrotask", 1, micro),
    ("task", 1, task),
    ("rest", 0, |vm, _| {
        rest(vm);
        Ok(Value::UNDEF)
    }),
    ("now", 0, |vm, _| {
        let now = js::float::floor(world(vm).now() * 10.0) / 10.0;
        Ok(vm.number(now))
    }),
    ("origin", 0, |vm, _| {
        let origin = world(vm).origin;
        Ok(vm.number(origin))
    }),
    ("heard", 1, |vm, call| {
        let name = string(vm, call, 0)?;
        world(vm).heard.insert(name.into());
        Ok(Value::UNDEF)
    }),
    ("wants", 1, |vm, call| {
        let name = string(vm, call, 0)?;
        Ok(Value::bool(world(vm).heard.contains(name.as_str())))
    }),
    ("isNode", 1, |_, call| Ok(Value::bool(node_of(call.at(0)) != 0))),
    ("report", 1, report_parts),
    ("log", 2, log),
    ("format", 1, format),
    ("notice", 1, |vm, call| {
        let text = string(vm, call, 0)?;
        world(vm).notices.push(text);
        Ok(Value::UNDEF)
    }),
    ("url", 2, parse_url),
    ("urlSet", 3, change_url),
    ("address", 0, address),
    ("escape", 1, |vm, call| {
        let text = url::encode_form(&string(vm, call, 0)?);
        Ok(vm.text(&text))
    }),
    ("unescape", 2, |vm, call| {
        let (text, plus) = (string(vm, call, 0)?, flag_of(vm, call, 1));
        let text = url::decode(&text, plus);
        Ok(vm.text(&text))
    }),
    ("encode", 1, encode_text),
    ("decode", 2, decode_text),
    ("base64", 1, base64),
    ("atob", 1, atob),
    ("btoa", 1, btoa),
    ("keepBlob", 2, keep_blob),
    ("dropBlob", 1, |vm, call| {
        let url = string(vm, call, 0)?;
        world(vm).blobs.remove(&url);
        Ok(Value::UNDEF)
    }),
    ("request", 6, request),
    ("abort", 1, abort),
    ("parse", 2, parse_html),
    ("parseXml", 1, parse_xml),
    ("view", 1, view),
    ("decodeImage", 3, |vm, call| {
        let id = node_of(call.at(0));
        if id == 0 || !world(vm).dom[id].is(n::img) {
            world(vm).tasks.push_back(Task::Call(call.at(2)));
        } else {
            world(vm).decode_image(id, call.at(1), call.at(2));
        }
        Ok(Value::UNDEF)
    }),
    ("rect", 1, rect),
    ("inner", 1, inner),
    // Что сейчас с элементом делает его анимация: описания CSS; пусто — анимация кончилась.
    ("moving", 2, |vm, call| {
        let id = node_of(call.at(0));
        let text = vm.string_of(call.at(1))?;
        let dom = &mut world(vm).dom;
        if id != 0 && dom[id].is_element() && dom.extra(id).moving != text {
            dom.extra(id).moving = text;
            dom.restyle(id);
        }
        Ok(Value::UNDEF)
    }),
    ("scroll", 3, scroll),
    ("look", 0, |vm, _| {
        world(vm).look = true;
        Ok(Value::UNDEF)
    }),
    ("canFocus", 1, |vm, call| Ok(Value::bool(node_of(call.at(0)) != 0 && world(vm).focusable(node_of(call.at(0)))))),
    ("focused", 0, focused),
    ("setFocus", 2, set_focus),
    ("nextFocus", 1, next_focus),
    ("resetField", 1, reset_field),
    ("caretOf", 1, caret_of),
    ("stretch", 2, stretch),
    ("placeCaret", 3, place_caret),
    ("openList", 1, |vm, call| {
        world(vm).popup = node_of(call.at(0));
        Ok(Value::UNDEF)
    }),
    ("visits", 0, visits),
    ("state", 0, state),
    ("restore", 0, restore),
    ("remember", 3, remember),
    ("travel", 1, |vm, call| {
        let steps = vm.to_i32(call.at(0))?;
        travel(vm, steps);
        Ok(Value::UNDEF)
    }),
    ("go", 7, go),
    ("rules", 1, rules),
    ("sheetText", 2, sheet_text),
    ("sheetSource", 1, sheet_source),
    ("xmlText", 1, xml_text),
    ("matrix", 1, matrix),
    ("raise", 2, raise),
    ("adopt", 2, adopt),
    ("makeSheet", 2, make_sheet),
    ("tokens", 2, tokens),
    ("media", 1, |vm, call| {
        let text = string(vm, call, 0)?;
        Ok(Value::bool(sheet::media(&text, &world(vm).view)))
    }),
    ("supports", 1, |vm, call| {
        let text = string(vm, call, 0)?;
        Ok(Value::bool(sheet::supports(&text, &mut world(vm).dom.names)))
    }),
    ("supportsValue", 2, |vm, call| {
        let (name, text) = (string(vm, call, 0)?, string(vm, call, 1)?);
        Ok(Value::bool(sheet::supports_value(&name, &text, &mut world(vm).dom.names)))
    }),
    ("computed", 1, style::computed),
    ("agent", 0, |vm, _| {
        let text = world(vm).shared.borrow().agent.clone();
        Ok(vm.text(&text))
    }),
    ("language", 0, |vm, _| {
        let w = world(vm);
        let text = String::from(w.shared.borrow().language_for(&w.url));
        Ok(vm.text(&text))
    }),
    ("copy", 1, |vm, call| {
        let text = string(vm, call, 0)?;
        world(vm).shared.borrow_mut().clip = text;
        Ok(Value::UNDEF)
    }),
    ("paste", 0, |vm, _| {
        let text = world(vm).shared.borrow().clip.clone();
        Ok(vm.text(&text))
    }),
    ("random", 1, random),
    ("define", 2, define),
    ("upgrade", 2, upgrade),
    ("isUpgraded", 1, |vm, call| Ok(Value::bool(node_of(call.at(0)) != 0 && world(vm).dom[node_of(call.at(0))].flags & flag::UPGRADED != 0))),
    ("watch", 1, |vm, call| {
        let yes = flag_of(vm, call, 0);
        world(vm).dom.watched = yes;
        Ok(Value::UNDEF)
    }),
    ("records", 0, records),
];
pub fn setup(vm: &mut Vm) {
    let actions = vm.new_object();
    vm.temps.push(actions);
    vm.table(actions, ACTIONS);
    let document = wrap(vm, DOCUMENT);
    vm.put_text(actions, "document", document);
    let proto = world(vm).protos.storage;
    for (name, session) in [("localStorage", 0), ("sessionStorage", 1)] {
        let store = new_host(vm, host::STORAGE, session, Value::UNDEF, 0, proto);
        set_flag(store.0, EXOTIC);
        vm.put_text(actions, name, store);
    }
    for index in 0..world(vm).faces.len() {
        let proto = world(vm).faces[index];
        visible(vm, proto);
    }
    let made = vm.run_text(PRELUDE, "browser").and_then(|function| vm.call(function, Value::UNDEF, &[actions, vm.global]));
    match made {
        Ok(functions) => {
            for name in CALLS {
                let value = vm.get_text(functions, name).unwrap_or(Value::UNDEF);
                world(vm).calls.each(&mut |own, place| {
                    if own == *name {
                        *place = value;
                    }
                });
            }
        }
        Err(thrown) => {
            let text = vm.describe(thrown);
            world(vm).say("error", text);
        }
    }
}
