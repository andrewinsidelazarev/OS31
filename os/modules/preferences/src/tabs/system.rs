//! Диски, приложения, защита, обновление, сведения о системе.
use crate::{
    facts::{Cache, word},
    page::{Act, Chip, Dialog, Files, Page},
    places::{disk_icon, disk_title},
    work::Job,
};
use os::{
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    icons,
    time::Date,
    words::Words,
};

/// Размер так, как о нём говорят: 3,4 ГБ.
pub fn size(words: &Words, kbytes: u32) -> String {
    words.size(u64::from(kbytes) * 1024)
}

pub fn disks(p: &mut Page) {
    let (words, facts) = (p.words, p.facts);
    p.head("disks.all");
    // Диски библиотеки места не занимают: на них только ссылки.
    for (volume, space) in facts.volumes.iter().filter(|(volume, _)| !volume.shelf) {
        let path = format!("/{}", volume.name);
        let title = disk_title(words, &path, &volume.label);
        let about = match space {
            Some((all, free)) => format!("/{} · {} {} {} {}", volume.name, words.say("disk.free"), size(words, *free), words.say("disk.of"), size(words, *all)),
            // Диска в «Файлах» нет — говорим почему: иначе непонятно, откуда он взялся здесь.
            None if volume.state == FILES_VOLUME_EMPTY => format!("/{} · {}", volume.name, words.say("disk.empty")),
            None if volume.state == FILES_VOLUME_STRANGE => format!("/{} · {}", volume.name, words.say("disk.strange")),
            None => format!("/{}", volume.name),
        };
        p.item(disk_icon(&path), &title, about, Vec::new());
    }
    p.yes("evodisk.write", "evodisk.write", false);

    p.head("files");
    p.choice("files.two", "explorer.two", "no", &[("files.one", "no"), ("files.pair", "yes")]);
    p.yes("files.hidden", "explorer.hidden", false);
    p.yes("files.system", "explorer.system", false);

    p.head("cache");
    let title = |cache: &Cache| {
        let label = facts.volumes.iter().find(|(one, _)| one.name == cache.disk).map_or("", |(one, _)| &one.label);
        disk_title(words, &format!("/{}", cache.disk), label)
    };
    let disks = facts.cache.as_deref().unwrap_or_default();
    let now = disks.iter().find(|one| one.home);
    // Выбирать диск предлагаем, только когда есть из чего.
    if disks.len() > 1 {
        let chip = |one: &Cache| {
            // Копии есть — спросить, брать ли их с собой. Нечего брать — и спрашивать не о чем.
            let ask = !one.home && now.is_some_and(|now| now.count > 0 || now.moving > 0);
            let act = if ask { Act::Dialog(Dialog::Cache(one.disk.clone())) } else { Act::Do(Job::CacheHome(one.disk.clone(), false)) };
            Chip::new(&title(one), act).on(one.home)
        };
        p.chips("cache.where", disks.iter().map(chip).collect());
    }
    // Под объяснением — на каком диске кэш, в какой папке и сколько занимает. Папки ещё может не быть: ОС создаст её вместе с первой копией.
    let home = match now {
        Some(one) => {
            let inside = match one {
                Cache { away: true, .. } => words.say("cache.away").into(),
                Cache { moving: 1.., .. } => format!("{} {}", words.say("cache.moving"), one.moving),
                Cache { count: 0, .. } => words.say("cache.empty").into(),
                _ => format!("{} · {} {}", size(words, one.kbytes), words.say("cache.copies"), one.count),
            };
            format!("{}, {} {}: {inside}", title(one), words.say("cache.folder"), one.folder)
        }
        None if facts.cache.is_none() => "…".into(),
        None => words.say("cache.nowhere").into(),
    };
    let busy = facts.busy.contains(&"cache");
    let row = p.chips("cache.clean", vec![Chip::new(words.say(if busy { "cache.busy" } else { "cache.do" }), Act::Do(Job::CleanCache))]);
    row.about = format!("{}\n{home}", row.about);
}

