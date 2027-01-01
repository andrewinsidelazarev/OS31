//! Избранное начальной страницы. У каждой плитки своё место и обычная ссылка.
//! Никаких запросов к сайтам или их значкам до перехода.
use super::{FORM, Place, bare, escaped, field, key, page, typed};
use crate::disk;
use os::{Error, Result, alloc::{format, string::String}, words::Words};

const DEFAULTS: [(&str, &str, &str, &str); 6] = [
    ("ZX-Evolution", "https://zx-evolution.com/", "ZX", "#08767b"),
    ("ZX-Art", "https://zxart.ee/", "ZA", "#8451a3"),
    ("Virtual TR-DOS", "https://vtrd.in/", "TR", "#b35326"),
    ("World of Spectrum", "https://worldofspectrum.org/", "W", "#3768ad"),
    ("ZX Press", "https://zxpress.ru/", "ZP", "#9d405c"),
    ("ZXAAA", "https://zxaaa.net/", "A", "#417442"),
];
type Tiles = [Place; DEFAULTS.len()];
const FILE: &str = "favorites";

fn default_at(i: usize) -> Place {
    let (title, address, ..) = DEFAULTS[i];
    Place { title: title.into(), address: address.into() }
}

fn checked(title: &str, address: &str) -> Result<Place, &'static str> {
    let (title, address) = (title.trim(), address.trim());
    if title.is_empty() || title.chars().count() > 48 || title.contains(char::is_control) {
        return Err("tile.bad.title");
    }
    let bad = "tile.bad.url";
    if address.len() > 2048 || address.contains(char::is_control) { return Err(bad) }
    let url = typed(address).ok_or(bad)?;
    if !matches!(url.scheme.as_str(), "http" | "https") || url.host.is_empty() || !url.user.is_empty() || !url.password.is_empty() {
        return Err(bad);
    }
    let address = url.text();
    if address.len() > 2048 { return Err(bad) }
    Ok(Place { title: title.into(), address })
}

fn parse(text: &str) -> Tiles {
    let mut rows = disk::rows(text);
    core::array::from_fn(|i| {
        rows.next().and_then(|row| match row.as_slice() {
            [address, title] => checked(title, address).ok(),
            _ => None,
        }).unwrap_or_else(|| default_at(i))
    })
}

fn load() -> Result<Tiles> {
    match disk::files()?.read_most(&format!("/data/{FILE}"), 32 << 10) {
        Ok(data) => Ok(parse(core::str::from_utf8(&data).map_err(|_| Error::IO)?)),
        Err(Error::NOT_FOUND) => Ok(core::array::from_fn(default_at)),
        Err(why) => Err(why),
    }
}
fn record(tiles: &Tiles) -> String {
    tiles.iter().map(|p| disk::row(&[&p.address, &p.title])).collect()
}

fn slot(query: &str) -> Option<usize> {
    field(query, "slot")?.parse::<usize>().ok()?.checked_sub(1).filter(|i| *i < DEFAULTS.len())
}
fn submitted(query: &str) -> Option<Place> {
    if field(query, "key")?.parse::<u64>().ok()? != key() { return None }
    Some(Place { title: field(query, "title")?, address: field(query, "url")? })
}

/// При успехе переходим на чистый about:home. F5 не повторит запись формы.
pub(super) fn save(query: &str) -> bool {
    let Some(i) = slot(query) else { return false };
    let Some(form) = submitted(query) else { return false };
    let Ok(place) = checked(&form.title, &form.address) else { return false };
    // После ошибки чтения нельзя поверх остальных пяти адресов положить исходные.
    let Ok(mut tiles) = load() else { return false };
    tiles[i] = place;
    disk::write(FILE, &record(&tiles)).is_ok()
}

pub(super) fn grid(words: &Words) -> String {
    let tiles = load().unwrap_or_else(|_| core::array::from_fn(default_at));
    cards(&tiles, words)
}

