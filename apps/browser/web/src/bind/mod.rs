//! Мост между страницей и её скриптами.
//!
//! У JavaScript свои объекты, у страницы — свои узлы. Объект узла (`document.body`, `button`) хранит только номер узла, а узел помнит
//! адрес своего объекта: сколько ни проси `document.body`, это будет один и тот же объект.
use crate::{
    dom::{DOCUMENT, Dom, Id, Kind, Space, flag},
    names::{Name, n},
    world::World,
};
use alloc::{string::String, vec::Vec};
use js::{Call, Res, Vm, objects::*, std::Table, value::*};

pub mod document;
pub mod element;
pub mod list;
pub mod node;
pub mod style;
pub mod window;

/// Что за объект браузера: первое слово объекта.
pub mod host {
    pub const NODE: u32 = 1;
    /// Живой список узлов: его состав каждый раз считается по дереву.
    pub const LIVE: u32 = 2;
    /// Готовый список: узлы лежат в массиве.
    pub const STATIC: u32 = 3;
    pub const CLASSES: u32 = 4;
    pub const DATASET: u32 = 5;
    pub const ATTRS: u32 = 6;
    pub const ATTR: u32 = 7;
    pub const STYLE: u32 = 8;
    /// Готовый стиль элемента: `getComputedStyle`.
    pub const COMPUTED: u32 = 9;
    pub const STORAGE: u32 = 10;
}
/// Состояние страницы. Оно лежит отдельно от движка, поэтому держать обоих сразу не опасно.
pub fn world(vm: &Vm) -> &'static mut World {
    // SAFETY: страница создаёт World раньше движка, а освобождает позже; движок в него не заглядывает.
    unsafe { &mut *(vm.host as *mut World) }
}
pub fn text(vm: &mut Vm, text: &str) -> Value {
    vm.text(text)
}
/// Имя тега, атрибута или класса — строкой JavaScript. Такие строки повторяются, поэтому хранятся по одной.
pub fn name_value(vm: &mut Vm, name: Name) -> Value {
    vm.name(world(vm).dom.names.text(name))
}
pub fn illegal(vm: &mut Vm) -> js::Thrown {
    vm.type_error("Illegal invocation")
}
/// Номер узла, на котором позвали функцию.
pub fn this_node(vm: &mut Vm, call: &Call) -> Res<Id> {
    match node_of(call.this) {
        0 => Err(illegal(vm)),
        id => Ok(id),
    }
}
pub fn node_of(value: Value) -> Id {
    if value.is_class(class::HOST) && data(value.0, 0) == host::NODE { data(value.0, 1) } else { 0 }
}
pub fn need_node(vm: &mut Vm, call: &Call, index: usize, function: &str) -> Res<Id> {
    match node_of(call.at(index)) {
        0 => Err(vm.type_error(&alloc::format!("Failed to execute '{function}': parameter {} is not of type 'Node'.", index + 1))),
        id => Ok(id),
    }
}
/// Ошибка браузера: `DOMException` с именем.
pub fn dom_error(vm: &mut Vm, name: &str, message: &str) -> js::Thrown {
    let maker = world(vm).calls.error;
    let (name, message) = (vm.text(name), vm.text(message));
    match vm.call(maker, Value::UNDEF, &[message, name]) {
        Ok(error) => js::Thrown(error),
        Err(thrown) => thrown,
    }
}
pub fn new_host(vm: &mut Vm, what: u32, number: u32, more: Value, spare: u32, proto: Value) -> Value {
    let object = vm.new_class(class::HOST, proto);
    set_data(object, 0, what);
    set_data(object, 1, number);
    set_data(object, 2, more.0);
    set_data(object, 3, spare);
    Value(object)
}
/// Объект JavaScript для узла.
pub fn wrap(vm: &mut Vm, id: Id) -> Value {
    if id == 0 {
        return Value::NULL;
    }
    let world = world(vm);
    let old = world.dom[id].wrapper;
    if old != 0 {
        return Value(old);
    }
    let proto = world.faces[face_of(&world.dom, id)];
    let object = new_host(vm, host::NODE, id, Value::UNDEF, 0, proto);
    world.dom[id].wrapper = object.0;
    object
}
pub fn wrap_all(vm: &mut Vm, ids: &[Id]) -> Value {
    let array = vm.new_array();
    for id in ids {
        let node = wrap(vm, *id);
        vm.push(array, node);
    }
    array
}
/// Готовый `NodeList`.
pub fn node_list(vm: &mut Vm, ids: &[Id]) -> Value {
    let array = wrap_all(vm, ids);
    let proto = world(vm).protos.node_list;
    let list = new_host(vm, host::STATIC, 0, array, 0, proto);
    set_flag(list.0, EXOTIC);
    list
}

