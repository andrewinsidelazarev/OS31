//! Списки: `children`, `querySelectorAll`, `classList`, `dataset`, `attributes`, `localStorage`.
use super::*;

/// Виды живых списков.
pub const CHILDREN: u32 = 0;
pub const CHILD_NODES: u32 = 1;
pub const BY_TAG: u32 = 2;
pub const BY_CLASS: u32 = 3;
pub const BY_NAME: u32 = 4;
pub const FIELDS: u32 = 5;
pub const OPTIONS: u32 = 6;
pub const CHOSEN: u32 = 7;
pub const LINKS: u32 = 8;
pub const ROWS: u32 = 9;
pub const CELLS: u32 = 10;
pub const SECTIONS: u32 = 11;
/// Вид занимает младшие биты, выше — номер имени, которое ищут.
const KIND_BITS: u32 = 4;

pub fn live(vm: &mut Vm, call: &Call, what: u32) -> Res<Value> {
    let id = this_node(vm, call)?;
    Ok(live_of(vm, id, call.this, what, n::empty))
}
/// `owner` — объект узла: пока жив список, жив и узел.
pub fn live_of(vm: &mut Vm, id: Id, owner: Value, what: u32, name: Name) -> Value {
    let protos = &world(vm).protos;
    let proto = if matches!(what, CHILD_NODES | BY_NAME) { protos.node_list } else { protos.collection };
    let list = new_host(vm, host::LIVE, id, owner, what | name.0 << KIND_BITS, proto);
    set_flag(list.0, EXOTIC);
    list
}
fn collect(world: &World, id: Id, spare: u32) -> Vec<Id> {
    let dom = &world.dom;
    let name = Name(spare >> KIND_BITS);
    let inside = |wanted: &dyn Fn(&crate::dom::Node) -> bool| dom.below(id).filter(|node| dom[*node].is_element() && wanted(&dom[*node])).collect::<Vec<Id>>();
    match spare & ((1 << KIND_BITS) - 1) {
        CHILDREN => dom.elements(id).collect(),
        CHILD_NODES => dom.children(id).collect(),
        BY_TAG if dom.names.text(name) == "*" => inside(&|_| true),
        BY_TAG => inside(&|node| node.tag == name),
        BY_CLASS => {
            let wanted: Vec<Name> = dom.names.text(name).split_ascii_whitespace().filter_map(|word| dom.names.find(word)).collect();
            let count = dom.names.text(name).split_ascii_whitespace().count();
            if wanted.len() < count || count == 0 { Vec::new() } else { inside(&|node| wanted.iter().all(|word| node.classes.contains(word))) }
        }
        BY_NAME => inside(&|node| node.attr(n::name) == Some(dom.names.text(name))),
        FIELDS => {
            // Поле может стоять и вне формы, если назвало её в атрибуте `form`.
            let own = dom[id].attr(n::id);
            let top = dom.root_of(id);
            dom.below(top)
                .filter(|node| matches!(dom[*node].tag, n::input | n::select | n::textarea | n::button | n::fieldset | n::output | n::object))
                .filter(|node| match dom[*node].attr(n::form) {
                    Some(form) => Some(form) == own,
                    None => dom.ancestors(*node).find(|up| dom[*up].is(n::form)) == Some(id),
                })
                .collect()
        }
        OPTIONS => inside(&|node| node.tag == n::option),
        CHOSEN => element::chosen(dom, id),
        LINKS => inside(&|node| matches!(node.tag, n::a | n::area) && node.has_attr(n::href)),
        ROWS => inside(&|node| node.tag == n::tr),
        CELLS => dom.elements(id).filter(|cell| matches!(dom[*cell].tag, n::td | n::th)).collect(),
        _ => dom.elements(id).filter(|part| dom[*part].tag == n::tbody).collect(),
    }
}
/// Состав живого списка. Последний собранный запоминается: по списку обычно идут подряд, номер за номером.
fn with_ids<T>(vm: &mut Vm, object: u32, run: impl FnOnce(&[Id]) -> T) -> T {
    let world = world(vm);
    let key = (data(object, 1), data(object, 3));
    let shape = world.dom.shape;
    if world.last_list.0 != shape || world.last_list.1 != (key.0 as u64) << 32 | key.1 as u64 {
        let ids = collect(world, key.0, key.1);
        world.last_list = (shape, (key.0 as u64) << 32 | key.1 as u64, ids);
    }
    run(&world.last_list.2)
}
pub fn size(vm: &mut Vm, object: u32) -> usize {
    match data(object, 0) {
        host::LIVE => with_ids(vm, object, |ids| ids.len()),
        host::STATIC => data(data(object, 2), 0) as usize,
        host::CLASSES => class_names(vm, object).len(),
        _ => world(vm).dom[data(object, 1)].attrs.len(),
    }
}
fn at(vm: &mut Vm, object: u32, index: usize) -> Option<Value> {
    match data(object, 0) {
        host::LIVE => {
            let id = with_ids(vm, object, |ids| ids.get(index).copied())?;
            Some(wrap(vm, id))
        }
        host::STATIC => Vm::element(data(object, 2), index as u32),
        _ => {
            let id = data(object, 1);
            let name = world(vm).dom[id].attrs.get(index)?.name;
            Some(attr_object(vm, id, Value(data(object, 2)), name))
        }
    }
}
pub fn get(vm: &mut Vm, object: u32, key: Value) -> Option<Value> {
    if key.is_int() {
        return if key.as_int() < 0 { None } else { at(vm, object, key.as_int() as usize) };
    }
    if !key.is_string() || data(object, 0) == host::STATIC || vm.own(proto_of(object).0, key).is_some() {
        return None;
    }
    // `document.forms.search`, `form.elements.password`, `attributes.href` — по имени.
    let name = vm.key_text(key);
    let world = world(vm);
    if data(object, 0) == host::ATTRS {
        let name = world.dom.names.find(&name).filter(|name| world.dom[data(object, 1)].has_attr(*name))?;
        return Some(attr_object(vm, data(object, 1), Value(data(object, 2)), name));
    }
    if data(object, 3) & 15 == CHILD_NODES {
        return None;
    }
    let ids = with_ids(vm, object, |ids| ids.to_vec());
    let found = ids.into_iter().find(|id| world.dom[*id].attr(n::id) == Some(&*name) || world.dom[*id].attr(n::name) == Some(&*name))?;
    Some(wrap(vm, found))
}
fn this_list(vm: &mut Vm, call: &Call) -> Res<u32> {
    if call.this.is_class(class::HOST) && matches!(data(call.this.0, 0), host::LIVE | host::STATIC | host::ATTRS | host::CLASSES) { Ok(call.this.0) } else { Err(illegal(vm)) }
}
fn length(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = this_list(vm, call)?;
    Ok(Value::int(size(vm, object) as i32))
}
fn item(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (object, index) = (this_list(vm, call)?, vm.to_i32(call.at(0))?);
    Ok(if index < 0 { None } else { at(vm, object, index as usize) }.unwrap_or(Value::NULL))
}
fn named_item(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (object, key) = (this_list(vm, call)?, vm.to_key(call.at(0))?);
    Ok(get(vm, object, key).unwrap_or(Value::NULL))
}

