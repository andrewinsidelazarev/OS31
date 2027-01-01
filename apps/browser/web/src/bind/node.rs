//! Узлы дерева глазами скрипта: `parentNode`, `appendChild`, `querySelector`…
use super::*;
use crate::{
    css::select::{self, Selector},
    dom::What,
};
use alloc::rc::Rc;

/// Дерево поменялось: сделать всё, что из этого следует, — запустить вставленные скрипты, предупредить свои элементы и наблюдателей.
pub fn settle(vm: &mut Vm) -> Res<()> {
    let world = world(vm);
    if !world.dom.records.is_empty() && !world.records_wait {
        world.records_wait = true;
        vm.jobs.push_back(js::Job { run: |vm, _| deliver_records(vm), with: [Value::UNDEF; 4] });
    }
    // Элементы страницы тоже занимают память, а куча скриптов их не видит: время от времени проверяем место сами.
    world.settled = world.settled.wrapping_add(1);
    if world.settled % 64 == 0 && (world.system.room)() < js::LAST {
        vm.heap.full = true;
    }
    world.sheets_changed |= core::mem::take(&mut world.dom.shadows_changed);
    if !world.dom.slots_changed.is_empty() && !core::mem::replace(&mut world.slots_wait, true) {
        vm.jobs.push_back(js::Job { run: |vm, _| tell_slots(vm), with: [Value::UNDEF; 4] });
    }
    if world.dom.arrived.is_empty() && world.dom.left.is_empty() {
        return Ok(());
    }
    window::arrivals(vm)
}
/// Сказать слотам, что в них теперь показано другое.
fn tell_slots(vm: &mut Vm) -> Res<()> {
    let world = world(vm);
    world.slots_wait = false;
    for id in core::mem::take(&mut world.dom.slots_changed) {
        let (node, name) = (wrap(vm, id), vm.name("slotchange"));
        window::call(vm, world.calls.fire, &[node, name, Value::TRUE, Value::FALSE]);
    }
    Ok(())
}
/// Отдать наблюдателям (`MutationObserver`) всё, что накопилось.
pub fn deliver_records(vm: &mut Vm) -> Res<()> {
    let world = world(vm);
    world.records_wait = false;
    let records = core::mem::take(&mut world.dom.records);
    let list = vm.new_array();
    for record in records {
        let one = vm.new_object();
        let what = match record.what {
            What::Children => "childList",
            What::Attributes => "attributes",
            What::Text => "characterData",
        };
        let what = vm.name(what);
        vm.put_text(one, "type", what);
        for (name, id) in [("target", record.target), ("previousSibling", record.prev), ("nextSibling", record.next)] {
            let node = wrap(vm, id);
            vm.put_text(one, name, node);
        }
        for (name, ids) in [("addedNodes", &record.added), ("removedNodes", &record.removed)] {
            let nodes = node_list(vm, ids);
            vm.put_text(one, name, nodes);
        }
        let attr = if record.what == What::Attributes { name_value(vm, record.attr) } else { Value::NULL };
        vm.put_text(one, "attributeName", attr);
        vm.put_text(one, "attributeNamespace", Value::NULL);
        let old = record.old.map_or(Value::NULL, |old| vm.text(&old));
        vm.put_text(one, "oldValue", old);
        vm.push(list, one);
    }
    let run = world.calls.records;
    vm.call(run, Value::UNDEF, &[list])?;
    Ok(())
}
fn go(vm: &mut Vm, call: &Call, step: fn(&Dom, Id) -> Id) -> Res<Value> {
    let id = this_node(vm, call)?;
    let found = step(&world(vm).dom, id);
    Ok(wrap(vm, found))
}
fn parent(vm: &mut Vm, call: &Call) -> Res<Value> {
    go(vm, call, |dom, id| dom[id].parent)
}
fn parent_element(vm: &mut Vm, call: &Call) -> Res<Value> {
    go(vm, call, |dom, id| if dom[dom[id].parent].is_element() { dom[id].parent } else { 0 })
}
fn first(vm: &mut Vm, call: &Call) -> Res<Value> {
    go(vm, call, |dom, id| dom[id].first)
}
fn last(vm: &mut Vm, call: &Call) -> Res<Value> {
    go(vm, call, |dom, id| dom[id].last)
}
fn next(vm: &mut Vm, call: &Call) -> Res<Value> {
    go(vm, call, |dom, id| dom[id].next)
}
fn prev(vm: &mut Vm, call: &Call) -> Res<Value> {
    go(vm, call, |dom, id| dom[id].prev)
}
fn first_element(vm: &mut Vm, call: &Call) -> Res<Value> {
    go(vm, call, |dom, id| dom.elements(id).next().unwrap_or(0))
}
fn last_element(vm: &mut Vm, call: &Call) -> Res<Value> {
    go(vm, call, |dom, id| dom.elements(id).last().unwrap_or(0))
}
fn next_element(vm: &mut Vm, call: &Call) -> Res<Value> {
    go(vm, call, select::after)
}
fn prev_element(vm: &mut Vm, call: &Call) -> Res<Value> {
    go(vm, call, select::before)
}
fn node_type(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    Ok(Value::int(match world(vm).dom[id].kind {
        Kind::Element => 1,
        Kind::Text => 3,
        Kind::Comment => 8,
        Kind::Document | Kind::Free => 9,
        Kind::Doctype => 10,
        Kind::Fragment | Kind::Shadow => 11,
    }))
}
pub fn node_name(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let node = &world(vm).dom[id];
    let name = match node.kind {
        Kind::Element => return element::tag_name(vm, call),
        Kind::Text => "#text",
        Kind::Comment => "#comment",
        Kind::Document | Kind::Free => "#document",
        Kind::Fragment | Kind::Shadow => "#document-fragment",
        Kind::Doctype => return Ok(vm.text(&node.text)),
    };
    Ok(vm.name(name))
}
fn is_data(dom: &Dom, id: Id) -> bool {
    matches!(dom[id].kind, Kind::Text | Kind::Comment)
}
fn node_value(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let dom = &world(vm).dom;
    Ok(if is_data(dom, id) { vm.text(&dom[id].text) } else { Value::NULL })
}
fn change_text(vm: &mut Vm, id: Id, text: String) -> Res<()> {
    let world = world(vm);
    world.dom.set_text(id, text);
    // Правила стилей живут в тексте `<style>`: поменялся текст — поменялись правила.
    if world.dom[world.dom[id].parent].is(n::style) {
        world.sheets_changed = true;
    }
    settle(vm)
}
fn string_or_empty(vm: &mut Vm, value: Value) -> Res<String> {
    if value == Value::NULL { Ok(String::new()) } else { vm.string_of(value) }
}
fn set_node_value(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    if is_data(&world(vm).dom, id) {
        let text = string_or_empty(vm, call.at(0))?;
        change_text(vm, id, text)?;
    }
    Ok(Value::UNDEF)
}
fn text_content(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let dom = &world(vm).dom;
    if matches!(dom[id].kind, Kind::Document | Kind::Doctype) {
        return Ok(Value::NULL);
    }
    let text = dom.text_of(id);
    Ok(vm.text(&text))
}
pub fn set_text_content(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let text = if call.at(0) == Value::UNDEF { String::new() } else { string_or_empty(vm, call.at(0))? };
    if is_data(&world(vm).dom, id) {
        change_text(vm, id, text)?;
        return Ok(Value::UNDEF);
    }
    let world = world(vm);
    if matches!(world.dom[id].kind, Kind::Document | Kind::Doctype) {
        return Ok(Value::UNDEF);
    }
    let mark = world.dom.records.len();
    world.dom.clear(id);
    if !text.is_empty() {
        let node = world.dom.text_node(text);
        world.dom.append(id, node);
    }
    world.dom.one_record(mark, id);
    if world.dom[id].is(n::style) {
        world.sheets_changed = true;
    }
    settle(vm)?;
    Ok(Value::UNDEF)
}
fn owner_document(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    Ok(if id == DOCUMENT { Value::NULL } else { wrap(vm, DOCUMENT) })
}
fn is_connected(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    Ok(Value::bool(world(vm).dom[id].connected()))
}
fn base_uri(vm: &mut Vm, _: &Call) -> Res<Value> {
    let base = world(vm).base().text();
    Ok(vm.text(&base))
}

