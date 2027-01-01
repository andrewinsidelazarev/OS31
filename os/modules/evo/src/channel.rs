//! Канал: байты между Evo и ESP по линии SPI. Железа здесь нет — оно за [`Line`], поэтому канал проверяется на ПК.
//!
//! Все действия начинает Evo. В общем буфере SPI (64 байта) лежат:
//!   байты 0…59 — запрос Evo, а потом на его месте ответ ESP;
//!   байты 60…63 — слово состояния: [есть что забрать: A5, нет: 5A][D7][версия 3][номер включения ESP].
//! Слово состояния Evo читает, когда захочет, и по нему узнаёт, что пора слать запрос.
//!
//!   запрос: [C3][номер][признаки][длина][сколько байтов готова принять][данные…][сумма]
//!   ответ:  [3C][номер][признаки][длина][сколько байтов взято][данные…][сумма]
//!
//! Номер растёт с каждым запросом. Тот же номер — повтор: ответ не дошёл, и ESP отдаёт его ещё раз, а данные второй раз не принимает.
//! Сумма — такая, что все байты вместе с ней дают FF.
//!
//! БЛОКИ. 54 байта за обмен мало, поэтому большое идёт через DMA — блоками по 512 байтов или порциями до 16384 байтов. У DMA
//! сумм нет. Блок к Evo проверяется так: она прочитала его и прислала обратно; не сошлось — он выставляется снова, трижды не сошлось —
//! уходит обычными ответами. Порцию секторов от Evo проверяют суммы самих секторов.
//!
//! БЛОК ПО ПРОСЬБЕ. Секторы для записи Evo берёт не кадрами, а сама просит по одному: запрос с признаком GIVE и данными
//! `[номер приказа][номер блока]`. Блок выставляется и сверяется как обычный, но берётся не из очереди, а у того, кто отдал приказ, и
//! ложится на Evo сразу туда, откуда пойдёт на диск: Z80 не разбирает его по байтам. Так 15 секторов доходят за 16 обменов вместо
//! восьми кадров по килобайту, которые собирались из блоков и остатков. Следующая просьба подтверждает прежний блок; о блоке «за
//! последним» Evo просит, чтобы узнать, дошёл ли последний.
//!
//! ЗАПИСЬ НА SD И NEMO. С OS.SPG 0.8 на SD и с 0.16 на Nemo одна просьба GIVE_SD на весь приказ:
//! [номер][устройство][LBA LE32][число секторов].
//! Evo возвращает данные целиком и повторяет просьбу с числом секторов 0. Только явный PORTION_OK разрешает запись.
//!
//! Конец чтения и конец записи Evo отмечает командами, и команда может пропасть в линии. Тогда блок для железа всё ещё выставлен, а приём
//! открыт, хотя Evo ушла дальше. Канал видит это по её следующему запросу и закрывает их сам.
use alloc::{collections::VecDeque, vec, vec::Vec};
use os::Mutex;

/// Провод. В ОС это драйвер evospi, на ПК — модель контроллера SPI.
pub trait Line {
    /// Байты буфера; первые четыре — последними.
    fn put(&self, offset: usize, data: &[u8]);
    /// Выставить блок для чтения через DMA.
    fn send(&self, block: &[u8]) -> bool;
    /// Открыть приём через DMA.
    fn listen(&self, size: usize) -> bool;
    /// Забрать принятое.
    fn take(&self, to: &mut [u8]) -> bool;
    /// Снять выставленный блок.
    fn drop_block(&self) -> bool;
    /// Закрыть открытый приём.
    fn drop_listen(&self) -> bool;
}

/// Данные одного кадра, не больше: и туда, и обратно.
pub const FRAME: usize = 1024;