// ───────── Атрибуты ─────────

/// `Attr`: имя, значение и чей он.
pub fn attr_object(vm: &mut Vm, id: Id, owner: Value, name: Name) -> Value {
    let proto = world(vm).protos.attr;
    new_host(vm, host::ATTR, id, owner, name.0, proto)
}
fn this_attr(vm: &mut Vm, call: &Call) -> Res<(Id, Name)> {
    if call.this.is_class(class::HOST) && data(call.this.0, 0) == host::ATTR { Ok((data(call.this.0, 1), Name(data(call.this.0, 3)))) } else { Err(illegal(vm)) }
}
fn attr_name(vm: &mut Vm, call: &Call) -> Res<Value> {
    let name = this_attr(vm, call)?.1;
    Ok(name_value(vm, name))
}
fn attr_value(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (id, name) = this_attr(vm, call)?;
    Ok(vm.text(world(vm).dom[id].attr(name).unwrap_or("")))
}
fn set_attr_value(vm: &mut Vm, call: &Call) -> Res<Value> {
    let ((id, name), value) = (this_attr(vm, call)?, vm.string_of(call.at(0))?);
    element::change_attr(vm, id, name, Some(&value))?;
    Ok(Value::UNDEF)
}
fn attr_owner(_: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value(data(call.this.0, 2)))
}

// ───────── classList ─────────