// ───────── Перестановка узлов ─────────

/// Поставить узел на место — со всеми проверками, которые положены.
pub fn place(vm: &mut Vm, parent: Id, child: Id, before: Id) -> Res<()> {
    let world = world(vm);
    let dom = &mut world.dom;
    let good = dom[parent].is_parent() && !matches!(dom[child].kind, Kind::Document | Kind::Shadow);
    if !good || dom.contains(child, parent) {
        return Err(dom_error(vm, "HierarchyRequestError", "The new child element contains the parent."));
    }
    if before != 0 && dom[before].parent != parent {
        return Err(dom_error(vm, "NotFoundError", "The node before which the new node is to be inserted is not a child of this node."));
    }
    let before = if before == child { dom[child].next } else { before };
    if dom[parent].is(n::style) {
        world.sheets_changed = true;
    }
    dom.insert(parent, child, before);
    settle(vm)
}
fn append_child(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, child) = (this_node(vm, call)?, need_node(vm, call, 0, "appendChild")?);
    place(vm, id, child, 0)?;
    Ok(call.at(0))
}
fn insert_before(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, child) = (this_node(vm, call)?, need_node(vm, call, 0, "insertBefore")?);
    let before = if call.at(1).is_nullish() { 0 } else { need_node(vm, call, 1, "insertBefore")? };
    place(vm, id, child, before)?;
    Ok(call.at(0))
}
fn take_away(vm: &mut Vm, child: Id) -> Res<()> {
    let world = world(vm);
    if world.dom[world.dom[child].parent].is(n::style) {
        world.sheets_changed = true;
    }
    world.dom.remove(child);
    settle(vm)
}
fn remove_child(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, child) = (this_node(vm, call)?, need_node(vm, call, 0, "removeChild")?);
    if world(vm).dom[child].parent != id {
        return Err(dom_error(vm, "NotFoundError", "The node to be removed is not a child of this node."));
    }
    take_away(vm, child)?;
    Ok(call.at(0))
}
fn replace_child(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, child, old) = (this_node(vm, call)?, need_node(vm, call, 0, "replaceChild")?, need_node(vm, call, 1, "replaceChild")?);
    let dom = &world(vm).dom;
    if dom[old].parent != id {
        return Err(dom_error(vm, "NotFoundError", "The node to be replaced is not a child of this node."));
    }
    if child != old {
        let mut before = dom[old].next;
        if before == child {
            before = dom[child].next;
        }
        world(vm).dom.remove(old);
        place(vm, id, child, before)?;
    }
    Ok(call.at(1))
}
/// Параметры `append("текст", узел…)` одним узлом: несколько складываются во фрагмент.
fn gather(vm: &mut Vm, call: &Call, from: usize) -> Res<Id> {
    let mut list = Vec::new();
    for value in call.args().iter().skip(from) {
        let id = match node_of(*value) {
            0 => {
                let text = vm.string_of(*value)?;
                world(vm).dom.text_node(text)
            }
            id => id,
        };
        list.push(id);
    }
    let dom = &mut world(vm).dom;
    if list.len() == 1 {
        return Ok(list[0]);
    }
    let fragment = dom.fragment();
    for id in list {
        dom.append(fragment, id);
    }
    Ok(fragment)
}
fn append(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, child) = (this_node(vm, call)?, gather(vm, call, 0)?);
    place(vm, id, child, 0)?;
    Ok(Value::UNDEF)
}
fn prepend(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, child) = (this_node(vm, call)?, gather(vm, call, 0)?);
    let before = world(vm).dom[id].first;
    place(vm, id, child, before)?;
    Ok(Value::UNDEF)
}
fn replace_children(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, child) = (this_node(vm, call)?, gather(vm, call, 0)?);
    let mark = world(vm).dom.records.len();
    world(vm).dom.clear(id);
    place(vm, id, child, 0)?;
    world(vm).dom.one_record(mark, id);
    Ok(Value::UNDEF)
}
fn put_before(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, child) = (this_node(vm, call)?, gather(vm, call, 0)?);
    let parent = world(vm).dom[id].parent;
    if parent != 0 {
        place(vm, parent, child, id)?;
    }
    Ok(Value::UNDEF)
}
fn put_after(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, child) = (this_node(vm, call)?, gather(vm, call, 0)?);
    let node = &world(vm).dom[id];
    if node.parent != 0 {
        place(vm, node.parent, child, node.next)?;
    }
    Ok(Value::UNDEF)
}
fn replace_with(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, child) = (this_node(vm, call)?, gather(vm, call, 0)?);
    let dom = &mut world(vm).dom;
    let (parent, next) = (dom[id].parent, dom[id].next);
    if parent != 0 && child != id {
        dom.remove(id);
        place(vm, parent, child, if next == child { 0 } else { next })?;
    }
    Ok(Value::UNDEF)
}
fn remove(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    take_away(vm, id)?;
    Ok(Value::UNDEF)
}
fn clone(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let deep = vm.truth(call.at(0));
    let copy = world(vm).dom.clone_node(id, deep);
    window::upgrade_below(vm, copy)?;
    Ok(wrap(vm, copy))
}