const REQUEST: u8 = 0xC3;
const ANSWER: u8 = 0x3C;
const START: u8 = 0x5A;
const HEAD: usize = 5;
const CHUNK: usize = 54;
const BLOCK: usize = 512;
/// Перед данными порции — до восьми байтов: чья она.
const PREFIX: usize = 8;
const PORTION: usize = os::abi::EVO_SD_STORE_SECTORS as usize * BLOCK;
const _: () = assert!(os::abi::EVO_NEMO_STORE_SECTORS as usize * BLOCK <= PORTION);
const STATE_AT: usize = 60;
/// Байтов к Evo в очереди.
const QUEUE: usize = 4096;

// Признаки запроса.
const DROP_OLD: u8 = 0x01; // забыть всё, что приготовлено для Evo
const CAN_BLOCK: u8 = 0x02; // Evo может принять блок через DMA
const PORTION_DONE: u8 = 0x08; // порция записана
const PORTION_ASK: u8 = 0x10; // хочу записать порцию: данные запроса — [код кадра][длина LE16][до 8 байтов перед данными]
const GIVE: u8 = 0x20; // дай блок данных приказа: данные запроса — [номер приказа][номер блока]
const GIVE_SD: u8 = 0x40; // дай всю порцию STORE_SD, STORE_NEMO или RAM_WRITE либо подтверди её приём
const NEW_SESSION: u8 = 0x80;
// Признаки ответа.
const MORE: u8 = 0x01; // для Evo есть ещё
const TAKE_BLOCK: u8 = 0x02; // блок выставлен; данных в ответе нет
const ECHO_BAD: u8 = 0x08; // прошлый блок вернулся с ошибкой
const PORTION_READY: u8 = 0x10; // пиши порцию
const PORTION_OK: u8 = 0x20;
const PORTION_BAD: u8 = 0x40;
const PORTION_ABLE: u8 = 0x80; // порции принимаем: стоит в каждом ответе

/// Такая, что вместе с ней все байты дают FF.
fn check(data: &[u8]) -> u8 {
    !data.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte))
}
fn mix(data: &[u8]) -> u8 {
    data.iter().fold(0, |x, &byte| x ^ byte)
}
/// DMA Evo передаёт кусками по 512.
fn whole(size: usize) -> usize {
    size.next_multiple_of(BLOCK)
}

/// Что видят и другие потоки: им можно положить кадр в очередь.
struct Queue {
    bytes: VecDeque<u8>,
    /// Блок выдан, и Evo его ещё не подтвердила.
    shown: bool,
    /// Сколько байтов негодного блока осталось отдать обычными ответами.
    left: usize,
    lost_frames: u32,
}

pub struct Channel<L> {
    pub line: L,
    boot: u8,
    queue: Mutex<Queue>,
}

/// Сколько чего случилось.
#[derive(Clone, Copy, Default)]
pub struct Stats {
    pub turns: u32,
    pub repeats: u32,
    pub bad: u32,
    pub blocks: u32,
    pub bad_blocks: u32,
    pub gave_up: u32,
    pub portions: u32,
    pub bad_portions: u32,
    pub lost_ends: u32,
}

impl<L: Line> Channel<L> {
    /// `boot` — номер включения: по нему Evo узнаёт, что здесь начали сначала.
    pub fn new(line: L, boot: u8) -> Channel<L> {
        Channel { line, boot, queue: Mutex::new(Queue { bytes: VecDeque::with_capacity(QUEUE), shown: false, left: 0, lost_frames: 0 }) }
    }
    /// Сначала пустая область обмена, потом слово состояния: увидев его, Evo сразу пишет запрос.
    pub fn begin(&self) {
        self.line.put(0, &[0; STATE_AT]);
        self.publish();
    }
    fn word(&self, ready: bool) {
        self.line.put(STATE_AT, &[if ready { 0xA5 } else { 0x5A }, 0xD7, 3, self.boot]);
    }
    fn publish(&self) {
        let queue = self.queue.lock();
        self.word(!queue.bytes.is_empty() || queue.shown);
    }
    /// Кадр для Evo: `[5A][код][длина LE16][данные][XOR]`. Из любого потока; `false` — очередь полна.
    pub fn send(&self, code: u8, data: &[u8]) -> bool {
        let [low, high] = (data.len() as u16).to_le_bytes();
        let mut queue = self.queue.lock();
        if data.len() > FRAME || QUEUE - queue.bytes.len() < data.len() + 5 {
            queue.lost_frames += 1;
            return false;
        }
        queue.bytes.extend([START, code, low, high]);
        queue.bytes.extend(data);
        queue.bytes.push_back(code ^ low ^ high ^ mix(data));
        self.word(true);
        true
    }
    #[allow(dead_code)] // нужны только проверкам
    pub fn lost_frames(&self) -> u32 {
        self.queue.lock().lost_frames
    }
}

