//! Плиты поверх окна: список, анкета, вопрос, «оставить так?».
//!
//! Пока плита открыта, всё под ней закрыто. Esc или нажатие мимо убирает её, Enter — главная кнопка.
use crate::{
    chord::Chord,
    facts::{Facts, dotted},
    options::plain,
    page::{Act, Chip, Dialog, Files, LINE, Wrapped, button, shown},
    places::{disk_icon, disk_title, shelf_name},
    tabs,
    trial::Change,
    work::Job,
};
use os::{
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    icons::{self, Icon},
    screen::*,
    time::Date,
    ui::{Canvas, Field, Line},
    words::Words,
};

/// Поле анкеты.
pub struct Entry {
    pub label: &'static str,
    pub line: Line,
    pub secret: bool,
}
impl Entry {
    fn new(label: &'static str, text: &str) -> Entry {
        Entry { label, line: Line::new(text), secret: false }
    }
    fn secret(label: &'static str) -> Entry {
        Entry { label, line: Line { secret: true, ..Line::default() }, secret: true }
    }
}
/// Строка списка.
pub struct Choice {
    pub icon: Icon,
    pub text: String,
    pub note: String,
    pub act: Act,
}
/// Поиск места в справочнике из интернета. Такой список наполняет не программа, а ответ на набранное: человек печатает
/// название, останавливается — и окно спрашивает службу погоды, какие места так называются.
#[derive(Default)]
pub struct Places {
    /// Что набрано сейчас и с какого времени, мкс: спрашиваем, когда набирать перестали, а не на каждую букву.
    pub typed: String,
    pub since: u64,
    /// О чём спросили в последний раз.
    pub asked: String,
    /// Справочник не ответил.
    pub trouble: bool,
}
pub enum Over {
    /// Список с поиском: печатают — остаётся подходящее.
    List {
        title: String,
        /// О каком деле он: пришла папка — список пополнится.
        files: Option<(Files, String)>,
        query: String,
        all: Vec<Choice>,
        top: usize,
        /// Выбранная строка: какая по счёту из подходящих.
        cursor: usize,
        /// Ещё читается.
        wait: bool,
        /// Кнопка внизу: «выбрать эту папку».
        button: Option<Act>,
        /// Это поиск места для погоды: строки — ответ справочника, а не отбор из готового списка.
        places: Option<Places>,
    },
    Form {
        what: Dialog,
        title: String,
        about: String,
        fields: Vec<Entry>,
        now: usize,
        /// Почему не вышло.
        trouble: Option<&'static str>,
        wait: bool,
    },
    Ask {
        title: String,
        about: String,
        yes: &'static str,
        act: Act,
        /// Дело у ответа «Нет»: тогда кнопок три, и ничего не менять — это «Отмена». `None` — «Нет» просто закрывает вопрос.
        no: Option<Act>,
        danger: bool,
    },
    /// Рискованная перемена сделана; `back` — вернуть прежнее, когда выйдет срок.
    Keep {
        until: u64,
        back: Vec<Change>,
    },
    Say {
        title: String,
        about: String,
        trouble: bool,
    },
    /// Ждём, пока человек нажмёт своё сочетание клавиш.
    Catch {
        /// Что держат сейчас и что из этого выходит.
        down: Vec<u8>,
        chord: Chord,
        trouble: bool,
    },
}

/// Столько строк списка видно сразу.
pub const ROWS: usize = 9;
const PITCH: i32 = 38;
/// Ширина пояснения на плите.
const TEXT: i32 = 452;

/// Чем сейчас печатают: язык ввода большими буквами и что включено у клавиатуры (`INPUT_LIGHT_…`). Обновляет окно — когда
/// открывает анкету и на каждую клавишу, пока она открыта; читает рисунок анкеты с паролем.
pub static TYPING: os::Mutex<(String, u32)> = os::Mutex::new((String::new(), 0));