// ───────── Вопросы о дереве ─────────

fn contains(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, inner) = (this_node(vm, call)?, node_of(call.at(0)));
    Ok(Value::bool(inner != 0 && world(vm).dom.contains(id, inner)))
}
fn compare(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, other) = (this_node(vm, call)?, need_node(vm, call, 0, "compareDocumentPosition")?);
    let dom = &world(vm).dom;
    if id == other {
        return Ok(Value::int(0));
    }
    let path = |id: Id| {
        let mut path: Vec<Id> = core::iter::once(id).chain(dom.ancestors(id)).collect();
        path.reverse();
        path
    };
    let (mine, theirs) = (path(id), path(other));
    if mine[0] != theirs[0] {
        return Ok(Value::int(1 | 32 | if id < other { 4 } else { 2 }));
    }
    let same = mine.iter().zip(&theirs).take_while(|(a, b)| a == b).count();
    Ok(Value::int(if same == mine.len() {
        16 | 4
    } else if same == theirs.len() {
        8 | 2
    } else {
        let mut at = mine[same];
        while at != 0 && at != theirs[same] {
            at = dom[at].next;
        }
        if at != 0 { 4 } else { 2 }
    }))
}
fn root_node(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let mut composed = false;
    if call.at(0).is_object() {
        let value = vm.get_text(call.at(0), "composed")?;
        composed = vm.truth(value);
    }
    let dom = &world(vm).dom;
    let mut root = dom.root_of(id);
    while composed && dom.host(root) != 0 && dom[root].kind == Kind::Shadow {
        root = dom.root_of(dom.host(root));
    }
    Ok(wrap(vm, root))
}
fn has_children(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    Ok(Value::bool(world(vm).dom[id].first != 0))
}
fn is_same(_: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(call.this == call.at(0)))
}
fn is_equal(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, other) = (this_node(vm, call)?, node_of(call.at(0)));
    let dom = &world(vm).dom;
    Ok(Value::bool(other != 0 && dom[id].kind == dom[other].kind && dom.outer_html(id) == dom.outer_html(other)))
}
/// Соседние куски текста — в один, пустые — прочь.
fn normalize(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let dom = &mut world(vm).dom;
    let texts: Vec<Id> = dom.below(id).filter(|node| dom[*node].is_text()).collect();
    for node in texts {
        let prev = dom[node].prev;
        if dom[node].text.is_empty() {
            dom.remove(node);
        } else if prev != 0 && dom[prev].is_text() {
            let joined = alloc::format!("{}{}", dom[prev].text, dom[node].text);
            dom.set_text(node, joined);
            dom.remove(prev);
        }
    }
    settle(vm)?;
    Ok(Value::UNDEF)
}
fn child_count(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    Ok(Value::int(world(vm).dom.elements(id).count() as i32))
}

