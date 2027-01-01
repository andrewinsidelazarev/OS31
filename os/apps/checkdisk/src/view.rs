//! Слева всегда виден выбранный раздел. Во время проверки и подтверждения
//! он зафиксирован, чтобы результат и согласие относились к одному тому.
use super::{Act, App, Mode, Page, work};
use os::{
    Error, Result,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    files::{Volume, audit_phase},
    icons,
    screen::*,
    ui::Canvas,
};

pub const W: i32 = 840;
pub const H: i32 = 464;
pub const SIDE: i32 = 242;
const X: i32 = SIDE + 24;
const R: i32 = W - 24;
const WIDTH: i32 = R - X;
const MAIN: Rect = Rect::new(R - 196, H - 59, 196, 42);
const SECOND: Rect = Rect::new(X, H - 59, 180, 42);
pub const FIELD: Rect = Rect::new(X, 145, WIDTH, 48);
pub const LABEL_FIELD: Rect = Rect::new(R - 278, 184, 278, 44);
pub const NAME: Rect = Rect::new(X, 260, WIDTH, 46);
pub const LINES: usize = 11;
const DISKS: usize = 5;
const TEXT: i32 = WIDTH - 60;
type Paint<'a> = Canvas<'a, Act>;

fn system(id: u32) -> &'static str {
    match id {
        FILES_FAT12 => "FAT12",
        FILES_FAT16 => "FAT16",
        FILES_EXFAT => "exFAT",
        _ => "FAT32",
    }
}