/// Спросить службу ввода, чем сейчас печатают, и запомнить в `TYPING`.
pub fn look_at_keyboard() {
    let Ok(input) = os::input::Devices::open() else { return };
    let language = input.mark().unwrap_or_default().to_uppercase();
    let locks = input.locks().map_or(0, |(_, on)| on);
    *TYPING.lock() = (language, locks);
}

impl Over {
    /// Открыть плиту.
    pub fn open(what: Dialog, words: &Words, facts: &Facts) -> Over {
        let form = |what: Dialog, title: &str, fields: Vec<Entry>| Over::Form {
            title: title.into(),
            about: words
                .maybe(match &what {
                    Dialog::Join(_) => "form.join?",
                    Dialog::Hidden => "form.hidden?",
                    Dialog::Share(_) => "form.share?",
                    Dialog::Address => "form.address?",
                    Dialog::Time => "form.time?",
                    Dialog::Server => "form.server?",
                    _ => "",
                })
                .unwrap_or("")
                .into(),
            what,
            fields,
            now: 0,
            trouble: None,
            wait: false,
        };
        let list = |title: &'static str, all: Vec<Choice>| Over::List {
            title: words.say(title).into(),
            files: None,
            query: String::new(),
            all,
            top: 0,
            cursor: 0,
            wait: false,
            button: None,
            places: None,
        };
        match what {
            Dialog::Place => {
                let mut over = list("weather.place", Vec::new());
                if let Over::List { places, .. } = &mut over {
                    *places = Some(Places::default());
                }
                over
            }
            Dialog::City => list(
                "zone.city",
                facts
                    .cities
                    .iter()
                    .map(|city| Choice {
                        icon: &icons::CLOCK,
                        text: city.name.clone(),
                        note: tabs::zone_text(city.zone),
                        act: Act::Set("clock.zone", Some(city.name.clone())),
                    })
                    .collect(),
            ),
            Dialog::Languages => {
                let marks: Vec<_> = facts.layouts.iter().filter(|layout| layout.place > 0).map(|layout| layout.mark.clone()).collect();
                let now = Some(facts.get("input.languages")).filter(|now| !now.is_empty()).map_or_else(|| marks.join(" "), String::from);
                let rest = facts.layouts.iter().filter(|layout| layout.place == 0);
                list(
                    "lang.add",
                    rest.map(|layout| Choice {
                        icon: &icons::GLOBE,
                        text: layout.name.clone(),
                        note: layout.mark.to_uppercase(),
                        act: Act::Set("input.languages", Some(format!("{now} {}", layout.mark).trim().into())),
                    })
                    .collect(),
                )
            }
            Dialog::Files(purpose, path) => Over::List {
                title: words.say(purpose_title(purpose)).into(),
                button: matches!(purpose, Files::Desk | Files::Save)
                    .then(|| Act::Do(Job::Chosen(purpose, path.clone())))
                    .filter(|_| path != "/" || purpose == Files::Desk),
                files: Some((purpose, path)),
                query: String::new(),
                all: Vec::new(),
                top: 0,
                cursor: 0,
                wait: true,
                places: None,
            },
            Dialog::Join(name) => form(Dialog::Join(name.clone()), &name, vec![Entry::secret("wifi.password")]),
            Dialog::Hidden => form(Dialog::Hidden, words.say("wifi.hidden"), vec![Entry::new("wifi.name", ""), Entry::secret("wifi.password")]),
            Dialog::Share(which) => {
                let user = facts.get(["smb.user", "ftp.user"][which]);
                form(Dialog::Share(which), words.say(["share.smb", "share.ftp"][which]), vec![Entry::new("share.user", user), Entry::secret("share.password")])
            }
            Dialog::Address => {
                // Подставлено то, что сеть выдала сама: поправить нужно, как правило, одно число.
                let link = tabs::main_link(&facts.links).copied().unwrap_or_default();
                let mask = u32::from_be_bytes(link.mask).count_ones();
                let all = vec![
                    Entry::new("net.address.field", &format!("{}/{}", dotted(link.address), if mask == 0 { 24 } else { mask })),
                    Entry::new("net.router", &dotted(link.gateway)),
                    Entry::new("net.dns", &dotted(link.dns)),
                ];
                form(Dialog::Address, words.say("net.hand"), all)
            }
            Dialog::Time => {
                let now = facts.now.map(|now| Date::of(now.seconds.wrapping_add_signed(now.zone)));
                let (time, date) = now.map_or((String::from("12:00"), String::from("01.01.2027")), |now| {
                    (format!("{:02}:{:02}", now.hour, now.minute), format!("{:02}.{:02}.{}", now.day, now.month, now.year))
                });
                form(Dialog::Time, words.say("time.hand"), vec![Entry::new("time.field", &time), Entry::new("date.field", &date)])
            }
            Dialog::Server => form(Dialog::Server, words.say("server.own"), vec![Entry::new("server.field", facts.get("nettime.server"))]),
            Dialog::Certificate(certificate, name, center) => {
                let about = [&*name, words.say(if center { "cert.center" } else { "cert.leaf" })].join("\n");
                let what = Dialog::Certificate(certificate, name, center);
                let mut form = form(what, words.say("ask.certificate"), vec![Entry::new("server.field", "")]);
                if let Over::Form { about: place, .. } = &mut form {
                    *place = about;
                }
                form
            }
            Dialog::Keys => Over::Catch { down: Vec::new(), chord: Chord::default(), trouble: false },
            // Спросить имя сервера, чей сертификат показать: это анкета, а не вопрос.
            Dialog::Ask("cert.meet", ..) => {
                let mut form =
                    form(Dialog::Ask("cert.meet", String::new(), Job::Meet(String::new())), words.say("cert.server"), vec![Entry::new("server.field", "")]);
                if let Over::Form { about, .. } = &mut form {
                    *about = words.say("cert.meet?").into();
                }
                form
            }
            // «Да» и «Нет» — два способа переехать; оставить всё как есть — «Отмена».
            Dialog::Cache(disk) => Over::Ask {
                title: words.say("ask.cache").into(),
                about: words.say("ask.cache?").into(),
                yes: "yes",
                act: Act::Do(Job::CacheHome(disk.clone(), true)),
                no: Some(Act::Do(Job::CacheHome(disk, false))),
                danger: false,
            },
            Dialog::Ask(key, about, job) => Over::Ask {
                title: words.say(key).into(),
                about: [about.as_str(), words.maybe(&(String::from(key) + "?")).unwrap_or("")]
                    .iter()
                    .filter(|part| !part.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join("\n"),
                yes: "yes",
                act: Act::Do(job),
                no: None,
                danger: true,
            },
        }
    }
    /// Что подходит под набранное: номера строк списка.
    pub fn matching(&self) -> Vec<usize> {
        let Over::List { all, query, places, .. } = self else { return Vec::new() };
        if places.is_some() {
            return (0..all.len()).collect(); // что подходит, уже решил справочник
        }
        let wanted = plain(query);
        (0..all.len()).filter(|number| plain(&all[*number].text).contains(&wanted)).collect()
    }
    /// Главная кнопка.
    pub fn yes(&self) -> Option<Act> {
        match self {
            // Набрали другое место, а в списке ещё ответ на прежнее: выбирать пока не из чего.
            Over::List { places: Some(places), query, .. } if places.asked != query.trim() => None,
            Over::List { all, cursor, .. } => self.matching().get(*cursor).map(|number| all[*number].act.clone()),
            Over::Form { wait: false, .. } => Some(Act::Yes),
            Over::Ask { act, .. } => Some(act.clone()),
            Over::Keep { .. } => Some(Act::Yes),
            Over::Say { .. } => Some(Act::No),
            _ => None,
        }
    }

