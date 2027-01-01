//! `document`.
use super::{node::*, *};
use crate::html::Parser;

fn part(vm: &mut Vm, call: &Call, tag: Name) -> Res<Value> {
    let id = this_node(vm, call)?;
    let found = world(vm).dom.part_of(id, tag);
    Ok(wrap(vm, found))
}
fn document_element(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let dom = &world(vm).dom;
    let found = dom.elements(id).next().unwrap_or(0);
    Ok(wrap(vm, found))
}
fn set_body(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, fresh) = (this_node(vm, call)?, need_node(vm, call, 0, "body")?);
    let dom = &mut world(vm).dom;
    let (old, html) = (dom.part_of(id, n::body), dom.elements(id).next().unwrap_or(0));
    if old != fresh && html != 0 {
        if old != 0 {
            dom.remove(old);
        }
        place(vm, html, fresh, 0)?;
    }
    Ok(Value::UNDEF)
}
fn title(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let text = world(vm).dom.title(id);
    Ok(vm.text(&text))
}
fn set_title(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, text) = (this_node(vm, call)?, vm.string_of(call.at(0))?);
    let dom = &mut world(vm).dom;
    let mut tag = dom.below(id).find(|node| dom[*node].is(n::title)).unwrap_or(0);
    if tag == 0 {
        let head = dom.part_of(id, n::head);
        if head == 0 {
            return Ok(Value::UNDEF);
        }
        tag = dom.element(n::title, Space::Html);
        dom.append(head, tag);
    }
    dom.clear(tag);
    let node = dom.text_node(text);
    dom.append(tag, node);
    settle(vm)?;
    Ok(Value::UNDEF)
}
/// Имя тега годится, если начинается с буквы и не содержит знаков разметки.
fn good_name(name: &str) -> bool {
    name.starts_with(|letter: char| letter.is_alphabetic() || matches!(letter, '_' | ':')) && !name.contains(|letter: char| letter.is_ascii_whitespace() || matches!(letter, '<' | '>' | '/' | '=' | '"' | '\''))
}
fn create(vm: &mut Vm, tag: &str, space: Space) -> Res<Value> {
    if !good_name(tag) {
        return Err(dom_error(vm, "InvalidCharacterError", &alloc::format!("The tag name provided ('{tag}') is not a valid name.")));
    }
    let world = world(vm);
    let tag = if space == Space::Html { world.dom.names.lower(tag) } else { world.dom.names.add(tag) };
    if space == Space::Html
        && let Some((_, class)) = world.custom.iter().find(|one| one.0 == tag)
    {
        let class = *class;
        return vm.construct(class, &[], class);
    }
    let id = world.dom.element(tag, space);
    world.dom[id].flags |= flag::BY_SCRIPT;
    Ok(wrap(vm, id))
}
fn create_element(vm: &mut Vm, call: &Call) -> Res<Value> {
    let tag = vm.string_of(call.at(0))?;
    create(vm, &tag, Space::Html)
}
fn create_element_ns(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (space, tag) = (if call.at(0).is_nullish() { String::new() } else { vm.string_of(call.at(0))? }, vm.string_of(call.at(1))?);
    let space = match space.as_str() {
        "http://www.w3.org/2000/svg" => Space::Svg,
        "http://www.w3.org/1998/Math/MathML" => Space::Math,
        "" | "http://www.w3.org/1999/xhtml" => Space::Html,
        _ => Space::Other,
    };
    create(vm, tag.rsplit(':').next().unwrap_or(&tag), space)
}
fn create_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = vm.string_of(call.at(0))?;
    let id = world(vm).dom.text_node(text);
    Ok(wrap(vm, id))
}
fn create_comment(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = vm.string_of(call.at(0))?;
    let id = world(vm).dom.comment(text);
    Ok(wrap(vm, id))
}
fn create_fragment(vm: &mut Vm, _: &Call) -> Res<Value> {
    let id = world(vm).dom.fragment();
    Ok(wrap(vm, id))
}
fn import_node(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_node(vm, call, 0, "importNode")?;
    let deep = vm.truth(call.at(1));
    let copy = world(vm).dom.clone_node(id, deep);
    window::upgrade_below(vm, copy)?;
    Ok(wrap(vm, copy))
}
fn adopt_node(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_node(vm, call, 0, "adoptNode")?;
    world(vm).dom.remove(id);
    settle(vm)?;
    Ok(call.at(0))
}
fn by_name(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, name) = (this_node(vm, call)?, vm.string_of(call.at(0))?);
    let name = world(vm).dom.names.add(&name);
    Ok(list::live_of(vm, id, call.this, list::BY_NAME, name))
}
fn all_of(vm: &mut Vm, call: &Call, tag: Name) -> Res<Value> {
    let id = this_node(vm, call)?;
    Ok(list::live_of(vm, id, call.this, list::BY_TAG, tag))
}
fn doctype(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let dom = &world(vm).dom;
    let found = dom.children(id).find(|child| dom[*child].kind == Kind::Doctype).unwrap_or(0);
    Ok(wrap(vm, found))
}
fn ready_state(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let state = if id == DOCUMENT { world(vm).ready } else { "complete" };
    Ok(vm.name(state))
}
fn address(vm: &mut Vm, _: &Call) -> Res<Value> {
    let url = world(vm).url.text();
    Ok(vm.text(&url))
}
fn domain(vm: &mut Vm, _: &Call) -> Res<Value> {
    let host = world(vm).url.host.clone();
    Ok(vm.text(&host))
}
fn referrer(vm: &mut Vm, _: &Call) -> Res<Value> {
    let referrer = world(vm).referrer.clone();
    Ok(vm.text(&referrer))
}
fn cookie(vm: &mut Vm, _: &Call) -> Res<Value> {
    let text = world(vm).cookies_text();
    Ok(vm.text(&text))
}
fn set_cookie(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = vm.string_of(call.at(0))?;
    world(vm).set_cookie(&text);
    Ok(Value::UNDEF)
}
fn active_element(vm: &mut Vm, _: &Call) -> Res<Value> {
    let world = world(vm);
    let mut focus = world.live.focus;
    // Кто внутри внутреннего дерева, снаружи виден как его хозяин.
    while focus != 0 && world.dom[world.dom.root_of(focus)].kind == Kind::Shadow {
        focus = world.dom.host(world.dom.root_of(focus));
    }
    let found = if focus != 0 { focus } else { world.dom.body() };
    Ok(wrap(vm, found))
}
fn current_script(vm: &mut Vm, _: &Call) -> Res<Value> {
    let id = world(vm).current_script;
    Ok(wrap(vm, id))
}
fn default_view(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    Ok(if id == DOCUMENT { vm.global } else { Value::NULL })
}
fn compat_mode(vm: &mut Vm, _: &Call) -> Res<Value> {
    let quirks = world(vm).dom.quirks;
    Ok(vm.name(if quirks { "BackCompat" } else { "CSS1Compat" }))
}
/// `document.write`: пока страница читается, текст встаёт в неё сразу после скрипта.
fn write(vm: &mut Vm, call: &Call, line: bool) -> Res<Value> {
    let mut text = String::new();
    for value in call.args() {
        text.push_str(&vm.string_of(*value)?);
    }
    if line {
        text.push('\n');
    }
    let world = world(vm);
    if world.reading {
        world.written.push_str(&text);
        return Ok(Value::UNDEF);
    }
    // Страница уже прочитана: по стандарту она начинается заново. Так чистят её старые рекламные скрипты, поэтому просто дописываем.
    let body = world.dom.body();
    if body != 0 {
        let fragment = Parser::fragment(&mut world.dom, &text, body);
        world.dom.append(body, fragment);
        world.dom.drop_fragment(fragment);
        settle(vm)?;
    }
    Ok(Value::UNDEF)
}
fn element_from_point(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (x, y) = (vm.to_number(call.at(0))? as f32, vm.to_number(call.at(1))? as f32);
    let found = world(vm).hit(x, y);
    Ok(wrap(vm, found))
}
fn elements_from_point(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (x, y) = (vm.to_number(call.at(0))? as f32, vm.to_number(call.at(1))? as f32);
    let world = world(vm);
    let found = world.hit(x, y);
    let mut path: Vec<Id> = Vec::new();
    if found != 0 {
        path.push(found);
        path.extend(world.dom.ancestors(found).filter(|up| world.dom[*up].is_element()));
    }
    Ok(wrap_all(vm, &path))
}

