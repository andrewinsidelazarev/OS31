//! ОБХОД ПЕСНИ до игры: сколько она длится, где кончается и сколько песен в файле. Читаем только то, что меняет время: переходы, повторы,
//! скорость, темп, задержки. Заодно для каждого места порядка запоминаем время, темп и громкость — чтобы начать прямо с него.
//!
//! Песня редко кончается словом «конец»: чаще её порядок возвращается к началу. Поэтому конец — это строка, которую мы уже проходили.
use crate::{
    effects::{BREAK, BREAK_HEX, EXTENDED, JUMP, LOOP, PATTERN_DELAY, ROW_DELAY, SCREAM_SPEED, SONG_SLIDE, SONG_VOLUME, SPEED, TEMPO, TEMPO_IT},
    player::{Flow, Player, TEMPO_LEAST},
    song::{ORDER_END, Tracker, flow, quirk},
};
use os::{
    Error, Result,
    alloc::{vec, vec::Vec},
    codec::{add, room},
};

/// Место порядка: каким его застанет песня.
#[derive(Clone, Copy, Default)]
pub struct Place {
    /// Время, мс; меньше нуля — песня сюда не приходит.
    pub time: f64,
    pub tempo: i32,
    pub speed: i32,
    pub volume: i32,
    pub row: usize,
    /// В какой песне это место.
    pub part: Option<usize>,
}
/// Песня файла: места порядка, по которым она ходит, у разных песен свои.
#[derive(Clone, Copy, Default)]
pub struct Part {
    /// Откуда начинается.
    pub entry: usize,
    /// Где кончается и сколько раз пройдёт это место до конца.
    pub order: usize,
    pub row: usize,
    pub times: i32,
    /// Сколько длится, мс.
    pub length: f64,
}
/// Строк подряд в одном узоре — не больше: иначе это вечный повтор.
const ROWS: usize = 1024;
const PARTS: usize = 255;

/// Часы обхода. Тики одного темпа складываем и переводим во время разом.
struct Clock {
    time: f64,
    ticks: i32,
    rows: i32,
    tempo: i32,
    speed: i32,
}
impl Clock {
    fn now(&self) -> f64 {
        self.time + 2500.0 * f64::from(self.ticks) / f64::from(self.tempo)
    }
    /// Учесть пройденные строки: сейчас сменится скорость.
    fn count_rows(&mut self) {
        self.ticks += core::mem::take(&mut self.rows) * self.speed;
    }
    fn set_tempo(&mut self, tempo: i32) {
        self.count_rows();
        (self.time, self.ticks) = (self.now(), 0);
        self.tempo = tempo;
    }
    /// IT: темп меняется с каждым тиком строки.
    fn slide_tempo(&mut self, step: i32) {
        self.set_tempo(self.tempo);
        self.time += 2500.0 / f64::from(self.tempo);
        for _ in 1..self.speed {
            self.tempo = (self.tempo + step).clamp(0x20, 0xFF);
            self.time += 2500.0 / f64::from(self.tempo);
        }
        self.time -= 2500.0 * f64::from(self.speed) / f64::from(self.tempo); // саму строку посчитают ещё раз, по новому темпу
    }
}