// ───────── Поиск ─────────

/// Разобранный селектор: одни и те же строки ищут тысячи раз.
pub fn selector(vm: &mut Vm, value: Value) -> Res<Rc<Vec<Selector>>> {
    let text = vm.string_of(value)?;
    let world = world(vm);
    if let Some(at) = world.selectors.iter().position(|one| *one.0 == *text) {
        return Ok(world.selectors[at].1.clone());
    }
    let Some(list) = select::parse_list(&text, &mut world.dom.names) else {
        return Err(dom_error(vm, "SyntaxError", &alloc::format!("'{text}' is not a valid selector.")));
    };
    let list = Rc::new(list);
    if world.selectors.len() >= 48 {
        world.selectors.remove(0);
    }
    world.selectors.push((text.into(), list.clone()));
    Ok(list)
}
fn query(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, list) = (this_node(vm, call)?, selector(vm, call.at(0))?);
    let world = world(vm);
    let found = select::Live { scope: id, ..world.live }.find(&world.dom, id, &list);
    Ok(wrap(vm, found))
}
fn query_all(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, list) = (this_node(vm, call)?, selector(vm, call.at(0))?);
    let world = world(vm);
    let found = select::Live { scope: id, ..world.live }.find_all(&world.dom, id, &list);
    Ok(node_list(vm, &found))
}
fn by_id(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, name) = (this_node(vm, call)?, vm.string_of(call.at(0))?);
    let found = world(vm).dom.by_id(id, &name);
    Ok(wrap(vm, found))
}