pub const DOCUMENT_FUNCTIONS: &Table = &[
    ("get documentElement", 0, document_element),
    ("get head", 0, |vm, call| part(vm, call, n::head)),
    ("get body", 0, |vm, call| part(vm, call, n::body)),
    ("set body", 1, set_body),
    ("get title", 0, title),
    ("set title", 1, set_title),
    ("createElement", 1, create_element),
    ("createElementNS", 2, create_element_ns),
    ("createTextNode", 1, create_text),
    ("createComment", 1, create_comment),
    ("createDocumentFragment", 0, create_fragment),
    ("importNode", 1, import_node),
    ("adoptNode", 1, adopt_node),
    ("getElementsByTagName", 1, element::by_tag),
    ("getElementsByTagNameNS", 2, element::by_tag_ns),
    ("getElementsByClassName", 1, element::by_class),
    ("getElementsByName", 1, by_name),
    ("get forms", 0, |vm, call| all_of(vm, call, n::form)),
    ("get images", 0, |vm, call| all_of(vm, call, n::img)),
    ("get scripts", 0, |vm, call| all_of(vm, call, n::script)),
    ("get links", 0, |vm, call| list::live(vm, call, list::LINKS)),
    ("get doctype", 0, doctype),
    ("get readyState", 0, ready_state),
    ("get URL", 0, address),
    ("get documentURI", 0, address),
    ("get domain", 0, domain),
    ("get referrer", 0, referrer),
    ("get cookie", 0, cookie),
    ("set cookie", 1, set_cookie),
    ("get activeElement", 0, active_element),
    ("get currentScript", 0, current_script),
    ("get defaultView", 0, default_view),
    ("get compatMode", 0, compat_mode),
    ("get characterSet", 0, |vm, _| Ok(vm.name("UTF-8"))),
    ("get charset", 0, |vm, _| Ok(vm.name("UTF-8"))),
    ("get contentType", 0, |vm, call| {
        let id = this_node(vm, call)?;
        let node = &world(vm).dom[id];
        let sort = if node.space != Space::Other { "text/html" } else if node.text.is_empty() { "application/xml" } else { &*node.text };
        Ok(vm.name(&String::from(sort)))
    }),
    ("get scrollingElement", 0, document_element),
    ("write", 0, |vm, call| write(vm, call, false)),
    ("writeln", 0, |vm, call| write(vm, call, true)),
    ("elementFromPoint", 2, element_from_point),
    ("elementsFromPoint", 2, elements_from_point),
];