impl Player {
    pub fn scan(&mut self) -> Result {
        let m = &self.m;
        let nowhere = Place { time: -1.0, tempo: m.tempo, speed: m.speed, volume: m.volume, row: 0, part: None };
        self.places = vec![nowhere; m.orders.len()];
        self.parts = Vec::new();
        let mut counts: Vec<Vec<u8>> = room(m.orders.len())?;
        for (order, count) in counts.iter_mut().enumerate() {
            *count = room(m.pattern(order).map_or(1, |pattern| pattern.rows()))?;
        }
        let mut entry = 0;
        while let Some(part) = self.scan_part(entry, self.parts.len(), &mut counts)?.or((entry == 0).then_some(Part::default())) {
            if part.length > 0.0 || self.parts.is_empty() {
                add(&mut self.parts, part)?;
            }
            let Some(next) = self.places.iter().position(|place| place.part.is_none()) else { break };
            if self.parts.len() >= PARTS {
                break;
            }
            entry = next;
        }
        // Места, с которых песня не получилась, причисляем к предыдущей.
        let mut before = 0;
        for place in &mut self.places {
            before = place.part.filter(|&part| part < self.parts.len()).unwrap_or(before);
            (place.part, place.time) = (Some(before), place.time.max(0.0));
        }
        if self.parts.iter().all(|part| part.length <= 0.0) { Err(Error::BAD_VALUE) } else { Ok(()) }
    }
    /// Пройти песню, которая начинается с этого места. `None` — играть там нечего.
    fn scan_part(&mut self, entry: usize, number: usize, counts: &mut [Vec<u8>]) -> Result<Option<Part>> {
        let m = &self.m;
        let (size, marks) = (m.orders.len(), m.has(quirk::MARKS));
        counts.iter_mut().for_each(|rows| rows.fill(0));
        let mut flow = Flow::new(m.tracks.len())?;
        let mut clock = Clock { time: 0.0, ticks: 0, rows: 0, tempo: m.tempo, speed: m.speed };
        let (mut volume, mut slide) = (m.volume, 0);
        let (mut began, mut inside, mut any, mut empty) = (0.0, false, false, 0);
        let (mut order, mut first) = (entry, true);
        let mut end = 0; // строка, на которой песня кончилась
        'song: loop {
            empty += 1;
            if empty > 512 {
                break;
            }
            if !core::mem::take(&mut first) {
                order += 1;
            }
            if order >= size {
                let restart = m.restart;
                order = if m.pattern(restart).is_some() && self.places[restart].part == Some(number) { restart } else { entry };
                if marks && m.orders[order] == ORDER_END {
                    break;
                }
            }
            let pattern = m.pattern(order);
            let last = marks && m.orders[order] == ORDER_END;
            // В чужую песню заходит только первая.
            if entry != 0 && self.places[order].part.is_some() && pattern.is_some() {
                break;
            }
            if entry == 0 || self.places[order].part.is_none() {
                self.places[order].part = Some(number);
            }
            let Some(pattern) = pattern else {
                if last {
                    order = size;
                }
                continue;
            };
            if flow.to_row >= pattern.rows() {
                flow.to_row = 0;
            }
            if m.flows(flow::PATTERN_RESETS) {
                flow.forget_loops();
            }
            if counts[order][flow.to_row] != 0 && !inside {
                end = flow.to_row;
                break;
            }
            let place = &mut self.places[order];
            if place.time < 0.0 {
                *place = Place { time: clock.now(), tempo: clock.tempo, speed: clock.speed, volume, row: flow.to_row, part: place.part };
            }
            if place.row == 0 && order != 0 && order == entry {
                began = clock.now();
            }
            let (mut row, mut rows, mut passed, mut delay) = (core::mem::take(&mut flow.to_row), pattern.rows(), 0, 0);
            while row < rows {
                clock.tempo = clock.tempo.max(TEMPO_LEAST);
                end = row;
                if passed > ROWS {
                    break 'song;
                }
                if flow.running == 0 && counts[order][row] != 0 {
                    clock.rows -= 1;
                    break 'song;
                }
                let count = &mut counts[order][row];
                *count = count.wrapping_add(1);
                (empty, any, delay) = (0, true, 0);
                if *count == 0 {
                    break 'song;
                }
                for cell in pattern.row(row) {
                    let ([one, two], [first, second]) = (cell.event.effect, cell.event.value);
                    if one == 0 && two == 0 {
                        continue;
                    }
                    let find = |kind: u8| if one == kind { Some(i32::from(first)) } else { (two == kind).then_some(i32::from(second)) };
                    if let Some(value) = find(SONG_VOLUME) {
                        volume = value.min(m.volume_top);
                    }
                    if let Some(value) = find(SONG_SLIDE) {
                        if value != 0 {
                            slide = value;
                        }
                        let (up, down) = (slide >> 4, slide & 15);
                        volume += match m.has(quirk::FINE) {
                            true if down == 15 && up != 0 => up,
                            true if up == 15 && down != 0 => -down,
                            _ => (up - down) * (clock.speed - i32::from(!m.has(quirk::SLIDE_ALWAYS))),
                        };
                    }
                    for (kind, value) in [(two, i32::from(second)), (one, i32::from(first))] {
                        if kind == SPEED && value != 0 {
                            if value < 0x20 {
                                clock.count_rows();
                                clock.speed = value;
                            } else {
                                clock.set_tempo(value);
                            }
                        }
                    }
                    if let Some(speed) = find(SCREAM_SPEED).filter(|&speed| speed != 0) {
                        clock.count_rows();
                        clock.speed = speed;
                    }
                    if let Some(tempo) = find(TEMPO).filter(|&tempo| tempo >= TEMPO_LEAST) {
                        clock.set_tempo(tempo);
                    }
                    match find(TEMPO_IT) {
                        None | Some(0) => {}
                        Some(value @ 1..16) => clock.slide_tempo(-value),
                        Some(value @ 16..32) => clock.slide_tempo(value - 16),
                        Some(tempo) => clock.set_tempo(tempo),
                    }
                    if one == ROW_DELAY {
                        let count = &mut counts[order][row];
                        *count = count.saturating_add(first & 15);
                        clock.ticks += i32::from(first & 15) * clock.speed;
                    }
                    if let Some(row) = find(BREAK_HEX) {
                        flow.leave(m, row as usize);
                    }
                    if let Some(order) = find(JUMP) {
                        flow.jump_to(m, order as usize);
                        inside &= !flow.break_row;
                    }
                    if let Some(row) = find(BREAK) {
                        flow.leave(m, (row >> 4) as usize * 10 + (row & 15) as usize);
                    }
                    if let Some(value) = find(EXTENDED) {
                        let (kind, value) = ((value >> 4) as u8, value & 15);
                        if kind == PATTERN_DELAY && (m.tracker != Tracker::ScreamTracker || delay == 0) {
                            delay = value;
                        }
                        if kind == LOOP {
                            flow.repeat(m, usize::from(cell.track), row, value);
                            if value == 0 {
                                inside = true;
                            } else if flow.loop_to.is_none() {
                                inside = false;
                            }
                        }
                    }
                }
                clock.ticks += delay * clock.speed;
                row = flow.loop_to.take().unwrap_or(row + 1);
                if core::mem::take(&mut flow.break_row) {
                    rows = 0;
                }
                clock.rows += 1;
                passed += 1;
            }
            if flow.to_row != 0 && delay != 0 {
                flow.to_row += 1;
            }
            if let Some(to) = flow.jump.take() {
                (order, first) = (to, true);
            }
            clock.count_rows();
            end = flow.to_row;
        }
        if !any {
            return Ok(None);
        }
        let row = if m.pattern(order).is_some_and(|pattern| end < pattern.rows()) { end } else { 0 };
        let times = counts.get(order).and_then(|rows| rows.get(row)).map_or(0, |&count| i32::from(count));
        clock.count_rows();
        Ok(Some(Part { entry, order, row, times, length: clock.now() - began }))
    }
}