fn time(seconds: u64) -> String {
    format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

/// В окне переносим, при записи оставляем исходный текст отчёта.
pub fn wrap(screen: &Screen, mut line: &str, rows: &mut Vec<String>) {
    while screen.width(BODY, line) > TEXT {
        let fit = screen.fit(BODY, line, TEXT);
        let end = fit.trim_end_matches('…').len();
        if end == 0 || end >= line.len() {
            break;
        }
        let split = line[..end].rfind(' ').filter(|&i| i > 0).unwrap_or(end);
        rows.push(String::from(&line[..split]));
        line = line[split..].trim_start();
    }
    rows.push(String::from(line));
}

impl App {
    pub fn draw(&mut self) -> Result {
        let hot = self.over.or(self.focus).and_then(|act| self.zones.iter().position(|zone| zone.act == act));
        let mut c = Canvas::new(&self.screen, self.look, &self.words, hot);
        c.steps.fill(Rect::new(0, 0, W, H), self.look.panel);
        self.sidebar(&mut c);
        c.line(X, 388, WIDTH);
        match self.page {
            Page::Loading | Page::Setup | Page::Format | Page::Smart | Page::Surface => self.setup(&mut c),
            Page::Preparing | Page::Reading => {
                c.icon(icons::SEARCH, X + WIDTH / 2 - 25, 120, 50, Some(self.look.accent));
                c.center(LABEL, Rect::new(X, 185, WIDTH, 48), c.say(if self.page == Page::Reading { "reading_smart" } else { "preparing" }), self.look.ink);
            }
            Page::Erase => self.confirm_format(&mut c),
            Page::Confirm => self.confirm(&mut c),
            Page::Running | Page::Stopping | Page::Formatting => self.progress(&mut c),
            Page::Report => self.results(&mut c),
            Page::Save | Page::Saving => self.save_as(&mut c),
        }
        if let (Some(Error::BUSY), Some(owner)) = (self.error, &self.busy) {
            let info = format!("{}  ·  {}", owner.holder(), owner.activity(self.words.mark()));
            c.short(BODY, Rect::new(X, 346, WIDTH, 34), &info, self.look.red);
        } else if let Some(error) = self.error {
            let key = match error {
                Error::NOT_FOUND => "not_found",
                Error::READ_ONLY => "locked",
                Error::NO_MEDIA | Error::CHANGED => "changed",
                Error::DENIED => "denied",
                Error::BUSY | Error::FULL => "busy",
                Error::NO_SPACE => "space",
                Error::NO_MEMORY => "memory",
                Error::EXISTS => "exists",
                Error::STOPPED => "cancelled",
                Error::BAD_VALUE if self.page == Page::Save => "invalid",
                Error::BAD_VALUE | Error::NO_OPERATION if self.page == Page::Format => "unsupported",
                Error::TIMEOUT => "timeout",
                _ if self.page == Page::Save => "write_failed",
                _ if self.page == Page::Format => "format_failed",
                Error::ABSENT | Error::NO_OPERATION if self.page == Page::Smart => "smart_missing",
                _ if self.page == Page::Smart => "smart_failed",
                _ if self.page == Page::Surface => "surface_failed",
                _ => "failed",
            };
            c.short(BODY, Rect::new(X, 346, WIDTH, 34), &format!("{}  ({})", c.say(key), error.code()), self.look.red);
        }
        self.screen.draw(self.window, &c.steps)?;
        if self.zones.is_empty() && self.focus.is_some() && !c.zones.is_empty() {
            self.dirty = true;
        }
        self.zones = c.zones;
        let pointer = if self.over.is_some_and(|act| !matches!(act, Act::Field | Act::Label | Act::Name)) { SCREEN_HAND } else { SCREEN_ARROW };
        let _ = self.screen.pointer(self.window, pointer);
        Ok(())
    }

    fn sidebar(&self, c: &mut Paint) {
        let look = self.look;
        c.steps.fill(Rect::new(0, 0, SIDE, H), look.head);
        c.steps.fill(Rect::new(SIDE - 1, 0, 1, H), look.line);
        c.text(LABEL, 20, 10, 40, c.say("volumes"), look.ink);
        let count = self.visible().len();
        let pos = self.selected().unwrap_or(0);
        let skip = pos.saturating_sub(DISKS / 2).min(count.saturating_sub(DISKS));
        if count > 0 {
            let text = if count > DISKS { format!("{} / {count}", pos + 1) } else { format!("{count}") };
            c.right(SMALL, SIDE - 20, 10, 40, &text, look.dim);
        }
        for (i, disk) in self.visible().iter().enumerate().skip(skip).take(DISKS) {
            let y = 56 + (i - skip) as i32 * 66;
            let at = Rect::new(10, y, SIDE - 20, 62);
            let active = disk.name == self.name;
            let hover = self.page.setup() && c.zone(at, Act::Disk(i));
            if active || hover {
                c.steps.round(at, if active { look.lift } else { look.hover }, 10);
            }
            if active {
                c.steps.round(Rect::new(10, y + 13, 4, 36), look.accent, 2);
            }
            let icon = if disk.name == "evo" || disk.device.contains("SD") {
                icons::SD
            } else if disk.device.contains("USB") {
                icons::USB
            } else {
                icons::DISC
            };
            c.icon(icon, 22, y + 14, 34, Some(if active { look.accent } else { look.dim }));
            let locked = disk.read_only || self.page == Page::Format && work::protected(disk);
            let space = SIDE - if locked { 114 } else { 92 };
            c.short(LABEL, Rect::new(67, y + 5, space, 27), &format!("/{}", disk.name), look.ink);
            if locked {
                c.icon(icons::LOCK, SIDE - 41, y + 9, 18, Some(look.dim));
            }
            let system = system(disk.system);
            let size = self.words.size(u64::from(disk.kbytes) * 1024);
            let text = if disk.kbytes > 0 { format!("{system}  ·  {size}") } else { String::from(system) };
            c.short(SMALL, Rect::new(67, y + 32, SIDE - 88, 24), &text, look.soft);
        }
        if self.page.setup() {
            c.button(Rect::new(16, 405, SIDE - 32, 42), &format!("{}   F5", c.say("refresh")), Act::Refresh, false);
        } else if self.page != Page::Loading {
            let key = if self.tab == Page::Setup { self.mode.key() } else { self.tab.title() };
            c.center(BODY, Rect::new(12, 405, SIDE - 24, 42), c.say(key), look.dim);
        }
    }

    fn setup(&self, c: &mut Paint) {
        let look = self.look;
        if self.page.setup() {
            let mut x = X;
            for (tab, width) in Page::TABS.into_iter().zip([108, 108, 142, 174]) {
                let at = Rect::new(x, 10, width, 42);
                x += width + 6;
                let active = self.page == tab;
                let hot = c.zone(at, Act::Tab(tab));
                c.steps.round(
                    at,
                    if hot {
                        look.hover
                    } else if active {
                        look.lift
                    } else {
                        look.head
                    },
                    9,
                );
                if active {
                    c.steps.round(Rect::new(at.x + 16, at.bottom() - 3, at.w - 32, 3), look.accent, 1);
                }
                c.center(BODY, at, c.say(tab.title()), if active { look.accent } else { look.soft });
            }
        }
        let Some(disk) = self.disk().filter(|_| self.page.setup()) else {
            let key = if self.page == Page::Loading {
                "looking"
            } else if self.name.is_empty() && self.tab.physical() {
                "no_drive"
            } else if self.name.is_empty() {
                "none"
            } else {
                "missing"
            };
            c.icon(icons::DISC, X + WIDTH / 2 - 30, 106, 60, Some(look.dim));
            c.center(LABEL, Rect::new(X, 181, WIDTH, 44), c.say(key), look.ink);
            let hint = if !self.name.is_empty() && self.page != Page::Loading {
                format!("/{}", self.name)
            } else if self.tab.physical() {
                String::new()
            } else {
                String::from("FAT32  ·  exFAT")
            };
            c.center(BODY, Rect::new(X, 230, WIDTH, 30), &hint, look.dim);
            return;
        };
        if self.page == Page::Format {
            self.format_setup(c, disk);
            return;
        }
        if self.page.physical() {
            self.drive_setup(c, disk);
            return;
        }
        let mut info = format!("/{}", disk.name);
        for field in [disk.device.as_str(), disk.label.as_str(), if disk.read_only { c.say("locked") } else { "" }] {
            if !field.is_empty() {
                if !info.is_empty() {
                    info.push_str("  ·  ");
                }
                info.push_str(field);
            }
        }
        c.short(BODY, Rect::new(X, 55, WIDTH, 34), &info, look.dim);
        for (i, mode) in Mode::ALL.iter().copied().enumerate() {
            let enabled = mode != Mode::Repair || !disk.read_only;
            let key = if enabled { ["quick_info", "full_info", "repair_info"][i] } else { "locked" };
            Self::mode_row(c, 92 + i as i32 * 84, Act::Choose(mode), mode == self.mode, enabled, mode.key(), key);
        }
        c.button(MAIN, c.say(if self.mode == Mode::Repair { "continue" } else { "start" }), Act::Start, true);
        let x = c.key(X, 414, "↑ ↓", c.say("volume"));
        c.key(x + 16, 414, "← →", c.say("mode"));
    }

    fn mode_row(c: &mut Paint, y: i32, action: Act, active: bool, enabled: bool, title: &str, detail: &str) {
        let look = c.look;
        let at = Rect::new(X, y, WIDTH, 75);
        let hot = enabled && c.zone(at, action);
        let (fill, edge) = if active { (look.lift, look.accent) } else if hot { (look.hover, look.edge) } else { (look.head, look.line) };
        c.steps.round(at, fill, 12);
        c.steps.border(at, edge, 12);
        let radio = Rect::new(X + 17, y + 27, 21, 21);
        c.steps.border(radio, if active { look.accent } else { look.muted }, 10);
        if active {
            c.steps.round(radio.inside(5), look.accent, 5);
        }
        c.text(LABEL, X + 54, y + 9, 29, c.say(title), if enabled { look.ink } else { look.muted });
        c.short(BODY, Rect::new(X + 54, y + 38, WIDTH - 64, 27), c.say(detail), if enabled { look.soft } else { look.muted });
    }

    fn drive_setup(&self, c: &mut Paint, disk: &Volume) {
        let look = self.look;
        let smart = self.page == Page::Smart;
        c.icon(icons::HDD, X, 77, 48, Some(look.accent));
        let name = if disk.device.is_empty() { c.say("drive") } else { &disk.device };
        c.heading(Rect::new(X + 64, 66, WIDTH - 64, 38), name, look.ink);
        let mut info = format!("/{}  ·  {}", disk.name, system(disk.system));
        if !disk.label.is_empty() {
            info.push_str("  ·  ");
            info.push_str(&disk.label);
        }
        c.short(BODY, Rect::new(X + 64, 104, WIDTH - 64, 26), &info, look.soft);
        if smart {
            c.steps.round(Rect::new(X, 150, WIDTH, 188), look.head, 12);
            c.short(LABEL, Rect::new(X + 16, 164, WIDTH - 32, 38), c.say("smart_title"), look.ink);
            for (i, key) in ["smart_info", "smart_supported", "smart_disabled"].into_iter().enumerate() {
                c.short(BODY, Rect::new(X + 16, 211 + 36 * i as i32, WIDTH - 32, 32), c.say(key), look.soft);
            }
        } else {
            Self::mode_row(c, 141, Act::Sample(false), !self.sample, true, "surface_title", "surface_info");
            Self::mode_row(c, 225, Act::Sample(true), self.sample, true, "sample_title", "sample_info");
            let (hint, note) = if self.sample { ("sample_edges", "sample_scope") } else { ("surface_wait", "surface_stop") };
            c.short(BODY, Rect::new(X, 309, WIDTH, 34), c.say(hint), look.soft);
            if self.error.is_none() {
                c.short(BODY, Rect::new(X, 346, WIDTH, 34), c.say(note), look.dim);
            }
            c.key(X + 180, 414, "← →", c.say("mode"));
        }
        c.icon(icons::LOCK, X, 414, 23, Some(look.green));
        c.short(BODY, Rect::new(X + 32, 405, if smart { MAIN.x - X - 38 } else { 142 }, 42), c.say("no_writes"), look.green);
        c.button(MAIN, c.say(if smart { "read_smart" } else { "test" }), Act::Start, true);
    }

    fn current_volume(&self, c: &mut Paint, disk: &Volume) {
        let look = self.look;
        let size = self.words.size(u64::from(disk.kbytes) * 1024);
        let left = c.right(BODY, R, 61, 31, &format!("{}  ·  {size}", system(disk.system)), look.soft);
        c.short(LABEL, Rect::new(X, 61, left - X - 8, 31), &format!("/{}", disk.name), look.ink);
        let mut info = disk.device.clone();
        if !disk.label.is_empty() {
            info.push_str("  ·  ");
            info.push_str(&disk.label);
        }
        c.short(BODY, Rect::new(X, 90, WIDTH, 29), &info, look.dim);
    }

    fn format_setup(&self, c: &mut Paint, disk: &Volume) {
        let look = self.look;
        self.current_volume(c, disk);
        if work::protected(disk) {
            c.icon(icons::LOCK, X + WIDTH / 2 - 24, 161, 48, Some(look.dim));
            c.center(LABEL, Rect::new(X, 216, WIDTH, 42), c.say("protected"), look.ink);
            c.center(BODY, Rect::new(X, 264, WIDTH, 30), c.say(if disk.read_only { "locked" } else { "system_disk" }), look.soft);
            c.key(X, 414, "↑ ↓", c.say("volume"));
            return;
        }
        c.short(BODY, Rect::new(X, 130, 258, 42), c.say("filesystem"), look.soft);
        for (i, id) in [FILES_FAT32, FILES_EXFAT].into_iter().enumerate() {
            let at = Rect::new(LABEL_FIELD.x + 143 * i as i32, 130, 135, 42);
            let active = id == self.format.system;
            let hot = c.zone(at, Act::System(id));
            c.steps.round(
                at,
                if hot {
                    look.hover
                } else if active {
                    look.lift
                } else {
                    look.head
                },
                9,
            );
            c.steps.border(at, if active { look.accent } else { look.edge }, 9);
            c.center(BODY, at, system(id), if active { look.accent } else { look.soft });
        }
        c.short(BODY, Rect::new(X, LABEL_FIELD.y, 258, LABEL_FIELD.h), c.say("label"), look.soft);
        c.zone(Rect::new(X, LABEL_FIELD.y, WIDTH, LABEL_FIELD.h), Act::Label);
        self.format.label.draw(c, LABEL_FIELD, self.focus == Some(Act::Label));
        let valid = work::valid_label(&self.format.label.text);
        c.short(SMALL, Rect::new(X, 231, WIDTH, 28), c.say("label_hint"), if valid { look.dim } else { look.red });
        c.steps.round(Rect::new(X, 268, WIDTH, 74), look.head, 10);
        c.icon(icons::WARNING, X + 11, 287, 36, Some(look.yellow));
        c.short(BODY, Rect::new(X + 60, 274, WIDTH - 70, 32), c.say("erase_files"), look.ink);
        c.short(SMALL, Rect::new(X + 60, 306, WIDTH - 70, 26), c.say("quick_format"), look.soft);
        if valid {
            c.button(MAIN, c.say("continue"), Act::Prepare, true);
        } else {
            c.short(BODY, Rect::new(X, 346, WIDTH, 34), c.say("label_error"), look.red);
            c.steps.round(MAIN, look.head, 9);
            c.center(BODY, MAIN, c.say("continue"), look.muted);
        }
        c.key(X, 414, "Ctrl + Tab", c.say("check"));
    }

    fn confirm_format(&self, c: &mut Paint) {
        let look = self.look;
        let Some(disk) = self.disk() else { return };
        c.icon(icons::WARNING, X, 12, 40, Some(look.red));
        c.heading(Rect::new(X + 52, 8, WIDTH - 52, 48), c.say("erase_question"), look.ink);
        self.current_volume(c, disk);
        let label = if self.format.label.text.is_empty() { c.say("no_label") } else { &self.format.label.text };
        let target = format!("{}   →   {}   ·   {label}", system(disk.system), system(self.format.system));
        c.steps.round(Rect::new(X, 122, WIDTH, 44), look.head, 9);
        c.short(LABEL, Rect::new(X + 12, 122, WIDTH - 24, 44), &target, look.ink);
        c.short(BODY, Rect::new(X, 171, WIDTH, 28), c.say("irreversible"), look.red);
        c.short(BODY, Rect::new(X, 198, WIDTH, 26), c.say("backup"), look.soft);
        c.short(BODY, Rect::new(X, 228, WIDTH, 30), &format!("{}  /{}", c.say("type"), self.name), look.ink);
        if self.format.ticket.is_some() {
            c.zone(NAME, Act::Name);
        }
        self.format.name.draw(c, NAME, self.focus == Some(Act::Name));
        let enabled = self.confirmed();
        if self.format.ticket.is_none() {
            c.short(BODY, Rect::new(X, 320, WIDTH, 36), c.say("expired"), look.red);
        } else {
            let time = format!("{} {}", self.format.seconds, c.say("sec"));
            let left = c.right(BODY, R, 320, 36, &time, look.dim);
            let key = if enabled {
                "ready"
            } else if self.format.name.text.is_empty() {
                "manual"
            } else {
                "mismatch"
            };
            c.short(BODY, Rect::new(X, 320, left - X - 8, 36), c.say(key), if enabled { look.red } else { look.soft });
        }
        // По умолчанию отмена. Вторая кнопка появляется в обходе Tab только при точном совпадении.
        c.button(MAIN, c.say("cancel"), Act::Back, true);
        let hot = enabled && c.zone(SECOND, Act::Erase);
        c.steps.round(SECOND, if hot { look.red } else { look.head }, 9);
        if enabled {
            c.steps.border(SECOND, look.red, 9);
        }
        c.center(
            BODY,
            SECOND,
            c.say("erase"),
            if hot {
                look.deep
            } else if enabled {
                look.red
            } else {
                look.muted
            },
        );
    }

    fn confirm(&self, c: &mut Paint) {
        let look = self.look;
        c.icon(icons::WARNING, X, 24, 44, Some(look.yellow));
        c.heading(Rect::new(X + 60, 20, WIDTH - 60, 52), c.say("confirm"), look.ink);
        c.steps.round(Rect::new(X, 96, WIDTH, 62), look.head, 10);
        let mut title = format!("/{}", self.name);
        if let Some(disk) = self.disk() {
            title.push_str(if disk.system == FILES_EXFAT { "  ·  exFAT  ·  PercentInUse" } else { "  ·  FAT32  ·  FSInfo" });
            if !disk.label.is_empty() {
                title.push_str("  ·  ");
                title.push_str(&disk.label);
            }
        }
        c.short(LABEL, Rect::new(X + 17, 96, WIDTH - 34, 62), &title, look.ink);
        for (n, key) in ["warning", "scope", "files_safe", "backup", "power"].iter().enumerate() {
            c.short(BODY, Rect::new(X, 184 + 34 * n as i32, WIDTH, 30), c.say(key), if n == 0 { look.yellow } else { look.soft });
        }
        // «Назад» стоит там, где только что была кнопка «Продолжить».
        c.button(MAIN, c.say("back"), Act::Back, true);
        c.button(SECOND, c.say("apply"), Act::Repair, false);
    }

    fn progress(&self, c: &mut Paint) {
        let look = self.look;
        let data = &self.data;
        let stopping = self.page == Page::Stopping;
        let surface = self.tab == Page::Surface;
        let sample = surface && data.flags & FILES_AUDIT_SAMPLE != 0;
        let phase = if stopping { c.say("stopping") } else if sample { c.say("sampling") } else { audit_phase(data.phase, self.words.mark()) };
        let title = if self.page == Page::Formatting {
            "format"
        } else if sample {
            "sample_title"
        } else if surface {
            "surface_title"
        } else {
            self.mode.key()
        };
        c.heading(Rect::new(X, 18, WIDTH, 45), &format!("{}  /{}", c.say(title), self.name), look.ink);
        if sample {
            // Секторы в выборке не идут подряд. Счётчик прочитанного не указывает на последний LBA.
            let sectors = format!("{} {} / {}", c.say("sample_sectors"), data.scanned, data.surface_plan());
            c.short(BODY, Rect::new(X, 58, WIDTH, 26), &sectors, look.soft);
        } else if surface {
            let last = if data.scanned == 0 { String::from("—") } else { format!("{}", data.scanned - 1) };
            let sector = format!("LBA {last}  ·  {} {} / {}", c.say("checked"), data.scanned, data.total_sectors);
            c.short(BODY, Rect::new(X, 58, WIDTH, 26), &sector, look.soft);
        }
        let linear = surface && !sample;
        let progress = if linear && data.total_sectors > 0 {
            u64::from(data.scanned.min(data.total_sectors)) * 1000 / u64::from(data.total_sectors)
        } else {
            u64::from(data.permille.min(1000))
        };
        let percent = format!("{}{}{} %", progress / 10, c.say("point"), progress % 10);
        let left = c.right(LABEL, R, 87, 35, &percent, look.accent);
        c.short(LABEL, Rect::new(X, 87, left - X - 8, 35), phase, look.ink);
        let bar = Rect::new(X, 137, WIDTH, 14);
        c.steps.round(bar, look.line, 7);
        if progress > 0 {
            let w = (WIDTH * progress as i32 / 1000).max(4);
            c.steps.round(Rect { w, ..bar }, if stopping { look.yellow } else { look.accent }, 7.min(w / 2));
        }
        if linear {
            // Линейная шкала всего диска. Отмечаем только достоверно известные
            // адреса ошибок, не закрашивая недостоверный диапазон между ними.
            for i in 1..16 {
                c.steps.fill(Rect::new(X + i * WIDTH / 16, bar.y, 2, bar.h), look.panel);
            }
            if data.unreadable > 0 {
                for bad in [data.first_bad, data.last_bad] {
                    if bad < data.total_sectors {
                        let x = u64::from(bad) * (WIDTH - 4) as u64 / u64::from(data.total_sectors);
                        c.steps.round(Rect::new(X + x as i32, bar.y - 3, 4, bar.h + 6), look.red, 2);
                    }
                }
            }
        }
        if surface {
            let detail = format!("{}   ·   {} {} {}", self.words.size(u64::from(data.read_kb) * 1024), c.say("slowest"), data.max_ms, c.say("ms"));
            c.short(SMALL, Rect::new(X, 155, WIDTH, 25), &detail, look.dim);
        }
        let read = u64::from(data.read_kb) * 1024;
        let ms = u64::from(data.elapsed_ms);
        let speed = if ms > 0 && read > 0 { format!("{}/{}", self.words.size(read * 1000 / ms), c.say("sec")) } else { String::from("—") };
        let (done, total) = if linear { (u64::from(data.scanned), u64::from(data.total_sectors)) } else { (progress, 1000) };
        let left = if ms >= 1000 && done > 0 && done < total && !stopping { time((ms * (total - done)).div_ceil(done * 1000)) } else { String::from("—") };
        let metrics = [
            if surface {
                ("last_bad", if data.unreadable == 0 { String::from("—") } else { format!("{}", data.last_bad) })
            } else {
                ("read", self.words.size(read))
            },
            ("speed", speed),
            if surface { ("unreadable", format!("{}", data.unreadable)) } else { ("files", format!("{}", data.files)) },
            ("elapsed", time(ms / 1000)),
            ("left", left),
            if surface { ("retries", format!("{}", data.retries)) } else { ("errors", format!("{}", data.errors)) },
        ];
        for (i, (key, value)) in metrics.into_iter().enumerate() {
            let x = X + (i % 3) as i32 * 187;
            let y = 183 + (i / 3) as i32 * 94;
            c.steps.round(Rect::new(x, y, 176, 82), look.head, 10);
            c.short(SMALL, Rect::new(x + 12, y + 8, 152, 26), c.say(key), look.dim);
            let color = match key {
                "errors" if data.errors > 0 => look.red,
                "last_bad" | "unreadable" if data.unreadable > 0 => look.red,
                "retries" if data.retries > 0 => look.yellow,
                _ => look.ink,
            };
            c.short(LABEL, Rect::new(x + 12, y + 34, 152, 36), &value, color);
        }
        if self.page == Page::Formatting {
            c.short(BODY, Rect::new(X, 405, WIDTH, 42), c.say("format_power"), look.yellow);
            return;
        }
        if !stopping {
            c.button(MAIN, c.say("stop"), Act::Stop, false);
        }
        c.short(BODY, Rect::new(X, 405, WIDTH - MAIN.w - 8, 42), c.say("power"), look.dim);
    }

    fn results(&self, c: &mut Paint) {
        let look = self.look;
        if let Some(smart) = self.smart.as_ref() {
            let (icon, color) = match (smart.state, smart.health) {
                (BLOCK_SMART_READY, BLOCK_HEALTH_OK) => (icons::TICK, look.green),
                (BLOCK_SMART_READY, BLOCK_HEALTH_FAIL) => (icons::WARNING, look.red),
                _ => (icons::INFO, look.yellow),
            };
            c.icon(icon, X, 17, 36, Some(color));
            c.heading(Rect::new(X + 48, 10, WIDTH - 48, 43), &format!("S.M.A.R.T.  /{}", self.name), look.ink);
            c.short(BODY, Rect::new(X, 55, WIDTH, 28), self.report.lines().nth(1).unwrap_or_default(), color);
        } else {
            self.audit_heading(c);
        }
        self.report_body(c);
    }

    fn audit_heading(&self, c: &mut Paint) {
        let look = self.look;
        let data = &self.data;
        let formatting = data.flags & FILES_AUDIT_FORMAT != 0;
        let surface = self.tab == Page::Surface;
        let sample = surface && data.flags & FILES_AUDIT_SAMPLE != 0;
        let (key, color) = if formatting && data.status < 0 {
            ("format_failed", look.red)
        } else if data.status == OS_E_STOPPED {
            ("cancelled", look.yellow)
        } else if surface && data.status < 0 {
            ("surface_failed", look.red)
        } else if data.status < 0 {
            ("failed", look.red)
        } else if data.complete == 0 || surface && (data.scanned == 0 || data.scanned != data.surface_plan()) {
            ("partial", look.yellow)
        } else if surface && data.unreadable > 0 {
            ("bad_sectors", look.red)
        } else if sample {
            ("sample_done", if data.retries > 0 { look.yellow } else { look.accent })
        } else if surface {
            ("surface_done", if data.retries > 0 { look.yellow } else { look.green })
        } else if data.errors > 0 || data.warnings > 0 || data.fixed > 0 {
            ("finished", look.yellow)
        } else if formatting {
            ("formatted", look.green)
        } else {
            ("clean", look.green)
        };
        let icon = if key == "sample_done" && data.retries == 0 { icons::INFO } else if color == look.green { icons::TICK } else { icons::WARNING };
        c.icon(icon, X, 17, 36, Some(color));
        c.heading(Rect::new(X + 48, 10, WIDTH - 48, 43), c.say(key), look.ink);
        let stat = if sample {
            format!("/{}   ·   {} {} / {}", self.name, c.say("checked"), data.scanned, data.total_sectors)
        } else if surface {
            format!("/{}   ·   {} {}    {} {}", self.name, c.say("unreadable"), data.unreadable, c.say("retries"), data.retries)
        } else {
            format!("/{}   ·   {} {}    {} {}    {} {}", self.name, c.say("errors"), data.errors, c.say("warnings"), data.warnings, c.say("fixed"), data.fixed)
        };
        c.short(BODY, Rect::new(X, 55, WIDTH, 28), &stat, look.soft);
    }

    fn report_line(&self, c: &mut Paint, text: &str, y: i32, header: bool) {
        // Числа и подписи пришли от SDK. Шрифт окна пропорциональный, поэтому
        // выравниваем пять столбцов по координатам, а не по числу пробелов.
        if self.columns.is_some() && (header || text.as_bytes().first().is_some_and(u8::is_ascii_digit)) {
            let cells: Vec<_> = text.split("  ").map(str::trim).filter(|s| !s.is_empty()).collect();
            if cells.len() == 5 {
                let mut x = X + 11;
                for (value, width) in cells.into_iter().zip([46, 92, 92, 85, 177]) {
                    let font = if header {
                        SMALL
                    } else if value.is_ascii() {
                        MONO
                    } else {
                        BODY
                    };
                    c.center(font, Rect::new(x, y, width, 24), value, if header { self.look.accent } else { self.look.ink });
                    x += width;
                }
                return;
            }
        }
        c.text(BODY, X + 13, y, 24, text, self.look.ink);
    }

    fn report_body(&self, c: &mut Paint) {
        let look = self.look;
        c.steps.round(Rect::new(X, 94, WIDTH, 280), look.head, 10);
        let lines = self.lines();
        if let Some(header) = self.columns.as_ref() {
            self.report_line(c, header, 102, true);
        }
        if self.rows.is_empty()
            && let Some(smart) = self.smart.as_ref()
        {
            let key = if smart.state == BLOCK_SMART_DISABLED { "smart_disabled" } else { "smart_supported" };
            c.icon(icons::HDD, X + WIDTH / 2 - 27, 147, 54, Some(look.dim));
            let device = self.disk().map_or("", |disk| disk.device.as_str());
            c.center(LABEL, Rect::new(X + 10, 218, WIDTH - 20, 33), device, look.ink);
            c.center(BODY, Rect::new(X + 10, 260, WIDTH - 20, 32), c.say(key), look.soft);
        }
        for (i, line) in self.rows.iter().skip(self.top).take(lines).enumerate() {
            self.report_line(c, line, 102 + 24 * (i + LINES - lines) as i32, false);
        }
        if self.rows.len() > lines {
            for (y, icon, jump) in [(96, icons::UP, -1), (337, icons::DOWN, 1)] {
                let hot = c.zone(Rect::new(R - 38, y, 36, 34), Act::Scroll(jump));
                c.icon(icon, R - 30, y + 7, 20, Some(if hot { look.accent } else { look.dim }));
            }
            let h = (208 * lines / self.rows.len()).max(14) as i32;
            let y = self.top as i32 * (208 - h) / (self.rows.len() - lines) as i32;
            c.zone(Rect::new(R - 36, 130, 32, y), Act::Scroll(-(lines as i32)));
            c.zone(Rect::new(R - 36, 130 + y + h, 32, 208 - y - h), Act::Scroll(lines as i32));
            c.steps.round(Rect::new(R - 23, 130, 6, 208), look.line, 3);
            c.steps.round(Rect::new(R - 23, 130 + y, 6, h), look.dim, 3);
        }
        c.button(SECOND, c.say(if self.tab.physical() { "back" } else { "again" }), Act::Back, false);
        c.button(MAIN, c.say("save_as"), Act::SaveAs, true);
        if self.saved {
            c.center(SMALL, Rect::new(SECOND.right(), 405, MAIN.x - SECOND.right(), 42), c.say("saved"), look.green);
        } else {
            c.center(SMALL, Rect::new(SECOND.right(), 405, MAIN.x - SECOND.right(), 42), "Ctrl + S", look.dim);
        }
    }

    fn save_as(&self, c: &mut Paint) {
        let look = self.look;
        let enabled = self.page == Page::Save;
        c.heading(Rect::new(X, 16, WIDTH, 44), c.say("save_as"), look.ink);
        c.text(BODY, X, 103, 32, c.say("path"), look.soft);
        self.path.draw(c, FIELD, self.focus == Some(Act::Field));
        c.short(BODY, Rect::new(X, 215, WIDTH, 30), c.say("another"), look.soft);
        c.short(BODY, Rect::new(X, 249, WIDTH, 30), c.say("new_file"), look.dim);
        if enabled {
            c.zone(FIELD, Act::Field);
            c.button(SECOND, c.say("back"), Act::Back, false);
            c.button(MAIN, c.say("save"), Act::Save, true);
        } else {
            c.text(BODY, X, 405, 42, c.say("saving"), look.accent);
        }
    }
}