// ───────── Текст ─────────
//
// Места в тексте JavaScript считает половинками знаков UTF-16, а узел хранит UTF-8: перед правкой место надо пересчитать.

/// Место в байтах по месту в UTF-16.
pub fn byte_at(text: &str, units: usize) -> usize {
    if text.is_ascii() {
        return units.min(text.len());
    }
    let mut left = units;
    for (at, letter) in text.char_indices() {
        if left == 0 {
            return at;
        }
        left = left.saturating_sub(letter.len_utf16());
    }
    text.len()
}
pub fn units(text: &str) -> usize {
    if text.is_ascii() { text.len() } else { text.chars().map(char::len_utf16).sum() }
}
fn data_length(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    Ok(Value::int(units(&world(vm).dom[id].text) as i32))
}
/// Заменить `count` знаков с места `at` на `with`.
fn splice(vm: &mut Vm, id: Id, at: Value, count: Option<Value>, with: &str) -> Res<()> {
    let (at, count) = (vm.to_i32(at)?.max(0) as usize, match count {
        Some(count) => vm.to_i32(count)?.max(0) as usize,
        None => 0,
    });
    let text = &world(vm).dom[id].text;
    if at > units(text) {
        return Err(dom_error(vm, "IndexSizeError", "The offset is larger than the node's length."));
    }
    let (from, to) = (byte_at(text, at), byte_at(text, at + count));
    let fresh = alloc::format!("{}{with}{}", &text[..from], &text[to..]);
    change_text(vm, id, fresh)
}
fn append_data(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, more) = (this_node(vm, call)?, vm.string_of(call.at(0))?);
    let fresh = alloc::format!("{}{more}", world(vm).dom[id].text);
    change_text(vm, id, fresh)?;
    Ok(Value::UNDEF)
}
fn insert_data(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, more) = (this_node(vm, call)?, vm.string_of(call.at(1))?);
    splice(vm, id, call.at(0), None, &more)?;
    Ok(Value::UNDEF)
}
fn delete_data(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    splice(vm, id, call.at(0), Some(call.at(1)), "")?;
    Ok(Value::UNDEF)
}
fn replace_data(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, more) = (this_node(vm, call)?, vm.string_of(call.at(2))?);
    splice(vm, id, call.at(0), Some(call.at(1)), &more)?;
    Ok(Value::UNDEF)
}
fn substring_data(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let (at, count) = (vm.to_i32(call.at(0))?.max(0) as usize, vm.to_i32(call.at(1))?.max(0) as usize);
    let text = &world(vm).dom[id].text;
    Ok(vm.text(&text[byte_at(text, at)..byte_at(text, at + count)]))
}
fn split_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let at = vm.to_i32(call.at(0))?.max(0) as usize;
    let dom = &mut world(vm).dom;
    let place = byte_at(&dom[id].text, at);
    let (head, tail) = (String::from(&dom[id].text[..place]), String::from(&dom[id].text[place..]));
    dom.set_text(id, head);
    let fresh = dom.text_node(tail);
    let (parent, next) = (dom[id].parent, dom[id].next);
    if parent != 0 {
        dom.insert(parent, fresh, next);
    }
    let result = wrap(vm, fresh);
    settle(vm)?;
    Ok(result)
}
/// Для наследников: `class A extends Text`.
fn finish(vm: &mut Vm, call: &Call, id: Id) -> Res<Value> {
    let object = wrap(vm, id);
    let usual = vm.get_proto(object)?;
    let proto = vm.proto_for(call, usual)?;
    if proto != usual {
        vm.set_proto(object.0, proto);
    }
    Ok(object)
}
pub fn new_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_new(call, "Text")?;
    let text = if call.argc > 0 { vm.string_of(call.at(0))? } else { String::new() };
    let id = world(vm).dom.text_node(text);
    finish(vm, call, id)
}
pub fn new_comment(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_new(call, "Comment")?;
    let text = if call.argc > 0 { vm.string_of(call.at(0))? } else { String::new() };
    let id = world(vm).dom.comment(text);
    finish(vm, call, id)
}
pub fn new_fragment(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_new(call, "DocumentFragment")?;
    let id = world(vm).dom.fragment();
    finish(vm, call, id)
}

