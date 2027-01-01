//! Виджет передачи по сети: что приходит на плату и уходит с неё, кто это делает, сколько прошло и с какой скоростью.
//!
//! ЗАЧЕМ. Компьютер не должен ничего передавать молча: человек видит и чужой доступ к своим файлам, и загрузку обновления. Поэтому плашка
//! лежит выше всего, кроме меню и вопросов, — даже над программой во весь экран. Рисунок — Codex, `design/transfer.py`.
//!
//! ОТКУДА ДАННЫЕ. Служба `net` считает байты каждого соединения, а программы рассказывают ей имена файлов (`NET_FLOWS`). Здесь решаем,
//! о чём из этого говорить: мелочь, которая кончается быстрее, чем её успеют прочитать, и радио, у которого нет конца, не показываем.
//!
//! ПЛАШКА рисуется отдельно от рабочего стола: числа на ней меняются дважды в секунду, а бегущая полоса — ещё чаще, и заново собирать
//! ради этого весь стол было бы расточительно.
use crate::canvas::{Act, Canvas};
use core::time::Duration;
use os::{
    Message, Port, PortId,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    icons,
    net::{Block, Flow, Net},
    screen::*,
    words::Words,
};

/// Короче и меньше этого не показываем: мс и байты.
const LONG: u32 = 2000;
const MUCH: u64 = 256 * 1024;
/// «Готово» висит столько, мкс.
const ENJOY: u64 = 2_000_000;
/// Спрятали — и не показываем, пока передачи не затихнут на столько: папку файлов передают по одному, с паузами.
const REST: u64 = 30_000_000;
/// Как часто спрашиваем числа и как часто двигаем полосу, у которой нет конца, мкс.
const ASK: u64 = 500_000;
const STEP: u64 = 100_000;
/// Сколько строк на плашке. Остальные — «и ещё N».
const SEEN: usize = 3;

const WIDE: i32 = 360;
const PAD: i32 = 16;
const GAP: i32 = 12;
const ROW: i32 = 60;
const NEXT: i32 = ROW + 25;
const RUN: i32 = 88;
const CROSS: i32 = 24;
/// Тень шире плашки на столько с каждой стороны; вниз она ещё и сдвинута.
pub const SHADE: i32 = 60;
const DOWN: i32 = 8;

