//! Элементы глазами скрипта: атрибуты, содержимое, поля форм, размеры.
use super::{node::*, *};
use crate::{
    css::select::{self, field_value, is_checked},
    html::Parser,
};

pub fn need_element(vm: &mut Vm, call: &Call) -> Res<Id> {
    let id = this_node(vm, call)?;
    if world(vm).dom[id].is_element() { Ok(id) } else { Err(illegal(vm)) }
}
pub fn tag_name(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let world = world(vm);
    let node = &world.dom[id];
    let name = world.dom.names.text(node.tag);
    // У элементов HTML имя отдают большими буквами: так повелось с девяностых.
    if node.space == Space::Html { let upper = name.to_ascii_uppercase(); Ok(vm.name(&upper)) } else { Ok(vm.name(name)) }
}
fn local_name(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let node = &world(vm).dom[id];
    let tag = node.tag;
    if node.space == Space::Other && let Some((_, name)) = world(vm).dom.names.text(tag).split_once(':') {
        return Ok(vm.name(name));
    }
    Ok(name_value(vm, tag))
}
fn namespace(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let name = match world(vm).dom[id].space {
        Space::Html => "http://www.w3.org/1999/xhtml",
        Space::Svg => "http://www.w3.org/2000/svg",
        Space::Math => "http://www.w3.org/1998/Math/MathML",
        Space::Other => return Ok(Value::NULL),
    };
    Ok(vm.name(name))
}

// ───────── Атрибуты ─────────

/// Поменять атрибут из программы и сделать то, что из этого следует.
pub fn change_attr(vm: &mut Vm, id: Id, name: Name, value: Option<&str>) -> Res<()> {
    let world = world(vm);
    let upgraded = world.dom[id].flags & flag::UPGRADED != 0;
    let old = if upgraded { world.dom[id].attr(name).map(String::from) } else { None };
    world.dom.set_attr(id, name, value);
    let node = &world.dom[id];
    let loads = match node.tag {
        // Картинка грузится, даже если на странице её ещё нет.
        n::img => matches!(name, n::src | n::srcset | n::sizes),
        n::source => matches!(name, n::src | n::srcset | n::media) && node.connected(),
        n::script => name == n::src && node.connected(),
        n::link => matches!(name, n::href | n::rel | n::media | n::disabled) && node.connected(),
        n::style => matches!(name, n::media) && node.connected(),
        n::meta | n::base => node.connected(),
        _ => false,
    };
    if loads {
        world.dom.arrived.push(id);
    }
    if upgraded {
        let run = world.calls.attribute;
        let (node, name) = (wrap(vm, id), name_value(vm, name));
        let old = old.map_or(Value::NULL, |old| vm.text(&old));
        let fresh = value.map_or(Value::NULL, |value| vm.text(value));
        vm.call(run, Value::UNDEF, &[node, name, old, fresh])?;
    }
    settle(vm)
}
/// Имя атрибута; в HTML большие буквы заменяются маленькими.
fn attr_key(vm: &mut Vm, id: Id, value: Value) -> Res<Name> {
    let text = vm.string_of(value)?;
    let world = world(vm);
    Ok(if world.dom[id].space == Space::Html { world.dom.names.lower(&text) } else { world.dom.names.add(&text) })
}
fn get_attribute(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let name = attr_key(vm, id, call.at(0))?;
    Ok(world(vm).dom[id].attr(name).map_or(Value::NULL, |value| vm.text(value)))
}
fn set_attribute(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let name = attr_key(vm, id, call.at(0))?;
    if world(vm).dom.names.text(name).contains(|letter: char| letter.is_ascii_whitespace() || matches!(letter, '>' | '=' | '/')) || name == n::empty {
        return Err(dom_error(vm, "InvalidCharacterError", "The attribute name is not valid."));
    }
    let value = vm.string_of(call.at(1))?;
    change_attr(vm, id, name, Some(&value))?;
    Ok(Value::UNDEF)
}
fn remove_attribute(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let name = attr_key(vm, id, call.at(0))?;
    if world(vm).dom[id].has_attr(name) {
        change_attr(vm, id, name, None)?;
    }
    Ok(Value::UNDEF)
}
fn has_attribute(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let name = attr_key(vm, id, call.at(0))?;
    Ok(Value::bool(world(vm).dom[id].has_attr(name)))
}
fn toggle_attribute(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let name = attr_key(vm, id, call.at(0))?;
    let had = world(vm).dom[id].has_attr(name);
    let want = if call.at(1) == Value::UNDEF { !had } else { vm.truth(call.at(1)) };
    if want != had {
        change_attr(vm, id, name, if want { Some("") } else { None })?;
    }
    Ok(Value::bool(want))
}
/// Атрибут с пространством имён: на странице встречается одно — `xlink:href`, — и имя хранится целиком.
fn full_key(vm: &mut Vm, space: Value, name: Value) -> Res<Name> {
    let (space, mut name) = (if space.is_nullish() { String::new() } else { vm.string_of(space)? }, vm.string_of(name)?);
    let prefix = match space.as_str() {
        "http://www.w3.org/1999/xlink" => "xlink:",
        "http://www.w3.org/XML/1998/namespace" => "xml:",
        _ => "",
    };
    if !prefix.is_empty() && !name.contains(':') {
        name.insert_str(0, prefix);
    }
    Ok(world(vm).dom.names.add(&name))
}
fn get_attribute_ns(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, name) = (need_element(vm, call)?, full_key(vm, call.at(0), call.at(1))?);
    Ok(world(vm).dom[id].attr(name).map_or(Value::NULL, |value| vm.text(value)))
}
fn set_attribute_ns(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, name, value) = (need_element(vm, call)?, full_key(vm, call.at(0), call.at(1))?, vm.string_of(call.at(2))?);
    change_attr(vm, id, name, Some(&value))?;
    Ok(Value::UNDEF)
}
fn remove_attribute_ns(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, name) = (need_element(vm, call)?, full_key(vm, call.at(0), call.at(1))?);
    change_attr(vm, id, name, None)?;
    Ok(Value::UNDEF)
}
fn has_attribute_ns(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, name) = (need_element(vm, call)?, full_key(vm, call.at(0), call.at(1))?);
    Ok(Value::bool(world(vm).dom[id].has_attr(name)))
}
fn attribute_names(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let array = vm.new_array();
    for attr in &world(vm).dom[id].attrs {
        let name = name_value(vm, attr.name);
        vm.push(array, name);
    }
    Ok(array)
}
fn has_attributes(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    Ok(Value::bool(!world(vm).dom[id].attrs.is_empty()))
}
fn attributes(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let proto = world(vm).protos.attrs;
    let list = new_host(vm, host::ATTRS, id, call.this, 0, proto);
    set_flag(list.0, EXOTIC);
    Ok(list)
}
fn attribute_node(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let name = attr_key(vm, id, call.at(0))?;
    Ok(if world(vm).dom[id].has_attr(name) { list::attr_object(vm, id, call.this, name) } else { Value::NULL })
}