/// Номер узла и какой атрибут показан: `class`, а у ссылок ещё `rel`.
pub fn token_list(vm: &mut Vm, element: Value, attr: Name) -> Res<Value> {
    let id = node_of(element);
    if id == 0 {
        return Err(illegal(vm));
    }
    let proto = world(vm).protos.classes;
    let list = new_host(vm, host::CLASSES, id, element, attr.0, proto);
    set_flag(list.0, EXOTIC);
    Ok(list)
}
fn class_names(vm: &mut Vm, object: u32) -> Vec<Name> {
    let (id, attr) = (data(object, 1), Name(data(object, 3)));
    let world = world(vm);
    if attr == n::class {
        return world.dom[id].classes.clone();
    }
    let value = String::from(world.dom[id].attr(attr).unwrap_or(""));
    value.split_ascii_whitespace().map(|word| world.dom.names.add(word)).collect()
}
pub fn class_at(vm: &mut Vm, object: u32, key: Value) -> Option<Value> {
    if !key.is_int() {
        return None;
    }
    let name = *class_names(vm, object).get(key.as_int() as usize)?;
    Some(name_value(vm, name))
}
fn this_classes(vm: &mut Vm, call: &Call) -> Res<u32> {
    if call.this.is_class(class::HOST) && data(call.this.0, 0) == host::CLASSES { Ok(call.this.0) } else { Err(illegal(vm)) }
}
fn word(vm: &mut Vm, value: Value) -> Res<Name> {
    let text = vm.string_of(value)?;
    if text.is_empty() {
        return Err(dom_error(vm, "SyntaxError", "The token provided must not be empty."));
    }
    if text.contains(|letter: char| letter.is_ascii_whitespace()) {
        return Err(dom_error(vm, "InvalidCharacterError", "The token provided contains HTML space characters, which are not valid in tokens."));
    }
    Ok(world(vm).dom.names.add(&text))
}
fn write_classes(vm: &mut Vm, object: u32, list: &[Name]) -> Res<()> {
    let world = world(vm);
    let text = list.iter().map(|name| world.dom.names.text(*name)).collect::<Vec<_>>().join(" ");
    let (id, attr) = (data(object, 1), Name(data(object, 3)));
    if text.is_empty() && !world.dom[id].has_attr(attr) {
        return Ok(());
    }
    element::change_attr(vm, id, attr, Some(&text))
}
fn add(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = this_classes(vm, call)?;
    let mut list = class_names(vm, object);
    let before = list.len();
    for value in call.args() {
        let name = word(vm, *value)?;
        if !list.contains(&name) {
            list.push(name);
        }
    }
    if list.len() != before {
        write_classes(vm, object, &list)?;
    }
    Ok(Value::UNDEF)
}
fn remove(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = this_classes(vm, call)?;
    let mut list = class_names(vm, object);
    let before = list.len();
    for value in call.args() {
        let name = word(vm, *value)?;
        list.retain(|other| *other != name);
    }
    if list.len() != before {
        write_classes(vm, object, &list)?;
    }
    Ok(Value::UNDEF)
}
fn contains(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (object, text) = (this_classes(vm, call)?, vm.string_of(call.at(0))?);
    let name = world(vm).dom.names.find(&text);
    Ok(Value::bool(name.is_some_and(|name| class_names(vm, object).contains(&name))))
}
fn toggle(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (object, name) = (this_classes(vm, call)?, word(vm, call.at(0))?);
    let mut list = class_names(vm, object);
    let had = list.contains(&name);
    let want = if call.at(1) == Value::UNDEF { !had } else { vm.truth(call.at(1)) };
    if want != had {
        if want { list.push(name) } else { list.retain(|other| *other != name) }
        write_classes(vm, object, &list)?;
    }
    Ok(Value::bool(want))
}
fn replace(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (object, old, fresh) = (this_classes(vm, call)?, word(vm, call.at(0))?, word(vm, call.at(1))?);
    let mut list = class_names(vm, object);
    let Some(at) = list.iter().position(|name| *name == old) else { return Ok(Value::FALSE) };
    list[at] = fresh;
    let mut seen = Vec::new();
    list.retain(|name| if seen.contains(name) { false } else { seen.push(*name); true });
    write_classes(vm, object, &list)?;
    Ok(Value::TRUE)
}
fn class_value(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = this_classes(vm, call)?;
    Ok(vm.text(world(vm).dom[data(object, 1)].attr(Name(data(object, 3))).unwrap_or("")))
}
fn set_class_value(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (object, text) = (this_classes(vm, call)?, vm.string_of(call.at(0))?);
    element::change_attr(vm, data(object, 1), Name(data(object, 3)), Some(&text))?;
    Ok(Value::UNDEF)
}
fn class_item(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (object, index) = (this_classes(vm, call)?, vm.to_i32(call.at(0))?);
    Ok(class_at(vm, object, Value::int(index)).unwrap_or(Value::NULL))
}