/// Evo записала в буфер.
pub struct Event {
    pub buffer: [u8; 64],
    /// С прошлого раза кончился приём блока.
    pub got: bool,
    /// Сколько принято.
    pub received: usize,
    /// Блок ещё не прочитан; приём ещё открыт.
    pub sending: bool,
    pub listening: bool,
}

#[derive(PartialEq)]
enum Expect {
    Echo,
    Portion,
}

/// Кто даёт данные приказа. Без буфера — проверить, что приказ ещё действителен, прежде чем разрешить запись.
pub type Give<'a> = dyn FnMut(&[u8], Option<&mut [u8]>) -> bool + 'a;

#[derive(Clone, Copy)]
enum Given {
    Block([u8; 2]),
    Portion([u8; 7]),
}

/// Сторона канала, у которой один хозяин — поток обмена.
pub struct Exchange {
    pub stats: Stats,
    /// Последний ответ: его же — на повтор запроса.
    answer: [u8; STATE_AT],
    answered: usize,
    /// Кадр, который собирается из байтов.
    frame: Vec<u8>,

    /// Блок или порция к Evo, плюс слово запаса для DMA.
    block: Vec<u8>,
    echo: Vec<u8>,
    sending: bool,
    listening: bool,
    /// Блок вернулся без ошибок.
    echo_good: bool,
    /// DMA не работает: до нового сеанса без блоков.
    gave_up: bool,
    tries: u8,
    /// Данные приказа выданы по просьбе и ещё не подтверждены.
    given: Option<Given>,
    /// Положительный ответ о приёме всех секторов. Если ответ потерялся, на повтор также сверяем приказ.
    confirmed: Option<[u8; 7]>,

    expect: Expect,
    /// Ждём порцию: код кадра, байты перед данными, данные.
    code: u8,
    prefix: usize,
    wanted: usize,
    arrived: usize,
    portion: Vec<u8>,
}

impl Exchange {
    pub fn new() -> Exchange {
        Exchange {
            stats: Stats::default(),
            answer: [0; STATE_AT],
            answered: 0,
            frame: Vec::with_capacity(FRAME + 5),
            block: vec![0; PORTION + 4],
            echo: vec![0; PORTION],
            sending: false,
            listening: false,
            echo_good: false,
            gave_up: false,
            tries: 0,
            given: None,
            confirmed: None,
            expect: Expect::Echo,
            code: 0,
            prefix: 0,
            wanted: 0,
            arrived: 0,
            portion: vec![0; PREFIX + PORTION],
        }
    }

    fn block_size(&self) -> usize {
        match self.given {
            Some(Given::Portion(ask)) => usize::from(ask[6]) * BLOCK,
            _ => BLOCK,
        }
    }

