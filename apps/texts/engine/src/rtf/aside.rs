//! Отдельные тексты RTF: колонтитулы, сноски, надписи — и примечания.
//!
//! Все они стоят в файле прямо посреди текста, группой в скобках: `{\footnote …}`. Чтобы их прочитать, разбор начинает эту группу как
//! маленький документ — со своей стопкой состояний и своими таблицами — и за её закрывающей скобкой возвращается к прежнему абзацу.
use super::*;
use crate::doc::{Home, Remark};
use core::mem::{replace, take};

/// Глубже этого отдельные тексты друг в друге не читаем.
const DEEP: u32 = 6;

/// Буквы группы без команд: по ним видно, что колонтитул нового раздела — тот же самый.
fn bare(bytes: &[u8]) -> Vec<u8> {
    let (mut out, mut at) = (Vec::new(), 0);
    while let Some(&byte) = bytes.get(at) {
        at += 1;
        match byte {
            b'{' | b'}' | b'\r' | b'\n' => {}
            b'\\' if bytes.get(at).is_some_and(u8::is_ascii_alphabetic) => {
                let from = at;
                while bytes.get(at).is_some_and(u8::is_ascii_alphabetic) {
                    at += 1;
                }
                let keep = matches!(&bytes[from..at], b"u" | b"par" | b"chpgn" | b"tab");
                while bytes.get(at).is_some_and(|byte| byte.is_ascii_digit() || *byte == b'-') {
                    at += 1;
                }
                if keep {
                    out.extend_from_slice(&bytes[from..at]);
                }
                at += usize::from(bytes.get(at) == Some(&b' '));
            }
            _ => out.push(byte),
        }
    }
    out
}