// ───────── Уборка мусора ─────────
//
// Узел на странице живёт, пока стоит на странице. Узел вне страницы живёт, пока программа держит его или любого его соседа по
// дереву: от соседа до него можно дойти. Объект узла без приписанных свойств терять можно: при надобности сделается такой же.

fn is_bare(object: u32) -> bool {
    rd(shape_of(object) + 12) == 0 && rd(object + 12) == 0
}
/// Пометить дерево целиком: узлы — чтобы не освободить, их объекты — чтобы не потерять дописанное программой.
fn mark_tree(vm: &mut Vm, top: Id) -> bool {
    let world = world(vm);
    let mut found = false;
    let mut at = top;
    while at != 0 {
        let node = &mut world.dom[at];
        node.flags |= flag::MARKED;
        let wrapper = node.wrapper;
        if wrapper != 0 && !vm.heap.marked(wrapper) && (node.flags & flag::UPGRADED != 0 || !is_bare(wrapper)) {
            vm.mark(Value(wrapper));
            found = true;
        }
        for inner in [world.dom.shadow(at), world.dom.content(at)] {
            if inner != 0 && world.dom[inner].flags & flag::MARKED == 0 {
                found |= mark_tree(vm, inner);
            }
        }
        at = world.dom.follow(at, top, true);
    }
    found
}
fn trace(vm: &mut Vm) {
    let world = world(vm);
    for node in world.dom.nodes.iter_mut() {
        node.flags &= !flag::MARKED;
    }
    mark_tree(vm, DOCUMENT);
    world.each_root(&mut |id| {
        let top = world.dom.root_of(id);
        if id != 0 && world.dom[top].flags & flag::MARKED == 0 {
            mark_tree(vm, top);
        }
    });
    world.each_value(&mut |value| vm.mark(value));
}
fn mates(vm: &mut Vm) -> bool {
    let world = world(vm);
    let mut found = false;
    for id in 1..world.dom.nodes.len() as Id {
        let node = &world.dom[id];
        if node.wrapper == 0 || node.flags & flag::MARKED != 0 || !vm.heap.marked(node.wrapper) {
            continue;
        }
        let mut top = world.dom.root_of(id);
        // Внутреннее дерево и содержимое шаблона держат своего хозяина: он — их верх.
        while world.dom.host(top) != 0 {
            top = world.dom.root_of(world.dom.host(top));
        }
        found |= mark_tree(vm, top);
    }
    if found {
        return true;
    }
    for id in 2..world.dom.nodes.len() as Id {
        let node = &mut world.dom[id];
        if node.kind == Kind::Free {
            continue;
        }
        if node.flags & flag::MARKED == 0 {
            world.dom.release(id);
        } else if node.wrapper != 0 && !vm.heap.marked(node.wrapper) {
            node.wrapper = 0;
        }
    }
    world.last_list = (0, 0, Vec::new());
    false
}

// ───────── Объекты с вычисляемыми свойствами ─────────