    /// Разобрать запрос Evo и ответить. Кадры от неё — в `frame`. Данные приказа, о которых она просит, даёт `give`.
    pub fn turn<L: Line>(&mut self, channel: &Channel<L>, event: &Event, frame: &mut dyn FnMut(u8, &[u8]), give: &mut Give) {
        (self.sending, self.listening) = (event.sending, event.listening);
        if event.got {
            if self.expect == Expect::Portion {
                self.arrived = event.received.min(whole(self.wanted));
                if self.arrived >= whole(self.wanted) && !channel.line.take(&mut self.portion[self.prefix..self.prefix + self.wanted]) {
                    self.arrived = 0;
                }
            } else {
                let size = self.block_size();
                self.echo_good = event.received >= size && channel.line.take(&mut self.echo[..size]) && self.echo[..size] == self.block[..size];
            }
        }
        let request = &event.buffer;
        if request[0] != REQUEST {
            return; // там наш же ответ
        }
        let end = HEAD + usize::from(request[3]);
        if end > HEAD + CHUNK || check(&request[..end]) != request[end] {
            self.stats.bad += 1; // не дошёл целым: Evo повторит
            return;
        }
        if request[2] & NEW_SESSION == 0 && self.answered > 0 && request[1] == self.answer[1] {
            self.stats.repeats += 1;
            // У обычной PORTION_DONE тот же бит успеха. Даже при совпадении номеров она не разрешает запись на SD.
            if self.answer[2] & PORTION_OK != 0
                && (self.confirmed.is_some() || request[2] & GIVE_SD != 0)
                && !self.confirmed.is_some_and(|ask| request[2] == GIVE_SD && is_confirmation(&ask, &request[HEAD..end]) && give(&ask, None))
            {
                self.answer[2..HEAD].copy_from_slice(&[PORTION_ABLE | ECHO_BAD, 0, request[3]]);
                self.answer[HEAD] = check(&self.answer[..HEAD]);
                self.answered = HEAD + 1;
                self.confirmed = None;
            }
        } else {
            self.stats.turns += 1;
            self.confirmed = None;
            self.reply(channel, &request[..end], frame, give);
        }
        self.prepare(channel);
        channel.line.put(0, &self.answer[..self.answered]);
        channel.publish();
    }

    /// Составить ответ на новый запрос.
    fn reply<L: Line>(&mut self, channel: &Channel<L>, request: &[u8], frame: &mut dyn FnMut(u8, &[u8]), give: &mut Give) {
        let (flags, data) = (request[2], &request[HEAD..]);
        let mut room = usize::from(request[4]).min(CHUNK);
        let mut status = PORTION_ABLE;
        if flags & NEW_SESSION != 0 {
            // Evo начала сначала: недописанный кадр и прежние неудачи к делу не относятся.
            self.gave_up = false;
            self.wanted = 0;
            self.frame.clear();
            self.answer[2] = 0;
            self.given = None;
            self.close_block(channel);
            self.close_listen(channel);
        }
        if flags & DROP_OLD != 0 {
            let mut queue = channel.queue.lock();
            queue.bytes.clear();
            queue.shown = false;
            queue.left = 0;
        }
        if flags & PORTION_DONE != 0 && flags & GIVE_SD == 0 {
            if self.wanted > 0 && self.arrived >= whole(self.wanted) {
                self.stats.portions += 1;
                status |= PORTION_OK;
                frame(self.code, &self.portion[..self.prefix + self.wanted]);
            } else {
                self.stats.bad_portions += 1;
                status |= PORTION_BAD;
                // Evo закончила или бросила, а приём открыт: следующая порция легла бы вслед за обрывком этой.
                if self.listening && self.expect == Expect::Portion {
                    self.stats.lost_ends += 1;
                    self.close_listen(channel);
                }
            }
            (self.wanted, self.arrived) = (0, 0);
        }
        // Блок, выданный по просьбе, подтверждает только следующая просьба. Пришло другое — Evo его бросила.
        if flags & (GIVE | GIVE_SD) == 0 && self.given.take().is_some() {
            self.close_block(channel);
            self.close_listen(channel);
        }
        if flags & (GIVE | GIVE_SD) != 0 {
            room = 0;
            // Блок из очереди ещё не подтверждён, и его место занято. Так не бывает: Evo берёт блоки по одному. Тогда блока по просьбе нет.
            let busy = channel.queue.lock().shown;
            if !busy {
                status |= self.give(channel, flags, data, give);
            }
        } else if flags & PORTION_ASK != 0 {
            room = 0;
            if let [code, low, high, prefix @ ..] = data {
                let wanted = usize::from(u16::from_le_bytes([*low, *high]));
                if wanted > 0 && prefix.len() <= PREFIX && whole(wanted) <= PORTION {
                    self.close_listen(channel); // открыт под возврат блока, который Evo ещё не читала: порции там тесно
                    (self.code, self.prefix, self.wanted) = (*code, prefix.len(), wanted);
                    self.portion[..prefix.len()].copy_from_slice(prefix);
                    status |= PORTION_READY;
                }
            }
        } else {
            self.read(data, frame);
        }

        let mut queue = channel.queue.lock();
        status |= self.offer_block(channel, &mut queue, flags & CAN_BLOCK != 0 && flags & (GIVE | GIVE_SD) == 0);
        let mut sent = 0;
        if status & TAKE_BLOCK == 0 {
            if queue.left > 0 {
                sent = room.min(queue.left);
                let from = BLOCK - queue.left;
                self.answer[HEAD..HEAD + sent].copy_from_slice(&self.block[from..from + sent]);
                queue.left -= sent;
                queue.shown = queue.left > 0;
            } else if !queue.shown {
                // Пока блок не подтверждён, очередь ждёт: байты должны прийти по порядку.
                sent = room.min(queue.bytes.len());
                take_bytes(&mut queue.bytes, &mut self.answer[HEAD..HEAD + sent]);
            }
        }
        if !queue.bytes.is_empty() || queue.shown {
            status |= MORE;
        }
        self.answer[..HEAD].copy_from_slice(&[ANSWER, request[1], status, sent as u8, data.len() as u8]);
        self.answer[HEAD + sent] = check(&self.answer[..HEAD + sent]);
        self.answered = HEAD + sent + 1;
    }