// ───────── dataset: `data-user-id` ↔ `dataset.userId` ─────────

pub fn dataset(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let object = new_host(vm, host::DATASET, id, call.this, 0, vm.p.object);
    set_flag(object.0, EXOTIC);
    Ok(object)
}
/// `fontSize` → `font-size`.
pub fn dashed(name: &str, start: &str) -> String {
    let mut text = String::from(start);
    for letter in name.chars() {
        if letter.is_ascii_uppercase() {
            text.push('-');
        }
        text.push(letter.to_ascii_lowercase());
    }
    text
}
/// `font-size` → `fontSize`.
pub fn camel(name: &str) -> String {
    let mut text = String::new();
    let mut letters = name.chars().peekable();
    while let Some(letter) = letters.next() {
        match letters.peek() {
            Some(next) if letter == '-' && next.is_ascii_lowercase() => {
                text.push(next.to_ascii_uppercase());
                letters.next();
            }
            _ => text.push(letter),
        }
    }
    text
}
fn data_attr(vm: &mut Vm, key: Value) -> Option<Name> {
    let name = dashed(&key_name(vm, key)?, "data-");
    Some(world(vm).dom.names.add(&name))
}
pub fn data_get(vm: &mut Vm, object: u32, key: Value) -> Option<Value> {
    let name = dashed(&key_name(vm, key)?, "data-");
    let world = world(vm);
    let value = world.dom[data(object, 1)].attr(world.dom.names.find(&name)?)?;
    Some(vm.text(value))
}
pub fn data_set(vm: &mut Vm, object: u32, key: Value, value: Value) -> Res<bool> {
    let Some(name) = data_attr(vm, key) else { return Ok(false) };
    let value = vm.string_of(value)?;
    element::change_attr(vm, data(object, 1), name, Some(&value))?;
    Ok(true)
}
pub fn data_delete(vm: &mut Vm, object: u32, key: Value) -> bool {
    data_attr(vm, key).is_some_and(|name| element::change_attr(vm, data(object, 1), name, None).is_ok())
}
pub fn data_keys(vm: &mut Vm, object: u32, to: &mut Vec<Value>) {
    let world = world(vm);
    for attr in &world.dom[data(object, 1)].attrs {
        if let Some(name) = world.dom.names.text(attr.name).strip_prefix("data-") {
            to.push(vm.name(&camel(name)));
        }
    }
}

// ───────── localStorage и sessionStorage ─────────