/// Ключ свойства обычным текстом; у символов текста нет.
pub fn key_name(vm: &mut Vm, key: Value) -> Option<String> {
    if key.is_symbol() { None } else { Some(vm.key_text(key)) }
}
fn get(vm: &mut Vm, object: u32, key: Value) -> Option<Value> {
    match data(object, 0) {
        host::LIVE | host::STATIC | host::ATTRS => list::get(vm, object, key),
        host::CLASSES => list::class_at(vm, object, key),
        host::DATASET => list::data_get(vm, object, key),
        host::STYLE | host::COMPUTED => style::get(vm, object, key),
        host::STORAGE => list::storage_get(vm, object, key),
        _ => None,
    }
}
fn set(vm: &mut Vm, object: u32, key: Value, value: Value) -> Res<bool> {
    match data(object, 0) {
        host::DATASET => list::data_set(vm, object, key, value),
        host::STYLE => style::set(vm, object, key, value),
        host::STORAGE => list::storage_set(vm, object, key, value),
        host::LIVE | host::STATIC | host::ATTRS | host::CLASSES => Ok(key.is_int()),
        _ => Ok(false),
    }
}
fn delete(vm: &mut Vm, object: u32, key: Value) -> bool {
    match data(object, 0) {
        host::DATASET => list::data_delete(vm, object, key),
        host::STORAGE => list::storage_delete(vm, object, key),
        _ => false,
    }
}
fn keys(vm: &mut Vm, object: u32, to: &mut Vec<Value>) {
    match data(object, 0) {
        host::LIVE | host::STATIC | host::ATTRS | host::CLASSES => {
            let size = list::size(vm, object);
            to.extend((0..size).map(|index| Value::int(index as i32)));
        }
        host::DATASET => list::data_keys(vm, object, to),
        host::STYLE | host::COMPUTED => style::keys(vm, object, to),
        host::STORAGE => list::storage_keys(vm, object, to),
        _ => {}
    }
}

// ───────── Виды узлов ─────────