    /// Собрать кадры из байтов. Не сошёлся XOR или длина невозможна — ищем следующее начало 5A.
    fn read(&mut self, data: &[u8], frame: &mut dyn FnMut(u8, &[u8])) {
        for &byte in data {
            if self.frame.is_empty() && byte != START {
                continue;
            }
            self.frame.push(byte);
            let [_, code, low, high, body @ ..] = &self.frame[..] else { continue };
            let size = usize::from(u16::from_le_bytes([*low, *high]));
            if size > FRAME {
                self.frame.clear();
            } else if let Some((sum, body)) = body.split_last()
                && body.len() == size
            {
                if code ^ low ^ high ^ mix(body) == *sum {
                    frame(*code, body);
                }
                self.frame.clear();
            }
        }
    }

    /// Что сказать про блок: прежний ещё не подтверждён — разобраться с ним, иначе взять новый, если набралось.
    fn offer_block<L: Line>(&mut self, channel: &Channel<L>, queue: &mut Queue, asked: bool) -> u8 {
        if queue.shown && queue.left == 0 {
            // Прошлый ответ велел взять блок, и вот Evo снова спрашивает: значит, она его прочитала и прислала обратно.
            let back = asked && self.answer[2] & TAKE_BLOCK != 0;
            if back && (self.sending || self.listening) {
                self.stats.lost_ends += 1;
                self.close_block(channel);
                self.close_listen(channel);
            }
            if self.echo_good {
                queue.shown = false;
            } else if asked {
                if !back && self.sending {
                    return TAKE_BLOCK; // ещё не прочитан
                }
                self.stats.bad_blocks += 1;
                self.tries += 1;
                if self.tries < 3 {
                    return TAKE_BLOCK | ECHO_BAD;
                }
                self.stats.gave_up += 1;
                self.gave_up = true;
                queue.left = BLOCK;
                return ECHO_BAD;
            }
        }
        if !asked || queue.shown || self.gave_up || queue.bytes.len() < BLOCK {
            return 0;
        }
        self.close_block(channel); // блок прежнего сеанса, который Evo уже не прочитает
        take_bytes(&mut queue.bytes, &mut self.block[..BLOCK]);
        queue.shown = true;
        self.tries = 0;
        self.stats.blocks += 1;
        TAKE_BLOCK
    }
    /// Evo просит блок данных приказа. Прежний, если он был, она этим подтверждает: вернулся верным — выставляем тот, о котором
    /// просит; нет — прежний ещё раз (ответ с ECHO_BAD), а после трёх неудач отказываем. Блока может и не оказаться (ответ без
    /// TAKE_BLOCK): так Evo, попросив блок «за последним», узнаёт, что последний дошёл.
    fn give<L: Line>(&mut self, channel: &Channel<L>, flags: u8, ask: &[u8], give: &mut Give) -> u8 {
        if let Some(previous) = self.given.take() {
            // Конец чтения или записи мог пропасть в линии: блок ещё выставлен, приём открыт. Закрыть самим.
            if self.sending || self.listening {
                self.stats.lost_ends += 1;
                self.close_block(channel);
                self.close_listen(channel);
            }
            // Просят следующий по порядку — значит, речь о том же приказе. Иначе Evo начала заново, и прежний блок ей не нужен.
            let follows = match previous {
                Given::Block([order, index]) => flags == GIVE && ask == [order, index.wrapping_add(1)],
                Given::Portion(sent) => flags == GIVE_SD && is_confirmation(&sent, ask),
            };
            if follows {
                if !self.echo_good {
                    self.stats.bad_blocks += 1;
                    self.tries += 1;
                    if self.tries >= 3 {
                        return ECHO_BAD;
                    }
                    self.given = Some(previous);
                    return TAKE_BLOCK | ECHO_BAD; // по-прежнему в self.block
                }
                if let Given::Portion(sent) = previous {
                    if !give(&sent, None) {
                        return ECHO_BAD;
                    }
                    self.confirmed = Some(sent);
                    return PORTION_OK;
                }
            }
        }
        let (given, size) = match (flags, ask) {
            (GIVE, &[order, index]) => (Given::Block([order, index]), BLOCK),
            (GIVE_SD, &[order, device, a, b, c, d, count]) if count > 0 && usize::from(count) * BLOCK <= PORTION => {
                (Given::Portion([order, device, a, b, c, d, count]), usize::from(count) * BLOCK)
            }
            _ => return ECHO_BAD,
        };
        if !give(ask, Some(&mut self.block[..size])) {
            return 0;
        }
        self.given = Some(given);
        self.tries = 0;
        self.stats.blocks += 1;
        TAKE_BLOCK
    }
    fn close_block<L: Line>(&mut self, channel: &Channel<L>) {
        if self.sending && channel.line.drop_block() {
            self.sending = false;
        }
    }
    fn close_listen<L: Line>(&mut self, channel: &Channel<L>) {
        if self.listening && channel.line.drop_listen() {
            self.listening = false;
        }
    }

