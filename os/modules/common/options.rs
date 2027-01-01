//! Что где лежит в «Настройках»: вкладки по порядку и их постоянные строки. По этой таблице ищут и само окно, и «Пуск».
//!
//! Здесь только имена. Имя строки — ключ её названия в `options/*.txt`; под тем же ключом со знаком «?» — пояснение. Строк, которые то есть,
//! то нет (найденные сети, наушники, адрес прокси), в таблице не бывает: по ней открывают окно, и строка должна оказаться на месте.
use os::{
    alloc::{string::String, vec::Vec},
    icons::{self, Icon},
    words::Words,
};

/// Значок службы ОС: приложения, у которого он мог бы быть, у неё нет.
pub fn service_icon(service: &str) -> Icon {
    match service {
        "weather" => &icons::PARTLY,
        "nettime" => &icons::CLOCK,
        "update" => &icons::UPDATE,
        "programs" => &icons::APPS,
        "console" | "netserial" => &icons::CODE,
        "netinput" => &icons::KEYBOARD,
        "smb" | "ftp" => &icons::SHARE,
        _ => &icons::NETWORK,
    }
}
pub struct Tab {
    /// Этим именем вкладку называют другие программы; оно же — конец ключа её названия.
    pub name: &'static str,
    pub title: &'static str,
    pub icon: Icon,
    pub rows: &'static [&'static str],
}
#[rustfmt::skip]
pub static TABS: [Tab; 13] = [
    Tab { name: "desk", title: "tab.desk", icon: &icons::DESKTOP, rows: &[
        "desk.garden", "desk.theme", "desk.wall", "desk.fit", "desk.folder",
        "w.start", "w.groups", "w.windows", "w.language", "w.bluetooth", "w.sound", "w.wifi", "w.clock", "w.weather", "w.playing", "w.title", "w.folder",
    ] },
    Tab { name: "screen", title: "tab.screen", icon: &icons::MONITOR, rows: &["screen.size", "screen.hz", "screen.idle", "light", "screen.hints"] },
    Tab { name: "sound", title: "tab.sound", icon: &icons::SOUND, rows: &["sound.where", "sound.level", "sound.mute", "sound.test", "sound.programs"] },
    Tab { name: "language", title: "tab.language", icon: &icons::KEYBOARD, rows: &[
        "lang.system", "lang.input", "lang.keys", "lang.each", "lang.own", "keyboard.delay", "keyboard.rate", "keyboard.num", "keyboard.try",
        "keyboard.list",
    ] },
    Tab { name: "mouse", title: "tab.mouse", icon: &icons::MOUSE, rows: &[
        "mouse.speed", "mouse.accel", "mouse.main", "mouse.double", "mouse.try", "wheel.way", "wheel.lines", "pointer.color", "pointer.size",
        "mouse.list",
    ] },
    Tab { name: "bluetooth", title: "tab.bluetooth", icon: &icons::BLUETOOTH, rows: &["air.on", "air.name", "air.known", "air.search", "air.visible"] },
    Tab { name: "network", title: "tab.network", icon: &icons::WIFI3, rows: &[
        "wifi.on", "wifi.list", "net.way", "net.name", "share.smb", "share.ftp", "access.apps", "access.services", "proxy", "proxy.on",
    ] },
    Tab { name: "time", title: "tab.time", icon: &icons::CLOCK, rows: &[
        "time.now", "zone.city", "zone.summer", "weather.place", "weather.now", "weather.source", "internet.on", "internet.sync", "internet.server", "evoclock.read", "evoclock.write", "time.hours", "time.week",
    ] },
    Tab { name: "disks", title: "tab.disks", icon: &icons::SD, rows: &["disks.all", "evodisk.write", "files.two", "files.hidden", "files.system", "cache", "cache.clean"] },
    Tab { name: "apps", title: "tab.apps", icon: &icons::APPS, rows: &["apps.new", "apps.running", "apps.rights"] },
    Tab { name: "trust", title: "tab.trust", icon: &icons::SHIELD, rows: &["lan.on", "cert.own", "cert.add", "cert.built", "cert.all"] },
    Tab { name: "update", title: "tab.update", icon: &icons::UPDATE, rows: &["update.now", "update.tang", "update.file", "update.last", "update.daily", "update.source"] },
    Tab { name: "about", title: "tab.about", icon: &icons::INFO, rows: &[
        "about.os", "about.memory", "about.flash", "about.heat", "about.time", "settings.save", "settings.restore", "settings.reset", "about.journal", "about.modules",
    ] },
];

/// Вкладка и, если назвали не её саму, строка на ней.
pub fn place(what: &str) -> Option<(usize, Option<&'static str>)> {
    let row = |(tab, all): (usize, &Tab)| all.rows.iter().find(|row| **row == what).map(|row| (tab, Some(*row)));
    TABS.iter().position(|tab| tab.name == what).map(|tab| (tab, None)).or_else(|| TABS.iter().enumerate().find_map(row))
}
/// Слово, каким его ищут: без больших букв, точек над «ё», ударений и чёрточек. «wifi» находит «Wi-Fi», а «темная» — «Тёмная».
pub fn plain(text: &str) -> String {
    let sign = |sign: char| match sign {
        'ё' => 'е',
        'à' | 'á' => 'a',
        'è' | 'é' => 'e',
        'ì' | 'í' => 'i',
        'ò' | 'ó' => 'o',
        'ù' | 'ú' => 'u',
        '’' => '\'',
        sign => sign,
    };
    text.trim().chars().flat_map(char::to_lowercase).filter(|sign| *sign != '-').map(sign).collect()
}
/// Насколько подходит: 0 — название с этого начинается, 1 — слово внутри, 2 — оно только в пояснении. `wanted` — уже после `plain`.
pub fn rank(wanted: &str, title: &str, about: &str) -> Option<u8> {
    let title = plain(title);
    if title.starts_with(wanted) {
        Some(0)
    } else if title.contains(wanted) {
        Some(1)
    } else {
        plain(about).contains(wanted).then_some(2)
    }
}
/// Найти по словам: подходящее лучше — раньше, а из подходящего одинаково раньше вкладки. Строка — номер вкладки и имя: пустое, если это
/// она сама.
pub fn search(query: &str, words: &Words) -> Vec<(u8, usize, &'static str)> {
    let wanted = plain(query);
    let mut found = Vec::new();
    for (number, tab) in TABS.iter().enumerate() {
        let whole = rank(&wanted, words.say(tab.title), "");
        found.extend(whole.map(|rank| (rank, number, "")));
        for row in tab.rows {
            let about = words.maybe(&os::alloc::format!("{row}?")).unwrap_or("");
            // Искали саму вкладку — всё, что на ней лежит, тоже пригодится: в конце.
            found.extend(rank(&wanted, words.say(row), about).or(whole.map(|_| 3)).map(|rank| (rank, number, *row)));
        }
    }
    found.sort_by_key(|(rank, _, row)| (*rank, !row.is_empty()));
    found
}