#[derive(Clone, Copy, PartialEq, Debug)]
enum End {
    Not,
    /// Кончилась в это время.
    Done(u64),
    /// Не удалась: слово, которым об этом сказать.
    Failed(&'static str),
}
struct Row {
    flow: Flow,
    end: End,
}
/// Чья это передача: следующий файл того же гостя займёт место прежнего.
fn same(a: &Flow, b: &Flow) -> bool {
    a.client == b.client && a.comes == b.comes && a.peer.ip == b.peer.ip && a.host == b.host
}

#[derive(Default)]
pub struct Traffic {
    net: Option<(Net, Port)>,
    rows: Vec<Row>,
    /// Когда снова спросить службу; 0 — незачем, скажет сама.
    ask: u64,
    /// Служба сказала, что кого-то не пустили в сеть: об этом говорит другая плашка, `guard`.
    blocked: bool,
    /// Человек спрятал плашку; `quiet` — с какого времени не передаётся ничего.
    hidden: bool,
    quiet: u64,
}
impl Traffic {
    /// Связаться со службой, если связи нет.
    pub fn meet(&mut self) {
        if self.net.is_none()
            && let (Ok(net), Ok(port)) = (Net::open(), Port::new())
            && net.watch(&port).is_ok()
        {
            self.net = Some((net, port));
            self.ask = os::clock_us();
        }
    }
    pub fn alone(&self) -> bool {
        self.net.is_none()
    }
    /// Сообщение из порта `from` — от службы `net`?
    pub fn hears(&mut self, from: PortId, message: &Message) -> bool {
        if self.net.as_ref().is_none_or(|(_, port)| port.id() != from) {
            return false;
        }
        match message {
            Message::Gone(_) => {
                self.net = None;
                self.rows.iter_mut().filter(|row| row.end == End::Not).for_each(|row| row.end = End::Failed("flow.broken"));
                self.ask = 0;
            }
            Message::Event(event) if event.code == NET_BLOCKED => self.blocked = true,
            Message::Event(event) if event.code == NET_FLOWING && self.ask == 0 => self.ask = os::clock_us(),
            _ => {}
        }
        true
    }
    /// Кого не пустили в сеть, если об этом есть новости.
    pub fn blocks(&mut self) -> Option<Vec<Block>> {
        core::mem::take(&mut self.blocked).then(|| self.net.as_ref()?.0.blocks().ok())?
    }
    /// Через сколько на плашке что-то изменится.
    pub fn pause(&self) -> Option<Duration> {
        let now = os::clock_us();
        let run = self.shown() && self.rows.iter().take(SEEN).any(|row| row.end == End::Not && row.flow.total == 0);
        let ends = self.rows.iter().filter_map(|row| if let End::Done(at) = row.end { Some(at + ENJOY) } else { None });
        let next = ends.chain((self.ask > 0).then_some(self.ask)).chain(run.then_some(now + STEP)).min()?;
        Some(Duration::from_micros(next.saturating_sub(now).max(1000)))
    }
    /// Пора ли взглянуть и изменилось ли что-нибудь.
    pub fn tick(&mut self) -> bool {
        let now = os::clock_us();
        let before = self.rows.len();
        self.rows.retain(|row| !matches!(row.end, End::Done(at) if now >= at + ENJOY));
        let mut fresh = before != self.rows.len();
        if self.ask > 0 && now >= self.ask {
            let flows = self.net.as_ref().and_then(|(net, _)| net.flows().ok()).unwrap_or_default();
            let runs = flows.iter().any(|flow| flow.state == NET_FLOW_RUNS);
            self.ask = if runs || self.rows.iter().any(|row| row.end == End::Not) { now + ASK } else { 0 };
            self.learn(flows, now);
            fresh = true;
        }
        if self.rows.iter().any(|row| row.end == End::Not) {
            self.quiet = now;
        } else if self.hidden && now >= self.quiet + REST {
            self.hidden = false;
        }
        fresh || self.shown() && self.rows.iter().take(SEEN).any(|row| row.end == End::Not && row.flow.total == 0)
    }
    fn learn(&mut self, flows: Vec<Flow>, now: u64) {
        // О ней больше не слышно, а чем она кончилась, никто не сказал: просто убираем.
        self.rows.retain(|row| row.end != End::Not || flows.iter().any(|flow| flow.number == row.flow.number));
        for flow in flows {
            let known = self.rows.iter().position(|row| row.flow.number == flow.number);
            match (flow.state, known) {
                (NET_FLOW_RUNS, Some(at)) => self.rows[at] = Row { flow, end: End::Not },
                (NET_FLOW_RUNS, None) => {
                    let place = self.rows.iter().position(|row| row.end != End::Not && same(&row.flow, &flow));
                    match place {
                        Some(at) => self.rows[at] = Row { flow, end: End::Not },
                        None if flow.ms >= LONG && flow.done >= MUCH => self.rows.push(Row { flow, end: End::Not }),
                        None => {}
                    }
                }
                (NET_FLOW_DONE, Some(at)) if self.rows[at].end == End::Not => self.rows[at] = Row { flow, end: End::Done(now) },
                (state, Some(at)) if self.rows[at].end == End::Not => {
                    let why = match state {
                        NET_FLOW_BROKEN => "flow.broken",
                        NET_FLOW_FULL => "flow.full",
                        NET_FLOW_FAILED => "flow.failed",
                        _ => continue,
                    };
                    self.rows[at] = Row { flow, end: End::Failed(why) };
                }
                _ => {}
            }
        }
    }
    pub fn shown(&self) -> bool {
        !self.hidden && !self.rows.is_empty()
    }
    /// Плашку спрятали, а передача идёт: на панели видна стрелка. `Some(true)` — к нам.
    pub fn arrow(&self) -> Option<bool> {
        let first = self.rows.iter().find(|row| row.end == End::Not).filter(|_| self.hidden)?;
        Some(first.flow.comes)
    }
    /// Как назвать крестик и пункт меню: пока что-то передаётся, плашку только прячут, а потом — закрывают.
    pub fn turn(&self, hide: bool) -> &'static str {
        match hide {
            false => "flow.show",
            true if self.rows.iter().any(|row| row.end == End::Not) => "flow.hide",
            true => "menu.close",
        }
    }
    pub fn hide(&mut self, hide: bool) {
        if hide {
            self.rows.retain(|row| row.end == End::Not); // об оборвавшихся и законченных человек уже узнал
            self.quiet = os::clock_us();
        }
        // Закрыли то, что уже кончилось, — это не «не показывай передачи»: следующую покажем сразу.
        self.hidden = hide && !self.rows.is_empty();
    }

    // ---- Рисунок ----

