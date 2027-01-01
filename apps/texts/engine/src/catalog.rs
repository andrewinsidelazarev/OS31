//! Каталог шрифтов: какие шрифты можно скачать, откуда и чьи они.
//!
//! Каталог — простой текст (`texts/fonts.txt`): строка — слово и то, что за ним. `font` начинает новую гарнитуру, строки
//! после неё — о ней. Незнакомые слова пропускаем: в каталоге поновее могут быть и такие.
use crate::sums::{self, Sum};
use alloc::{format, string::String, vec::Vec};

/// Один файл в сети.
#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub address: String,
    pub size: u32,
    pub sum: Sum,
}
impl Item {
    /// Имя файла — последняя часть адреса.
    pub fn name(&self) -> &str {
        self.address.rsplit('/').next().unwrap_or("")
    }
}
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Offer {
    pub family: String,
    pub owner: String,
    /// Где прочитать лицензию, с которой надо согласиться. Пусто — шрифт свободный, спрашивать не о чем.
    pub ask: String,
    pub items: Vec<Item>,
    /// Файлы — не шрифты, а программы с архивом внутри.
    pub packed: bool,
}
impl Offer {
    /// Сколько байтов качать.
    pub fn size(&self) -> u32 {
        self.items.iter().map(|item| item.size).sum()
    }
}
#[derive(Default)]
pub struct Catalog {
    pub version: u32,
    pub offers: Vec<Offer>,
}
impl Catalog {
    /// Прочитать каталог. Строка с ошибкой пропадает сама, а не портит весь список; гарнитура без файлов — тоже.
    pub fn parse(text: &str) -> Catalog {
        let (mut it, mut base) = (Catalog::default(), "");
        for line in text.lines().map(str::trim).filter(|line| !line.starts_with('#')) {
            let Some((word, rest)) = line.split_once(' ') else { continue };
            let rest = rest.trim();
            match (word, it.offers.last_mut()) {
                ("version", _) => it.version = rest.parse().unwrap_or(0),
                ("base", _) => base = rest,
                ("font", _) => it.offers.push(Offer { family: rest.into(), ..Offer::default() }),
                ("owner", Some(font)) => font.owner = rest.into(),
                ("ask", Some(font)) => font.ask = rest.into(),
                ("file" | "pack", Some(font)) => {
                    font.packed |= word == "pack";
                    let mut parts = rest.split_whitespace();
                    if let (Some(address), Some(Ok(size)), Some(sum)) = (parts.next(), parts.next().map(str::parse), parts.next().and_then(sums::parse)) {
                        let address = if address.contains("://") { address.into() } else { format!("{base}{address}") };
                        font.items.push(Item { address, size, sum });
                    }
                }
                _ => {}
            }
        }
        it.offers.retain(|font| !font.items.is_empty() && !font.family.is_empty());
        it
    }
    /// Большие и малые буквы в имени шрифта не различаются.
    pub fn find(&self, family: &str) -> Option<&Offer> {
        let wanted = family.trim().to_lowercase();
        self.offers.iter().find(|font| font.family.to_lowercase() == wanted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUM: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn reads_what_is_written() {
        let text = format!("# слова\nversion 3\nbase https://a.b/c/\n\nfont PT Serif\nowner ParaType\nlicence OFL\nfile x/R.ttf 10 {SUM}\nfile x/B.ttf 20 {SUM}\nfont Arial\nask m.com/eula\npack http://m.com/arial32.exe 5 {SUM}\n");
        let it = Catalog::parse(&text);
        assert_eq!((it.version, it.offers.len()), (3, 2));
        let serif = it.find(" pt serif").unwrap();
        assert_eq!((serif.size(), serif.packed, serif.ask.as_str(), serif.owner.as_str()), (30, false, "", "ParaType"));
        assert_eq!((serif.items[1].address.as_str(), serif.items[1].name()), ("https://a.b/c/x/B.ttf", "B.ttf"));
        let arial = it.find("Arial").unwrap();
        assert_eq!((arial.packed, arial.ask.as_str(), arial.items[0].address.as_str()), (true, "m.com/eula", "http://m.com/arial32.exe"));
        assert!(it.find("Nope").is_none());
    }
    #[test]
    fn bad_lines_are_left_out() {
        let text = format!("owner nobody\nfont One\nfile a.ttf ten {SUM}\nfont Two\nfile a.ttf 10 {SUM}\nfile b.ttf 10 12\nnew thing\n");
        let it = Catalog::parse(&text);
        assert_eq!(it.offers.len(), 1);
        assert_eq!((it.offers[0].family.as_str(), it.offers[0].items.len()), ("Two", 1));
    }
    #[test]
    fn ours_is_whole() {
        let it = Catalog::parse(include_str!("../../fonts.txt"));
        assert!(it.version >= 1 && it.offers.len() >= 34);
        for font in &it.offers {
            assert!(!font.owner.is_empty(), "{}", font.family);
            assert!(font.items.iter().all(|item| item.address.starts_with("https://") && item.size > 10_000), "{}", font.family);
            // Чужой шрифт отличается от свободного тем, что о нём спрашивают.
            assert_eq!(font.owner == "Microsoft", !font.ask.is_empty(), "{}", font.family);
        }
        let mut names: Vec<String> = it.offers.iter().map(|font| font.family.to_lowercase()).collect();
        let sorted = { let mut copy = names.clone(); copy.sort(); copy };
        assert_eq!(names, sorted);
        names.dedup();
        assert_eq!(names.len(), it.offers.len());
    }
}