fn cards(tiles: &Tiles, words: &Words) -> String {
    let mut html = format!("<h2>{}<a href=\"about:bookmarks\">{}</a></h2><div class=cards>",
        escaped(words.say("tile.favorites")), escaped(words.say("home.more")));
    let edit = escaped(words.say("tile.edit"));
    for (i, place) in tiles.iter().enumerate() {
        let (original, site, mark, color) = DEFAULTS[i];
        let sign = if place.title == original && place.address == site {
            String::from(mark)
        } else {
            place.title.chars().next().unwrap_or('?').to_uppercase().collect()
        };
        let host = bare(&place.address).split(['/', '?', '#']).next().unwrap_or("");
        html += &format!(
            "<div class=tile><a class=site href=\"{}\"><span class=sign aria-hidden=true style=\"background:{color}\">{}</span>\
             <b>{}</b><small>{}</small></a><a class=edit href=\"about:favorite?slot={}\" aria-label=\"{edit} {}\">{edit}</a></div>",
            escaped(&place.address), escaped(&sign), escaped(&place.title), escaped(host), i + 1, escaped(&place.title)
        );
    }
    html += "</div>";
    html
}

pub(super) fn edit(query: &str, words: &Words) -> String {
    let Some(i) = slot(query) else { return super::own("home", "", words) };
    let say = |name| escaped(words.say(name));
    let mut note = String::new();
    let place = if let Some(form) = submitted(query) {
        // Успех уже обработан в save. Показываем, что было введено, даже при отказе диска.
        let error = checked(&form.title, &form.address).err().unwrap_or("settings.trouble");
        note = format!("<p class=\"note bad\" role=alert>{}</p>", say(error));
        form
    } else if field(query, "reset").as_deref() == Some("1") {
        default_at(i)
    } else {
        load().map(|mut all| core::mem::replace(&mut all[i], default_at(i))).unwrap_or_else(|_| default_at(i))
    };
    let body = format!(
        "<div class=name>TSafari</div><main><h1>{}</h1>{note}<form action=\"about:favorite\">\
         <input type=hidden name=slot value={number}><input type=hidden name=key value={}>\
         <label>{}<input name=title value=\"{}\" maxlength=48 autofocus autocomplete=off></label>\
         <label>{}<input name=url value=\"{}\" maxlength=2048 autocomplete=off></label>\
         <div class=row><button>{}</button><a class=\"button second\" href=\"about:home\">{}</a></div>\
         <p class=small><a href=\"about:favorite?slot={number}&amp;reset=1\">{}</a></p></form></main>",
        say("tile.heading"), key(), say("tile.title"), escaped(&place.title), say("tile.url"), escaped(&place.address),
        say("settings.save"), say("cancel"), say("tile.reset"), number = i + 1
    );
    page(words.say("tile.heading"), FORM, &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn six_links_and_separate_editors_in_each_language() {
        let tiles = parse("");
        for now in 0..crate::LANGUAGES.len() {
            let words = Words { all: &crate::LANGUAGES, now };
            let html = cards(&tiles, &words);
            assert_eq!(html.matches("class=site ").count(), 6);
            assert_eq!(html.matches("class=edit ").count(), 6);
            for (i, (_, url, ..)) in DEFAULTS.iter().enumerate() {
                assert!(html.contains(&format!("href=\"{url}\"")));
                assert!(html.contains(&format!("href=\"about:favorite?slot={}\"", i + 1)));
            }
            assert!(!html.contains("<script") && !html.contains("<img") && !html.contains("src="));
        }
    }
    #[test]
    fn changed_slot_survives_reload_and_is_escaped() {
        let mut tiles = parse("");
        tiles[4] = checked("Тест <b> & \"я\"", "example.org/search?q=s&n=2").unwrap();
        assert_eq!(tiles[4].address, "https://example.org/search?q=s&n=2");
        assert_eq!(parse(&record(&tiles)), tiles);
        let html = cards(&tiles, &Words::new(&crate::LANGUAGES));
        assert!(html.contains("Тест &lt;b&gt; &amp; &quot;я&quot;"));
        assert!(html.contains("q=s&amp;n=2"));
    }
    #[test]
    fn invalid_rows_cannot_shift_or_execute_other_tiles() {
        let tiles = parse("javascript:alert(1)\tbad\nbroken\nhttp://test/site/\tThird\n");
        assert_eq!(tiles[0], default_at(0));
        assert_eq!(tiles[1], default_at(1));
        assert_eq!(tiles[2].title, "Third");
        for url in ["about:home", "data:text/html,test", "https://user:pass@site.org", "a b", ""] {
            assert!(checked("name", url).is_err());
        }
        assert!(!save("slot=1&title=x&url=https%3A%2F%2Ffake.example"));
        assert_eq!(slot("slot=0"), None);
        assert_eq!(slot("slot=7"), None);
    }
}
