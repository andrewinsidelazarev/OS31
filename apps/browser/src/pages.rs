//! Свои страницы браузера: `about:home` — с чего он начинает, `about:settings`, `about:help`, `about:bookmarks`, `about:history` и объяснение,
//! почему страница не открылась.
//!
//! Это обычный HTML, и рисует его тот же движок, что и сайты: ссылки, прокрутка и поля на них работают так же. Вид — из `design/DESIGN.md`,
//! цвета обеих тем — из `skin.rs`.
//!
//! РАСПОРЯЖЕНИЯ. Кнопкам этих страниц нужны дела, которых у сайтов нет: вернуться назад, открыть строку адреса, сохранить настройку. Для этого есть
//! особые адреса — `about:back`, `about:address`, `about:go?q=…` и `about:settings?…`. Настройку меняет только та ссылка, где стоит число `KEY`:
//! оно случайное, живёт до конца программы и написано только на наших страницах настроек и избранного.
mod tiles;
use crate::{
    book::{self, Place},
    cache,
    skin::PAGES,
};
use os::{
    Mutex,
    alloc::{format, string::String},
    settings::Settings,
    words::Words,
};
use web::{
    tab::{Excuse, escaped, typed},
    url::{decode, to_base64},
};

/// Общий вид.
const LOOK: &str = "*{box-sizing:border-box}
body{margin:0;min-height:100vh;display:grid;align-content:center;justify-content:center;padding:64px 24px 40px;background:var(--background);color:var(--text);font:18px/1.45 sans-serif}
main{width:920px;max-width:calc(100vw - 48px)}
.name{position:absolute;left:60px;top:17px;font-weight:bold;font-size:17px;line-height:22px;color:var(--link)}.bad{color:var(--error)}
h1{font-size:36px;line-height:44px;margin:0}h2{font-size:23px;line-height:30px;margin:44px 0 16px}p{margin:0}
.quiet{color:var(--muted)}
a{color:var(--link)}a:visited{color:var(--visited)}
hr{border:0;height:1px;background:var(--line);margin:0}
.icon{display:block;width:24px;height:24px;background:var(--link);mask-repeat:no-repeat}
input{height:46px;padding:0 16px;font:18px sans-serif;color:var(--text);background:var(--field);border:1px solid var(--field-edge);border-radius:8px;outline:none}
input:focus{border-color:var(--field-focus)}input::placeholder{color:var(--muted)}
button,.button{display:inline-block;height:46px;padding:0 28px;font:bold 18px/44px sans-serif;text-align:center;text-decoration:none;border:1px solid var(--primary);border-radius:8px;background:var(--primary);color:var(--primary-text);cursor:pointer}
.button:visited{color:var(--primary-text)}
.second,.second:visited{background:var(--secondary);color:var(--secondary-text);border-color:var(--field-edge)}
button:hover,.button:hover{border-color:var(--field-focus)}
button:focus-visible,.button:focus-visible,a:focus-visible{outline:2px solid var(--field-focus);outline-offset:2px}";
/// Вид начальной страницы.
const HOME: &str = "h1{font-size:52px;line-height:56px}h1+p{font-size:19px;margin:12px 0}
form{display:flex;gap:12px;position:relative}form input{flex:1;min-width:0;padding-left:48px}form .icon{position:absolute;left:14px;top:11px;background:var(--field-focus)}form button{width:132px;padding:0}
.cards{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:14px}
h2{display:flex;justify-content:space-between;align-items:baseline;margin:26px 0 12px}h2 a{font-size:16px;font-weight:normal}
.tile{position:relative;min-width:0}.tile a{text-decoration:none}
.site{display:block;height:116px;padding:12px 15px;background:var(--card);border:2px solid var(--field-edge);border-radius:10px}
.site:hover,.site:focus-visible{border-color:var(--field-focus)}
.sign{display:block;width:34px;height:30px;text-align:center;border-radius:7px;font:bold 15px/30px sans-serif;color:#fff}
.edit,.edit:visited{position:absolute;right:8px;top:10px;color:var(--link);font-size:14px;line-height:30px;padding:0 8px;border-radius:5px}
.tile .edit:hover{background:var(--background);text-decoration:underline}
.site b,.site small{display:block;overflow:hidden;white-space:nowrap;text-overflow:ellipsis}
.site b{color:var(--text);font-size:20px;line-height:25px;margin-top:8px}.site small{color:var(--muted);font-size:15px;line-height:20px;margin-top:3px}
footer{display:flex;align-items:center;gap:12px;margin-top:26px;padding-top:18px;border-top:1px solid var(--line);font-size:17px}footer .quiet{flex:1;margin-left:4px}
footer .button{height:40px;line-height:38px;font-size:16px;padding:0 20px}
@media(max-height:650px){body{padding-top:46px;padding-bottom:22px}h1{font-size:38px;line-height:42px}h1+p{margin:5px 0 9px}
h2{margin:15px 0 8px}.cards{gap:10px}.site{height:100px;padding:8px 12px}.site b{margin-top:4px}.edit{top:7px}footer{margin-top:16px;padding-top:12px}}
@media(max-width:740px){.cards{grid-template-columns:repeat(2,minmax(0,1fr))}footer b,footer .quiet{display:none}}
@media(max-width:480px){.cards{grid-template-columns:1fr}form button{width:90px}h2{font-size:20px}h2 a{font-size:14px}footer .button{padding:0 10px}}";
/// Списки: закладки и где человек был.
const LIST: &str = ".list{margin-top:28px;border-top:1px solid var(--line)}
.list a{display:flex;align-items:center;gap:12px;height:46px;padding:0 12px;border-bottom:1px solid var(--line);color:var(--text);text-decoration:none}
.list a:hover{background:var(--card)}.list b{flex:1;min-width:0;font-weight:normal}.list b,.list small{overflow:hidden;white-space:nowrap;text-overflow:ellipsis}.list small{max-width:40%;color:var(--link);font-size:16px}";
const HELP: &str = "h1+p{margin:12px 0 18px}table{border-collapse:collapse;width:100%;font-size:17px}td{height:32px;padding:0;border-top:1px solid var(--line)}
td:first-child{width:224px;font-weight:bold;color:var(--link)}table+p{border-top:1px solid var(--line);padding-top:20px;font-size:17px}table+p a{margin-right:24px}";
const FORM: &str = "h1+p{margin:10px 0 20px}label{display:block;margin-top:24px;font-weight:bold;font-size:17px}label input{display:block;width:100%;margin-top:8px;font-weight:normal}
.small{font-size:16px;margin-top:10px}.row{display:flex;gap:14px;margin-top:28px}hr{margin:32px 0 0}.note{margin:0 0 20px;padding:12px 16px;border-radius:8px;background:var(--card);border:1px solid var(--field-edge)}";
const FAIL: &str = "h1{display:flex;align-items:center;gap:18px}h1 span{width:48px;height:48px;padding:12px;border-radius:8px;background:var(--error-bg)}h1 .icon{background:var(--error)}
.why{font-size:21px;line-height:36px;margin-top:42px}.where{margin:36px 0 42px;padding:17px 18px;background:var(--card);border:1px solid var(--line);border-radius:7px;color:var(--muted);font-size:19px;overflow-wrap:anywhere}
.row{display:flex;gap:14px}";

macro_rules! icon {
    ($name:literal) => {
        ($name, include_bytes!(concat!("../art/", $name, ".png")).as_slice())
    };
}
/// Значки: рисунок прозрачностью, а цвет ему даёт страница.
static ICONS: [(&str, &[u8]); 4] = [icon!("search"), icon!("bookmark"), icon!("history"), icon!("warning")];

/// Записать слова так, чтобы они годились в адрес: пробелы, русские буквы и знаки — через «%».
pub fn percent(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            b' ' => out.push('+'),
            _ => out += &format!("%{byte:02X}"),
        }
    }
    out
}
/// Поле из данных формы: `q=…&home=…`.
pub fn field(query: &str, name: &str) -> Option<String> {
    query.split('&').filter_map(|pair| pair.split_once('=')).find(|(own, _)| *own == name).map(|(_, value)| decode(value, true))
}
fn page(title: &str, look: &str, body: &str) -> String {
    let icons: String = ICONS.iter().filter(|(name, _)| body.contains(&format!("icon {name}"))).map(|(name, file)| format!(".{name}{{mask-image:url(data:image/png;base64,{})}}", to_base64(file))).collect();
    format!("<!doctype html><meta charset=utf-8><title>{}</title><style>{PAGES}{LOOK}{look}{icons}</style>{body}", escaped(title))
}
fn bare(address: &str) -> &str {
    address.split_once("://").map_or(address, |(_, rest)| rest).trim_end_matches('/')
}