    /// Приготовить DMA до того, как Evo увидит ответ: увидев его, она начнёт сразу. На повтор — то же самое.
    fn prepare<L: Line>(&mut self, channel: &Channel<L>) {
        let status = self.answer[2];
        if status & TAKE_BLOCK != 0 {
            self.echo_good = false;
            self.expect = Expect::Echo;
            let size = self.block_size();
            self.block[size..size + 4].fill(0);
            self.sending = self.sending || channel.line.send(&self.block[..size + 4]);
            self.listening = self.listening || channel.line.listen(size + 4);
        }
        if status & PORTION_READY != 0 {
            self.expect = Expect::Portion;
            self.arrived = 0;
            self.listening = self.listening || channel.line.listen(whole(self.wanted) + 4);
        }
    }
}

fn is_confirmation(sent: &[u8; 7], ask: &[u8]) -> bool {
    ask.len() == 7 && ask[..6] == sent[..6] && ask[6] == 0
}

/// Забрать из очереди столько байтов, сколько влезает в `to`: они там есть.
fn take_bytes(queue: &mut VecDeque<u8>, to: &mut [u8]) {
    let (first, second) = queue.as_slices();
    let part = first.len().min(to.len());
    to[..part].copy_from_slice(&first[..part]);
    let rest = to.len() - part;
    to[part..].copy_from_slice(&second[..rest]);
    queue.drain(..to.len());
}