impl Reader<'_> {
    /// Прочитать группу, внутри которой мы стоим, как отдельный текст. Ответ — её место; разбор встаёт за её закрывающей скобкой.
    pub(super) fn story(&mut self, kind: Home) -> u32 {
        self.flush();
        self.settle();
        let home = self.build.place(kind);
        let state = State { to: To::Body, under: To::Body, shape: ParaStyle::PLAIN, line: (0, false), link: 0, list: 0, nest: 0, props: false, counted: false, shp: 0, ..self.now };
        let stack = replace(&mut self.stack, vec![state]);
        let (base, tables, plans, shapes) = (replace(&mut self.base, home), take(&mut self.tables), take(&mut self.plans), take(&mut self.shapes));
        let (torn, next, talks, talk) = (take(&mut self.torn), take(&mut self.break_page), take(&mut self.talks), take(&mut self.talk));
        self.now = state;
        self.deep += 1;
        self.build.enter(home);
        let _ = self.run(); // дойдёт до скобки, которая закрывает этот текст
        self.build.leave();
        self.deep -= 1;
        (self.stack, self.base, self.tables, self.plans, self.shapes) = (stack, base, tables, plans, shapes);
        (self.torn, self.break_page, self.talks, self.talk) = (torn, next, talks, talk);
        self.now = self.stack.pop().unwrap_or(state);
        home
    }
    /// Текст кончается: последний абзац знака конца не имеет, а таблица может быть не закрыта.
    pub(super) fn story_end(&mut self) {
        self.flush();
        self.settle();
        if !self.build.is_empty() || self.build.ready() == 0 {
            self.end_para();
        }
        self.stand(0);
    }
    /// Можно ли сейчас начать ещё один отдельный текст. Нельзя — группа пропускается, и об этом говорим.
    pub(super) fn may(&mut self, most: u32, lost: Lost) -> bool {
        let may = self.deep < most.min(DEEP) && !self.now.hidden;
        if !may {
            self.lost.add(lost);
            self.now.to = To::Skip;
        }
        may
    }
    /// Где кончается группа, внутри которой мы стоим.
    fn group(&self) -> &[u8] {
        let (mut at, mut deep) = (self.at, 1);
        while let Some(byte) = self.bytes.get(at) {
            match byte {
                b'\\' => at += 1,
                b'{' => deep += 1,
                b'}' => deep -= 1,
                _ => {}
            }
            if deep == 0 {
                break;
            }
            at += 1;
        }
        &self.bytes[self.at..at.min(self.bytes.len())]
    }
    /// Колонтитул: `slot` — которое из шести мест.
    pub(super) fn head(&mut self, slot: usize) {
        let text = bare(self.group());
        if let Some(known) = &self.heads[slot] {
            if *known != text {
                self.lost.add(Lost::HEADERS); // у следующего раздела он другой, а раздел у нас один
            }
            return self.now.to = To::Skip;
        }
        if !self.may(1, Lost::HEADERS) {
            return;
        }
        let home = self.story(Home::Head);
        // Word пишет все колонтитулы, даже те, которых нет: пустой — это и значит «нет».
        if self.build.drop_blank(home) {
            self.heads[slot] = Some(text);
            return;
        }
        if self.sections > 0 {
            self.lost.add(Lost::HEADERS); // раньше этого раздела колонтитулов не было, а теперь будут
        }
        self.build.doc.heads.homes[slot] = home;
        self.heads[slot] = Some(text);
    }
    pub(super) fn note(&mut self) {
        let mark = self.mark.take();
        if !self.may(1, Lost::NOTES) {
            return;
        }
        let end = self.group().trim_ascii_start().starts_with(b"\\ftnalt");
        // Номер в самой сноске ссылается на её место, а оно станет известно только сейчас — на единицу больше последнего.
        self.note_home = self.build.doc.homes.len() as u32 + 1;
        let home = self.story(Home::Note);
        self.note_home = 0;
        self.put(Object::Note { home, end, mute: mark.is_none() }, mark.unwrap_or(self.now.look));
    }
    /// Поле «номер страницы»: свой номер программа ставит сама, вместо того, что записан в файле.
    pub(super) fn settle(&mut self) {
        if let Some(object) = self.counting.take() {
            self.put(object, self.now.look);
        }
    }
    /// Поставить в абзац то, что не буква.
    pub(super) fn put(&mut self, object: Object, look: CharStyle) {
        self.flush();
        let talk = self.said();
        self.build.object(object, CharStyle { link: self.now.link, talk, ..look });
    }

    // ---- Примечания ----

    /// Набор примечаний, под которыми сейчас идут слова.
    pub(super) fn said(&mut self) -> u16 {
        for at in &self.talks {
            if !self.had.contains(at) {
                self.had.push(*at);
            }
        }
        self.talk
    }
    fn talks_changed(&mut self) {
        self.talk = self.build.doc.talks_id(self.talks.clone());
    }
    fn new_remark(&mut self, number: i32) -> Option<u16> {
        let at = u16::try_from(self.build.doc.remarks.len()).ok()?;
        self.build.doc.remarks.push(Remark::default());
        self.refs.push((number, at));
        Some(at)
    }
    /// `\atrfstart` и `\atrfend`: слова между ними — те, к которым написано примечание. Само оно придёт позже.
    pub(super) fn remark_edge(&mut self, starts: bool) {
        let number = take(&mut self.name).trim().parse().unwrap_or(-1);
        self.flush();
        if starts {
            if let Some(at) = self.new_remark(number) {
                self.talks.push(at);
            }
        } else if let Some((_, at)) = self.refs.iter().rev().find(|(one, _)| *one == number) {
            let at = *at;
            self.talks.retain(|one| *one != at);
        }
        self.talks_changed();
    }
    pub(super) fn remark_ready(&mut self) {
        let text = take(&mut self.words).trim_matches('\n').into();
        let (number, date) = take(&mut self.remark_of);
        let known = self.refs.iter().rev().find(|(one, _)| Some(*one) == number).map(|(_, at)| *at);
        let Some(at) = known.or_else(|| self.new_remark(number.unwrap_or(-1))) else { return };
        self.build.doc.remarks[usize::from(at)] = Remark { author: take(&mut self.author), date, text };
        self.flush();
        // Слова не названы — примечание к слову, за которым оно стоит.
        if !self.had.contains(&at) {
            if self.build.mark_last(at) {
                self.had.push(at);
            } else {
                self.lone = Some(at);
            }
        }
    }
}
/// Время в одном числе: минуты, часы, день, месяц, год с 1900-го — по порядку от младших битов.
pub(super) fn date_of(number: u32) -> String {
    if number == 0 {
        return String::new();
    }
    let part = |from: u32, bits: u32| number >> from & ((1 << bits) - 1);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:00Z", part(20, 9) + 1900, part(16, 4).clamp(1, 12), part(11, 5).clamp(1, 31), part(6, 5).min(23), part(0, 6).min(59))
}
pub(super) fn date_to(date: &str) -> u32 {
    let mut parts = date.split(|sign: char| !sign.is_ascii_digit()).map(|part| part.parse::<u32>().unwrap_or(0));
    let mut next = || parts.next().unwrap_or(0);
    let (year, month, day, hour, minute) = (next(), next(), next(), next(), next());
    if !(1900..2411).contains(&year) || month == 0 || month > 12 || day == 0 || day > 31 {
        return 0;
    }
    // День недели Word пишет в трёх старших битах: считаем его по формуле Сакамото.
    const SHIFTS: [u32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let turn = year - u32::from(month < 3);
    let week = (turn + turn / 4 - turn / 100 + turn / 400 + SHIFTS[month as usize - 1] + day) % 7;
    minute.min(59) | hour.min(23) << 6 | day << 11 | month << 16 | (year - 1900) << 20 | week << 29
}
