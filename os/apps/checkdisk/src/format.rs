//! Форматирование — отдельная вкладка. Билет выдаёт files для одного тома,
//! одной файловой системы и одной метки. До старта на диск не пишем.
use super::{
    Act, App, Page,
    work::{self, Job, Ticket, WORK},
};
use os::{abi::*, screen::Key, ui::Line};

#[derive(Default)]
pub(super) struct Draft {
    pub system: u32,
    pub label: Line,
    pub name: Line,
    pub ticket: Option<Ticket>,
    pub seconds: u64,
}

impl App {
    pub(super) fn reset_format(&mut self) {
        self.format = Draft { system: self.disk().map_or(FILES_FAT32, |disk| disk.system), ..Draft::default() };
    }

    pub(super) fn prepare(&mut self) {
        if let Some(disk) = self.disk().filter(|d| !work::protected(d))
            && work::valid_label(&self.format.label.text)
        {
            let job = Job::Prepare(disk.clone(), self.format.system, self.format.label.text.clone());
            self.change(Page::Preparing);
            WORK.give(job);
        }
    }

    pub(super) fn tick_ticket(&mut self) {
        if let Some(ticket) = &self.format.ticket {
            let seconds = ticket.expires.saturating_sub(os::clock_us()).div_ceil(1_000_000);
            self.dirty |= self.format.seconds != seconds;
            self.format.seconds = seconds;
            if seconds == 0 {
                self.format.ticket = None;
                self.focus = Some(Act::Back);
            }
        }
    }

    pub(super) fn confirmed(&self) -> bool {
        self.page == Page::Erase
            && self.format.name.text.strip_prefix('/') == Some(self.name.as_str())
            && self.disk().is_some_and(|disk| !work::protected(disk))
            && self.format.ticket.as_ref().is_some_and(|ticket| os::clock_us() < ticket.expires)
    }

    pub(super) fn erase(&mut self) {
        if self.confirmed()
            && let Some(ticket) = self.format.ticket.take()
        {
            self.data = files_audit { phase: 8, system: self.format.system, flags: FILES_AUDIT_FORMAT, ..files_audit::default() };
            self.change(Page::Formatting);
            WORK.give(Job::Format(ticket));
        }
    }

    pub(super) fn format_key(&mut self, k: &Key) -> bool {
        if matches!(k.code, INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER | INPUT_KEY_TAB | INPUT_KEY_ESC) {
            return false;
        }
        if self.page == Page::Erase && self.focus == Some(Act::Name) {
            // Требуем ручного ввода, в том числе начальной черты. Вставлять из буфера нельзя.
            if k.ctrl && !k.sign.is_some_and(|s| s.eq_ignore_ascii_case(&'a')) || k.alt || k.gui {
                return true;
            }
            self.format.name.key(k);
            return true;
        }
        if self.page != Page::Format || !self.disk().is_some_and(|disk| !work::protected(disk)) {
            return false;
        }
        if self.focus == Some(Act::Label) && self.format.label.key(k) {
            self.format.label.text.make_ascii_uppercase();
            self.error = None;
            return true;
        }
        if matches!(k.code, INPUT_KEY_LEFT | INPUT_KEY_RIGHT) {
            self.act(Act::System(if self.format.system == FILES_FAT32 { FILES_EXFAT } else { FILES_FAT32 }));
            return true;
        }
        false
    }
}