// ---- Настройки ----

/// Поиск, если человек не выбрал своего. Вместо `{query}` встанут слова.
const SEARCH: &str = "https://html.duckduckgo.com/html/?q={query}";
const START: &str = "about:home";
fn setting(name: &str, usual: &str) -> String {
    Settings::open().and_then(|settings| settings.get(name)).ok().filter(|text| !text.trim().is_empty()).unwrap_or_else(|| usual.into())
}
/// Начальная страница: её выбрал человек или она наша.
pub fn home() -> String {
    setting("browser.home", START)
}
/// Адрес, по которому ищут эти слова.
pub fn search(words: &str) -> String {
    setting("browser.search", SEARCH).replacen("{query}", &percent(words), 1)
}
static KEY: Mutex<u64> = Mutex::new(0);
fn key() -> u64 {
    let mut key = KEY.lock();
    if *key == 0 {
        let mut bytes = [0; 8];
        let _ = os::random(&mut bytes);
        *key = u64::from_le_bytes(bytes) | 1;
    }
    *key
}
/// Записать то, что прислала форма. Ответ — какую строку показать; вторая часть — ошибка ли это.
fn save(query: &str) -> (&'static str, bool) {
    let get = |name| field(query, name).map(|text| String::from(text.trim())).unwrap_or_default();
    let (home, search) = (get("home"), get("search"));
    if !home.is_empty() && typed(&home).is_none() {
        return ("settings.bad.home", true);
    }
    if !search.is_empty() && !(search.contains("{query}") && typed(&search.replacen("{query}", "a", 1)).is_some()) {
        return ("settings.bad.search", true);
    }
    let put = |settings: &Settings, name: &str, value: &str, usual: &str| if value == usual || value.is_empty() { settings.set(name, "") } else { settings.set(name, value) };
    let done = Settings::open().and_then(|settings| {
        put(&settings, "browser.home", &home, START)?;
        put(&settings, "browser.search", &search, SEARCH)
    });
    match done {
        Ok(()) => ("settings.saved", false),
        Err(why) => {
            os::warn!("settings are not saved: {:?}", why);
            ("settings.trouble", true)
        }
    }
}
fn settings(query: &str, words: &Words) -> String {
    let say = |name: &str| escaped(words.say(name));
    let own = field(query, "key").and_then(|text| text.parse::<u64>().ok()) == Some(key());
    let name = |body: String| page(words.say("settings"), FORM, &format!("<div class=name>TSafari</div><main>{body}</main>"));
    let clear = field(query, "clear").filter(|_| own);
    if clear.as_deref() == Some("ask") {
        return name(format!(
            "<h1>{}</h1><p class=quiet>{}</p><div class=row><a class=button href=\"about:settings?key={}&clear=yes\">{}</a><a class=\"button second\" href=\"about:settings\">{}</a></div>",
            say("settings.clear"), say("settings.clear.ask"), key(), say("yes"), say("no")
        ));
    }
    let mut note = None;
    let (mut home, mut search) = (home(), setting("browser.search", SEARCH));
    if clear.is_some() {
        cache::clear();
        note = Some(("settings.cleared", false));
    } else if own && field(query, "home").is_some() {
        note = Some(save(query));
        // Записано не всё — показываем, что было набрано: человеку останется поправить, а не набирать заново.
        (home, search) = (field(query, "home").unwrap_or(home), field(query, "search").unwrap_or(search));
    }
    let note = note.map_or(String::new(), |(text, bad)| format!("<p class=\"note{}\" role=status>{}</p>", if bad { " bad" } else { "" }, say(text)));
    name(format!(
        "<h1>{}</h1><p class=quiet>{}</p>{note}<hr style=\"margin:0\"><form action=\"about:settings\"><input type=hidden name=key value={}>\
        <label>{}<input name=home value=\"{}\" autofocus autocomplete=off></label><label>{}<input name=search value=\"{}\" autocomplete=off></label><p class=\"quiet small\">{}</p>\
        <div class=row><button>{}</button><a class=\"button second\" href=\"about:back\">{}</a></div></form>\
        <hr><p class=\"quiet small\" style=\"margin-top:20px\">{}</p><div class=row style=\"margin-top:14px\"><a class=\"button second\" href=\"about:settings?key={}&clear=ask\">{}</a></div>",
        say("settings"), say("settings.about"), key(), say("menu.home"), escaped(&home), say("settings.search"), escaped(&search), say("settings.search.about"),
        say("settings.save"), say("cancel"), say("settings.cache"), key(), say("settings.clear")
    ))
}