// ───────── Содержимое ─────────

fn inner_html(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let text = world(vm).dom.inner_html(id);
    Ok(vm.text(&text))
}
fn html_text(vm: &mut Vm, value: Value) -> Res<String> {
    if value == Value::NULL { Ok(String::new()) } else { vm.string_of(value) }
}
fn set_inner_html(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let text = html_text(vm, call.at(0))?;
    // Дерево занимает в несколько раз больше своего текста: не поместится — лучше остановить программу, чем всю страницу.
    if text.len() > 8 << 10 && (vm.hooks.room)() < text.len() * 4 + js::LAST {
        vm.save_memory()?;
    }
    let world = world(vm);
    let context = if world.dom[id].kind == Kind::Shadow { world.dom.host(id) } else { id };
    let fragment = Parser::fragment(&mut world.dom, &text, context);
    let content = world.dom.content(id);
    let into = if content != 0 { content } else { id };
    if world.dom[id].is(n::style) {
        world.sheets_changed = true;
    }
    let mark = world.dom.records.len();
    world.dom.clear(into);
    world.dom.append(into, fragment);
    world.dom.one_record(mark, into);
    world.dom.drop_fragment(fragment);
    settle(vm)?;
    Ok(Value::UNDEF)
}
fn outer_html(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let text = world(vm).dom.outer_html(id);
    Ok(vm.text(&text))
}
fn set_outer_html(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let text = html_text(vm, call.at(0))?;
    let dom = &mut world(vm).dom;
    let (parent, next) = (dom[id].parent, dom[id].next);
    if parent != 0 && dom[parent].kind != Kind::Document {
        let fragment = Parser::fragment(dom, &text, parent);
        dom.remove(id);
        dom.insert(parent, fragment, next);
        dom.drop_fragment(fragment);
        settle(vm)?;
    }
    Ok(Value::UNDEF)
}
/// Место для `insertAdjacent…`: куда и перед кем.
fn beside(vm: &mut Vm, id: Id, place: Value) -> Res<(Id, Id)> {
    let place = vm.string_of(place)?.to_ascii_lowercase();
    let node = &world(vm).dom[id];
    let spot = match place.as_str() {
        "beforebegin" => (node.parent, id),
        "afterbegin" => (id, node.first),
        "beforeend" => (id, 0),
        "afterend" => (node.parent, node.next),
        _ => return Err(dom_error(vm, "SyntaxError", "The value provided is not one of 'beforebegin', 'afterbegin', 'beforeend', or 'afterend'.")),
    };
    if spot.0 == 0 { Err(dom_error(vm, "NoModificationAllowedError", "The element has no parent.")) } else { Ok(spot) }
}
fn insert_html(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let ((parent, before), text) = (beside(vm, id, call.at(0))?, vm.string_of(call.at(1))?);
    let dom = &mut world(vm).dom;
    let fragment = Parser::fragment(dom, &text, parent);
    dom.insert(parent, fragment, before);
    dom.drop_fragment(fragment);
    settle(vm)?;
    Ok(Value::UNDEF)
}
fn insert_element(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let ((parent, before), child) = (beside(vm, id, call.at(0))?, need_node(vm, call, 1, "insertAdjacentElement")?);
    place(vm, parent, child, before)?;
    Ok(call.at(1))
}
fn insert_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let ((parent, before), text) = (beside(vm, id, call.at(0))?, vm.string_of(call.at(1))?);
    let child = world(vm).dom.text_node(text);
    place(vm, parent, child, before)?;
    Ok(Value::UNDEF)
}
fn matches(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, list) = (need_element(vm, call)?, selector(vm, call.at(0))?);
    let world = world(vm);
    Ok(Value::bool(select::Live { scope: id, ..world.live }.matches_any(&world.dom, id, &list)))
}
fn closest(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, list) = (need_element(vm, call)?, selector(vm, call.at(0))?);
    let world = world(vm);
    let live = select::Live { scope: id, ..world.live };
    let found = core::iter::once(id).chain(world.dom.ancestors(id)).find(|up| world.dom[*up].is_element() && live.matches_any(&world.dom, *up, &list));
    Ok(wrap(vm, found.unwrap_or(0)))
}
pub fn by_tag(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, name) = (this_node(vm, call)?, vm.string_of(call.at(0))?);
    let dom = &mut world(vm).dom;
    // В документах XML большие и маленькие буквы различаются.
    let root = dom.ancestors(id).last().unwrap_or(id);
    let name = if dom[root].space == Space::Other { dom.names.add(&name) } else { dom.names.lower(&name) };
    Ok(list::live_of(vm, id, call.this, list::BY_TAG, name))
}
pub fn by_tag_ns(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, name) = (this_node(vm, call)?, vm.string_of(call.at(1))?);
    let name = world(vm).dom.names.add(&name);
    Ok(list::live_of(vm, id, call.this, list::BY_TAG, name))
}
pub fn by_class(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, name) = (this_node(vm, call)?, vm.string_of(call.at(0))?);
    let name = world(vm).dom.names.class(name.trim());
    Ok(list::live_of(vm, id, call.this, list::BY_CLASS, name))
}

