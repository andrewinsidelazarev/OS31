//! Часовой пояс: сколько минут прибавить к Гринвичу в эту секунду. Летнее время — по правилу страны, а не по календарю в памяти:
//! «последнее воскресенье марта, два часа ночи».
//!
//! Пояс называют по-разному: городом («Rome»), минутами («60») или правилом POSIX, каким его пишут в роутерах и в Linux:
//! «CET-1CEST,M3.5.0,M10.5.0/3». Город — это просто имя такого правила из таблицы.
use os::time::Date;

/// День перевода стрелок.
#[derive(Clone, Copy)]
struct Edge {
    month: u32,
    /// Которая по счёту в месяце; 5 — последняя.
    week: i64,
    /// 0 — воскресенье.
    day: i64,
    /// Секунды от полуночи по часам, которые шли до перевода.
    seconds: i64,
}
#[derive(Clone, Copy, Default)]
pub struct Zone {
    /// Минуты.
    standard: i64,
    summer: i64,
    /// Начало и конец летнего времени; `None` — его нет.
    edges: Option<(Edge, Edge)>,
}

const MIDDLE_EUROPE: &str = "CET-1CEST,M3.5.0,M10.5.0/3";
const EAST_EUROPE: &str = "EET-2EEST,M3.5.0/3,M10.5.0/4";
const WEST_EUROPE: &str = "WET0WEST,M3.5.0/1,M10.5.0";
const BRITAIN: &str = "GMT0BST,M3.5.0/1,M10.5.0";
/// Города по алфавиту.
#[rustfmt::skip]
pub static PLACES: [(&str, &str); 53] = [
    ("Almaty", "+05-5"), ("Amsterdam", MIDDLE_EUROPE), ("Athens", EAST_EUROPE), ("Baku", "+04-4"), ("Belgrade", MIDDLE_EUROPE), ("Berlin", MIDDLE_EUROPE),
    ("Brussels", MIDDLE_EUROPE), ("Bucharest", EAST_EUROPE), ("Budapest", MIDDLE_EUROPE), ("Chicago", "CST6CDT,M3.2.0,M11.1.0"), ("Copenhagen", MIDDLE_EUROPE),
    ("Denver", "MST7MDT,M3.2.0,M11.1.0"), ("Dubai", "+04-4"), ("Dublin", BRITAIN), ("Helsinki", EAST_EUROPE), ("Irkutsk", "+08-8"), ("Istanbul", "+03-3"),
    ("Kaliningrad", "EET-2"), ("Kamchatka", "+12-12"), ("Krasnoyarsk", "+07-7"), ("Kyiv", EAST_EUROPE), ("Lisbon", WEST_EUROPE), ("London", BRITAIN),
    ("Los Angeles", "PST8PDT,M3.2.0,M11.1.0"), ("Madrid", MIDDLE_EUROPE), ("Minsk", "+03-3"), ("Moscow", "MSK-3"), ("New York", "EST5EDT,M3.2.0,M11.1.0"),
    ("Novosibirsk", "+07-7"), ("Omsk", "+06-6"), ("Oslo", MIDDLE_EUROPE), ("Paris", MIDDLE_EUROPE), ("Prague", MIDDLE_EUROPE), ("Riga", EAST_EUROPE),
    ("Rome", MIDDLE_EUROPE), ("Samara", "+04-4"), ("Shanghai", "CST-8"), ("Sofia", EAST_EUROPE), ("Stockholm", MIDDLE_EUROPE), ("Sydney", "AEST-10AEDT,M10.1.0,M4.1.0/3"),
    ("Tallinn", EAST_EUROPE), ("Tashkent", "+05-5"), ("Tbilisi", "+04-4"), ("Tokyo", "JST-9"), ("UTC", "UTC0"), ("Vienna", MIDDLE_EUROPE), ("Vilnius", EAST_EUROPE),
    ("Vladivostok", "+10-10"), ("Warsaw", MIDDLE_EUROPE), ("Yakutsk", "+09-9"), ("Yekaterinburg", "+05-5"), ("Yerevan", "+04-4"), ("Zurich", MIDDLE_EUROPE),
];

