//! Разбор JSON — записи, которой отвечают многие серверы интернета: `{"temp": 12.5, "days": [1, 2], "name": "Рим"}`.
//!
//! Весь ответ превращается в дерево [`Json`], и дальше по нему ходят словами: `answer.get("current").get("temp").number()`.
//! Чего в ответе нет, то читается как `Null`: цепочку не нужно проверять на каждом шаге, достаточно посмотреть на её конец.
//! Ответы невелики (самый большой — 40 КБ), поэтому дерево в памяти дешевле и понятнее, чем поиск слов по тексту.
use alloc::{string::String, vec::Vec};

/// Одно значение JSON.
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Json>),
    /// Запись «ключ — значение»; порядок как в тексте.
    Map(Vec<(String, Json)>),
}
/// То, чего нет.
static NULL: Json = Json::Null;
/// Глубже вкладывать нельзя: разбор идёт вглубь вызовами самого себя, а стек не бесконечен. Настоящим ответам хватает шести.
const DEEP: u32 = 24;

impl Json {
    /// Разобрать текст. `None` — это не JSON или он оборван.
    pub fn parse(text: &[u8]) -> Option<Json> {
        let mut reader = Reader { text, at: 0 };
        let value = reader.value(0)?;
        reader.spaces();
        (reader.at == text.len()).then_some(value)
    }
    /// Значение по ключу записи.
    pub fn get(&self, key: &str) -> &Json {
        match self {
            Json::Map(pairs) => pairs.iter().find(|(name, _)| name == key).map_or(&NULL, |(_, value)| value),
            _ => &NULL,
        }
    }
    /// Значение по номеру в списке, с нуля.
    pub fn at(&self, index: usize) -> &Json {
        self.list().get(index).unwrap_or(&NULL)
    }
    pub fn list(&self) -> &[Json] {
        match self {
            Json::List(all) => all,
            _ => &[],
        }
    }
    /// Число. Некоторые службы пишут числа в кавычках (`"temp_C": "12"`) — годится и так; «да» и «нет» — это 1 и 0.
    pub fn number(&self) -> Option<f64> {
        match self {
            Json::Number(number) => Some(*number),
            Json::Text(text) => text.trim().parse().ok().filter(|number: &f64| number.is_finite()),
            Json::Bool(yes) => Some(f64::from(u8::from(*yes))),
            _ => None,
        }
    }
    pub fn text(&self) -> Option<&str> {
        match self {
            Json::Text(text) => Some(text),
            _ => None,
        }
    }
}

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
}
impl Reader<'_> {
    fn spaces(&mut self) {
        while self.text.get(self.at).is_some_and(|byte| b" \t\r\n".contains(byte)) {
            self.at += 1;
        }
    }
    /// Дальше идёт это слово? Тогда пройти его.
    fn word(&mut self, word: &[u8]) -> bool {
        let found = self.text[self.at..].starts_with(word);
        if found {
            self.at += word.len();
        }
        found
    }
    fn value(&mut self, depth: u32) -> Option<Json> {
        self.spaces();
        match *self.text.get(self.at)? {
            b'{' if depth < DEEP => {
                self.at += 1;
                let mut pairs = Vec::new();
                loop {
                    self.spaces();
                    if self.word(b"}") {
                        return Some(Json::Map(pairs));
                    }
                    if !pairs.is_empty() && !self.word(b",") {
                        return None;
                    }
                    self.spaces();
                    let key = self.string()?;
                    self.spaces();
                    if !self.word(b":") {
                        return None;
                    }
                    pairs.push((key, self.value(depth + 1)?));
                }
            }
            b'[' if depth < DEEP => {
                self.at += 1;
                let mut all = Vec::new();
                loop {
                    self.spaces();
                    if self.word(b"]") {
                        return Some(Json::List(all));
                    }
                    if !all.is_empty() && !self.word(b",") {
                        return None;
                    }
                    all.push(self.value(depth + 1)?);
                }
            }
            b'"' => self.string().map(Json::Text),
            b't' => self.word(b"true").then_some(Json::Bool(true)),
            b'f' => self.word(b"false").then_some(Json::Bool(false)),
            b'n' => self.word(b"null").then_some(Json::Null),
            _ => {
                let start = self.at;
                while self.text.get(self.at).is_some_and(|byte| b"+-.eE0123456789".contains(byte)) {
                    self.at += 1;
                }
                let number: f64 = core::str::from_utf8(&self.text[start..self.at]).ok()?.parse().ok()?;
                number.is_finite().then_some(Json::Number(number))
            }
        }
    }
    /// Четыре шестнадцатеричных знака после `\u`.
    fn hex(&mut self) -> Option<u32> {
        let digits = core::str::from_utf8(self.text.get(self.at..self.at + 4)?).ok()?;
        self.at += 4;
        u32::from_str_radix(digits, 16).ok()
    }
    /// Строка в кавычках. Внутри могут быть `\n`, `\"` и буквы по номеру: `\u0420` — «Р».
    fn string(&mut self) -> Option<String> {
        if !self.word(b"\"") {
            return None;
        }
        let mut bytes = Vec::new();
        loop {
            let byte = *self.text.get(self.at)?;
            self.at += 1;
            match byte {
                b'"' => return String::from_utf8(bytes).ok(),
                b'\\' => {
                    let sign = *self.text.get(self.at)?;
                    self.at += 1;
                    let letter = match sign {
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'u' => {
                            let first = self.hex()?;
                            // Буквы дальше 0xFFFF записаны двумя половинами подряд: `\uD83C\uDF27`.
                            let code = if (0xD800..0xDC00).contains(&first) && self.word(b"\\u") {
                                let second = self.hex()?;
                                0x10000 + ((first - 0xD800) << 10) + second.checked_sub(0xDC00)?
                            } else {
                                first
                            };
                            char::from_u32(code).unwrap_or('?')
                        }
                        other => other as char, // кавычка, косая черта
                    };
                    bytes.extend_from_slice(letter.encode_utf8(&mut [0; 4]).as_bytes());
                }
                other => bytes.push(other),
            }
        }
    }
}