// ───────── Внутреннее дерево ─────────

fn attach_shadow(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    if world(vm).dom.shadow(id) != 0 {
        return Err(dom_error(vm, "NotSupportedError", "Shadow root cannot be created on a host which already hosts a shadow tree."));
    }
    let mode = vm.get_text(call.at(0), "mode")?;
    let closed = vm.string_of(mode)? == "closed";
    let shadow = world(vm).dom.attach_shadow(id);
    let object = wrap(vm, shadow);
    let mode = vm.name(if closed { "closed" } else { "open" });
    vm.hidden(object, "mode", mode);
    if closed {
        world(vm).dom[shadow].flags |= flag::STARTED;
    }
    Ok(object)
}
fn shadow_root(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let dom = &world(vm).dom;
    let shadow = dom.shadow(id);
    // У закрытого внутреннего дерева стоит пометка: чужим его не показывают.
    Ok(if shadow != 0 && dom[shadow].flags & flag::STARTED == 0 { wrap(vm, shadow) } else { Value::NULL })
}
fn shadow_host(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let host = world(vm).dom.host(id);
    Ok(wrap(vm, host))
}
fn active_inside(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let world = world(vm);
    let focus = world.live.focus;
    Ok(if focus != 0 && world.dom.contains(id, focus) { wrap(vm, focus) } else { Value::NULL })
}

// ───────── Размеры ─────────