pub fn apps(p: &mut Page) {
    let (words, facts) = (p.words, p.facts);
    p.choice("apps.new", "shell.newapps", "ask", &[("apps.ask", "ask"), ("apps.add", "add"), ("apps.skip", "no")]);
    p.head("apps.running");
    for one in &facts.running {
        let about = format!("{} · {} {}", size(words, one.kbytes), one.seconds / 60, words.say("minutes"));
        let stop = Chip::danger(words.say("stop"), Act::Dialog(Dialog::Ask("ask.stop", one.name.clone(), Job::Stop(one.number))));
        p.item(one.icon, &one.name, about, vec![stop]);
    }
    if facts.running.is_empty() {
        p.rows.last_mut().unwrap().about = words.say("apps.none").into();
    }
    p.head("apps.rights");
    // Разрешение служба помнит для каждой версии программы отдельно, а человек думает о программе целиком: строка у неё одна, и «Отозвать» — о всех.
    let mut programs: Vec<(String, Vec<String>, Vec<[u8; 32]>)> = Vec::new();
    for one in &facts.consents {
        let name = word(&one.name);
        let at = programs.iter().position(|known| known.0 == name).unwrap_or_else(|| {
            programs.push((name, Vec::new(), Vec::new()));
            programs.len() - 1
        });
        let (_, rights, marks) = &mut programs[at];
        for right in word(&one.rights).split_whitespace() {
            let right = String::from(words.maybe(&format!("right.{right}")).unwrap_or(right));
            if !rights.contains(&right) {
                rights.push(right);
            }
        }
        marks.push(one.mark);
    }
    for (name, rights, marks) in programs {
        let revoke = Chip::danger(words.say("revoke"), Act::Dialog(Dialog::Ask("ask.revoke", name.clone(), Job::Revoke(marks))));
        p.item(&icons::LOCK, &name, rights.join(", "), vec![revoke]);
    }
    if facts.consents.is_empty() {
        p.rows.last_mut().unwrap().about = words.say("rights.none").into();
    }
}

/// Кому выдан: первая и самая понятная часть длинного имени.
fn whose(certificate: &tls_certificate) -> String {
    let name = word(&certificate.name);
    let part = |start: &str| name.split(',').map(str::trim).find_map(|part| part.strip_prefix(start)).map(String::from);
    part("CN=").or_else(|| part("O=")).unwrap_or(name)
}
fn until(words: &Words, seconds: u32) -> String {
    let date = Date::of(seconds);
    if seconds == u32::MAX { words.say("cert.forever").into() } else { format!("{} {:02}.{:02}.{}", words.say("cert.until"), date.day, date.month, date.year) }
}

