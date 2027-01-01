//! Модуль формата «простой текст» (`abi/codec.h`): программа без единого права. Байты файла ей выдаёт служба formats, текст в UTF-8
//! она отдаёт ей же. Вся связь со службой — в `os::codec`; здесь только сам разбор.
//!
//! ЧТО ОН ДЕЛАЕТ. Русский текст бывает в четырёх кодировках: UTF-8 (сейчас почти всегда), CP1251 (Windows), CP866 (DOS) и KOI8-R
//! (Unix и старая почта). В трёх последних буква — один байт, и какой байт какая буква, в каждой своё. Модуль узнаёт кодировку по
//! содержимому (или берёт ту, что назвали), переводит всё в UTF-8 и делает концы строк одинаковыми: один знак `\n`.
//!
//! КАК УЗНАЁТСЯ КОДИРОВКА (`guess`). Сначала — не UTF-8 ли это: в нём у русской буквы два байта строго определённого вида, случайно
//! так не совпадает. Если нет, пробуем прочитать начало файла каждой из трёх однобайтных кодировок и смотрим, где получилось
//! больше похоже на русский язык: частые буквы (о, е, а, и, н, т) дают много очков, редкие — мало, а не буквы — штраф.
#![no_std]

#[path = "../../common/letters.rs"]
mod letters;

use letters::{MARK, UNKNOWN, guess, sign};
use os::{
    Result,
    abi::*,
    alloc::{string::String, vec, vec::Vec},
    codec::{Job, Source, Text},
};

os::program!(main);

fn main() -> Result {
    os::codec::texts(read)
}

/// Собирает очередной кусок текста и делает концы строк одинаковыми: `\r\n` (Windows) и одинокий `\r` (старый Mac) — это `\n`.
#[derive(Default)]
struct Piece {
    text: String,
    /// Предыдущий знак был `\r`: если следом идёт `\n`, это тот же конец строки.
    after_return: bool,
}
impl Piece {
    fn push(&mut self, sign: char) {
        match sign {
            '\r' => self.text.push('\n'),
            '\n' if self.after_return => {}
            '\0' => self.text.push(UNKNOWN), // нулевого знака в тексте не бывает
            sign => self.text.push(sign),
        }
        self.after_return = sign == '\r';
    }
}

fn read(job: &Job, source: &mut Source, out: &mut Text) -> Result {
    let mut chunk = vec![0; 16384];
    let mut got = source.read(&mut chunk);
    let encoding = match job.arg[0] {
        TEXT_AUTO => guess(&chunk[..got]),
        named => named,
    };
    out.encoding(encoding)?;
    let mut from = if encoding == TEXT_UTF8 && chunk[..got].starts_with(MARK) { MARK.len() } else { 0 };
    let mut piece = Piece::default();
    // Буква UTF-8, которую разрезала граница куска: её начало ждёт здесь продолжения.
    let mut cut: Vec<u8> = Vec::new();
    while got > 0 {
        piece.text.clear();
        if encoding == TEXT_UTF8 {
            cut.extend_from_slice(&chunk[from..got]);
            let mut rest = cut.as_slice();
            let left = loop {
                match core::str::from_utf8(rest) {
                    Ok(text) => {
                        text.chars().for_each(|sign| piece.push(sign));
                        break 0;
                    }
                    Err(wrong) => {
                        let good = core::str::from_utf8(&rest[..wrong.valid_up_to()]).unwrap_or("");
                        good.chars().for_each(|sign| piece.push(sign));
                        rest = &rest[wrong.valid_up_to()..];
                        match wrong.error_len() {
                            Some(size) => {
                                piece.push(UNKNOWN);
                                rest = &rest[size..];
                            }
                            None => break rest.len(), // буква не дописана: подождём следующего куска
                        }
                    }
                }
            };
            cut.drain(..cut.len() - left);
        } else {
            chunk[from..got].iter().for_each(|byte| piece.push(sign(encoding, *byte)));
        }
        if !out.put(&piece.text)? {
            return Ok(()); // предел набран: остальной файл не нужен
        }
        from = 0;
        got = source.read(&mut chunk);
    }
    if !cut.is_empty() {
        out.put("\u{FFFD}")?; // файл оборвался посреди буквы
    }
    Ok(())
}
