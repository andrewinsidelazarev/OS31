//! Закладки и где человек уже был. Из них же берутся подсказки под строкой адреса.
use crate::disk;
use os::{
    Mutex,
    alloc::{string::String, vec::Vec},
};

#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    pub address: String,
    pub title: String,
}
#[derive(Default)]
struct Book {
    marks: Vec<Place>,
    /// Последние — первыми.
    past: Vec<Place>,
}
static BOOK: Mutex<Book> = Mutex::new(Book { marks: Vec::new(), past: Vec::new() });
/// Столько последних мест помним.
const PAST: usize = 200;

pub fn load() {
    let list = |name: &str| -> Vec<Place> {
        let text = disk::read(name).unwrap_or_default();
        disk::rows(&text).filter_map(|mut parts| (parts.len() == 2).then(|| Place { title: parts.pop().unwrap_or_default(), address: parts.pop().unwrap_or_default() })).collect()
    };
    let (marks, past) = (list("bookmarks"), list("history"));
    *BOOK.lock() = Book { marks, past };
}
fn write(name: &str, list: &[Place]) {
    let text: String = list.iter().map(|place| disk::row(&[&place.address, &place.title])).collect();
    if let Err(why) = disk::write(name, &text) {
        os::warn!("{} is not saved: {:?}", name, why);
    }
}
/// Страница открылась.
pub fn visited(address: &str, title: &str) {
    if !address.starts_with("http") {
        return;
    }
    let list = {
        let mut book = BOOK.lock();
        book.past.retain(|place| place.address != address);
        book.past.insert(0, Place { address: address.into(), title: title.into() });
        book.past.truncate(PAST);
        book.past.clone()
    };
    write("history", &list);
}
pub fn marks() -> Vec<Place> {
    BOOK.lock().marks.clone()
}
pub fn past() -> Vec<Place> {
    BOOK.lock().past.clone()
}
pub fn is_marked(address: &str) -> bool {
    BOOK.lock().marks.iter().any(|place| place.address == address)
}
/// Поставить закладку или убрать её. Ответ — стоит ли она теперь.
pub fn turn(address: &str, title: &str) -> bool {
    let (list, stands) = {
        let mut book = BOOK.lock();
        let before = book.marks.len();
        book.marks.retain(|place| place.address != address);
        let stands = book.marks.len() == before;
        if stands {
            book.marks.push(Place { address: address.into(), title: title.into() });
        }
        (book.marks.clone(), stands)
    };
    write("bookmarks", &list);
    stands
}
/// Подсказки к набранному: сначала закладки, потом места, где человек был. `true` — это закладка.
pub fn suggest(text: &str, most: usize) -> Vec<(Place, bool)> {
    let want = text.trim().to_lowercase();
    if want.is_empty() {
        return Vec::new();
    }
    let book = BOOK.lock();
    let fits = |place: &&Place| {
        let bare = place.address.split_once("://").map_or(place.address.as_str(), |(_, rest)| rest).trim_start_matches("www.");
        bare.to_lowercase().starts_with(&want) || place.title.to_lowercase().contains(&want) || want.len() > 2 && bare.to_lowercase().contains(&want)
    };
    let mut found: Vec<(Place, bool)> = book.marks.iter().filter(fits).map(|place| (place.clone(), true)).collect();
    for place in book.past.iter().filter(fits) {
        if !found.iter().any(|(known, _)| known.address == place.address) {
            found.push((place.clone(), false));
        }
    }
    found.truncate(most);
    found
}