pub fn trust(p: &mut Page) {
    let (words, facts) = (p.words, p.facts);
    p.head("lan");
    match &facts.lan {
        None => p.note("lan.absent", words.say("lan.absent?").into()).trouble = true,
        Some((on, code)) => {
            p.switch("lan.on", *on, Act::Do(Job::Lan(if *on { UPDATE_LAN_OFF } else { UPDATE_LAN_ON })));
            if *on {
                let open = facts.busy.contains(&"code");
                let code: Vec<_> = code.as_bytes().chunks(4).map(|part| String::from_utf8_lossy(part).into_owned()).collect();
                let row = p.chips(
                    "lan.code",
                    vec![
                        Chip::new(words.say(if open { "code.hide" } else { "code.show" }), Act::Unfold("code")),
                        Chip::danger(words.say("code.new"), Act::Dialog(Dialog::Ask("ask.code", String::new(), Job::Lan(UPDATE_LAN_NEW)))),
                    ],
                );
                if open {
                    row.about = code.join("-");
                }
            }
        }
    }

    p.head("cert.own");
    let is = |one: &tls_certificate, flag: u32| one.flags & flag != 0;
    for one in facts.certificates.iter().filter(|one| is(one, TLS_OWN)) {
        let host = word(&one.host);
        let about = if host.is_empty() { until(words, one.until) } else { format!("{} {host} · {}", words.say("cert.for"), until(words, one.until)) };
        let forget = Chip::danger(words.say("forget"), Act::Dialog(Dialog::Ask("ask.cert", whose(one), Job::Distrust(one.print, host))));
        p.item(&icons::LOCK, &whose(one), about, vec![forget]);
    }
    let busy = facts.busy.contains(&"meet");
    p.chips(
        "cert.add",
        vec![
            Chip::new(words.say("file"), Act::Dialog(Dialog::Files(Files::Certificate, "/".into()))),
            Chip::new(
                words.say(if busy { "sync.busy" } else { "cert.server" }),
                Act::Dialog(Dialog::Ask("cert.meet", String::new(), Job::Meet(String::new()))),
            ),
        ],
    );

    p.head("cert.built");
    let built = || facts.certificates.iter().filter(|one| !is(one, TLS_OWN));
    let off = built().filter(|one| is(one, TLS_OFF)).count();
    let open = facts.busy.contains(&"certificates");
    let mut chips = vec![Chip::new(words.say(if open { "fold" } else { "unfold" }), Act::Unfold("certificates"))];
    if off > 0 {
        chips.push(Chip::new(words.say("cert.back"), Act::Do(Job::Restore(None))));
    }
    p.chips("cert.all", chips).about = format!("{} {} · {} {off}", words.say("cert.count"), built().count(), words.say("cert.off"));
    if open {
        for one in built() {
            let off = is(one, TLS_OFF);
            let act = if off { Act::Do(Job::Restore(Some(one.print))) } else { Act::Do(Job::Distrust(one.print, String::new())) };
            p.item(&icons::LOCK, &whose(one), until(words, one.until), vec![Chip::new(words.say(if off { "cert.no" } else { "cert.yes" }), act).on(!off)]);
        }
    }
}

/// Что идёт с обновлением, словами.
fn progress(p: &Page, state: &update_state) -> Option<String> {
    Some(match state.phase {
        UPDATE_ASKING => p.say("update.asking").into(),
        UPDATE_LOADING => {
            format!("{} {} {} {}", p.say("update.loading"), size(p.words, state.done / 1024), p.say("disk.of"), size(p.words, state.total / 1024))
        }
        UPDATE_CHECKING => p.say("update.checking").into(),
        UPDATE_CORE => p.say("update.core").into(),
        UPDATE_RESTARTING => p.say("update.restarting").into(),
        UPDATE_TRIAL => p.say("update.trial").into(),
        _ => return None,
    })
}

