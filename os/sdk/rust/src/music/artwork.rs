//! Обложка песни из сети — для станций радио и файлов, у которых своей нет.
//!
//! Станция говорит только исполнителя и название. По ним ищем запись в открытом справочнике Deezer: он отвечает без ключей и регистрации.
//! Справочник всегда найдёт что-нибудь похожее, поэтому берём лишь обложку записи ТОГО ЖЕ исполнителя: чужая хуже, чем никакой.
//! Правила те же, что у плеера ESP32-S3 (`online_cover.c`).
//!
//! Запрос длится секунды: звать отсюда надо в своём потоке. В описании модуля нужны `wants net 1.1`, `wants tls 1.0` и `right net`.
use crate::{
    Error, Result,
    http::{self, Url},
    json::Json,
};
use alloc::{format, string::String, vec::Vec};
use core::time::Duration;

const SEARCH: &str = "https://api.deezer.com/search?limit=5&q=";
const PATIENCE: Duration = Duration::from_secs(8);
/// Ответ на пять записей — около десяти килобайтов, а картинка — от пятидесяти до ста.
const ANSWER_MOST: usize = 128 * 1024;
const PICTURE_MOST: usize = 4 << 20;
/// Соединение оборвалось посреди картинки — просим её снова.
const TRIES: usize = 3;

/// Файл картинки для этой песни. `NOT_FOUND` — такой записи в справочнике нет, другая ошибка — до него не дошли.
/// «Nowhere Man (2009 Remaster)» справочник может знать и просто как «Nowhere Man»: не нашлось — ищем без скобок в конце.
pub fn find(artist: &str, title: &str) -> Result<Vec<u8>> {
    let end = [" (", " ["].iter().filter_map(|bracket| title.find(bracket)).min().unwrap_or(title.len());
    match search(artist, title) {
        Err(Error::NOT_FOUND) if end < title.len() => search(artist, title[..end].trim()),
        found => found,
    }
}
fn search(artist: &str, title: &str) -> Result<Vec<u8>> {
    if artist.is_empty() || title.is_empty() {
        return Err(Error::NOT_FOUND);
    }
    let answer = load(&format!("{SEARCH}{}%20{}", escaped(artist), escaped(title)), "application/json", ANSWER_MOST)?;
    fetch(pick(&Json::parse(&answer).ok_or(Error::IO)?, artist).ok_or(Error::NOT_FOUND)?)
}
/// Картинка, адрес которой назвала сама станция.
pub fn fetch(url: &str) -> Result<Vec<u8>> {
    load(url, "image/*", PICTURE_MOST)
}
fn load(url: &str, kind: &str, most: usize) -> Result<Vec<u8>> {
    let url = Url::parse(url).ok_or(Error::NOT_FOUND)?;
    let mut why = Error::IO;
    for _ in 0..TRIES {
        let mut reply = http::get(&url, &[("Accept", kind)], PATIENCE, |_| {})?;
        if reply.status != 200 {
            return Err(if reply.status == 404 { Error::NOT_FOUND } else { Error::IO });
        }
        match reply.whole(most, PATIENCE) {
            Ok(data) if data.is_empty() => return Err(Error::NOT_FOUND),
            Err(short @ (Error::IO | Error::TIMEOUT)) => why = short,
            other => return other,
        }
    }
    Err(why)
}

/// Адрес обложки из ответа справочника: первая запись этого исполнителя, у которой обложка есть.
fn pick<'a>(answer: &'a Json, artist: &str) -> Option<&'a str> {
    let wanted = folded(artist);
    let ours = |song: &&Json| song.get("artist").get("name").text().is_some_and(|name| alike(&wanted, &folded(name)));
    // «…/cover//…» вместо номера картинки — это «обложки нет».
    let cover = |song: &'a Json| song.get("album").get("cover_big").text().filter(|url| url.starts_with("https://") && !url.contains("/cover//"));
    answer.get("data").list().iter().filter(ours).find_map(cover)
}
/// Одно имя входит в другое: «Robert Miles» и «Robert Miles feat. Kathy Sledge» — это он же.
fn alike(one: &str, two: &str) -> bool {
    let (short, long) = if one.len() < two.len() { (one, two) } else { (two, one) };
    short.chars().nth(1).is_some() && long.contains(short)
}
/// Имя для сверки: только буквы и цифры, все строчные; «ё» и «е» — одно и то же.
fn folded(name: &str) -> String {
    name.chars().filter(|sign| sign.is_alphanumeric()).flat_map(char::to_lowercase).map(|sign| if sign == 'ё' { 'е' } else { sign }).collect()
}
/// Текст внутри запроса: всё, кроме латинских букв, цифр и четырёх знаков, — как «%» и число.
fn escaped(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) { out.push(byte as char) } else { out.push_str(&format!("%{byte:02X}")) }
    }
    out
}