// ---- Остальные ----

fn list(places: &[Place], icon: &str) -> String {
    let row = |place: &Place| format!("<a href=\"{}\"><span class=\"icon {icon}\"></span><b>{}</b><small>{}</small></a>", escaped(&place.address), escaped(&place.title), escaped(bare(&place.address)));
    places.iter().map(row).collect()
}
/// Своя страница с таким именем; незнакомое имя — начальная.
pub fn own(name: &str, query: &str, words: &Words) -> String {
    let say = |key: &str| escaped(words.say(key));
    match name {
        "favorite" => tiles::edit(query, words),
        "settings" => settings(query, words),
        "help" => {
            // Каждая строка справки: клавиша, черта, что она делает.
            let rows: String = (1..)
                .map_while(|number| words.maybe(&format!("help.{number}")))
                .map(|line| {
                    let (key, text) = line.split_once(" — ").unwrap_or((line, ""));
                    let mut letters = text.chars();
                    let first: String = letters.next().map_or(String::new(), |first| first.to_uppercase().collect());
                    format!("<tr><td>{}<td>{}{}", escaped(key), escaped(&first), escaped(letters.as_str()))
                })
                .collect();
            let body = format!(
                "<div class=name>TSafari</div><main><h1>{}</h1><p class=quiet>{}</p><table>{rows}</table><p><a href=\"about:home\">{}</a><a href=\"about:settings\">{}</a></p></main>",
                say("menu.help"), say("help.about"), say("menu.home"), say("settings")
            );
            page(words.say("menu.help"), HELP, &body)
        }
        "bookmarks" | "history" => {
            let (key, icon, places) = if name == "history" { ("menu.past", "history", book::past()) } else { ("menu.marks", "bookmark", book::marks()) };
            let body = if places.is_empty() { format!("<p class=quiet style=\"margin-top:20px\">{}</p>", say("list.empty")) } else { format!("<div class=list>{}</div>", list(&places, icon)) };
            page(words.say(key), LIST, &format!("<div class=name>TSafari</div><main><h1>{}</h1>{body}</main>", say(key)))
        }
        _ => {
            let marks = tiles::grid(words);
            // Чей поиск: у своей поисковой системы называем сайт.
            let address = setting("browser.search", SEARCH);
            let engine = if address == SEARCH { "DuckDuckGo" } else { bare(&address).split('/').next().unwrap_or("").trim_start_matches("www.") };
            let engine = String::from(engine);
            let body = format!(
                "<main><h1>TSafari</h1><p class=quiet>{}</p><form action=\"about:go\"><span class=\"icon search\"></span><input name=q autofocus autocomplete=off placeholder=\"{}\"><button>{}</button></form>{marks}\
                <footer><b>{}</b><span class=quiet>{}</span><a class=\"button second\" href=\"about:settings\">{}</a><a class=\"button second\" href=\"about:help\">{}</a></footer></main>",
                say("home.search").replacen('%', &escaped(&engine), 1), say("bar.hint"), say("home.find"), say("home.keys"), say("home.address"), say("settings"), say("menu.help")
            );
            page(words.say("title"), HOME, &body)
        }
    }
}
/// Объяснение вместо страницы, которая не открылась.
pub fn failure(excuse: &Excuse, words: &Words) -> String {
    let say = |key: &str| escaped(words.say(key));
    let why = excuse.why.map_or("fail.room", |why| if words.maybe(why).is_some() { why } else { "fail.silent" });
    let title = if excuse.why.is_none() { "fail.big" } else { "fail.title" };
    // Первое предложение — что случилось, остальное — что делать.
    let text = words.say(why).split_once(". ").map_or_else(|| say(why), |(what, then)| format!("{}.<br>{}", escaped(what), escaped(then)));
    // Адрес набран неверно — открывать его ещё раз незачем, его надо поправить.
    let first = if why == "fail.name" { format!("<a class=button href=\"about:address\">{}</a>", say("fail.mend")) } else { format!("<a class=button href=\"{}\">{}</a>", escaped(excuse.address), say("fail.again")) };
    let back = if excuse.back { format!("<a class=\"button second\" href=\"about:back\">{}</a>", say("tip.back")) } else { String::new() };
    let body = format!(
        "<main><h1><span><i class=\"icon warning\"></i></span>{}</h1><p class=why>{text}</p><p class=where>{}</p><div class=row>{first}{back}</div></main>",
        say(title), escaped(excuse.address)
    );
    page(words.say(title), FAIL, &body)
}
/// Адреса-распоряжения своих страниц.
pub enum Command {
    Back,
    Address,
    Go(String),
}
pub fn command(name: &str, query: &str) -> Option<Command> {
    match name {
        "favorite" if tiles::save(query) => Some(Command::Go(START.into())),
        "back" => Some(Command::Back),
        "address" => Some(Command::Address),
        "go" => Some(Command::Go(field(query, "q").unwrap_or_default())),
        _ => None,
    }
}