pub fn update(p: &mut Page) {
    let (words, facts) = (p.words, p.facts);
    let Some(state) = &facts.update else {
        p.note("update.absent", words.say("update.absent?").into()).trouble = true;
        return;
    };
    let busy = facts.busy.contains(&"check");
    let version = format!("{} · {} {:08X}", word(&state.version), words.say("update.build"), state.build);
    let going = progress(p, state);
    let free = going.is_none();
    let chips = if free { vec![Chip::new(words.say(if busy { "sync.busy" } else { "update.check" }), Act::Do(Job::Check))] } else { Vec::new() };
    let row = p.chips("update.now", chips);
    // Поставить не вышло — сказать почему. Если же только спрашивали сервер, об ответе уже сказано отдельно.
    let failed = free && state.status != 0 && state.placed != 0;
    let failure = failed.then(|| format!("{} {}", words.say("update.broken"), word(&state.text)));
    row.about = going.or(failure).map_or(version.clone(), |more| format!("{version}\n{more}"));
    row.trouble = failed;
    if let Some((fresh, version, build, notes)) = &facts.offer {
        // Служба говорит только «новее» или «не новее». А «не новее» — это три разных случая, и человеку надо сказать, какой:
        // та же самая сборка, та же версия, но собранная иначе, или версия старее нашей.
        let numbers = |version: &str| -> Vec<u32> { version.split('.').map(|part| part.parse().unwrap_or(0)).collect() };
        let (theirs, ours) = (numbers(version), numbers(&word(&state.version)));
        let text = words.say(match () {
            () if *fresh => "update.fresh",
            () if theirs < ours => "update.older",
            () if theirs == ours && *build != state.build => "update.rebuilt",
            () => "update.same",
        });
        let install = Chip::new(words.say("update.install"), Act::Dialog(Dialog::Ask("ask.install", version.clone(), Job::Install(*build))));
        // Назад версию не ставят (решение пользователя 28.12.2026): у выпуска старее нашего кнопки нет. Ту же — переставить можно.
        let may = free && (*fresh || theirs >= ours);
        p.chips("update.offer", if may { vec![install] } else { Vec::new() }).about =
            format!("{version} · {text}{}{notes}", if notes.is_empty() { "" } else { "\n" });
    }
    if facts.tang != UPDATE_TANG_UNKNOWN {
        let same = facts.tang == UPDATE_TANG_SAME;
        let write = Chip::new(words.say("tang.write"), Act::Dialog(Dialog::Ask("ask.tang", String::new(), Job::Tang)));
        p.chips("update.tang", if free && !same { vec![write] } else { Vec::new() }).about = words.say(if same { "tang.same" } else { "tang.other" }).into();
    }
    if free {
        p.chips("update.file", vec![Chip::new(words.say("file"), Act::Dialog(Dialog::Files(Files::Release, "/".into())))]);
        if state.other_state == SLOTS_GOOD {
            let other = format!("{} · {} {:08X}", word(&state.other_version), words.say("update.build"), state.other_build);
            let back = Chip::new(words.say("update.return"), Act::Dialog(Dialog::Ask("ask.back", other.clone(), Job::Back)));
            p.chips("update.back", vec![back]).about = other;
        }
    }
    let last = word(&state.last_version);
    let (text, trouble) = match state.last {
        UPDATE_KEPT => (format!("{last}: {}", words.say("last.kept")), false),
        UPDATE_RETURNED => (format!("{last}: {} {}", words.say("last.returned"), word(&state.last_text)), true),
        UPDATE_STOPPED => (format!("{last}: {} {}", words.say("last.stopped"), word(&state.last_text)), true),
        _ => (words.say("last.never").into(), false),
    };
    p.note("update.last", text).trouble = trouble;
    p.yes("update.daily", "update.daily", true);
    p.field("update.source", "update.source", words.say("source.usual"));
}

/// Сколько времени прошло: дни, часы и минуты.
fn span(words: &Words, seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60);
    let mut text = String::new();
    for (number, key) in [(days, "days"), (hours, "hours"), (minutes, "minutes")] {
        if number > 0 || (key == "minutes" && text.is_empty()) {
            text += &format!("{}{number} {}", if text.is_empty() { "" } else { " " }, words.say(key));
        }
    }
    text
}