/// Прямоугольник объектом `DOMRect`.
pub fn rect_value(vm: &mut Vm, rect: [f32; 4]) -> Res<Value> {
    let maker = world(vm).calls.rect;
    let numbers = rect.map(|number| vm.number(number as f64));
    vm.call(maker, Value::UNDEF, &numbers)
}
fn bounding_rect(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let rect = world(vm).screen_rect(id).unwrap_or_default();
    rect_value(vm, rect)
}
fn client_rects(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let array = vm.new_array();
    for rect in world(vm).screen_rects(id) {
        let rect = rect_value(vm, rect)?;
        vm.push(array, rect);
    }
    Ok(array)
}
fn whole(vm: &mut Vm, number: f32) -> Value {
    vm.integer(js::convert::to_int32((number + 0.5) as f64))
}
/// `clientWidth` и другие размеры: какое число взять, говорит `which`.
fn measure(vm: &mut Vm, call: &Call, which: crate::world::Measure) -> Res<Value> {
    let id = need_element(vm, call)?;
    let number = world(vm).measure(id, which);
    Ok(whole(vm, number))
}
fn offset_parent(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let found = world(vm).offset_parent(id);
    Ok(wrap(vm, found))
}
fn scroll_top(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let place = world(vm).scroll_of(id).1;
    Ok(vm.number(place as f64))
}
fn scroll_left(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let place = world(vm).scroll_of(id).0;
    Ok(vm.number(place as f64))
}
fn set_scroll_top(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, to) = (need_element(vm, call)?, vm.to_number(call.at(0))? as f32);
    let world = world(vm);
    let left = world.scroll_of(id).0;
    world.scroll_to(id, left, to);
    Ok(Value::UNDEF)
}
fn set_scroll_left(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, to) = (need_element(vm, call)?, vm.to_number(call.at(0))? as f32);
    let world = world(vm);
    let top = world.scroll_of(id).1;
    world.scroll_to(id, to, top);
    Ok(Value::UNDEF)
}
/// `scrollTo(x, y)` и `scrollTo({ left, top })`.
pub fn scroll_target(vm: &mut Vm, call: &Call, now: (f32, f32), by: bool) -> Res<(f32, f32)> {
    let start = if by { now } else { (0.0, 0.0) };
    if !call.at(0).is_object() {
        return Ok((start.0 + vm.to_number(call.at(0))? as f32, start.1 + vm.to_number(call.at(1))? as f32));
    }
    let mut to = now;
    for (name, place, start) in [("left", &mut to.0, start.0), ("top", &mut to.1, start.1)] {
        let value = vm.get_text(call.at(0), name)?;
        if value != Value::UNDEF {
            *place = start + vm.to_number(value)? as f32;
        }
    }
    Ok(to)
}
fn scroll(vm: &mut Vm, call: &Call, by: bool) -> Res<Value> {
    let id = need_element(vm, call)?;
    let now = world(vm).scroll_of(id);
    let to = scroll_target(vm, call, now, by)?;
    world(vm).scroll_to(id, to.0, to.1);
    Ok(Value::UNDEF)
}
fn scroll_into_view(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let mut block = "start";
    if call.at(0).is_object() {
        let value = vm.get_text(call.at(0), "block")?;
        block = match vm.string_of(value)?.as_str() {
            "center" => "center",
            "end" => "end",
            "nearest" => "nearest",
            _ => "start",
        };
    } else if call.at(0) == Value::FALSE {
        block = "end";
    }
    world(vm).show(id, block);
    Ok(Value::UNDEF)
}

// ───────── HTMLElement ─────────

/// Конструктор всех элементов HTML. Сам по себе он не работает — только для своих элементов: `class MyButton extends HTMLElement`.
pub fn new_element(vm: &mut Vm, call: &Call) -> Res<Value> {
    if !call.is_new() {
        return Err(vm.type_error("Illegal constructor"));
    }
    let world = world(vm);
    let Some(tag) = world.custom.iter().find(|one| one.1 == call.new_target).map(|one| one.0) else {
        return Err(vm.type_error("Illegal constructor"));
    };
    let usual = world.faces[HTML_ELEMENT];
    let proto = vm.proto_for(call, usual)?;
    // Элемент уже стоит на странице и ждёт своего класса — или его создают прямо сейчас.
    let id = match world.upgrading.last_mut() {
        Some(id) if *id != 0 => core::mem::take(id),
        _ => world.dom.element(tag, Space::Html),
    };
    let object = wrap(vm, id);
    vm.set_proto(object.0, proto);
    world.dom[id].flags |= flag::UPGRADED | flag::DEFINED;
    Ok(object)
}
fn hidden(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    Ok(Value::bool(world(vm).dom[id].has_attr(n::hidden)))
}
fn set_hidden(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let value = if vm.truth(call.at(0)) { Some("") } else { None };
    change_attr(vm, id, n::hidden, value)?;
    Ok(Value::UNDEF)
}
fn tab_index(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let world = world(vm);
    let number = world.dom[id].attr(n::tabindex).and_then(leading_int);
    Ok(Value::int(number.unwrap_or(if world.focusable(id) { 0 } else { -1 })))
}
fn set_tab_index(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, number) = (need_element(vm, call)?, vm.to_i32(call.at(0))?);
    change_attr(vm, id, n::tabindex, Some(&alloc::format!("{number}")))?;
    Ok(Value::UNDEF)
}
fn inner_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let text = world(vm).shown_text(id);
    Ok(vm.text(&text))
}
fn set_inner_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let text = html_text(vm, call.at(0))?;
    let dom = &mut world(vm).dom;
    dom.clear(id);
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            let br = dom.element(n::br, Space::Html);
            dom.append(id, br);
        }
        if !line.is_empty() {
            let node = dom.text_node(line.into());
            dom.append(id, node);
        }
    }
    settle(vm)?;
    Ok(Value::UNDEF)
}
fn content_editable(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let value = match world(vm).dom[id].attr(n::contenteditable) {
        Some("" | "true") => "true",
        Some("false") => "false",
        _ => "inherit",
    };
    Ok(vm.name(value))
}
fn set_content_editable(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, value) = (need_element(vm, call)?, vm.string_of(call.at(0))?);
    change_attr(vm, id, n::contenteditable, if value == "inherit" { None } else { Some(&value) })?;
    Ok(Value::UNDEF)
}
fn is_editable(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let dom = &world(vm).dom;
    let found = core::iter::once(id).chain(dom.ancestors(id)).find_map(|up| dom[up].attr(n::contenteditable));
    Ok(Value::bool(matches!(found, Some("" | "true" | "plaintext-only"))))
}