    /// Место плиты в окне.
    pub fn place(&self, screen: &Screen, words: &Words, wrapped: &mut Wrapped, size: (i32, i32)) -> Rect {
        let mut high = |text: &str| wrapped.lines(screen, BODY, text, TEXT).len() as i32 * LINE;
        let (w, h) = match self {
            Over::List { button, .. } => (560, 124 + self.rows(size) as i32 * PITCH + if button.is_some() { 48 } else { 0 }),
            // У анкеты с паролем над кнопками ещё строка: язык ввода, Caps Lock, Num Lock.
            Over::Form { about, fields, .. } => {
                (500, 84 + high(about) + fields.len() as i32 * 74 + 34 + 62 + if fields.iter().any(|entry| entry.secret) { 26 } else { 0 })
            }
            Over::Ask { about, .. } | Over::Say { about, .. } => (500, 78 + high(about) + 78),
            Over::Keep { .. } => (500, 78 + high(words.say("keep?")) + 128),
            Over::Catch { .. } => (500, 78 + high(words.say("keys.catch?")) + 84 + 2 * LINE + 78),
        };
        Rect::new((size.0 - w) / 2, (size.1 - h) / 2, w, h)
    }
    /// Сколько строк списка видно сразу: в низком окне меньше.
    pub fn rows(&self, size: (i32, i32)) -> usize {
        ((size.1 - 124 - 48 - 24) / PITCH).clamp(3, ROWS as i32) as usize
    }
    /// Нарисовать то, что на плите: тень и саму плиту рисует окно — один раз, а не на каждую букву.
    pub fn draw(&self, c: &mut Canvas<Act>, wrapped: &mut Wrapped, plate: Rect, size: (i32, i32)) {
        c.steps.round(plate.inside(1), c.look.pop, 15);
        match self {
            Over::List { title, query, all, top, cursor, wait, button: main, places, .. } => {
                let rows = self.rows(size);
                c.heading(Rect::new(plate.x + 24, plate.y + 12, plate.w - 48, 40), title, c.look.ink);
                let field = Rect::new(plate.x + 20, plate.y + 60, plate.w - 40, 42);
                self.query(c, field, query);
                let found = self.matching();
                if found.is_empty() {
                    // В окне «Место» пустой список значит разное: ещё не набрали, ищем, справочник молчит или такого места нет.
                    let text = c.say(match places {
                        Some(_) if *wait => "place.seeking",
                        Some(places) if places.trouble => "place.silent",
                        Some(places) if places.asked.chars().count() < 2 || places.asked != query.trim() => "place.hint",
                        _ if *wait => "reading",
                        _ => "search.none",
                    });
                    for (number, line) in wrapped.lines(c.screen, BODY, text, TEXT).iter().enumerate() {
                        c.center(BODY, Rect::new(plate.x, field.bottom() + 24 + number as i32 * LINE, plate.w, LINE), line, c.look.dim);
                    }
                }
                for (place, number) in found.iter().skip(*top).take(rows).enumerate() {
                    let choice = &all[*number];
                    // Строки вровень с полем поиска, полоса прокрутки — в поле справа от них.
                    let row = Rect::new(field.x, field.bottom() + 12 + place as i32 * PITCH, field.w, PITCH - 3);
                    c.zone(row, choice.act.clone());
                    let hot = top + place == *cursor;
                    if hot {
                        c.steps.round(row, c.look.accent, 8);
                    }
                    let deep = hot.then_some(c.look.deep);
                    c.icon(choice.icon, row.x + 10, row.y + 6, 22, deep);
                    let note = c.right(BODY, row.right() - 12, row.y, row.h, &choice.note, deep.unwrap_or(c.look.dim));
                    c.short(LABEL, Rect::new(row.x + 44, row.y, note - row.x - 56, row.h), &choice.text, deep.unwrap_or(c.look.ink));
                }
                if found.len() > rows {
                    let track = Rect::new(plate.right() - 12, field.bottom() + 14, 4, rows as i32 * PITCH - 6);
                    c.steps.round(track, c.look.field, 2);
                    let count = found.len() as i32;
                    c.steps.round(Rect::new(track.x, track.y + track.h * *top as i32 / count, 4, track.h * rows as i32 / count), c.look.muted, 2);
                }
                if let Some(act) = main {
                    button(c, Rect::new(plate.x + 20, plate.bottom() - 56, 260, 40), &Chip::strong(c.words.say("this.folder"), act.clone()));
                }
            }
            Over::Form { title, about, fields, now, trouble, wait, .. } => {
                let lines = wrapped.lines(c.screen, BODY, about, TEXT);
                c.heading(Rect::new(plate.x + 24, plate.y + 14, plate.w - 48, 40), title, c.look.ink);
                let mut y = plate.y + 62;
                for line in &lines {
                    c.text(BODY, plate.x + 24, y, LINE, line, c.look.dim);
                    y += LINE;
                }
                y += 6;
                for (number, entry) in fields.iter().enumerate() {
                    c.text(BODY, plate.x + 24, y, 24, c.words.say(entry.label), c.look.soft);
                    let field = Rect::new(plate.x + 20, y + 26, plate.w - 40, 40);
                    c.zone(field, Act::Field(number));
                    shown(&entry.line, entry.secret).draw(c, field, number == *now && !*wait);
                    y += 74;
                }
                let (text, ink) = if *wait { (c.say("wait"), c.look.yellow) } else { (trouble.map_or("", |key| c.words.say(key)), c.look.red) };
                c.short(BODY, Rect::new(plate.x + 24, y, plate.w - 48, 26), text, ink);
                // Пароль скрыт точками, поэтому над кнопками написано, чем он сейчас набирается (решение пользователя 27.12.2026).
                // Включённый Caps Lock — жёлтым: это самая частая причина «пароль не подошёл».
                if fields.iter().any(|entry| entry.secret) {
                    let (language, locks) = TYPING.lock().clone();
                    let state = |light: u32| c.words.say(if locks & light != 0 { "lock.on" } else { "lock.off" });
                    let caps = locks & INPUT_LIGHT_CAPS != 0;
                    let parts = [
                        (format!("{} {language}", c.words.say("form.language")), c.look.dim),
                        (format!("Caps Lock: {}", state(INPUT_LIGHT_CAPS)), if caps { c.look.yellow } else { c.look.dim }),
                        (format!("Num Lock: {}", state(INPUT_LIGHT_NUM)), c.look.dim),
                    ];
                    let mut x = plate.x + 24;
                    for (text, ink) in &parts {
                        c.text(SMALL, x, plate.bottom() - 96, 22, text, *ink);
                        x += c.screen.width(SMALL, text) + 18;
                    }
                }
                if !*wait {
                    self.pair(c, plate, "ok", Act::Yes, "cancel", Act::No, false);
                }
            }
            Over::Ask { title, about, yes, act, no, danger } => {
                let lines = wrapped.lines(c.screen, BODY, about, TEXT);
                self.words(c, plate, title, &lines, if *danger { &icons::WARNING } else { &icons::INFO });
                match no {
                    None => self.pair(c, plate, yes, act.clone(), "no", Act::No, *danger),
                    // «Нет» здесь — тоже дело, поэтому оставить всё как есть — третья кнопка (решение пользователя 29.12.2026).
                    Some(no) => {
                        let (yes, no) = (Chip::strong(c.words.say(yes), act.clone()), Chip::new(c.words.say("no"), no.clone()));
                        answers(c, plate, (plate.w - 48 - 20) / 3, &[yes, no, Chip::new(c.words.say("cancel"), Act::No)]);
                    }
                }
            }
            Over::Keep { until, .. } => {
                let left = until.saturating_sub(os::clock_us()).div_ceil(1_000_000);
                let lines = wrapped.lines(c.screen, BODY, c.words.say("keep?"), TEXT);
                self.words(c, plate, c.words.say("keep"), &lines, &icons::INFO);
                let text = format!("{} {left} {}", c.words.say("keep.left"), c.words.say("seconds"));
                c.text(LABEL, plate.x + 24, plate.bottom() - 116, 24, &text, c.look.yellow);
                let bar = Rect::new(plate.x + 24, plate.bottom() - 86, plate.w - 48, 5);
                c.steps.round(bar, c.look.edge, 2);
                c.steps.round(Rect { w: bar.w * left as i32 / 15, ..bar }, c.look.yellow, 2);
                self.pair(c, plate, "keep.yes", Act::Yes, "keep.no", Act::No, false);
            }
            Over::Catch { chord, trouble, .. } => {
                let lines = wrapped.lines(c.screen, BODY, c.words.say("keys.catch?"), TEXT);
                self.words(c, plate, c.words.say("keys.catch"), &lines, &icons::KEYBOARD);
                let field = Rect::new(plate.x + 24, plate.y + 78 + lines.len() as i32 * LINE, plate.w - 48, 64);
                c.steps.round(field, c.look.field, 10);
                c.steps.border(field, c.look.accent, 10);
                let words = c.words;
                let (text, ink) = match chord.name(|key| words.say(key)) {
                    name if name.is_empty() => (words.say("keys.wait").into(), c.look.muted),
                    name => (name, c.look.ink),
                };
                c.center(TITLE, field.inside(8), &text, ink);
                if *trouble {
                    for (number, line) in wrapped.lines(c.screen, BODY, words.say("keys.bad"), TEXT).iter().enumerate() {
                        c.text(BODY, field.x, field.bottom() + 8 + number as i32 * LINE, LINE, line, c.look.yellow);
                    }
                }
                button(c, Rect::new(plate.right() - 174, plate.bottom() - 62, 150, 38), &Chip::new(words.say("cancel"), Act::No));
            }
            Over::Say { title, about, trouble } => {
                let lines = wrapped.lines(c.screen, BODY, about, TEXT);
                self.words(c, plate, title, &lines, if *trouble { &icons::WARNING } else { &icons::TICK });
                button(c, Rect::new(plate.right() - 174, plate.bottom() - 62, 150, 38), &Chip::strong(c.words.say("ok"), Act::No));
            }
        }
    }
    fn words(&self, c: &mut Canvas<Act>, plate: Rect, title: &str, lines: &[String], icon: Icon) {
        c.icon(icon, plate.x + 24, plate.y + 22, 26, None);
        c.heading(Rect::new(plate.x + 62, plate.y + 14, plate.w - 84, 40), title, c.look.ink);
        for (number, line) in lines.iter().enumerate() {
            c.text(BODY, plate.x + 24, plate.y + 66 + number as i32 * LINE, LINE, line, c.look.soft);
        }
    }
    fn pair(&self, c: &mut Canvas<Act>, plate: Rect, yes: &str, act: Act, no: &str, other: Act, danger: bool) {
        let chip = if danger { Chip::danger(c.words.say(yes), act) } else { Chip::strong(c.words.say(yes), act) };
        answers(c, plate, 150, &[chip, Chip::new(c.words.say(no), other)]);
    }
    fn query(&self, c: &mut Canvas<Act>, field: Rect, query: &str) {
        search_field(c, field, query, true);
    }
}
/// Ряд ответов внизу плиты, прижат вправо. Порядок — как читают, слева направо: сначала главный ответ, последним отказ (решение
/// пользователя 29.12.2026). Так же стоят кнопки в «Файлах» и в вопросах рабочего стола.
fn answers(c: &mut Canvas<Act>, plate: Rect, wide: i32, chips: &[Chip]) {
    let mut x = plate.right() - 24 + 10 - chips.len() as i32 * (wide + 10);
    for chip in chips {
        button(c, Rect::new(x, plate.bottom() - 62, wide, 38), chip);
        x += wide + 10;
    }
}
/// Координата так, как она лежит в настройке `weather.at`: градусы с двумя знаками после точки — это около километра.
fn degrees(value: i32) -> String {
    let hundredths = (value + if value < 0 { -50 } else { 50 }) / 100;
    format!("{}{}.{:02}", if hundredths < 0 { "-" } else { "" }, hundredths.abs() / 100, hundredths.abs() % 100)
}
/// Строка списка мест. Выбрали — в настройки ложатся координаты, страна и название: название последним, чтобы службы,
/// которые следят за ним, увидели уже всё место целиком.
fn place(name: &str, region: String, country: &str, latitude: i32, longitude: i32) -> Choice {
    let at = format!("{},{}", degrees(latitude), degrees(longitude));
    let country = Some(String::from(country)).filter(|country| !country.is_empty());
    Choice {
        icon: &icons::GLOBE,
        text: name.into(),
        note: region,
        act: Act::Sets(vec![("weather.at", Some(at)), ("weather.country", country), ("weather.place", Some(name.into()))]),
    }
}
/// Ответ справочника — строками списка.
pub fn places(found: &[weather_place]) -> Vec<Choice> {
    let text = os::weather::text;
    found.iter().map(|one| place(&text(&one.name), text(&one.region), &text(&one.country), one.latitude, one.longitude)).collect()
}
/// Набраны не слова, а координаты («46.07, 11.12») — тогда справочник не нужен: это и есть место. Так выбирают то, чего в
/// справочнике нет, и так можно обойтись без сети.
pub fn point(text: &str, words: &Words) -> Option<Choice> {
    let mut parts = text.split([',', ' ', ';']).filter(|part| !part.is_empty()).map(|part| part.parse::<f64>().ok());
    let (Some(Some(latitude)), Some(Some(longitude)), None) = (parts.next(), parts.next(), parts.next()) else { return None };
    if !text.contains('.') || latitude.abs() > 90.0 || longitude.abs() > 180.0 {
        return None; // «12 34» — скорее начало названия или индекс, чем координаты
    }
    let whole = |value: f64| (value * 10000.0 + if value < 0.0 { -0.5 } else { 0.5 }) as i32;
    let name = format!("{}, {}", degrees(whole(latitude)), degrees(whole(longitude)));
    Some(place(&name, words.say("place.point").into(), "", whole(latitude), whole(longitude)))
}
/// Поле поиска: и над вкладками, и в списках.
pub fn search_field(c: &mut Canvas<Act>, field: Rect, query: &str, focus: bool) {
    c.field(Field { search: true, small: true, hint: c.words.say("search"), ..Field::new(field, query, focus) });
}
fn purpose_title(purpose: Files) -> &'static str {
    match purpose {
        Files::Wall => "desk.wall",
        Files::Garden => "desk.garden",
        Files::Desk => "desk.folder",
        Files::Layout => "lang.own",
        Files::Certificate => "cert.add",
        Files::Release => "update.file",
        Files::Save => "settings.save",
        Files::Restore => "settings.restore",
    }
}
/// Строки списка, когда папка прочитана.
pub fn folder(purpose: Files, path: &str, found: Vec<(String, bool)>, words: &Words) -> Vec<Choice> {
    let mut all = Vec::new();
    if path != "/" {
        let up = tabs::near(path);
        all.push(Choice { icon: &icons::PARENT, text: "..".into(), note: words.say("up").into(), act: Act::Dialog(Dialog::Files(purpose, up)) });
    }
    for (name, folder) in found {
        let full = format!("{}/{name}", path.trim_end_matches('/'));
        let text = if path == "/" { disk_title(words, &full, "") } else { shelf_name(words, &full).unwrap_or_else(|| name.clone()) };
        let icon = if path == "/" { disk_icon(&full) } else { icon_of(&name, folder) };
        let act = if folder { Act::Dialog(Dialog::Files(purpose, full)) } else { Act::Do(Job::Chosen(purpose, full)) };
        all.push(Choice { icon, text, note: String::new(), act });
    }
    all
}