pub fn about(p: &mut Page) {
    let (words, facts) = (p.words, p.facts);
    let version =
        facts.update.as_ref().map_or(String::new(), |state| format!("{} · {} {:08X}\n", word(&state.version), words.say("update.build"), state.build));
    p.note("about.os", version + words.say("about.board"));
    let part = |key: &str, free: u32, all: u32| {
        format!("{} {} {} {} {}", words.say(key), words.say("disk.free"), size(words, free), words.say("disk.of"), size(words, all))
    };
    // Сведения о памяти приходят чуть позже, чем открывается страница. Строки стоят на своих местах сразу, с многоточиями: иначе
    // всё, что ниже, прыгнуло бы вниз прямо под указателем мыши.
    const WAIT: &str = "…\n…";
    // Память платы делится на две части, и показаны обе, чтобы в сумме выходила вся (решение пользователя 27.12.2026: одно
    // число «из 24 МБ» при 32 МБ на плате непонятно). Первую часть ядро отдаёт программам и модулям ОС, страницами.
    // Вторую — остаток микросхемы памяти и встроенную память контроллера — держит себе: драйверы, Wi-Fi, буферы.
    let memory = facts.memory.as_ref().map(|memory| {
        const BOARD_KB: u32 = 32 * 1024; // столько памяти у платы; это же число стоит в строке `about.board`
        let page = memory.page_size / 1024;
        let programs = part("about.memory.programs", memory.pages_free * page, memory.pages * page);
        let kernel_free = (memory.kernel_free + memory.kernel_internal_free) / 1024;
        let kernel = part("about.memory.kernel", kernel_free, BOARD_KB.saturating_sub(memory.pages * page).max(kernel_free));
        format!("{programs}\n{kernel}")
    });
    p.note("about.memory", memory.unwrap_or_else(|| WAIT.into()));
    // Flash-память тоже из двух частей. Половину занимает сама ОС — ядро и модули, по две копии: обновление пишется рядом с
    // работающей версией, и при неудаче есть куда вернуться. Вторая половина — диск ОС (`/sys`): настройки, журнал и то, что
    // человек положил туда сам. Свободная flash-память — это свободное место на нём.
    let flash = facts.flash.map(|(all, free)| {
        const FLASH_KB: u32 = 32 * 1024; // столько flash у платы; это же число стоит в строке `about.board`
        let disk = part("about.flash.disk", free, all);
        format!("{disk}\n{} {}", words.say("about.flash.os"), size(words, FLASH_KB.saturating_sub(all)))
    });
    p.note("about.flash", flash.unwrap_or_else(|| WAIT.into()));
    // Температура — тем же знаком и той же шкалой, что у погоды. Не ответил датчик — строки нет; пока ответа не было, её место занято.
    if facts.heat.is_some() || facts.memory.is_none() {
        let heat = facts.heat.map_or(String::from("…"), os::weather::celsius);
        p.note("about.heat", format!("{} {heat}", words.say("about.heat.chip")));
    }
    let restart = Chip::danger(words.say("restart"), Act::Dialog(Dialog::Ask("ask.restart", String::new(), Job::Restart)));
    p.chips("about.time", vec![restart]).about = span(words, os::clock_us() / 1_000_000);

    p.head("about.settings");
    p.chips("settings.save", vec![Chip::new(words.say("save"), Act::Dialog(Dialog::Files(Files::Save, "/".into())))]);
    p.chips("settings.restore", vec![Chip::new(words.say("file"), Act::Dialog(Dialog::Files(Files::Restore, "/".into())))]);
    p.chips("settings.reset", vec![Chip::danger(words.say("reset"), Act::Dialog(Dialog::Ask("ask.reset", String::new(), Job::Reset)))]);

    p.head("about.more");
    let unfold = |open: bool, what: &'static str| vec![Chip::new(words.say(if open { "fold" } else { "unfold" }), Act::Unfold(what))];
    let open = facts.busy.contains(&"journal");
    p.chips("about.journal", unfold(open, "journal"));
    if open {
        p.item(&icons::TEXT, words.say("journal.last"), facts.journal.clone(), Vec::new());
    }
    let open = facts.busy.contains(&"modules");
    p.chips("about.modules", unfold(open, "modules")).about = format!("{} {}", words.say("modules.count"), facts.modules.len());
    if open {
        for one in &facts.modules {
            let state = words.say(["module.idle", "module.waits", "module.works", "module.broken"].get(one.state as usize).unwrap_or(&"module.idle"));
            let version = format!("{}.{}.{}", one.version >> 16, one.version >> 8 & 255, one.version & 255);
            let memory = if one.pages > 0 { format!(" · {}", size(words, one.pages * 4)) } else { String::new() };
            p.item(&icons::CHIP, one.name(), format!("{version} · {state}{memory}"), Vec::new());
        }
    }
}