/// Остаток правила, который ещё не разобран.
struct Rule<'a>(&'a [u8]);
impl Rule<'_> {
    fn next(&self) -> u8 {
        self.0.first().copied().unwrap_or(0)
    }
    /// Пропустить этот знак, если он следующий.
    fn skip(&mut self, sign: u8) -> bool {
        let here = self.next() == sign;
        if here {
            self.0 = &self.0[1..];
        }
        here
    }
    /// Взять подряд все знаки, какие подходят.
    fn while_is(&mut self, good: fn(&u8) -> bool) -> &[u8] {
        let size = self.0.iter().take_while(|&sign| good(sign)).count();
        let (taken, rest) = self.0.split_at(size);
        self.0 = rest;
        taken
    }
    /// Число не больше `most`.
    fn number(&mut self, most: i64) -> Option<i64> {
        let digits = self.while_is(u8::is_ascii_digit);
        let digits = Some(digits).filter(|digits| (1..=6).contains(&digits.len()))?;
        Some(digits.iter().fold(0, |value, digit| value * 10 + i64::from(digit - b'0'))).filter(|&value| value <= most)
    }
    /// `[+|−]часы[:минуты[:секунды]]` — в секундах.
    fn clock(&mut self, most: i64) -> Option<i64> {
        let minus = self.skip(b'-');
        if !minus {
            self.skip(b'+');
        }
        let mut seconds = self.number(most)? * 3600;
        for unit in [60, 1] {
            if !self.skip(b':') {
                break;
            }
            seconds += self.number(59)? * unit;
        }
        Some(if minus { -seconds } else { seconds })
    }
    /// Имя пояса самим часам не нужно: пропустить. Это буквы, не меньше трёх, или что угодно в скобках < >.
    fn name(&mut self) -> Option<()> {
        if self.skip(b'<') {
            self.while_is(|&sign| sign != b'>');
            return self.skip(b'>').then_some(());
        }
        (self.while_is(u8::is_ascii_alphabetic).len() >= 3).then_some(())
    }
    /// `,Mмесяц.неделя.день[/время]`
    fn edge(&mut self) -> Option<Edge> {
        let mut part = |before: &[u8], least: i64, most: i64| {
            before.iter().all(|&sign| self.skip(sign)).then_some(())?;
            self.number(most).filter(|&value| value >= least)
        };
        let (month, week, day) = (part(b",M", 1, 12)? as u32, part(b".", 1, 5)?, part(b".", 0, 6)?);
        let seconds = if self.skip(b'/') { self.clock(167)? } else { 2 * 3600 };
        Some(Edge { month, week, day, seconds })
    }
}

const DAY: i64 = 86400;
/// Первое число месяца — в днях с 1 января 1970 года.
fn first(year: u32, month: u32) -> i64 {
    let (year, month) = if month > 12 { (year + 1, 1) } else { (year, month) };
    Date { year, month, day: 1, hour: 0, minute: 0, second: 0 }.seconds().map_or(0, |seconds| i64::from(seconds) / DAY)
}
impl Edge {
    /// Когда это случится в этом году: секунды по часам, которые шли до перевода.
    fn moment(&self, year: u32) -> i64 {
        let start = first(year, self.month);
        let weekday = (start + 4) % 7; // 1 января 1970 года — четверг
        let mut day = start + (self.day - weekday + 7) % 7 + (self.week - 1) * 7;
        while day >= first(year, self.month + 1) {
            day -= 7; // пятой такой недели в месяце нет — значит, последняя
        }
        day * DAY + self.seconds
    }
}

impl Zone {
    /// `None` — непонятно.
    pub fn read(text: &str) -> Option<Zone> {
        /// На Земле пояса от −12 до +14 часов.
        const LIMIT: i64 = 14 * 60;
        // Без разницы между большими и малыми буквами, «_» — то же, что пробел.
        let plain = |sign: u8| if sign == b'_' { b' ' } else { sign.to_ascii_lowercase() };
        let same = |name: &str| name.len() == text.len() && name.bytes().map(plain).eq(text.bytes().map(plain));
        let mut rule = Rule(PLACES.iter().find(|place| same(place.0)).map_or(text, |place| place.1).as_bytes());
        // Просто минуты.
        if rule.next() == b'-' || rule.next().is_ascii_digit() {
            let minus = rule.skip(b'-');
            let minutes = rule.number(LIMIT).filter(|_| rule.0.is_empty())?;
            return Some(Zone { standard: if minus { -minutes } else { minutes }, summer: 0, edges: None });
        }
        // У «+05-5» имени нет, есть цифры: так правила пишут без скобок наши же таблицы.
        if rule.skip(b'+') {
            rule.while_is(u8::is_ascii_digit);
        } else {
            rule.name()?;
        }
        let standard = -rule.clock(24)? / 60; // в правиле знак наоборот: сколько прибавить к местному, чтобы вышел Гринвич
        let mut zone = Zone { standard, summer: standard + 60, edges: None };
        if !rule.0.is_empty() {
            rule.name()?;
            if rule.next() != b',' {
                zone.summer = -rule.clock(24)? / 60;
            }
            zone.edges = Some((rule.edge()?, rule.edge()?)).filter(|_| rule.0.is_empty());
            zone.edges?;
        }
        (zone.standard.abs() <= LIMIT && zone.summer.abs() <= LIMIT).then_some(zone)
    }
    pub fn changes(&self) -> bool {
        self.edges.is_some()
    }
    /// То же место, но стрелки на лето не переводят.
    pub fn without_summer(self) -> Zone {
        Zone { edges: None, ..self }
    }
    /// `utc` — секунды с 1970 года.
    pub fn minutes(&self, utc: i64) -> i64 {
        let Some((begin, end)) = &self.edges else { return self.standard };
        let year = Date::of((utc + self.standard * 60) as u32).year;
        let (on, off) = (begin.moment(year) - self.standard * 60, end.moment(year) - self.summer * 60);
        // К югу от экватора лето — на стыке годов.
        let warm = if on < off { (on..off).contains(&utc) } else { !(off..on).contains(&utc) };
        if warm { self.summer } else { self.standard }
    }
    /// Местное время — в Гринвич. Час, который осенью идёт дважды, считается летним.
    pub fn utc(&self, local: i64) -> i64 {
        let warm = local - self.summer * 60;
        if self.changes() && self.minutes(warm) == self.summer { warm } else { local - self.standard * 60 }
    }
}