pub fn storage(vm: &mut Vm, session: bool) -> Value {
    let proto = world(vm).protos.storage;
    let object = new_host(vm, host::STORAGE, session as u32, Value::UNDEF, 0, proto);
    set_flag(object.0, EXOTIC);
    object
}
fn this_storage(vm: &mut Vm, call: &Call) -> Res<bool> {
    if call.this.is_class(class::HOST) && data(call.this.0, 0) == host::STORAGE { Ok(data(call.this.0, 1) != 0) } else { Err(illegal(vm)) }
}
pub fn storage_get(vm: &mut Vm, object: u32, key: Value) -> Option<Value> {
    if vm.own(proto_of(object).0, key).is_some() {
        return None;
    }
    let name = key_name(vm, key)?;
    let value = world(vm).store(data(object, 1) != 0, |store| store.get(&name).map(String::from))?;
    Some(vm.text(&value))
}
pub fn storage_set(vm: &mut Vm, object: u32, key: Value, value: Value) -> Res<bool> {
    let Some(name) = key_name(vm, key) else { return Ok(false) };
    let value = vm.string_of(value)?;
    if !world(vm).store(data(object, 1) != 0, |store| store.set(&name, &value)) {
        return Err(dom_error(vm, "QuotaExceededError", "Setting the value exceeded the quota."));
    }
    Ok(true)
}
pub fn storage_delete(vm: &mut Vm, object: u32, key: Value) -> bool {
    let Some(name) = key_name(vm, key) else { return false };
    world(vm).store(data(object, 1) != 0, |store| store.remove(&name))
}
pub fn storage_keys(vm: &mut Vm, object: u32, to: &mut Vec<Value>) {
    let names = world(vm).store(data(object, 1) != 0, |store| store.names());
    for name in names {
        let name = vm.text(&name);
        let key = vm.string_key(name);
        to.push(key);
    }
}
fn get_item(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (session, name) = (this_storage(vm, call)?, vm.string_of(call.at(0))?);
    let value = world(vm).store(session, |store| store.get(&name).map(String::from));
    Ok(value.map_or(Value::NULL, |value| vm.text(&value)))
}
fn set_item(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (session, name, value) = (this_storage(vm, call)?, vm.string_of(call.at(0))?, vm.string_of(call.at(1))?);
    if !world(vm).store(session, |store| store.set(&name, &value)) {
        return Err(dom_error(vm, "QuotaExceededError", "Setting the value exceeded the quota."));
    }
    Ok(Value::UNDEF)
}
fn remove_item(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (session, name) = (this_storage(vm, call)?, vm.string_of(call.at(0))?);
    world(vm).store(session, |store| store.remove(&name));
    Ok(Value::UNDEF)
}
fn storage_clear(vm: &mut Vm, call: &Call) -> Res<Value> {
    let session = this_storage(vm, call)?;
    world(vm).store(session, |store| store.clear());
    Ok(Value::UNDEF)
}
fn storage_key(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (session, index) = (this_storage(vm, call)?, vm.to_i32(call.at(0))?);
    let name = world(vm).store(session, |store| store.names().into_iter().nth(index.max(0) as usize));
    Ok(name.map_or(Value::NULL, |name| vm.text(&name)))
}
fn storage_length(vm: &mut Vm, call: &Call) -> Res<Value> {
    let session = this_storage(vm, call)?;
    Ok(Value::int(world(vm).store(session, |store| store.names().len()) as i32))
}
fn nobody(vm: &mut Vm, _: &Call) -> Res<Value> {
    Err(vm.type_error("Illegal constructor"))
}
pub fn setup(vm: &mut Vm) {
    let object = vm.p.object;
    let world = world(vm);
    let list: &Table = &[("get length", 0, length), ("item", 1, item)];
    let named: &Table = &[("namedItem", 1, named_item), ("getNamedItem", 1, named_item)];
    let classes: &Table = &[
        ("add", 0, add),
        ("remove", 0, remove),
        ("contains", 1, contains),
        ("toggle", 1, toggle),
        ("replace", 2, replace),
        ("item", 1, class_item),
        ("get length", 0, length),
        ("get value", 0, class_value),
        ("set value", 1, set_class_value),
        ("toString", 0, class_value),
        ("supports", 1, |_, _| Ok(Value::TRUE)),
    ];
    let attr: &Table = &[
        ("get name", 0, attr_name),
        ("get localName", 0, attr_name),
        ("get nodeName", 0, attr_name),
        ("get value", 0, attr_value),
        ("set value", 1, set_attr_value),
        ("get nodeValue", 0, attr_value),
        ("get textContent", 0, attr_value),
        ("get ownerElement", 0, attr_owner),
        ("get nodeType", 0, |_, _| Ok(Value::int(2))),
        ("get specified", 0, |_, _| Ok(Value::TRUE)),
        ("get namespaceURI", 0, |_, _| Ok(Value::NULL)),
        ("get prefix", 0, |_, _| Ok(Value::NULL)),
    ];
    let storage: &Table = &[
        ("getItem", 1, get_item),
        ("setItem", 2, set_item),
        ("removeItem", 1, remove_item),
        ("clear", 0, storage_clear),
        ("key", 1, storage_key),
        ("get length", 0, storage_length),
    ];
    // `walk`: 0 — списком не является, 1 — его можно обойти в `for (… of …)`, 2 — есть ещё `forEach` и другие.
    let mut make = |name: &'static str, tables: &[&Table], walk: u8| {
        let proto = vm.new_proto(object);
        vm.class(name, 0, nobody, proto, &[], &[]);
        vm.tag(proto, name);
        for table in tables {
            vm.table(proto, table);
        }
        // Обход у списков узлов тот же, что у массивов: им хватает `length` и номеров.
        let array = vm.p.array;
        if walk == 2 {
            for name in ["forEach", "entries", "keys", "values"] {
                let key = vm.name(name);
                let function = vm.plain(array, key);
                vm.put(proto, key, function, HIDDEN);
            }
        }
        if walk > 0 {
            let values = vm.name("values");
            let function = vm.plain(array, values);
            vm.put(proto, vm.sym.iterator, function, HIDDEN);
        }
        proto
    };
    world.protos.node_list = make("NodeList", &[list], 2);
    world.protos.collection = make("HTMLCollection", &[list, named], 1);
    world.protos.attrs = make("NamedNodeMap", &[list, named], 1);
    world.protos.classes = make("DOMTokenList", &[classes], 2);
    world.protos.attr = make("Attr", &[attr], 0);
    world.protos.storage = make("Storage", &[storage], 0);
}