// ───────── Поля форм ─────────

fn value(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let text = field_value(&world(vm).dom, id);
    Ok(vm.text(&text))
}
/// Записать в поле новый текст: курсор встаёт в конец.
pub fn write_value(world: &mut World, id: Id, text: String) {
    let end = units(&text) as u32;
    let dom = &mut world.dom;
    let extra = dom.extra(id);
    (extra.value, extra.caret) = (Some(text), (end, end));
    dom.restyle(id);
}
fn set_value(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, text) = (need_element(vm, call)?, html_text(vm, call.at(0))?);
    let world = world(vm);
    if select::is_box(&world.dom, id) || matches!(world.dom[id].attr(n::r#type), Some("hidden" | "submit" | "button" | "reset" | "image")) {
        change_attr(vm, id, n::value, Some(&text))?;
    } else if field_value(&world.dom, id) != text || world.dom.extra(id).value.is_none() {
        let single = world.dom[id].tag == n::input;
        write_value(world, id, if single { text.replace(['\n', '\r'], "") } else { text });
    }
    Ok(Value::UNDEF)
}
fn default_value(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let text = world(vm).dom.text_of(id);
    Ok(vm.text(&text))
}
fn text_length(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    Ok(Value::int(units(&field_value(&world(vm).dom, id)) as i32))
}
fn checked(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    Ok(Value::bool(is_checked(&world(vm).dom, id)))
}
/// Поставить галочку. У кружков (`radio`) выбранный один на всю группу: остальные гаснут.
pub fn check(dom: &mut Dom, id: Id, yes: bool) {
    if yes && dom[id].attr(n::r#type).is_some_and(|kind| kind.eq_ignore_ascii_case("radio")) {
        let (group, form) = (dom[id].attr(n::name).map(String::from), form_of(dom, id));
        let others: Vec<Id> = dom.below(dom.root_of(id)).filter(|other| *other != id && select::is_box(dom, *other) && is_checked(dom, *other)).collect();
        for other in others {
            let radio = dom[other].attr(n::r#type).is_some_and(|kind| kind.eq_ignore_ascii_case("radio"));
            if radio && group.is_some() && dom[other].attr(n::name) == group.as_deref() && form_of(dom, other) == form {
                dom.extra(other).checked = Some(false);
                dom.restyle(other);
            }
        }
    }
    dom.extra(id).checked = Some(yes);
    dom.restyle(id);
}
fn set_checked(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let yes = vm.truth(call.at(0));
    check(&mut world(vm).dom, id, yes);
    Ok(Value::UNDEF)
}
fn indeterminate(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    Ok(Value::bool(world(vm).dom[id].extra.as_ref().is_some_and(|extra| extra.indeterminate)))
}
fn set_indeterminate(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let yes = vm.truth(call.at(0));
    let dom = &mut world(vm).dom;
    dom.extra(id).indeterminate = yes;
    dom.restyle(id);
    Ok(Value::UNDEF)
}
pub fn form_of(dom: &Dom, id: Id) -> Id {
    if let Some(name) = dom[id].attr(n::form) {
        return dom.by_id(dom.root_of(id), name);
    }
    dom.ancestors(id).find(|up| dom[*up].is(n::form)).unwrap_or(0)
}
fn form(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let found = form_of(&world(vm).dom, id);
    Ok(wrap(vm, found))
}
fn labels(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let dom = &world(vm).dom;
    let own = dom[id].attr(n::id);
    let found: Vec<Id> = dom.below(dom.root_of(id)).filter(|label| dom[*label].is(n::label) && if dom[*label].has_attr(n::r#for) { dom[*label].attr(n::r#for) == own } else { dom.contains(*label, id) }).collect();
    Ok(node_list(vm, &found))
}
fn caret(vm: &mut Vm, call: &Call) -> Res<(u32, u32)> {
    let id = need_element(vm, call)?;
    let dom = &world(vm).dom;
    let size = units(&field_value(dom, id)) as u32;
    Ok(dom[id].extra.as_ref().map_or((0, 0), |extra| (extra.caret.0.min(size), extra.caret.1.min(size))))
}
fn selection_start(vm: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::int(caret(vm, call)?.0 as i32))
}
fn selection_end(vm: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::int(caret(vm, call)?.1 as i32))
}
fn move_caret(vm: &mut Vm, call: &Call, from: i32, to: i32) -> Res<Value> {
    let id = need_element(vm, call)?;
    let dom = &mut world(vm).dom;
    let size = units(&field_value(dom, id)) as i32;
    let (from, to) = (from.clamp(0, size) as u32, to.clamp(0, size) as u32);
    dom.extra(id).caret = (from.min(to), to);
    dom.changes += 1;
    Ok(Value::UNDEF)
}
fn set_selection_start(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (to, from) = (caret(vm, call)?.1 as i32, vm.to_i32(call.at(0))?);
    move_caret(vm, call, from, to.max(from))
}
fn set_selection_end(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (from, to) = (caret(vm, call)?.0 as i32, vm.to_i32(call.at(0))?);
    move_caret(vm, call, from.min(to), to)
}
fn set_selection_range(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (from, to) = (vm.to_i32(call.at(0))?, vm.to_i32(call.at(1))?);
    move_caret(vm, call, from, to)
}
fn select_all(vm: &mut Vm, call: &Call) -> Res<Value> {
    move_caret(vm, call, 0, i32::MAX)
}

// ───────── Выпадающий список ─────────

pub fn options(dom: &Dom, id: Id) -> Vec<Id> {
    dom.below(id).filter(|option| dom[*option].is(n::option)).collect()
}
pub fn chosen(dom: &Dom, id: Id) -> Vec<Id> {
    let options = options(dom, id);
    let list: Vec<Id> = options.iter().copied().filter(|option| is_checked(dom, *option)).collect();
    if dom[id].has_attr(n::multiple) {
        return list;
    }
    // Ничего не выбрано — действует первый пункт.
    list.last().or(options.first()).copied().into_iter().collect()
}
/// Выбрать пункт номер `index`; остальные снять.
pub fn choose(dom: &mut Dom, id: Id, index: i32) {
    for (at, option) in options(dom, id).into_iter().enumerate() {
        dom.extra(option).selected = Some(at as i32 == index);
    }
    dom.restyle(id);
}
fn selected_index(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let dom = &world(vm).dom;
    let first = chosen(dom, id).first().copied();
    Ok(Value::int(options(dom, id).iter().position(|option| Some(*option) == first).map_or(-1, |at| at as i32)))
}
fn set_selected_index(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, index) = (need_element(vm, call)?, vm.to_i32(call.at(0))?);
    choose(&mut world(vm).dom, id, index);
    Ok(Value::UNDEF)
}
fn set_select_value(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, want) = (need_element(vm, call)?, vm.string_of(call.at(0))?);
    let dom = &mut world(vm).dom;
    let index = options(dom, id).into_iter().position(|option| field_value(dom, option) == want);
    choose(dom, id, index.map_or(-1, |at| at as i32));
    Ok(Value::UNDEF)
}
fn select_type(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let many = world(vm).dom[id].has_attr(n::multiple);
    Ok(vm.name(if many { "select-multiple" } else { "select-one" }))
}
fn option_length(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    Ok(Value::int(options(&world(vm).dom, id).len() as i32))
}
fn add_option(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, child) = (need_element(vm, call)?, need_node(vm, call, 0, "add")?);
    let before = if call.at(1).is_int() { options(&world(vm).dom, id).get(call.at(1).as_int().max(0) as usize).copied().unwrap_or(0) } else { node_of(call.at(1)) };
    let parent = if before != 0 { world(vm).dom[before].parent } else { id };
    place(vm, parent, child, before)?;
    Ok(Value::UNDEF)
}
fn set_selected(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let yes = vm.truth(call.at(0));
    let dom = &mut world(vm).dom;
    let list = dom.ancestors(id).find(|up| dom[*up].is(n::select)).unwrap_or(0);
    if yes && list != 0 && !dom[list].has_attr(n::multiple) {
        let index = options(dom, list).iter().position(|option| *option == id).map_or(-1, |at| at as i32);
        choose(dom, list, index);
    } else {
        dom.extra(id).selected = Some(yes);
        dom.restyle(id);
    }
    Ok(Value::UNDEF)
}
fn option_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let text = world(vm).dom.text_of(id).split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    Ok(vm.text(&text))
}
fn option_index(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let dom = &world(vm).dom;
    let list = dom.ancestors(id).find(|up| dom[*up].is(n::select)).unwrap_or(0);
    Ok(Value::int(if list == 0 { 0 } else { options(dom, list).iter().position(|option| *option == id).unwrap_or(0) as i32 }))
}
fn set_option_value(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, text) = (need_element(vm, call)?, vm.string_of(call.at(0))?);
    change_attr(vm, id, n::value, Some(&text))?;
    Ok(Value::UNDEF)
}
fn option_label(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    match world(vm).dom[id].attr(n::label) {
        Some(label) => Ok(vm.text(label)),
        None => option_text(vm, call),
    }
}

