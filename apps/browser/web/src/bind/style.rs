//! `element.style` и `getComputedStyle`.
use super::*;
use crate::css::{
    props::{self, Prop, p},
    select::Part,
    sheet,
    style::{Style, inline_decls, split_inline},
    value::Val,
    word::w,
};

/// Имя свойства, как его пишет программа: `backgroundColor`, `background-color`, `webkitTransform`.
fn css_name(name: &str) -> Option<String> {
    let dashed = if name.starts_with("--") {
        return Some(name.into());
    } else if name == "cssFloat" {
        "float".into()
    } else if name.contains('-') {
        name.to_ascii_lowercase()
    } else {
        let text = list::dashed(name, "");
        match text.strip_prefix('-').unwrap_or(&text).split_once('-') {
            Some(("webkit" | "moz" | "ms", _)) if !text.starts_with('-') => alloc::format!("-{text}"),
            _ => text,
        }
    };
    if Prop::find(&dashed).is_some() || props::is_harmless(&dashed) { Some(dashed) } else { None }
}
/// Собрать сокращённое свойство из полных: `margin: 1px 2px`.
fn joined(prop: Prop, get: &dyn Fn(Prop) -> Option<String>) -> Option<String> {
    let parts: Option<Vec<String>> = props::parts_of(prop).iter().map(|part| get(*part)).collect();
    let mut parts = parts?;
    match prop {
        p::border_top | p::border_right | p::border_bottom | p::border_left | p::outline => return Some(parts.join(" ")),
        p::border => {
            let same = |from: usize| parts[from..from + 4].iter().all(|part| *part == parts[from]);
            return if same(0) && same(4) && same(8) { Some(alloc::format!("{} {} {}", parts[0], parts[4], parts[8])) } else { Some(String::new()) };
        }
        p::background => return Some(alloc::format!("{} {} {}", parts[0], parts[1], parts[4])),
        p::font => return Some(alloc::format!("{} {} {} / {} {}", parts[0], parts[2], parts[4], parts[5], parts[6])),
        p::flex | p::flex_flow | p::transition | p::animation | p::list_style | p::text_decoration => return Some(parts.join(" ")),
        _ => {}
    }
    if parts.len() == 4 && parts[3] == parts[1] {
        parts.pop();
        if parts[2] == parts[0] {
            parts.pop();
        }
    }
    if parts.len() == 2 && parts[1] == parts[0] {
        parts.pop();
    }
    Some(parts.join(" "))
}
/// Значение из атрибута `style`.
fn inline_text(text: &str, name: &str, old: bool) -> String {
    let Some(prop) = Prop::find(name) else {
        return split_inline(text).into_iter().rev().find(|one| one.0 == name).map_or(String::new(), |one| one.1.into());
    };
    let decls = inline_decls(text, old, None, &|url| url.into());
    let value = |prop: Prop| decls.iter().rev().find(|decl| decl.prop == prop).map(|decl| decl.val.text());
    value(prop).or_else(|| if prop.is_short() { joined(prop, &value) } else { None }).unwrap_or_default()
}
/// Поменять одно объявление в атрибуте `style`. Пустое значение — убрать.
fn change(vm: &mut Vm, id: Id, name: &str, value: &str, important: bool) -> Res<()> {
    let world = world(vm);
    let quirks = world.dom.quirks;
    let old = String::from(world.dom[id].attr(n::style).unwrap_or(""));
    let value = value.trim();
    if !value.is_empty() && !sheet::declare(name, value, false, &mut world.dom.names, &|url| url.into(), &mut Vec::new()) {
        return Ok(());
    }
    let prop = Prop::find(name);
    let covers = |other: &str| {
        let Some(other) = Prop::find(other) else { return other == name };
        prop.is_some_and(|prop| prop == other || props::parts_of(prop).contains(&other) || !props::parts_of(prop).is_empty() && !props::parts_of(other).is_empty() && props::parts_of(other).iter().all(|part| props::parts_of(prop).contains(part)))
    };
    let mut fresh = String::new();
    let mut put = |name: &str, value: &str, important: bool| {
        if !fresh.is_empty() {
            fresh.push(' ');
        }
        fresh.push_str(name);
        fresh.push_str(": ");
        fresh.push_str(value);
        fresh.push_str(if important { " !important;" } else { ";" });
    };
    let mut placed = value.is_empty();
    for (other, text, strong) in split_inline(&old) {
        if covers(other) {
            // Новое значение остаётся на месте старого.
            if !placed {
                put(name, value, important);
                placed = true;
            }
            continue;
        }
        let parent = Prop::find(other).filter(|other| prop.is_some_and(|prop| props::parts_of(*other).contains(&prop)));
        if parent.is_some() && value.is_empty() {
            // Из `margin: 1px` убрали `margin-top`: остаются три другие стороны.
            for decl in inline_decls(&alloc::format!("{other}: {text}"), quirks, None, &|url| url.into()) {
                if Some(decl.prop) != prop {
                    put(decl.prop.name(), &decl.val.text(), strong);
                }
            }
            continue;
        }
        put(other, text, strong);
    }
    if !placed {
        put(name, value, important);
    }
    if fresh == old {
        return Ok(());
    }
    if fresh.is_empty() && !world.dom[id].has_attr(n::style) {
        return Ok(());
    }
    element::change_attr(vm, id, n::style, Some(&fresh))
}
/// Готовое значение свойства — то, что показывает `getComputedStyle`.
fn computed_text(world: &mut World, id: Id, part: u32, name: &str) -> String {
    let Some(style) = world.style_of(id, part) else { return String::new() };
    if name.starts_with("--") {
        return world.styles.names.find(name).and_then(|name| style.vars.get(name)).map_or(String::new(), |text| (**text).into());
    }
    let Some(prop) = Prop::find(name) else { return String::new() };
    let size = if part == 0 && matches!(prop, p::width | p::height | p::top | p::left | p::right | p::bottom | p::margin | p::margin_left | p::margin_right | p::margin_top | p::margin_bottom | p::padding_left | p::padding_right | p::padding_top | p::padding_bottom | p::padding) {
        world.used_sizes(id)
    } else {
        None
    };
    let value = |prop: Prop| {
        let number = size.as_ref().and_then(|size| match prop {
            p::width => Some(size.width),
            p::height => Some(size.height),
            p::margin_top => Some(size.margin[0]),
            p::margin_right => Some(size.margin[1]),
            p::margin_bottom => Some(size.margin[2]),
            p::margin_left => Some(size.margin[3]),
            p::padding_top => Some(size.padding[0]),
            p::padding_right => Some(size.padding[1]),
            p::padding_bottom => Some(size.padding[2]),
            p::padding_left => Some(size.padding[3]),
            _ => None,
        });
        Some(match number {
            Some(number) => crate::css::value::px(number).text(),
            None if part != 0 && prop == p::content => match style.get(prop) {
                Val::Word(w::normal | w::none) => "none".into(),
                val if val.text().contains("attr(") => alloc::format!("{:?}", crate::layout::build::content(&world.dom, id, if part == 1 { crate::layout::Part::Before } else { crate::layout::Part::After }, &style)),
                val => val.text(),
            },
            None => shown(&style, prop),
        })
    };
    if prop.is_short() { joined(prop, &value).unwrap_or_default() } else { value(prop).unwrap_or_default() }
}
fn shown(style: &Style, prop: Prop) -> String {
    match (prop, style.get(prop)) {
        (_, Val::Word(w::current)) => Val::Color(style.color(prop)).text(),
        (p::border_top_width | p::border_right_width | p::border_bottom_width | p::border_left_width, _) => {
            let side = props::BORDER_WIDTH.iter().position(|one| *one == prop).unwrap_or(0);
            crate::css::value::px(style.border(side)).text()
        }
        (p::word_spacing, Val::Word(w::normal)) => crate::css::value::ZERO.text(),
        (p::line_height, Val::Num(_)) => crate::css::value::px(style.line_height().unwrap_or(0.0)).text(),
        (p::transform, val) if !val.is(w::none) => {
            let m = crate::css::shape::matrix(val, 0.0, 0.0);
            let [a, b, c, d, e, f] = m.map(crate::css::value::Short);
            alloc::format!("matrix({a}, {b}, {c}, {d}, {e}, {f})")
        }
        (_, val) => val.text(),
    }
}