    /// Место плашки: `right` и `bottom` — края места, которое она занимает.
    pub fn place(&self, right: i32, bottom: i32) -> Rect {
        let rows = self.rows.len().min(SEEN) as i32;
        let high = 2 * PAD + ROW + (rows - 1) * NEXT + if self.rows.len() > SEEN { 34 } else { 0 };
        Rect::new(right - GAP - WIDE, bottom - GAP - high, WIDE, high)
    }
    /// Тень — на своём листе, сквозь который мышь проходит к тому, что под ним.
    pub fn shade(c: &mut Canvas, size: (i32, i32)) {
        c.steps.shape(Rect::new(SHADE, SHADE + DOWN, size.0, size.1), 144 << 24, 16, 0, SHADE);
    }
    /// Сама плашка от угла своего листа. `service` — как зовут программу для человека.
    pub fn draw(&self, c: &mut Canvas, size: (i32, i32), service: &dyn Fn(&str) -> String) {
        let look = c.look;
        let whole = Rect::new(0, 0, size.0, size.1);
        c.steps.round(whole, look.pop, 16);
        c.steps.border(whole, look.edge, 16);
        for (number, row) in self.rows.iter().take(SEEN).enumerate() {
            let y = PAD + number as i32 * NEXT;
            if number > 0 {
                c.line(PAD, y - 13, WIDE - 2 * PAD);
            }
            self.row(c, y, row, service);
        }
        // Крестик виден всегда: иначе о нём никто не узнал бы.
        let cross = Rect::new(WIDE - PAD - CROSS, PAD - 5, CROSS, CROSS);
        let hot = c.zone(cross.inside(-4), Act::Traffic(true));
        c.steps.round(cross, if hot { look.hover } else { look.lift }, 6);
        c.steps.border(cross, look.edge, 6);
        c.icon(&icons::CLOSE, cross.x + 3, cross.y + 3, 18, Some(look.ink));
        if self.rows.len() > SEEN {
            let text = c.say("flow.more").replace("{}", &format!("{}", self.rows.len() - SEEN));
            c.text(SMALL, PAD, PAD + (SEEN as i32 - 1) * NEXT + ROW + 17, 20, &text, look.dim);
        }
    }
    fn row(&self, c: &mut Canvas, y: i32, row: &Row, service: &dyn Fn(&str) -> String) {
        let (look, flow) = (c.look, &row.flow);
        let (left, right) = (PAD + 28 + 12, WIDE - PAD);
        let percent = (flow.total > 0).then(|| (flow.done.min(flow.total) as u128 * 100 / u128::from(flow.total)) as i32);
        let mut tone = if flow.comes { look.green } else { look.blue };
        let mut status = percent.map_or_else(|| size_text(c.words, flow.done), |part| format!("{part} %"));
        let mut info = format!("{}{}", size_text(c.words, flow.speed.into()), c.say("flow.second"));
        match row.end {
            End::Not => {
                c.steps.round(Rect::new(PAD, y + 6, 28, 28), tone, 14);
                c.icon(if flow.comes { &icons::ARRIVE } else { &icons::DEPART }, PAD + 3, y + 9, 22, Some(look.deep));
            }
            End::Done(_) => {
                tone = look.green;
                (status, info) = (c.say("flow.done").into(), String::new());
                c.icon(&icons::TICK, PAD + 14 - 18, y + 20 - 18, 36, Some(tone));
            }
            End::Failed(why) => {
                tone = look.red;
                info = c.say(why).into();
                c.icon(&icons::WARNING, PAD, y + 6, 28, Some(tone));
            }
        }
        // Имя и число справа стоят на одной строке, служба и скорость — на другой. Числа всех строк — одним столбцом, левее крестика.
        let room = c.right(LABEL, right - CROSS - GAP, y - 5, 24, &status, if matches!(row.end, End::Done(_)) { tone } else { look.ink });
        let who = service(&flow.client);
        let title = if !flow.name.is_empty() { flow.name.clone() } else { String::from(c.say(if flow.comes { "flow.in" } else { "flow.out" })) };
        let title = c.screen.fit_file(LABEL, &title, room - GAP - left);
        c.text(LABEL, left, y - 5, 24, &title, look.ink);
        let mut room = right;
        if !info.is_empty() {
            room = c.right(SMALL, right, y + 25, 20, &info, look.dim) - 10;
        }
        let peer = if !flow.host.is_empty() { flow.host.clone() } else { format!("{}", flow.peer) };
        let peer = c.say(if flow.comes { "flow.from" } else { "flow.to" }).replace("{}", &peer);
        c.short(SMALL, Rect::new(left, y + 25, room - left, 20), &format!("{who} · {peer}"), look.dim);
        // Полоса. Сколько всего — неизвестно: по ней бежит отрезок.
        let track = Rect::new(PAD, y + ROW - 4, WIDE - 2 * PAD, 4);
        if look.light {
            c.steps.round(track, 0xBDCBE0, 2);
            c.steps.border(track, 0x9CAEC6, 2);
        } else {
            c.steps.round(track, look.edge, 2);
        }
        let part = match (row.end, percent) {
            (End::Done(_), _) => track,
            (End::Failed(_), None) => return,
            (_, Some(part)) => Rect { w: track.w * part / 100, ..track },
            (End::Not, None) => {
                let way = track.w - RUN;
                let at = (os::clock_us() / 8000 % (2 * way as u64)) as i32; // туда и обратно
                Rect::new(track.x + if at < way { at } else { 2 * way - at }, track.y, RUN, track.h)
            }
        };
        if part.w > 0 {
            c.steps.round(Rect { w: part.w.max(4), ..part }, tone, 2);
        }
    }
}

/// «3,2 МБ». Число занимает не больше трёх цифр: справа оно не должно прыгать.
fn size_text(words: &Words, size: u64) -> String {
    let (mut unit, mut tenths) = (0, (size.saturating_mul(10) + 512) / 1024);
    while tenths >= 10000 && unit < 2 {
        tenths = (tenths + 512) / 1024;
        unit += 1;
    }
    let name = words.say(["flow.kb", "flow.mb", "flow.gb"][unit]);
    if unit == 0 || tenths >= 1000 { format!("{} {name}", tenths / 10) } else { format!("{}{}{} {name}", tenths / 10, words.say("flow.point"), tenths % 10) }
}