// ───────── Картинки, скрипты, шаблоны ─────────

/// Размеры картинки: `width` — как показана, `naturalWidth` — какая есть.
fn image_size(vm: &mut Vm, call: &Call, natural: bool, height: bool) -> Res<Value> {
    let id = need_element(vm, call)?;
    let world = world(vm);
    let size = if natural { world.picture_size(id) } else { world.shown_size(id) };
    Ok(whole(vm, if height { size.1 } else { size.0 }))
}
fn set_image_width(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, number) = (need_element(vm, call)?, vm.to_i32(call.at(0))?);
    change_attr(vm, id, n::width, Some(&alloc::format!("{number}")))?;
    Ok(Value::UNDEF)
}
fn set_image_height(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, number) = (need_element(vm, call)?, vm.to_i32(call.at(0))?);
    change_attr(vm, id, n::height, Some(&alloc::format!("{number}")))?;
    Ok(Value::UNDEF)
}
fn image_complete(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    Ok(Value::bool(world(vm).picture_ready(id)))
}
fn image_source(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let url = world(vm).picture_url(id);
    Ok(vm.text(&url))
}
fn script_async(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let node = &world(vm).dom[id];
    Ok(Value::bool(node.has_attr(n::r#async) || node.flags & (flag::BY_SCRIPT | flag::IN_ORDER) == flag::BY_SCRIPT))
}
fn set_script_async(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let yes = vm.truth(call.at(0));
    let node = &mut world(vm).dom[id];
    if yes { node.flags &= !flag::IN_ORDER } else { node.flags |= flag::IN_ORDER }
    change_attr(vm, id, n::r#async, if yes { Some("") } else { None })?;
    Ok(Value::UNDEF)
}
fn template_content(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = need_element(vm, call)?;
    let content = world(vm).dom.content(id);
    Ok(wrap(vm, content))
}
fn class_list(vm: &mut Vm, call: &Call) -> Res<Value> {
    list::token_list(vm, call.this, n::class)
}
fn set_class_list(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, text) = (need_element(vm, call)?, vm.string_of(call.at(0))?);
    change_attr(vm, id, n::class, Some(&text))?;
    Ok(Value::UNDEF)
}

use crate::world::Measure as M;
pub const ELEMENT: &Table = &[
    ("get tagName", 0, tag_name),
    ("get localName", 0, local_name),
    ("get namespaceURI", 0, namespace),
    ("get prefix", 0, |_, _| Ok(Value::NULL)),
    ("get attributes", 0, attributes),
    ("get classList", 0, class_list),
    ("set classList", 1, set_class_list),
    ("getAttribute", 1, get_attribute),
    ("setAttribute", 2, set_attribute),
    ("removeAttribute", 1, remove_attribute),
    ("hasAttribute", 1, has_attribute),
    ("toggleAttribute", 1, toggle_attribute),
    ("getAttributeNS", 2, get_attribute_ns),
    ("setAttributeNS", 3, set_attribute_ns),
    ("removeAttributeNS", 2, remove_attribute_ns),
    ("hasAttributeNS", 2, has_attribute_ns),
    ("getAttributeNames", 0, attribute_names),
    ("getAttributeNode", 1, attribute_node),
    ("hasAttributes", 0, has_attributes),
    ("get innerHTML", 0, inner_html),
    ("set innerHTML", 1, set_inner_html),
    ("get outerHTML", 0, outer_html),
    ("set outerHTML", 1, set_outer_html),
    ("insertAdjacentHTML", 2, insert_html),
    ("insertAdjacentElement", 2, insert_element),
    ("insertAdjacentText", 2, insert_text),
    ("matches", 1, matches),
    ("webkitMatchesSelector", 1, matches),
    ("closest", 1, closest),
    ("getElementsByTagName", 1, by_tag),
    ("getElementsByTagNameNS", 2, by_tag_ns),
    ("getElementsByClassName", 1, by_class),
    ("attachShadow", 1, attach_shadow),
    ("get shadowRoot", 0, shadow_root),
    ("getBoundingClientRect", 0, bounding_rect),
    ("getClientRects", 0, client_rects),
    ("get clientWidth", 0, |vm, call| measure(vm, call, M::ClientWidth)),
    ("get clientHeight", 0, |vm, call| measure(vm, call, M::ClientHeight)),
    ("get clientLeft", 0, |vm, call| measure(vm, call, M::ClientLeft)),
    ("get clientTop", 0, |vm, call| measure(vm, call, M::ClientTop)),
    ("get scrollWidth", 0, |vm, call| measure(vm, call, M::ScrollWidth)),
    ("get scrollHeight", 0, |vm, call| measure(vm, call, M::ScrollHeight)),
    ("get scrollTop", 0, scroll_top),
    ("set scrollTop", 1, set_scroll_top),
    ("get scrollLeft", 0, scroll_left),
    ("set scrollLeft", 1, set_scroll_left),
    ("scroll", 2, |vm, call| scroll(vm, call, false)),
    ("scrollTo", 2, |vm, call| scroll(vm, call, false)),
    ("scrollBy", 2, |vm, call| scroll(vm, call, true)),
    ("scrollIntoView", 0, scroll_into_view),
];
pub const SHADOW: &Table = &[
    ("get host", 0, shadow_host),
    ("get innerHTML", 0, inner_html),
    ("set innerHTML", 1, set_inner_html),
    ("get activeElement", 0, active_inside),
];
/// То, что есть и у HTML, и у SVG.
pub const STYLED: &Table = &[
    ("get style", 0, style::inline),
    ("set style", 1, style::set_inline),
    ("get dataset", 0, list::dataset),
    ("get tabIndex", 0, tab_index),
    ("set tabIndex", 1, set_tab_index),
];
pub const HTML: &Table = &[
    ("get style", 0, style::inline),
    ("set style", 1, style::set_inline),
    ("get dataset", 0, list::dataset),
    ("get tabIndex", 0, tab_index),
    ("set tabIndex", 1, set_tab_index),
    ("get hidden", 0, hidden),
    ("set hidden", 1, set_hidden),
    ("get innerText", 0, inner_text),
    ("set innerText", 1, set_inner_text),
    ("get outerText", 0, inner_text),
    ("get contentEditable", 0, content_editable),
    ("set contentEditable", 1, set_content_editable),
    ("get isContentEditable", 0, is_editable),
    ("get offsetWidth", 0, |vm, call| measure(vm, call, M::OffsetWidth)),
    ("get offsetHeight", 0, |vm, call| measure(vm, call, M::OffsetHeight)),
    ("get offsetLeft", 0, |vm, call| measure(vm, call, M::OffsetLeft)),
    ("get offsetTop", 0, |vm, call| measure(vm, call, M::OffsetTop)),
    ("get offsetParent", 0, offset_parent),
];
pub const TEMPLATE: &Table = &[("get content", 0, template_content)];
/// Поле, в котором набирают текст.
pub const VALUE: &Table = &[
    ("get value", 0, value),
    ("set value", 1, set_value),
    ("get form", 0, form),
    ("get labels", 0, labels),
    ("get selectionStart", 0, selection_start),
    ("set selectionStart", 1, set_selection_start),
    ("get selectionEnd", 0, selection_end),
    ("set selectionEnd", 1, set_selection_end),
    ("get selectionDirection", 0, |vm, _| Ok(vm.name("none"))),
    ("setSelectionRange", 2, set_selection_range),
    ("select", 0, select_all),
];
pub const INPUT: &Table = &[
    ("get checked", 0, checked),
    ("set checked", 1, set_checked),
    ("get indeterminate", 0, indeterminate),
    ("set indeterminate", 1, set_indeterminate),
];
pub const TEXTAREA: &Table = &[
    ("get type", 0, |vm, _| Ok(vm.name("textarea"))),
    ("get textLength", 0, text_length),
    ("get defaultValue", 0, default_value),
    ("set defaultValue", 1, set_text_content),
];
pub const SELECT: &Table = &[
    ("get value", 0, value),
    ("set value", 1, set_select_value),
    ("get type", 0, select_type),
    ("get form", 0, form),
    ("get labels", 0, labels),
    ("get options", 0, |vm, call| list::live(vm, call, list::OPTIONS)),
    ("get selectedOptions", 0, |vm, call| list::live(vm, call, list::CHOSEN)),
    ("get selectedIndex", 0, selected_index),
    ("set selectedIndex", 1, set_selected_index),
    ("get length", 0, option_length),
    ("add", 1, add_option),
];
pub const OPTION: &Table = &[
    ("get value", 0, value),
    ("set value", 1, set_option_value),
    ("get selected", 0, checked),
    ("set selected", 1, set_selected),
    ("get text", 0, option_text),
    ("set text", 1, set_text_content),
    ("get label", 0, option_label),
    ("get index", 0, option_index),
    ("get form", 0, form),
];
pub const IMAGE: &Table = &[
    ("get width", 0, |vm, call| image_size(vm, call, false, false)),
    ("set width", 1, set_image_width),
    ("get height", 0, |vm, call| image_size(vm, call, false, true)),
    ("set height", 1, set_image_height),
    ("get naturalWidth", 0, |vm, call| image_size(vm, call, true, false)),
    ("get naturalHeight", 0, |vm, call| image_size(vm, call, true, true)),
    ("get complete", 0, image_complete),
    ("get currentSrc", 0, image_source),
];
pub const SCRIPT: &Table = &[
    ("get async", 0, script_async),
    ("set async", 1, set_script_async),
    ("get text", 0, default_value),
    ("set text", 1, set_text_content),
];
pub const FORM: &Table = &[("get elements", 0, |vm, call| list::live(vm, call, list::FIELDS)), ("get length", 0, |vm, call| {
    let id = need_element(vm, call)?;
    let list = list::live_of(vm, id, call.this, list::FIELDS, n::empty);
    Ok(Value::int(list::size(vm, list.0) as i32))
})];