/// Имя, от кого происходит, какие теги, свойства-атрибуты.
///
/// Свойство записано так: `имя=атрибут:вид:если нет`. Виды: `bool` — есть атрибут или нет, `int` — целое число, `url` — полный адрес,
/// `one` — одно из известных слов маленькими буквами; без вида — просто текст.
type Face = (&'static str, &'static str, &'static [Name], &'static str);
const FACES: &[Face] = &[
    ("EventTarget", "", &[], ""),
    ("Node", "EventTarget", &[], ""),
    ("Document", "Node", &[], ""),
    ("HTMLDocument", "Document", &[], ""),
    ("XMLDocument", "Document", &[], ""),
    ("DocumentFragment", "Node", &[], ""),
    ("ShadowRoot", "DocumentFragment", &[], ""),
    ("DocumentType", "Node", &[], ""),
    ("CharacterData", "Node", &[], ""),
    ("Text", "CharacterData", &[], ""),
    ("Comment", "CharacterData", &[], ""),
    ("Element", "Node", &[], "id className=class slot"),
    ("HTMLElement", "Element", &[], "title lang dir::one accessKey=accesskey inert:bool autofocus:bool nonce enterKeyHint=enterkeyhint inputMode=inputmode"),
    ("SVGElement", "Element", &[], ""),
    ("SVGGraphicsElement", "SVGElement", &[], ""),
    ("SVGSVGElement", "SVGGraphicsElement", &[n::svg], ""),
    ("SVGPathElement", "SVGGraphicsElement", &[n::path], ""),
    ("SVGUseElement", "SVGGraphicsElement", &[n::r#use], ""),
    ("MathMLElement", "Element", &[], ""),
    ("HTMLUnknownElement", "HTMLElement", &[], ""),
    ("HTMLHtmlElement", "HTMLElement", &[n::html], ""),
    ("HTMLHeadElement", "HTMLElement", &[n::head], ""),
    ("HTMLBodyElement", "HTMLElement", &[n::body], "bgColor=bgcolor background"),
    ("HTMLTitleElement", "HTMLElement", &[n::title], ""),
    ("HTMLBaseElement", "HTMLElement", &[n::base], "href:url target"),
    ("HTMLLinkElement", "HTMLElement", &[n::link], "href:url rel media type as crossOrigin=crossorigin integrity hreflang referrerPolicy=referrerpolicy fetchPriority=fetchpriority sizes imageSrcset=imagesrcset imageSizes=imagesizes charset rev target"),
    ("HTMLMetaElement", "HTMLElement", &[n::meta], "content name httpEquiv=http-equiv media"),
    ("HTMLStyleElement", "HTMLElement", &[n::style], "media type"),
    ("HTMLScriptElement", "HTMLElement", &[n::script], "src:url type defer:bool noModule=nomodule:bool charset crossOrigin=crossorigin integrity referrerPolicy=referrerpolicy fetchPriority=fetchpriority event htmlFor=for"),
    ("HTMLTemplateElement", "HTMLElement", &[n::template], ""),
    ("HTMLSlotElement", "HTMLElement", &[n::slot], "name"),
    ("HTMLDivElement", "HTMLElement", &[n::div], "align"),
    ("HTMLSpanElement", "HTMLElement", &[n::span], ""),
    ("HTMLParagraphElement", "HTMLElement", &[n::p], "align"),
    ("HTMLHeadingElement", "HTMLElement", &[n::h1, n::h2, n::h3, n::h4, n::h5, n::h6], "align"),
    ("HTMLBRElement", "HTMLElement", &[n::br], "clear"),
    ("HTMLHRElement", "HTMLElement", &[n::hr], "align color size width"),
    ("HTMLPreElement", "HTMLElement", &[n::pre], ""),
    ("HTMLQuoteElement", "HTMLElement", &[n::blockquote, n::q], "cite:url"),
    ("HTMLUListElement", "HTMLElement", &[n::ul], "type"),
    ("HTMLOListElement", "HTMLElement", &[n::ol], "type start:int:1 reversed:bool"),
    ("HTMLLIElement", "HTMLElement", &[n::li], "type value:int"),
    ("HTMLDListElement", "HTMLElement", &[n::dl], ""),
    ("HTMLTimeElement", "HTMLElement", &[n::time], "dateTime=datetime"),
    ("HTMLDataElement", "HTMLElement", &[n::data], "value"),
    ("HTMLModElement", "HTMLElement", &[n::ins, n::del], "cite:url dateTime=datetime"),
    ("HTMLFontElement", "HTMLElement", &[n::font], "color face size"),
    ("HTMLAnchorElement", "HTMLElement", &[n::a], "target download rel type hreflang ping referrerPolicy=referrerpolicy name coords charset rev shape"),
    ("HTMLAreaElement", "HTMLElement", &[n::area], "target alt coords shape download rel"),
    ("HTMLMapElement", "HTMLElement", &[n::map], "name"),
    ("HTMLImageElement", "HTMLElement", &[n::img], "src:url srcset sizes alt loading:one:eager decoding:one:auto crossOrigin=crossorigin isMap=ismap:bool useMap=usemap referrerPolicy=referrerpolicy fetchPriority=fetchpriority name align border lowsrc:url hspace:int vspace:int longDesc=longdesc:url"),
    ("HTMLPictureElement", "HTMLElement", &[n::picture], ""),
    ("HTMLSourceElement", "HTMLElement", &[n::source], "src:url type srcset sizes media"),
    ("HTMLTrackElement", "HTMLElement", &[n::track], "src:url kind srclang label default:bool"),
    ("HTMLMediaElement", "HTMLElement", &[], "src:url crossOrigin=crossorigin autoplay:bool loop:bool controls:bool defaultMuted=muted:bool preload"),
    ("HTMLAudioElement", "HTMLMediaElement", &[n::audio], ""),
    ("HTMLVideoElement", "HTMLMediaElement", &[n::video], "width:int height:int poster:url playsInline=playsinline:bool disablePictureInPicture=disablepictureinpicture:bool"),
    ("HTMLCanvasElement", "HTMLElement", &[n::canvas], ""),
    ("HTMLIFrameElement", "HTMLElement", &[n::iframe], "src:url srcdoc name width height allow allowFullscreen=allowfullscreen:bool loading:one:eager referrerPolicy=referrerpolicy align scrolling frameBorder=frameborder longDesc=longdesc:url marginHeight=marginheight marginWidth=marginwidth"),
    ("HTMLEmbedElement", "HTMLElement", &[n::embed], "src:url type width height"),
    ("HTMLObjectElement", "HTMLElement", &[n::object], "data:url type name width height useMap=usemap"),
    ("HTMLParamElement", "HTMLElement", &[n::param], "name value"),
    ("HTMLTableElement", "HTMLElement", &[n::table], "align border cellPadding=cellpadding cellSpacing=cellspacing width bgColor=bgcolor summary frame rules"),
    ("HTMLTableCaptionElement", "HTMLElement", &[n::caption], "align"),
    ("HTMLTableColElement", "HTMLElement", &[n::col, n::colgroup], "span:int:1 align width"),
    ("HTMLTableSectionElement", "HTMLElement", &[n::tbody, n::thead, n::tfoot], "align vAlign=valign"),
    ("HTMLTableRowElement", "HTMLElement", &[n::tr], "align vAlign=valign bgColor=bgcolor"),
    ("HTMLTableCellElement", "HTMLElement", &[n::td, n::th], "colSpan=colspan:int:1 rowSpan=rowspan:int:1 headers scope abbr align vAlign=valign bgColor=bgcolor width height noWrap=nowrap:bool"),
    ("HTMLFormElement", "HTMLElement", &[n::form], "acceptCharset=accept-charset action:url autocomplete enctype:one:application/x-www-form-urlencoded method:one:get name noValidate=novalidate:bool target rel"),
    ("HTMLInputElement", "HTMLElement", &[n::input], "accept alt autocomplete defaultChecked=checked:bool defaultValue=value disabled:bool formAction=formaction:url formMethod=formmethod max min maxLength=maxlength:int:-1 minLength=minlength:int:-1 multiple:bool name pattern placeholder readOnly=readonly:bool required:bool size:int:20 src:url step type:one:text width:int height:int dirName=dirname formEnctype=formenctype formNoValidate=formnovalidate:bool formTarget=formtarget align useMap=usemap"),
    ("HTMLButtonElement", "HTMLElement", &[n::button], "disabled:bool formAction=formaction:url formMethod=formmethod name type:one:submit value formEnctype=formenctype formNoValidate=formnovalidate:bool formTarget=formtarget command"),
    ("HTMLSelectElement", "HTMLElement", &[n::select], "autocomplete disabled:bool multiple:bool name required:bool size:int"),
    ("HTMLOptionElement", "HTMLElement", &[n::option], "defaultSelected=selected:bool disabled:bool"),
    ("HTMLOptGroupElement", "HTMLElement", &[n::optgroup], "disabled:bool label"),
    ("HTMLTextAreaElement", "HTMLElement", &[n::textarea], "autocomplete cols:int:20 rows:int:2 disabled:bool maxLength=maxlength:int:-1 minLength=minlength:int:-1 name placeholder readOnly=readonly:bool required:bool wrap dirName=dirname"),
    ("HTMLLabelElement", "HTMLElement", &[n::label], "htmlFor=for"),
    ("HTMLFieldSetElement", "HTMLElement", &[n::fieldset], "disabled:bool name"),
    ("HTMLLegendElement", "HTMLElement", &[n::legend], "align"),
    ("HTMLDataListElement", "HTMLElement", &[n::datalist], ""),
    ("HTMLOutputElement", "HTMLElement", &[n::output], "name"),
    ("HTMLProgressElement", "HTMLElement", &[n::progress], ""),
    ("HTMLMeterElement", "HTMLElement", &[n::meter], ""),
    ("HTMLDetailsElement", "HTMLElement", &[n::details], "open:bool name"),
    ("HTMLDialogElement", "HTMLElement", &[n::dialog], "open:bool"),
    ("HTMLMenuElement", "HTMLElement", &[n::menu], ""),
    ("HTMLFrameSetElement", "HTMLElement", &[n::frameset], "cols rows"),
    ("HTMLFrameElement", "HTMLElement", &[n::frame], "src:url name"),
];
/// Место в таблице по имени: считается при сборке программы.
const fn face(name: &str) -> usize {
    let name = name.as_bytes();
    let mut index = 0;
    while index < FACES.len() {
        let other = FACES[index].0.as_bytes();
        let mut at = 0;
        while at < name.len() && at < other.len() && name[at] == other[at] {
            at += 1;
        }
        if at == name.len() && at == other.len() {
            return index;
        }
        index += 1;
    }
    panic!()
}
/// Обычные элементы HTML, у которых своего вида нет.
const PLAIN_TAGS: &[Name] = &[
    n::abbr, n::acronym, n::address, n::article, n::aside, n::b, n::bdi, n::bdo, n::big, n::center, n::cite, n::code, n::dd, n::dfn, n::dt, n::em, n::figcaption, n::figure,
    n::footer, n::header, n::hgroup, n::i, n::kbd, n::main, n::mark, n::nav, n::nobr, n::noembed, n::noframes, n::noscript, n::plaintext, n::rb, n::rp, n::rt, n::rtc,
    n::ruby, n::s, n::samp, n::search, n::section, n::small, n::strike, n::strong, n::sub, n::summary, n::sup, n::tt, n::u, n::var, n::wbr, n::xmp, n::listing,
];
fn face_of(dom: &Dom, id: Id) -> usize {
    const SHARED: [usize; 8] = [
        face("HTMLDocument"),
        face("DocumentFragment"),
        face("ShadowRoot"),
        face("Text"),
        face("Comment"),
        face("DocumentType"),
        face("HTMLElement"),
        face("HTMLUnknownElement"),
    ];
    let node = &dom[id];
    match node.kind {
        Kind::Document if node.space == Space::Other => return const { face("XMLDocument") },
        Kind::Document | Kind::Free => return SHARED[0],
        Kind::Fragment => return SHARED[1],
        Kind::Shadow => return SHARED[2],
        Kind::Text => return SHARED[3],
        Kind::Comment => return SHARED[4],
        Kind::Doctype => return SHARED[5],
        Kind::Element => {}
    }
    let found = FACES.iter().position(|face| face.2.contains(&node.tag));
    match node.space {
        Space::Math => const { face("MathMLElement") },
        Space::Other => const { face("Element") },
        Space::Svg => {
            const FIRST: usize = face("SVGElement");
            const LAST: usize = face("MathMLElement");
            match found {
                Some(index) if index > FIRST && index < LAST => index,
                _ if matches!(node.tag, n::g | n::rect | n::circle | n::ellipse | n::line | n::polyline | n::polygon | n::text | n::a | n::image | n::defs | n::foreign_object) => FIRST + 1,
                _ => FIRST,
            }
        }
        Space::Html => match found {
            Some(index) if index > const { face("MathMLElement") } => index,
            _ if PLAIN_TAGS.contains(&node.tag) || dom.names.text(node.tag).contains('-') => SHARED[6],
            _ => SHARED[7],
        },
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Text,
    Bool,
    Int,
    Url,
    One,
}
/// Свойство, которое просто показывает атрибут.
pub struct Field {
    pub attr: Name,
    pub sort: Sort,
    pub usual: &'static str,
}
fn field_get(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let world = world(vm);
    let field = &world.fields[call.data().as_int() as usize];
    let value = world.dom[id].attr(field.attr);
    Ok(match field.sort {
        Sort::Bool => Value::bool(value.is_some()),
        Sort::Int => {
            let number = value.and_then(|value| leading_int(value)).unwrap_or(field.usual.parse().unwrap_or(0));
            vm.integer(number)
        }
        Sort::Url => match value {
            Some(value) => {
                let full = world.full_url(value).map_or(value.into(), |url| url.text());
                vm.text(&full)
            }
            None => vm.empty,
        },
        Sort::One => {
            let value = value.unwrap_or(field.usual).to_ascii_lowercase();
            vm.name(&value)
        }
        Sort::Text => vm.text(value.unwrap_or(field.usual)),
    })
}
pub fn leading_int(text: &str) -> Option<i32> {
    let text = text.trim_start();
    let end = text.char_indices().find(|(at, letter)| !(letter.is_ascii_digit() || *at == 0 && matches!(letter, '-' | '+'))).map_or(text.len(), |(at, _)| at);
    text[..end].parse().ok()
}
fn field_set(vm: &mut Vm, call: &Call) -> Res<Value> {
    let id = this_node(vm, call)?;
    let field = &world(vm).fields[call.data().as_int() as usize];
    let (attr, sort) = (field.attr, field.sort);
    let value = match sort {
        Sort::Bool if !vm.truth(call.at(0)) => None,
        Sort::Bool => Some(String::new()),
        Sort::Int => Some(alloc::format!("{}", vm.to_i32(call.at(0))?)),
        _ => Some(vm.string_of(call.at(0))?),
    };
    element::change_attr(vm, id, attr, value.as_deref())?;
    Ok(Value::UNDEF)
}
fn no_constructor(vm: &mut Vm, _: &Call) -> Res<Value> {
    Err(vm.type_error("Illegal constructor"))
}
/// `new EventTarget()` и классы программы, которые от него происходят.
fn new_target(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_new(call, "EventTarget")?;
    let proto = vm.proto_for(call, vm.p.object)?;
    Ok(vm.new_object_with(proto))
}
/// Функции для вида узла по имени.
fn tables(name: &str) -> (js::Native, &'static [&'static Table]) {
    match name {
        "EventTarget" => (new_target, &[]),
        "Node" => (no_constructor, &[node::NODE]),
        "CharacterData" => (no_constructor, &[node::DATA, node::CHILD]),
        "Text" => (node::new_text, &[node::TEXT]),
        "Comment" => (node::new_comment, &[]),
        "DocumentType" => (no_constructor, &[node::DOCTYPE, node::CHILD]),
        "DocumentFragment" => (node::new_fragment, &[node::PARENT, node::ROOT]),
        "ShadowRoot" => (no_constructor, &[element::SHADOW]),
        "Document" => (no_constructor, &[node::PARENT, node::ROOT, document::DOCUMENT_FUNCTIONS]),
        "Element" => (no_constructor, &[node::PARENT, node::CHILD, element::ELEMENT]),
        "HTMLElement" => (element::new_element, &[element::HTML]),
        "SVGElement" => (no_constructor, &[element::STYLED]),
        "HTMLTemplateElement" => (element::new_element, &[element::TEMPLATE]),
        "HTMLInputElement" => (element::new_element, &[element::VALUE, element::INPUT]),
        "HTMLTextAreaElement" => (element::new_element, &[element::VALUE, element::TEXTAREA]),
        "HTMLSelectElement" => (element::new_element, &[element::SELECT]),
        "HTMLOptionElement" => (element::new_element, &[element::OPTION]),
        "HTMLImageElement" => (element::new_element, &[element::IMAGE]),
        "HTMLScriptElement" => (element::new_element, &[element::SCRIPT]),
        "HTMLFormElement" => (element::new_element, &[element::FORM]),
        "HTMLTableElement" | "HTMLTableSectionElement" | "HTMLTableRowElement" => (element::new_element, &[]),
        name if name.starts_with("HTML") => (element::new_element, &[]),
        _ => (no_constructor, &[]),
    }
}
/// Собрать все виды узлов.
pub fn setup(vm: &mut Vm) {
    vm.hooks.get = get;
    vm.hooks.set = set;
    vm.hooks.delete = delete;
    vm.hooks.keys = keys;
    vm.hooks.trace = trace;
    vm.hooks.mates = mates;
    vm.hooks.import = crate::modules::import;
    vm.hooks.save = |vm| world(vm).save_for_scripts();
    vm.hooks.named = |vm, name| {
        let text = vm.string_of(name).ok()?;
        let world = world(vm);
        let id = world.dom.by_id(crate::dom::DOCUMENT, &text);
        (id != 0).then(|| wrap(vm, id))
    };
    let world = world(vm);
    let mut constructors: Vec<Value> = Vec::new();
    for (index, (name, up, _, fields)) in FACES.iter().enumerate() {
        let base = FACES[..index].iter().position(|face| face.0 == *up);
        let proto = vm.new_proto(base.map_or(vm.p.object, |base| world.faces[base]));
        world.faces.push(proto);
        let (maker, tables) = tables(name);
        let class = vm.class(name, 0, maker, proto, &[], &[]);
        if let Some(base) = base {
            vm.set_proto(class.0, constructors[base]);
        }
        constructors.push(class);
        vm.tag(proto, name);
        for table in tables {
            vm.table(proto, table);
        }
        for field in fields.split(' ').filter(|field| !field.is_empty()) {
            add_field(vm, proto, field);
        }
    }
    list::setup(vm);
    style::setup(vm);
    node::setup(vm, &constructors);
    window::setup(vm);
}
fn add_field(vm: &mut Vm, proto: Value, field: &'static str) {
    let world = world(vm);
    let mut parts = field.split(':');
    let names = parts.next().unwrap_or("");
    let (property, attr) = names.split_once('=').unwrap_or((names, names));
    let sort = match parts.next() {
        Some("bool") => Sort::Bool,
        Some("int") => Sort::Int,
        Some("url") => Sort::Url,
        Some("one") => Sort::One,
        _ => Sort::Text,
    };
    let attr = world.dom.names.add(attr);
    world.fields.push(Field { attr, sort, usual: parts.next().unwrap_or("") });
    let with = Value::int(world.fields.len() as i32 - 1);
    let get = vm.with_data("get", 0, field_get, with);
    let set = vm.with_data("set", 1, field_set, with);
    let key = vm.name(property);
    let pair = vm.new_pair(get, set);
    vm.put(proto, key, pair, C | ACC);
}
/// Место прототипа обычного элемента HTML.
pub const HTML_ELEMENT: usize = face("HTMLElement");