pub const NODE: &Table = &[
    ("get nodeType", 0, node_type),
    ("get nodeName", 0, node_name),
    ("get nodeValue", 0, node_value),
    ("set nodeValue", 1, set_node_value),
    ("get textContent", 0, text_content),
    ("set textContent", 1, set_text_content),
    ("get parentNode", 0, parent),
    ("get parentElement", 0, parent_element),
    ("get childNodes", 0, |vm, call| list::live(vm, call, list::CHILD_NODES)),
    ("get firstChild", 0, first),
    ("get lastChild", 0, last),
    ("get nextSibling", 0, next),
    ("get previousSibling", 0, prev),
    ("get ownerDocument", 0, owner_document),
    ("get isConnected", 0, is_connected),
    ("get baseURI", 0, base_uri),
    ("appendChild", 1, append_child),
    ("insertBefore", 2, insert_before),
    ("removeChild", 1, remove_child),
    ("replaceChild", 2, replace_child),
    ("cloneNode", 0, clone),
    ("contains", 1, contains),
    ("compareDocumentPosition", 1, compare),
    ("getRootNode", 0, root_node),
    ("hasChildNodes", 0, has_children),
    ("isSameNode", 1, is_same),
    ("isEqualNode", 1, is_equal),
    ("normalize", 0, normalize),
];
/// У элемента, документа и фрагмента.
pub const PARENT: &Table = &[
    ("get children", 0, |vm, call| list::live(vm, call, list::CHILDREN)),
    ("get firstElementChild", 0, first_element),
    ("get lastElementChild", 0, last_element),
    ("get childElementCount", 0, child_count),
    ("append", 0, append),
    ("prepend", 0, prepend),
    ("replaceChildren", 0, replace_children),
    ("querySelector", 1, query),
    ("querySelectorAll", 1, query_all),
];
pub const ROOT: &Table = &[("getElementById", 1, by_id)];
/// У элемента, текста и примечания.
pub const CHILD: &Table = &[
    ("before", 0, put_before),
    ("after", 0, put_after),
    ("replaceWith", 0, replace_with),
    ("remove", 0, remove),
    ("get nextElementSibling", 0, next_element),
    ("get previousElementSibling", 0, prev_element),
];
pub const DATA: &Table = &[
    ("get data", 0, node_value),
    ("set data", 1, set_node_value),
    ("get length", 0, data_length),
    ("appendData", 1, append_data),
    ("insertData", 2, insert_data),
    ("deleteData", 2, delete_data),
    ("replaceData", 3, replace_data),
    ("substringData", 2, substring_data),
];
pub const TEXT: &Table = &[("splitText", 1, split_text), ("get wholeText", 0, node_value)];
pub const DOCTYPE: &Table = &[
    ("get name", 0, node_name),
    ("get publicId", 0, |vm, _| Ok(vm.empty)),
    ("get systemId", 0, |vm, _| Ok(vm.empty)),
];
/// Числа вроде `Node.ELEMENT_NODE`.
pub fn setup(vm: &mut Vm, constructors: &[Value]) {
    let proto = world(vm).faces[1];
    for (name, number) in [
        ("ELEMENT_NODE", 1),
        ("ATTRIBUTE_NODE", 2),
        ("TEXT_NODE", 3),
        ("CDATA_SECTION_NODE", 4),
        ("PROCESSING_INSTRUCTION_NODE", 7),
        ("COMMENT_NODE", 8),
        ("DOCUMENT_NODE", 9),
        ("DOCUMENT_TYPE_NODE", 10),
        ("DOCUMENT_FRAGMENT_NODE", 11),
        ("DOCUMENT_POSITION_DISCONNECTED", 1),
        ("DOCUMENT_POSITION_PRECEDING", 2),
        ("DOCUMENT_POSITION_FOLLOWING", 4),
        ("DOCUMENT_POSITION_CONTAINS", 8),
        ("DOCUMENT_POSITION_CONTAINED_BY", 16),
        ("DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC", 32),
    ] {
        vm.fixed(proto, name, Value::int(number));
        vm.fixed(constructors[1], name, Value::int(number));
    }
}
