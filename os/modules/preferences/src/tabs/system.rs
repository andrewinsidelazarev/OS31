//! Диски, приложения, защита, обновление, сведения о системе.
use crate::{
    facts::word,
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
    let (unit, one) = match kbytes {
        0..1024 => return format!("{kbytes} {}", words.say("kb")),
        1024..1_048_576 => ("mb", 1024),
        _ => ("gb", 1_048_576),
    };
    let tenths = u64::from(kbytes) * 10 / one;
    let part = if tenths < 100 { format!("{}{}", words.say("point"), tenths % 10) } else { String::new() };
    format!("{}{part} {}", tenths / 10, words.say(unit))
}

pub fn disks(p: &mut Page) {
    let (words, facts) = (p.words, p.facts);
    p.head("disks.all");
    for (volume, space) in &facts.volumes {
        let path = format!("/{}", volume.name);
        let title = disk_title(words, &path, if path.starts_with("/evo") { "" } else { &volume.label });
        let about = match space {
            Some((all, free)) => format!("/{} · {} {} {} {}", volume.name, words.say("disk.free"), size(words, *free), words.say("disk.of"), size(words, *all)),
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
    let busy = facts.busy.contains(&"cache");
    p.chips("cache.clean", vec![Chip::new(words.say(if busy { "cache.busy" } else { "cache.do" }), Act::Do(Job::CleanCache))]);
}

pub fn apps(p: &mut Page) {
    let (words, facts) = (p.words, p.facts);
    p.choice("apps.new", "shell.newapps", "ask", &[("apps.ask", "ask"), ("apps.add", "add"), ("apps.skip", "no")]);
    p.head("apps.running");
    for one in &facts.running {
        let about = format!("{} · {} {}", size(words, one.kbytes), one.seconds / 60, words.say("minutes"));
        let stop = Chip::danger(words.say("stop"), Act::Dialog(Dialog::Ask("ask.stop", one.name.clone(), Job::Stop(one.number))));
        p.item(&icons::PLAY, &one.name, about, vec![stop]);
    }
    if facts.running.is_empty() {
        p.rows.last_mut().unwrap().about = words.say("apps.none").into();
    }
    p.head("apps.rights");
    for one in &facts.consents {
        let rights: Vec<_> = word(&one.rights).split_whitespace().map(|right| String::from(words.maybe(&format!("right.{right}")).unwrap_or(right))).collect();
        let name = word(&one.name);
        let revoke = Chip::danger(words.say("revoke"), Act::Dialog(Dialog::Ask("ask.revoke", name.clone(), Job::Revoke(one.mark))));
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
    let chips = if free { vec![Chip::main(words.say(if busy { "sync.busy" } else { "update.check" }), Act::Do(Job::Check))] } else { Vec::new() };
    let row = p.chips("update.now", chips);
    row.about = going.map_or(version.clone(), |going| format!("{version}\n{going}"));
    if let Some((fresh, version, notes)) = &facts.offer {
        let text = words.say(if *fresh { "update.fresh" } else { "update.same" });
        let install = Chip::new(words.say("update.install"), Act::Dialog(Dialog::Ask("ask.install", version.clone(), Job::Install(String::new()))));
        let install = if *fresh { Chip { style: crate::page::Style::Main, ..install } } else { install };
        p.chips("update.offer", if free { vec![install] } else { Vec::new() }).about =
            format!("{version} · {text}{}{notes}", if notes.is_empty() { "" } else { "\n" });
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
    if let Some(memory) = &facts.memory {
        let page = memory.page_size / 1024;
        let text =
            format!("{} {} {} {}", words.say("disk.free"), size(words, memory.pages_free * page), words.say("disk.of"), size(words, memory.pages * page));
        p.note("about.memory", text);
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