/// Анкету заполнили. Ответ — что сделать, или ключ слов о том, что в ней не так.
pub fn filled(what: &Dialog, fields: &[Entry]) -> core::result::Result<Vec<Act>, &'static str> {
    let get = |number: usize| fields[number].line.text.trim();
    Ok(match what {
        // Пробелы в пароле — его часть.
        Dialog::Join(name) if fields[0].line.text.len() >= 8 => vec![Act::Do(Job::Join(name.clone(), fields[0].line.text.clone()))],
        Dialog::Join(_) => return Err("form.short"),
        Dialog::Hidden if get(0).is_empty() => return Err("form.empty"),
        Dialog::Hidden => vec![Act::Do(Job::Join(fields[0].line.text.clone(), fields[1].line.text.clone()))],
        Dialog::Share(_) if get(0).is_empty() || fields[1].line.text.is_empty() => return Err("form.empty"),
        Dialog::Share(which) => vec![Act::Do(Job::Share(*which, get(0).into(), fields[1].line.text.clone()))],
        Dialog::Address => {
            let four = |text: &str| text.split('.').count() == 4 && text.split('.').all(|part| part.parse::<u8>().is_ok());
            let (address, bits) = get(0).split_once('/').ok_or("form.address")?;
            if !four(address) || !bits.parse::<u8>().is_ok_and(|bits| (1..=30).contains(&bits)) || !four(get(1)) || !get(2).split_whitespace().all(four) {
                return Err("form.address");
            }
            // Адрес — последним: по нему служба решает, что пора жить своим умом.
            let set = |key: &str, number| (String::from(key), Some(String::from(get(number))));
            vec![Act::Risks(vec![set("net.wifi.gateway", 1), set("net.wifi.dns", 2), set("net.wifi.address", 0)])]
        }
        Dialog::Time => {
            let numbers = |text: &str, apart: char| text.split(apart).map(|part| part.trim().parse::<u32>().ok()).collect::<Option<Vec<_>>>();
            let (time, date) = (numbers(get(0), ':').ok_or("form.time")?, numbers(get(1), '.').ok_or("form.time")?);
            let ([hour, minute], [day, month, year]) = (&time[..], &date[..]) else { return Err("form.time") };
            let date = Date { year: *year, month: *month, day: *day, hour: *hour, minute: *minute, second: 0 };
            vec![Act::Do(Job::Clock(date.seconds().ok_or("form.time")?))]
        }
        Dialog::Server if get(0).is_empty() => return Err("form.empty"),
        Dialog::Server => vec![Act::Set("nettime.server", Some(get(0).into()))],
        Dialog::Certificate(_, _, false) if get(0).is_empty() => return Err("form.empty"),
        Dialog::Certificate(certificate, ..) => vec![Act::Do(Job::Trust(get(0).into(), certificate.clone()))],
        Dialog::Ask(..) if get(0).is_empty() => return Err("form.empty"),
        Dialog::Ask(..) => vec![Act::Do(Job::Meet(get(0).into()))],
        _ => Vec::new(),
    })
}
/// Причина, по которой сеть не пустила.
pub fn wifi_why(why: u32) -> &'static str {
    match why {
        WIFI_WHY_PASSWORD => "wifi.why.password",
        WIFI_WHY_ABSENT => "wifi.why.absent",
        WIFI_WHY_SECURITY => "wifi.why.security",
        _ => "wifi.why.other",
    }
}
/// Вопрос Bluetooth: что показать и что ответить. `None` — не о чем.
pub fn air_question(state: &bluetooth_state, words: &Words) -> Option<Over> {
    let code = format!("{:06}", state.code);
    let ask = |key: &'static str, yes: &'static str, about: String| Over::Ask {
        title: words.say(key).into(),
        about,
        yes,
        act: Act::Do(Job::AirAnswer(true, 0)),
        no: Some(Act::Do(Job::AirAnswer(false, 0))),
        danger: false,
    };
    match u32::from(state.question) {
        BLUETOOTH_SHOW => Some(Over::Say { title: code, about: words.say("air.ask.show").into(), trouble: false }),
        BLUETOOTH_CONFIRM => Some(ask("air.ask.same", "yes", code)),
        BLUETOOTH_ALLOW => Some(ask("air.ask.allow", "yes", words.say("air.ask.allow?").into())),
        BLUETOOTH_ENTER => Some(Over::Form {
            what: Dialog::Ask("air.code", String::new(), Job::AirAnswer(true, 0)),
            title: words.say("air.ask.enter").into(),
            about: String::new(),
            fields: vec![Entry::new("air.code", "")],
            now: 0,
            trouble: None,
            wait: false,
        }),
        _ => None,
    }
}
/// Плита не для ожидания: её можно закрыть нажатием мимо.
pub fn light(over: &Over) -> bool {
    !matches!(over, Over::Keep { .. } | Over::Form { wait: true, .. })
}
