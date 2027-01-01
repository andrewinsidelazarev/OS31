//! Рабочий стол, экран, звук.
use crate::{
    facts::word,
    page::{Act, Chip, Control, Dialog, Files, Page, Slide},
    work::Job,
};
use os::{
    abi::*,
    alloc::{
        format,
        string::{String, ToString},
        vec,
        vec::Vec,
    },
    icons,
};

/// Папка, в которой лежит файл; нет его — диски.
pub fn near(path: &str) -> String {
    path.rsplit_once('/').map(|(folder, _)| folder).filter(|folder| !folder.is_empty()).unwrap_or("/").into()
}
fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
/// Настройка — список слов через пробел: добавить слово или убрать.
fn toggled(list: &str, word: &str) -> String {
    let mut words: Vec<&str> = list.split(' ').filter(|one| !one.is_empty()).collect();
    match words.iter().position(|one| *one == word) {
        Some(place) => drop(words.remove(place)),
        None => words.push(word),
    }
    words.join(" ")
}
/// Виджеты, которые можно убрать или поднять поверх всего. Имена — как в саде виджетов.
const WIDGETS: [&str; 12] = ["start", "groups", "windows", "language", "bluetooth", "sound", "wifi", "clock", "weather", "playing", "title", "folder"];

pub fn desk(p: &mut Page) {
    let garden = p.now("shell.garden", "windows");
    let mut options = vec![("garden.windows", "windows"), ("garden.macos", "macos"), ("garden.free", "free")];
    let own = garden.starts_with('/');
    if own {
        options.push((last(&garden), &garden));
    }
    let more = Chip::new(p.say("file"), Act::Dialog(Dialog::Files(Files::Garden, if own { near(&garden) } else { "/".into() })));
    let row = p.choice("desk.garden", "shell.garden", "windows", &options);
    if let Control::Choice(chips) = &mut row.control {
        chips.push(more);
    }
    p.choice("desk.theme", "screen.theme", "dark", &[("theme.dark", "dark"), ("theme.light", "light"), ("theme.auto", "auto")]);

    p.head("desk.wall.head");
    let wall = p.now("shell.wallpaper", "");
    let mut chips = vec![Chip::new(p.say("choose"), Act::Dialog(Dialog::Files(Files::Wall, near(&wall))))];
    if !wall.is_empty() {
        chips.push(Chip::new(p.say("remove"), Act::Set("shell.wallpaper", None)));
    }
    let row = p.chips("desk.wall", chips);
    if !wall.is_empty() {
        row.about = wall;
    }
    p.choice("desk.fit", "shell.wallpaper.fit", "fill", &[("fit.fill", "fill"), ("fit.inside", "inside")]);
    let folder = p.now("shell.folder", "/");
    let chips = vec![
        Chip::new(p.say("folder.disks"), Act::Set("shell.folder", None)).on(folder == "/"),
        Chip::new(p.say("folder.other"), Act::Dialog(Dialog::Files(Files::Desk, folder.clone()))).on(folder != "/"),
    ];
    let row = p.segments("desk.folder", chips);
    if folder != "/" {
        row.about = folder;
    }

    p.head("desk.widgets");
    let (hidden, over) = (p.now("shell.hide", ""), p.now("shell.over", ""));
    let has = |list: &str, name: &str| list.split(' ').any(|one| one == name);
    for (id, name) in
        ["w.start", "w.groups", "w.windows", "w.language", "w.bluetooth", "w.sound", "w.wifi", "w.clock", "w.weather", "w.playing", "w.title", "w.folder"]
            .into_iter()
            .zip(WIDGETS)
    {
        let shown = !has(&hidden, name);
        let above = Chip::new(p.say("widget.over"), Act::Set("shell.over", Some(toggled(&over, name)))).on(has(&over, name));
        let row = p.switch(id, shown, Act::Set("shell.hide", Some(toggled(&hidden, name))));
        row.also = (shown && name != "folder").then_some(above);
    }
}

pub fn screen(p: &mut Page) {
    p.choose("screen.size", "screen.size", "100", &[("100 %", "100"), ("95 %", "95"), ("90 %", "90")], Act::Risky);
    p.choose("screen.hz", "screen.hz", "60", &[("hz.60", "60"), ("hz.50", "50")], Act::Risky);
    let minutes = |n: u32| (format!("{n} {}", p.say("minutes")), (n * 60).to_string());
    let times: Vec<_> = [5, 10, 30, 60].map(minutes).into();
    let mut options = vec![("idle.never", "0")];
    options.extend(times.iter().map(|(text, value)| (text.as_str(), value.as_str())));
    p.choice("screen.idle", "screen.idle", "0", &options);
    p.number("light", "light.brightness", 20, (0, 100, 5), |value| value.to_string() + " %");
    // Подсказки у кнопок без слов: что кнопка делает и какими клавишами то же делается (решение пользователя 27.12.2026).
    p.yes("screen.hints", "shell.hints", true);
}

pub fn sound(p: &mut Page) {
    let facts = p.facts;
    let is = |output: &audio_output, flag: u32| u32::from(output.flags) & flag != 0;
    p.head("sound.where");
    if facts.outputs.is_empty() {
        p.note("sound.none", p.say("sound.none?").into()).trouble = true;
    }
    let chosen = facts.outputs.iter().any(|output| is(output, AUDIO_CHOSEN));
    for output in &facts.outputs {
        let kind = match u32::from(output.kind) {
            AUDIO_DAC => "output.dac",
            AUDIO_HEADPHONES => "output.ears",
            _ => "output.speaker",
        };
        let chip = Chip::new(p.say(if is(output, AUDIO_CURRENT) { "sound.here" } else { "sound.use" }), Act::Do(Job::Output(output.number)));
        p.item(
            if u32::from(output.kind) == AUDIO_HEADPHONES { &icons::HEADPHONES } else { &icons::SOUND },
            &word(&output.name),
            p.say(kind).into(),
            vec![chip.on(is(output, AUDIO_CURRENT))],
        );
    }
    if facts.outputs.len() > 1 {
        p.switch(
            "sound.auto",
            !chosen,
            Act::Do(Job::Output(if chosen { 0 } else { facts.outputs.iter().find(|one| is(one, AUDIO_CURRENT)).map_or(0, |one| one.number) })),
        );
    }

    p.head("sound.level");
    if let Some(output) = facts.outputs.iter().find(|output| is(output, AUDIO_CURRENT)).or(facts.outputs.first()) {
        p.slide("sound.volume", Slide::Volume(output.number), output.volume.into());
        let muted = is(output, AUDIO_MUTED);
        p.switch("sound.mute", muted, Act::Do(Job::Mute(output.number, !muted)));
        let busy = facts.busy.contains(&"beep");
        p.chips("sound.test", vec![Chip::new(p.say(if busy { "sound.testing" } else { "sound.try" }), Act::Do(Job::Beep))]);
    }

    p.head("sound.programs");
    let mut seen: Vec<String> = Vec::new();
    for stream in &facts.streams {
        let name = word(&stream.from);
        if seen.contains(&name) {
            continue;
        }
        let row = p.slide("sound.program", Slide::Program(name.clone()), stream.program.into());
        (row.id, row.title, row.about) = ("", name.clone(), word(&stream.title));
        seen.push(name);
    }
    if seen.is_empty() {
        p.note("sound.quiet", p.say("sound.quiet?").into());
    }
}