pub fn get(vm: &mut Vm, object: u32, key: Value) -> Option<Value> {
    let (id, part, computed) = (data(object, 1), data(object, 3), data(object, 0) == host::COMPUTED);
    let world = world(vm);
    if key.is_int() {
        let name = if computed {
            String::from(Prop::longs().nth(key.as_int() as usize)?.name())
        } else {
            split_inline(world.dom[id].attr(n::style).unwrap_or("")).get(key.as_int() as usize)?.0.into()
        };
        return Some(vm.text(&name));
    }
    let name = css_name(&key_name(vm, key)?)?;
    let text = if computed { computed_text(world, id, part, &name) } else { inline_text(world.dom[id].attr(n::style).unwrap_or(""), &name, world.dom.quirks) };
    Some(vm.text(&text))
}
pub fn set(vm: &mut Vm, object: u32, key: Value, value: Value) -> Res<bool> {
    let Some(name) = key_name(vm, key).and_then(|name| css_name(&name)) else { return Ok(false) };
    let text = if value == Value::NULL { String::new() } else { vm.string_of(value)? };
    change(vm, data(object, 1), &name, &text, false)?;
    Ok(true)
}
pub fn keys(vm: &mut Vm, object: u32, to: &mut Vec<Value>) {
    let count = if data(object, 0) == host::COMPUTED { 0 } else { split_inline(world(vm).dom[data(object, 1)].attr(n::style).unwrap_or("")).len() };
    to.extend((0..count).map(|index| Value::int(index as i32)));
}
pub fn inline(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let proto = world(vm).protos.style;
    let object = new_host(vm, host::STYLE, id, call.this, 0, proto);
    set_flag(object.0, EXOTIC);
    Ok(object)
}
/// `element.style = "color: red"`.
pub fn set_inline(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, text) = (this_node(vm, call)?, vm.string_of(call.at(0))?);
    element::change_attr(vm, id, n::style, Some(&text))?;
    Ok(Value::UNDEF)
}
pub fn computed(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = node_of(call.at(0));
    if id == 0 || !world(vm).dom[id].is_element() {
        return Err(vm.type_error("Failed to execute 'getComputedStyle' on 'Window': parameter 1 is not of type 'Element'."));
    }
    let part = if call.at(1).is_nullish() { String::new() } else { vm.string_of(call.at(1))? };
    let part = match part.trim_start_matches(':') {
        "before" => Part::Before as u32,
        "after" => Part::After as u32,
        _ => 0,
    };
    let proto = world(vm).protos.style;
    let object = new_host(vm, host::COMPUTED, id, call.at(0), part, proto);
    set_flag(object.0, EXOTIC);
    Ok(object)
}
fn this_style(vm: &mut Vm, call: &Call) -> Res<(Id, bool)> {
    if call.this.is_class(class::HOST) && matches!(data(call.this.0, 0), host::STYLE | host::COMPUTED) { Ok((data(call.this.0, 1), data(call.this.0, 0) == host::COMPUTED)) } else { Err(illegal(vm)) }
}
fn property_name(vm: &mut Vm, value: Value) -> Res<String> {
    let name = vm.string_of(value)?;
    Ok(if name.starts_with("--") { name } else { name.to_ascii_lowercase() })
}
fn get_property(vm: &mut Vm, call: &Call) -> Res<Value> {
    let ((id, computed), name) = (this_style(vm, call)?, property_name(vm, call.at(0))?);
    let part = data(call.this.0, 3);
    let world = world(vm);
    let text = if computed { computed_text(world, id, part, &name) } else { inline_text(world.dom[id].attr(n::style).unwrap_or(""), &name, world.dom.quirks) };
    Ok(vm.text(&text))
}
fn get_priority(vm: &mut Vm, call: &Call) -> Res<Value> {
    let ((id, _), name) = (this_style(vm, call)?, property_name(vm, call.at(0))?);
    let strong = split_inline(world(vm).dom[id].attr(n::style).unwrap_or("")).iter().any(|one| one.0 == name && one.2);
    Ok(vm.name(if strong { "important" } else { "" }))
}
fn set_property(vm: &mut Vm, call: &Call) -> Res<Value> {
    let ((id, computed), name) = (this_style(vm, call)?, property_name(vm, call.at(0))?);
    if computed {
        return Err(dom_error(vm, "NoModificationAllowedError", "These styles are computed, and therefore the property is read-only."));
    }
    let text = if call.at(1).is_nullish() { String::new() } else { vm.string_of(call.at(1))? };
    let important = !call.at(2).is_nullish() && vm.string_of(call.at(2))?.eq_ignore_ascii_case("important");
    change(vm, id, &name, &text, important)?;
    Ok(Value::UNDEF)
}
fn remove_property(vm: &mut Vm, call: &Call) -> Res<Value> {
    let ((id, _), name) = (this_style(vm, call)?, property_name(vm, call.at(0))?);
    let world = world(vm);
    let old = inline_text(world.dom[id].attr(n::style).unwrap_or(""), &name, world.dom.quirks);
    change(vm, id, &name, "", false)?;
    Ok(vm.text(&old))
}
fn css_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, computed) = this_style(vm, call)?;
    Ok(if computed { vm.empty } else { vm.text(world(vm).dom[id].attr(n::style).unwrap_or("")) })
}
fn set_css_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    let ((id, _), text) = (this_style(vm, call)?, vm.string_of(call.at(0))?);
    element::change_attr(vm, id, n::style, Some(&text))?;
    Ok(Value::UNDEF)
}
fn length(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, computed) = this_style(vm, call)?;
    Ok(Value::int(if computed { Prop::longs().count() } else { split_inline(world(vm).dom[id].attr(n::style).unwrap_or("")).len() } as i32))
}
fn item(vm: &mut Vm, call: &Call) -> Res<Value> {
    let index = vm.to_i32(call.at(0))?;
    this_style(vm, call)?;
    Ok(get(vm, call.this.0, Value::int(index)).unwrap_or(vm.empty))
}
pub fn setup(vm: &mut Vm) {
    let proto = vm.new_proto(vm.p.object);
    vm.class("CSSStyleDeclaration", 0, |vm, _| Err(vm.type_error("Illegal constructor")), proto, &[
        ("getPropertyValue", 1, get_property),
        ("getPropertyPriority", 1, get_priority),
        ("setProperty", 2, set_property),
        ("removeProperty", 1, remove_property),
        ("get cssText", 0, css_text),
        ("set cssText", 1, set_css_text),
        ("get length", 0, length),
        ("item", 1, item),
        ("get parentRule", 0, |_, _| Ok(Value::NULL)),
    ], &[]);
    vm.tag(proto, "CSSStyleDeclaration");
    world(vm).protos.style = proto;
}
