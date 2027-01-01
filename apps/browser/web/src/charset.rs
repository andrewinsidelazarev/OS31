//! Кодировки: байты страницы — в буквы.
use alloc::{borrow::Cow, string::String, vec::Vec};

// Буквы для байтов 128–255; первые 128 у всех кодировок одинаковые.
const CP1251: &str = "ЂЃ‚ѓ„…†‡€‰Љ‹ЊЌЋЏђ‘’“”•–—�™љ›њќћџ\u{A0}ЎўЈ¤Ґ¦§Ё©Є«¬\u{AD}®Ї°±Ііґµ¶·ё№є»јЅѕїАБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдежзийклмнопрстуфхцчшщъыьэюя";
const KOI8_R: &str = "─│┌┐└┘├┤┬┴┼▀▄█▌▐░▒▓⌠■∙√≈≤≥\u{A0}⌡°²·÷═║╒ё╓╔╕╖╗╘╙╚╛╜╝╞╟╠╡Ё╢╣╤╥╦╧╨╩╪╫╬©юабцдефгхийклмнопярстужвьызшэщчъЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬЫЗШЭЩЧЪ";
const CP866: &str = "АБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдежзийклмноп░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀рстуфхцчшщъыьэюяЁёЄєЇїЎў°∙·√№¤■\u{A0}";
const ISO8859_5: &str = "\u{80}\u{81}\u{82}\u{83}\u{84}\u{85}\u{86}\u{87}\u{88}\u{89}\u{8A}\u{8B}\u{8C}\u{8D}\u{8E}\u{8F}\u{90}\u{91}\u{92}\u{93}\u{94}\u{95}\u{96}\u{97}\u{98}\u{99}\u{9A}\u{9B}\u{9C}\u{9D}\u{9E}\u{9F}\u{A0}ЁЂЃЄЅІЇЈЉЊЋЌ\u{AD}ЎЏАБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдежзийклмнопрстуфхцчшщъыьэюя№ёђѓєѕіїјљњћќ§ўџ";
const CP1252: &str = "€�‚ƒ„…†‡ˆ‰Š‹Œ�Ž��‘’“”•–—˜™š›œ�žŸ\u{A0}¡¢£¤¥¦§¨©ª«¬\u{AD}®¯°±²³´µ¶·¸¹º»¼½¾¿ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖ×ØÙÚÛÜÝÞßàáâãäåæçèéêëìíîïðñòóôõö÷øùúûüýþÿ";
const ISO8859_2: &str = "\u{80}\u{81}\u{82}\u{83}\u{84}\u{85}\u{86}\u{87}\u{88}\u{89}\u{8A}\u{8B}\u{8C}\u{8D}\u{8E}\u{8F}\u{90}\u{91}\u{92}\u{93}\u{94}\u{95}\u{96}\u{97}\u{98}\u{99}\u{9A}\u{9B}\u{9C}\u{9D}\u{9E}\u{9F}\u{A0}Ą˘Ł¤ĽŚ§¨ŠŞŤŹ\u{AD}ŽŻ°ą˛ł´ľśˇ¸šşťź˝žżŔÁÂĂÄĹĆÇČÉĘËĚÍÎĎĐŃŇÓÔŐÖ×ŘŮÚŰÜÝŢßŕáâăäĺćçčéęëěíîďđńňóôőö÷řůúűüýţ˙";
const CP1250: &str = "€�‚�„…†‡�‰Š‹ŚŤŽŹ�‘’“”•–—�™š›śťžź\u{A0}ˇ˘Ł¤Ą¦§¨©Ş«¬\u{AD}®Ż°±˛ł´µ¶·¸ąş»Ľ˝ľżŔÁÂĂÄĹĆÇČÉĘËĚÍÎĎĐŃŇÓÔŐÖ×ŘŮÚŰÜÝŢßŕáâăäĺćçčéęëěíîďđńňóôőö÷řůúűüýţ˙";
const KOI8_U: &str = "─│┌┐└┘├┤┬┴┼▀▄█▌▐░▒▓⌠■∙√≈≤≥\u{A0}⌡°²·÷═║╒ёє╔ії╗╘╙╚╛ґ╝╞╟╠╡ЁЄ╣ІЇ╦╧╨╩╪Ґ╬©юабцдефгхийклмнопярстужвьызшэщчъЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬЫЗШЭЩЧЪ";
const ISO8859_15: &str = "\u{80}\u{81}\u{82}\u{83}\u{84}\u{85}\u{86}\u{87}\u{88}\u{89}\u{8A}\u{8B}\u{8C}\u{8D}\u{8E}\u{8F}\u{90}\u{91}\u{92}\u{93}\u{94}\u{95}\u{96}\u{97}\u{98}\u{99}\u{9A}\u{9B}\u{9C}\u{9D}\u{9E}\u{9F}\u{A0}¡¢£€¥Š§š©ª«¬\u{AD}®¯°±²³Žµ¶·ž¹º»ŒœŸ¿ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖ×ØÙÚÛÜÝÞßàáâãäåæçèéêëìíîïðñòóôõö÷øùúûüýþÿ";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Charset {
    #[default]
    Utf8,
    /// Один байт — одна буква из таблицы.
    Table(&'static str),
    Utf16 { big: bool },
}
impl Charset {
    pub fn find(name: &str) -> Option<Charset> {
        let name = name.trim().trim_matches(['"', '\'']).to_ascii_lowercase();
        Some(match name.as_str() {
            "utf-8" | "utf8" | "unicode-1-1-utf-8" => Charset::Utf8,
            "windows-1251" | "cp1251" | "cp-1251" | "win-1251" | "x-cp1251" => Charset::Table(CP1251),
            "koi8-r" | "koi8" | "koi" => Charset::Table(KOI8_R),
            "koi8-u" => Charset::Table(KOI8_U),
            "cp866" | "ibm866" | "866" | "cp-866" => Charset::Table(CP866),
            "iso-8859-5" => Charset::Table(ISO8859_5),
            // Так подписывают и чистый ASCII, и Windows-1252: стандарт велит читать всё это одинаково.
            "iso-8859-1" | "latin1" | "windows-1252" | "cp1252" | "us-ascii" | "ascii" => Charset::Table(CP1252),
            "iso-8859-2" => Charset::Table(ISO8859_2),
            "iso-8859-15" => Charset::Table(ISO8859_15),
            "windows-1250" | "cp1250" => Charset::Table(CP1250),
            "utf-16" | "utf-16le" => Charset::Utf16 { big: false },
            "utf-16be" => Charset::Utf16 { big: true },
            _ => return None,
        })
    }
    /// Кодировка из заголовка `Content-Type`.
    pub fn from_type(text: &str) -> Option<Charset> {
        let at = text.to_ascii_lowercase().find("charset=")?;
        Charset::find(text[at + 8..].split(';').next()?)
    }
    /// Кодировка, как её называет сама страница в первых байтах: метка порядка байтов или `<meta charset>`.
    pub fn sniff(bytes: &[u8]) -> Option<Charset> {
        match bytes {
            [0xEF, 0xBB, 0xBF, ..] => return Some(Charset::Utf8),
            [0xFF, 0xFE, ..] => return Some(Charset::Utf16 { big: false }),
            [0xFE, 0xFF, ..] => return Some(Charset::Utf16 { big: true }),
            _ => {}
        }
        let head: String = bytes.iter().take(2048).map(|byte| (*byte as char).to_ascii_lowercase()).collect();
        let mut rest = head.as_str();
        while let Some(at) = rest.find("<meta") {
            rest = &rest[at + 5..];
            let tag = &rest[..rest.find('>').unwrap_or(rest.len())];
            if let Some(at) = tag.find("charset") {
                let value = tag[at + 7..].trim_start().strip_prefix('=')?.trim_start().trim_start_matches(['"', '\'']);
                let end = value.find(|letter: char| !letter.is_ascii_alphanumeric() && letter != '-' && letter != '_').unwrap_or(value.len());
                return match Charset::find(&value[..end])? {
                    // Раз слово `charset` прочиталось побайтно, это точно не UTF-16.
                    Charset::Utf16 { .. } => Some(Charset::Utf8),
                    found => Some(found),
                };
            }
        }
        None
    }
}
/// Перевод по кускам: буква на стыке двух кусков не ломается.
#[derive(Default)]
pub struct Decoder {
    pub charset: Charset,
    rest: Vec<u8>,
    begun: bool,
}
impl Decoder {
    pub fn new(charset: Charset) -> Decoder {
        Decoder { charset, ..Decoder::default() }
    }
    pub fn take(&mut self, bytes: &[u8], last: bool) -> String {
        let joined;
        let bytes = if self.rest.is_empty() {
            bytes
        } else {
            self.rest.extend_from_slice(bytes);
            joined = core::mem::take(&mut self.rest);
            &joined
        };
        let mut text = match self.charset {
            Charset::Table(table) => {
                let letters: Vec<char> = table.chars().collect();
                bytes.iter().map(|byte| if *byte < 128 { *byte as char } else { letters[*byte as usize - 128] }).collect()
            }
            Charset::Utf16 { big } => {
                let size = bytes.len() & !1;
                let codes = bytes[..size].chunks_exact(2).map(|pair| if big { u16::from_be_bytes([pair[0], pair[1]]) } else { u16::from_le_bytes([pair[0], pair[1]]) });
                let text: String = char::decode_utf16(codes).map(|letter| letter.unwrap_or('\u{FFFD}')).collect();
                self.rest = bytes[size..].to_vec();
                text
            }
            Charset::Utf8 => {
                // Недописанная буква в конце ждёт следующего куска.
                let mut size = bytes.len();
                if !last {
                    for back in 1..=bytes.len().min(3) {
                        let byte = bytes[bytes.len() - back];
                        if byte >= 0xC0 {
                            let want = if byte >= 0xF0 { 4 } else if byte >= 0xE0 { 3 } else { 2 };
                            if want > back {
                                size = bytes.len() - back;
                            }
                            break;
                        }
                        if byte < 0x80 {
                            break;
                        }
                    }
                }
                self.rest = bytes[size..].to_vec();
                String::from_utf8_lossy(&bytes[..size]).into_owned()
            }
        };
        if !self.begun && !text.is_empty() {
            self.begun = true;
            if text.starts_with('\u{FEFF}') {
                text.remove(0);
            }
        }
        text
    }
}
/// Прочитать всё сразу.
pub fn decode(bytes: &[u8], charset: Charset) -> Cow<'_, str> {
    if charset == Charset::Utf8
        && let Ok(text) = core::str::from_utf8(bytes)
    {
        return Cow::Borrowed(text.strip_prefix('\u{FEFF}').unwrap_or(text));
    }
    Cow::Owned(Decoder::new(charset).take(bytes, true))
}
