//! Звук по Classic: как о нём договариваются (AVDTP) и как его везут (A2DP).
//!
//! У каждой стороны есть «концы» — источники и приёмники звука, каждый со своим номером. У нас их два: источник, он кормит наушники, и
//! приёмник, он слушает телефон. Договор идёт по отдельному каналу и всегда в одном порядке: какие у тебя концы → что умеет этот → вот вид
//! звука → открываем канал → начали → остановились. Начать каждый шаг может любая сторона, поэтому у конца есть состояние, [`Stage`], а не
//! сценарий: просит устройство — меняем состояние мы, просим мы — меняем, когда оно согласилось.
//!
//! Звук едет пакетами по несколько кадров SBC. Наушники держат запас на 100–200 мс и играют по своим часам, а мы шлём пакеты по своим.
use crate::{
    air,
    fault::{Bytes, Done, Fault},
    host::Os,
    known::Device,
    link::{AVCTP, AVDTP, Channel, Link},
    remote::Remote,
    run::{after, at, now, passed, pause, race, stir, until, within},
    sbc::{self, Decoder, Encoder, Format},
    speaker::{Output, Stream},
};
use core::{
    cell::{Cell, RefCell},
    slice,
    time::Duration,
};
use os::{
    abi::*,
    alloc::{boxed::Box, format, rc::Rc, string::String, vec, vec::Vec},
};

/// Что устройство умеет делать со звуком: играть наш, присылать свой. И надевают ли его на голову.
pub const PLAYS: u8 = 1;
pub const SENDS: u8 = 2;
pub const EARS: u8 = 4;

/// Наши концы: номер в договоре на единицу больше.
const OUT: usize = 0;
const IN: usize = 1;

const DISCOVER: u8 = 1;
const ABILITIES: u8 = 2;
const CONFIGURE: u8 = 3;
const CONFIGURATION: u8 = 4;
const RECONFIGURE: u8 = 5;
const OPEN: u8 = 6;
const START: u8 = 7;
const CLOSE: u8 = 8;
const SUSPEND: u8 = 9;
const ABORT: u8 = 0x0A;
const ALL_ABILITIES: u8 = 0x0C;
const DELAY: u8 = 0x0D;

/// Части договора: звук идёт отдельным каналом; вид сжатия; «скажу, с какой задержкой играю».
const TRANSPORT: u8 = 1;
const CODEC: u8 = 7;
const REPORTS_DELAY: u8 = 8;

/// Отказы.
const BAD_LENGTH: u8 = 0x11;
const BAD_END: u8 = 0x12;
const IN_USE: u8 = 0x13;
const UNSUITABLE: u8 = 0x29;
const BAD_STATE: u8 = 0x31;

/// Обычная задержка наушников и наша, когда звук принимаем: половина запаса потока и ЦАП; мс.
const USUAL_DELAY: u32 = 150;
const OUR_DELAY: u16 = 150;
/// Больше разрядов на кадр не просим: 328 кбит/с, и эфира ещё хватает на Wi-Fi и мышь.
const POOL: u8 = 53;
/// Меньше этого в тесном эфире не тратим: дальше потери уже слышнее провалов.
const THIN: u8 = 22;

/// Щедрость: сколько разрядов тратить на кадр звука.
///
/// В эфире бывает тесно: рядом скачивают по Wi-Fi, или наушники ушли в другую комнату, и пакеты приходится повторять. Тогда они копятся в
/// очереди, и если ничего не менять, звук прервётся. Поэтому, когда очередь растёт, сжимаем сильнее: пакетов становится меньше, и они успевают.
/// Отпустило — понемногу возвращаем прежнее. Наушникам говорить об этом не нужно: число разрядов написано в каждом кадре.
struct Thrift {
    most: u8,
    least: u8,
    now: u8,
    /// Когда в последний раз было тесно или меняли щедрость; мкс.
    since: u64,
    /// До чего доходило.
    lowest: u8,
}
impl Thrift {
    fn new(most: u8, least: u8) -> Thrift {
        Thrift { most, least: least.max(THIN).min(most), now: most, since: 0, lowest: most }
    }
    /// `queue` — сколько пакетов ждёт эфира. Ответ — переменилась ли щедрость.
    fn look(&mut self, queue: usize, now: u64) -> bool {
        let before = self.now;
        if queue >= 5 && now >= self.since + 300_000 {
            self.now = (self.now / 4 * 3).max(self.least);
            self.since = now;
        } else if queue >= 3 {
            self.since = self.since.max(now.saturating_sub(300_000)); // ещё тесно: время покоя считается заново
        } else if self.now < self.most && now >= self.since + 10_000_000 {
            self.now = (self.now + 6).min(self.most);
            self.since = now;
        }
        self.lowest = self.lowest.min(self.now);
        before != self.now
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Idle,
    /// Договорились о виде звука.
    Agreed,
    /// Ждём, что устройство откроет канал для него.
    Opening,
    Open,
    Playing,
}
/// Один наш конец.
struct End {
    stage: Cell<Stage>,
    /// Номер конца на той стороне.
    theirs: Cell<u8>,
    format: Cell<Format>,
    /// Меньше разрядов на кадр договор не разрешает.
    least: Cell<u8>,
    /// Канал со звуком.
    media: RefCell<Option<Rc<Channel>>>,
}
impl End {
    fn settle(&self, (format, least): (Format, u8)) {
        self.format.set(format);
        self.least.set(least);
    }
    fn reset(&self) {
        self.stage.set(Stage::Idle);
        self.media.replace(None);
        stir();
    }
}

struct Talk<'a> {
    os: Os,
    device: &'a Device,
    link: &'a Rc<Link>,
    /// Каналы договора: обычно один, а два — если обе стороны открыли его сразу.
    signals: RefCell<Vec<Rc<Channel>>>,
    label: Cell<u8>,
    /// Ответ на наш вопрос под этим номером.
    answer: RefCell<Option<(u8, Done<Vec<u8>>)>>,
    ends: [End; 2],
    remote: Remote<'a>,
    /// Наушники, какими их знает служба audio, и сколько мс проходит, пока они сыграют присланное.
    output: RefCell<Option<Rc<Output>>>,
    late: Cell<u32>,
    /// Наушники сами остановили звук: раньше этого часа не предлагать его снова.
    rest: Cell<u64>,
    /// Звук с телефона.
    stream: RefCell<Option<Stream>>,
    decoder: RefCell<Box<Decoder>>,
    /// Телефон хочет знать нашу задержку: тогда губы в его видео совпадут со словами.
    curious: Cell<bool>,
    /// Каналов нет, и если не появятся до этого часа — прощаемся.
    patience: Cell<u64>,
}

/// Вести звук, пока есть связь. Связь уже шифруется.
pub async fn serve(os: Os, device: &Device, link: &Rc<Link>) -> Done {
    let end = || End { stage: Cell::new(Stage::Idle), theirs: Cell::new(0), format: Cell::new(BEST), least: Cell::new(2), media: RefCell::default() };
    let talk = Talk {
        os,
        device,
        link,
        signals: RefCell::default(),
        label: Cell::new(0),
        answer: RefCell::default(),
        ends: [end(), end()],
        remote: Remote::new(os, &device.name),
        output: RefCell::default(),
        late: Cell::new(USUAL_DELAY),
        rest: Cell::new(0),
        stream: RefCell::default(),
        decoder: RefCell::new(Box::new(Decoder::new())),
        curious: Cell::new(false),
        patience: Cell::new(after(Duration::from_secs(20))),
    };
    let done = race(vec![
        Box::pin(until(|| talk.turn())),
        Box::pin(talk.begin()),
        Box::pin(talk.manage()),
        Box::pin(talk.play()),
        Box::pin(air::suit(os, link, || talk.sounds())),
    ])
    .await;
    done
}
impl Drop for Talk<'_> {
    fn drop(&mut self) {
        self.output.take().inspect(|output| self.os.speaker.hide(output));
        self.stream.take().inspect(|stream| self.os.speaker.close(stream));
    }
}

const BEST: Format = Format { rate: 2, blocks: 16, mode: sbc::JOINT, snr: false, bands: 8, bitpool: POOL };

/// Части договора: номер и содержимое.
fn parts(data: &[u8]) -> Vec<(u8, &[u8])> {
    let (mut rest, mut out) = (Bytes(data), Vec::new());
    while let (Ok(kind), Ok(size)) = (rest.byte(), rest.byte()) {
        let Ok(body) = rest.take(size.into()) else { break };
        out.push((kind, body));
    }
    out
}
/// Возможности SBC — это разряды: по одному на каждую частоту, число каналов, длину кадра. Нужны только четыре байта после вида сжатия.
fn sbc_part(parts: &[(u8, &[u8])]) -> Option<[u8; 4]> {
    match parts.iter().find(|part| part.0 == CODEC)?.1 {
        &[0, 0, a, b, c, d] => Some([a, b, c, d]), // звук, сжатие SBC
        _ => None,
    }
}
/// Выбрать лучшее из того, что умеет та сторона.
fn choose(able: [u8; 4], end: usize) -> Option<[u8; 4]> {
    let first = |byte: u8, list: &[u8]| list.iter().copied().find(|bit| byte & bit != 0);
    let rates: &[u8] = if end == OUT { &[0x20, 0x10] } else { &[0x20, 0x10, 0x40, 0x80] };
    let mode = first(able[0], &[1, 2, 4, 8])?;
    let bands = first(able[1], if end == OUT { &[4] } else { &[4, 8] })?;
    let least = able[2].max(2);
    let most = able[3].min(if mode >= 4 { 31 } else { POOL });
    (least <= most).then_some([first(able[0], rates)? | mode, first(able[1], &[0x10, 0x20, 0x40, 0x80])? | bands | first(able[1], &[1, 2])?, least, most])
}
/// Вид звука, о котором договорились: каждого разряда ровно по одному. И меньше скольких разрядов на кадр тратить нельзя.
fn agreed([kind, shape, least, most]: [u8; 4], end: usize) -> Option<(Format, u8)> {
    let one = |half: u8| (half.count_ones() == 1).then(|| half.leading_zeros() as u8 - 4);
    let format = Format {
        rate: one(kind >> 4)?,
        mode: one(kind & 15)?,
        blocks: one(shape >> 4)? * 4 + 4,
        bands: match shape >> 2 & 3 {
            2 => 4,
            1 => 8,
            _ => return None,
        },
        snr: match shape & 3 {
            1 => false,
            2 => true,
            _ => return None,
        },
        bitpool: most.min(if kind & 12 != 0 { 31 } else { POOL }).max(least),
    };
    (least <= most && format.good() && (end == IN || format.bands == 8 && format.rate >= 2)).then_some((format, least))
}

impl Talk<'_> {
    // ---- Что пришло ----

    /// Разобрать всё новое. `Some` — разговаривать больше не о чем.
    fn turn(&self) -> Option<Done> {
        if self.link.secure.get() {
            while let Some(channel) = self.link.waiting(AVDTP) {
                self.link.agree(self.os, &channel);
                match self.ends.iter().find(|end| end.stage.get() == Stage::Opening) {
                    Some(end) => {
                        end.media.replace(Some(channel));
                        end.stage.set(Stage::Open);
                    }
                    None => self.signals.borrow_mut().push(channel),
                }
                stir();
            }
            while let Some(channel) = self.link.waiting(AVCTP) {
                self.link.agree(self.os, &channel);
                self.remote.meet(channel);
            }
        }
        let next = || self.signals.borrow().iter().find_map(|channel| channel.inbox.pop().map(|data| (channel.clone(), data)));
        while let Some((channel, data)) = next() {
            if self.signal(&channel, &data).is_err() {
                os::warn!("{}: a broken message about the sound", self.device.name);
            }
        }
        while let Some((channel, data)) = self.remote.next() {
            if self.remote.message(self.link, &channel, &data).is_err() {
                os::warn!("{}: a broken message of the remote control", self.device.name);
            }
        }
        for end in &self.ends {
            if end.media.borrow().as_ref().is_some_and(|channel| channel.closed()) {
                end.reset();
            }
        }
        let sound = || self.ends[IN].media.borrow().as_ref().and_then(|channel| channel.inbox.pop());
        while let Some(data) = sound() {
            self.hear(&data);
        }
        if self.ends[IN].stage.get() == Stage::Idle {
            self.stream.take().inspect(|stream| self.os.speaker.close(stream));
        }
        self.signals.borrow_mut().retain(|channel| !channel.closed());
        if self.link.talks() {
            self.patience.set(after(Duration::from_secs(20)));
        }
        passed(self.patience.get()).then_some(Ok(()))
    }

    // ---- Договор ----

    fn signal(&self, channel: &Channel, data: &[u8]) -> Done {
        let mut rest = Bytes(data);
        let (head, code) = (rest.byte()?, rest.byte()? & 0x3F);
        if head & 0x0C != 0 {
            return Err(Fault::Odd); // сообщение кусками. Наш предел длины велик, и так никто не делает
        }
        match head & 3 {
            0 => {
                let (kind, body) = match self.asked(code, rest.0) {
                    Some(Ok(body)) => (2, body),
                    Some(Err(body)) => (3, body),
                    None => (1, Vec::new()), // такого не умеем
                };
                channel.send(self.os, self.link, &[&[head & 0xF0 | kind, code][..], &body].concat());
            }
            kind => {
                let done = if kind == 2 { Ok(rest.0.into()) } else { Err(Fault::Sound(rest.0.last().copied().unwrap_or(0))) };
                self.answer.replace(Some((head >> 4, done)));
            }
        }
        stir();
        Ok(())
    }
    /// Просьба устройства. Ответ — согласие или отказ, со своими данными.
    fn asked(&self, code: u8, body: &[u8]) -> Option<Result<Vec<u8>, Vec<u8>>> {
        let end = |byte: Option<&u8>| byte.and_then(|byte| self.ends.get(usize::from(byte >> 2).wrapping_sub(1)));
        let index = |byte: u8| usize::from(byte >> 2).wrapping_sub(1);
        Some(match code {
            DISCOVER => {
                Ok((0..2).flat_map(|i| [(i as u8 + 1) << 2 | u8::from(self.ends[i].stage.get() != Stage::Idle) << 1, if i == IN { 8 } else { 0 }]).collect())
            }
            ABILITIES | ALL_ABILITIES => match body {
                [number] if index(*number) <= IN => {
                    let kinds = if index(*number) == OUT { [0x3F, 0xF7] } else { [0xFF, 0xFF] };
                    let mut able = vec![TRANSPORT, 0, CODEC, 6, 0, 0, kinds[0], kinds[1], 2, POOL];
                    if code == ALL_ABILITIES {
                        able.extend([REPORTS_DELAY, 0]);
                    }
                    Ok(able)
                }
                _ => Err(vec![BAD_END]),
            },
            CONFIGURE => match body {
                [ours, theirs, wish @ ..] => match end(Some(ours)) {
                    None => Err(vec![0, BAD_END]),
                    Some(end) if end.stage.get() != Stage::Idle => Err(vec![0, IN_USE]),
                    Some(end) => self.configured(end, index(*ours), wish).map(|()| {
                        end.theirs.set(theirs >> 2);
                        end.stage.set(Stage::Agreed);
                        self.curious.set(index(*ours) == IN && parts(wish).iter().any(|part| part.0 == REPORTS_DELAY));
                        Vec::new()
                    }),
                },
                _ => Err(vec![0, BAD_LENGTH]),
            },
            RECONFIGURE => match (end(body.first()), body) {
                (Some(end), [ours, wish @ ..]) if end.stage.get() == Stage::Open => self.configured(end, index(*ours), wish).map(|()| Vec::new()),
                (Some(_), _) => Err(vec![0, BAD_STATE]),
                (None, _) => Err(vec![0, BAD_END]),
            },
            CONFIGURATION => match end(body.first()) {
                Some(end) if end.stage.get() != Stage::Idle => {
                    let format = end.format.get();
                    let bands = if format.bands == 8 { 4 } else { 8 } | if format.snr { 2 } else { 1 };
                    Ok(vec![TRANSPORT, 0, CODEC, 6, 0, 0, 0x80 >> format.rate | 8 >> format.mode, 0x80 >> (format.blocks / 4 - 1) | bands, 2, format.bitpool])
                }
                Some(_) => Err(vec![BAD_STATE]),
                None => Err(vec![BAD_END]),
            },
            OPEN => match end(body.first()) {
                Some(end) if end.stage.get() == Stage::Agreed => {
                    end.stage.set(Stage::Opening);
                    Ok(Vec::new())
                }
                Some(_) => Err(vec![BAD_STATE]),
                None => Err(vec![BAD_END]),
            },
            // «Начинаем» и «остановились» — можно сразу о нескольких концах.
            START | SUSPEND => {
                let (from, to) = if code == START { (Stage::Open, Stage::Playing) } else { (Stage::Playing, Stage::Open) };
                let wrong = body.iter().find_map(|number| match end(Some(number)) {
                    Some(end) if end.stage.get() == from => None,
                    Some(_) => Some(vec![*number, BAD_STATE]),
                    None => Some(vec![*number, BAD_END]),
                });
                match wrong {
                    Some(wrong) => Err(wrong),
                    None if body.is_empty() => Err(vec![0, BAD_LENGTH]),
                    None => {
                        body.iter().filter_map(|number| end(Some(number))).for_each(|end| end.stage.set(to));
                        if code == SUSPEND && self.ends[OUT].stage.get() == Stage::Open {
                            self.rest.set(after(Duration::from_secs(3)));
                        }
                        Ok(Vec::new())
                    }
                }
            }
            CLOSE | ABORT => match end(body.first()) {
                Some(end) if code == ABORT || matches!(end.stage.get(), Stage::Open | Stage::Playing) => {
                    end.reset(); // канал закроет тот, кто просит
                    Ok(Vec::new())
                }
                Some(_) => Err(vec![BAD_STATE]),
                None => Err(vec![BAD_END]),
            },
            DELAY => match body {
                [_, high, low] => {
                    self.late.set((u32::from(u16::from_be_bytes([*high, *low])) / 10).min(2000)); // в сообщении — десятые доли мс
                    Ok(Vec::new())
                }
                _ => Err(vec![BAD_LENGTH]),
            },
            _ => return None,
        })
    }
    /// Подходит ли нам предложенный вид звука.
    fn configured(&self, end: &End, index: usize, wish: &[u8]) -> Result<(), Vec<u8>> {
        let wish = parts(wish);
        if let Some(strange) = wish.iter().find(|part| !matches!(part.0, TRANSPORT | CODEC | REPORTS_DELAY)) {
            return Err(vec![strange.0, UNSUITABLE]);
        }
        end.settle(sbc_part(&wish).and_then(|kind| agreed(kind, index)).ok_or(vec![CODEC, UNSUITABLE])?);
        Ok(())
    }

    /// Попросить устройство.
    async fn ask(&self, code: u8, body: &[u8]) -> Done<Vec<u8>> {
        let channel = self.signals.borrow().first().cloned().ok_or(Fault::Gone)?;
        let channel = self.link.opened(channel).await?;
        let label = self.label.replace((self.label.get() + 1) & 15);
        self.answer.replace(None);
        channel.send(self.os, self.link, &[&[label << 4, code][..], body].concat());
        within(Duration::from_secs(8), until(|| self.answer.borrow_mut().take_if(|answer| answer.0 == label).map(|answer| answer.1))).await
    }
    fn busy(&self) -> bool {
        self.ends.iter().any(|end| end.stage.get() != Stage::Idle)
    }
    /// Договориться самим, если устройство не предложит первым.
    async fn begin(&self) -> Done {
        // Кто звал, тот обычно и предлагает. Телефон и компьютер предлагают всегда.
        let first = match self.link.ours {
            true if self.device.sound & PLAYS != 0 => 0,
            true => 2,
            false => 3,
        };
        for seconds in [first, 4, 15] {
            let _ = within(Duration::from_secs(seconds), until(|| self.busy().then_some(Ok(())))).await;
            if self.busy() {
                break;
            }
            match self.propose().await {
                Ok(()) => break,
                Err(why) => os::info!("{}: no agreement about the sound yet: {why:?}", self.device.name),
            }
        }
        core::future::pending().await
    }
    async fn propose(&self) -> Done {
        if self.signals.borrow().is_empty() {
            let channel = self.link.open(self.os, AVDTP).await?;
            self.signals.borrow_mut().push(channel);
        }
        let list = self.ask(DISCOVER, &[]).await?;
        // Концы: номер, занят ли, звук ли это, приёмник ли.
        let free: Vec<(u8, bool)> =
            list.as_chunks::<2>().0.iter().filter(|end| end[0] & 2 == 0 && end[1] >> 4 == 0).map(|end| (end[0] >> 2, end[1] & 8 != 0)).collect();
        let mut done = Err(Fault::Odd);
        for index in [OUT, IN] {
            // Наушникам — наш звук. Телефон и компьютер умеют и то и другое.
            let able = self.device.sound & if index == OUT { PLAYS } else { SENDS } != 0;
            if !able || index == IN && done.is_ok() && self.device.kind == BLUETOOTH_SOUND as u8 {
                continue;
            }
            for &(theirs, _) in free.iter().filter(|end| end.1 == (index == OUT)) {
                match self.join(index, theirs).await {
                    Ok(()) => {
                        done = Ok(());
                        break;
                    }
                    Err(Fault::Sound(_) | Fault::Odd) => {} // другое сжатие; может быть, подойдёт следующий
                    Err(why) => return Err(why),
                }
            }
        }
        done
    }
    /// Соединить наш конец с этим концом устройства.
    async fn join(&self, index: usize, theirs: u8) -> Done {
        let (end, name) = (&self.ends[index], theirs << 2);
        let able = match self.ask(ALL_ABILITIES, &[name]).await {
            Err(Fault::Sound(_)) => self.ask(ABILITIES, &[name]).await?, // устройство старше 2010 года
            other => other?,
        };
        let able = parts(&able);
        let choice = sbc_part(&able).and_then(|able| choose(able, index)).ok_or(Fault::Odd)?;
        let mut wish = vec![name, (index as u8 + 1) << 2, TRANSPORT, 0, CODEC, 6, 0, 0];
        wish.extend(choice);
        let reports = able.iter().any(|part| part.0 == REPORTS_DELAY);
        if reports {
            wish.extend([REPORTS_DELAY, 0]);
        }
        if end.stage.get() != Stage::Idle {
            return Err(Fault::Odd); // устройство опередило
        }
        self.ask(CONFIGURE, &wish).await?;
        if end.stage.get() != Stage::Idle {
            // Предложили друг другу одновременно, и обе стороны согласились. Уступим: откроет канал она. А если передумает — откроем мы.
            let _ = within(Duration::from_secs(3), until(|| (end.stage.get() != Stage::Agreed).then_some(Ok(())))).await;
            match end.stage.get() {
                Stage::Agreed => {}
                Stage::Idle => return Err(Fault::Odd),
                _ => return Ok(()),
            }
        } else {
            end.settle(agreed(choice, index).ok_or(Fault::Odd)?);
        }
        end.theirs.set(theirs);
        end.stage.set(Stage::Agreed);
        self.curious.set(index == IN && reports);
        let open = async {
            self.ask(OPEN, &[name]).await?;
            self.link.open(self.os, AVDTP).await
        };
        match open.await {
            Ok(channel) => {
                end.media.replace(Some(channel));
                end.stage.set(Stage::Open);
                stir();
                Ok(())
            }
            Err(why) => {
                end.reset();
                let _ = self.ask(ABORT, &[name]).await;
                Err(why)
            }
        }
    }

    // ---- Поручения ----

    /// Выход, громкость, задержка: всё, что делается по одному и с ответами.
    async fn manage(&self) -> Done {
        enum Chore {
            Greet,
            Show,
            Part,
            Delay,
            Volume(u32),
            Turned(u8),
        }
        let open = |index: usize| matches!(self.ends[index].stage.get(), Stage::Open | Stage::Playing);
        let (mut greeted, mut again, mut own) = (false, 0, false);
        loop {
            let chore = until(|| {
                let output = self.output.borrow();
                match &*output {
                    _ if self.curious.get() && open(IN) => Some(Chore::Delay),
                    _ if !greeted && (open(OUT) || open(IN)) => Some(Chore::Greet),
                    Some(_) if !open(OUT) => Some(Chore::Part),
                    None if open(OUT) => Some(Chore::Show),
                    Some(output) if !output.shown() && passed(again) => Some(Chore::Show),
                    Some(output) if own && output.shown() => output.volume.take().map(Chore::Volume).or_else(|| self.remote.turned.take().map(Chore::Turned)),
                    _ => self.remote.turned.take().map(Chore::Turned),
                }
            })
            .await;
            match chore {
                Chore::Delay => {
                    self.curious.set(false);
                    let [high, low] = (OUR_DELAY * 10).to_be_bytes();
                    let _ = self.ask(DELAY, &[self.ends[IN].theirs.get() << 2, high, low]).await;
                }
                Chore::Greet => {
                    greeted = true;
                    own = self.remote.begin(self.link).await.is_ok() && open(OUT);
                }
                Chore::Show => {
                    let output = self.output.borrow().clone().unwrap_or_else(|| {
                        // Постоянное имя: по нему служба audio помнит громкость именно этих наушников.
                        let id = self.device.peer.address.iter().rev().fold(String::from("bt-"), |id, byte| id + &format!("{byte:02x}"));
                        self.os.speaker.output(id, &self.device.name, self.device.sound & EARS != 0, self.ends[OUT].format.get().hertz(), own)
                    });
                    again = after(Duration::from_secs(5)); // службы audio нет или она занята: попробовать позже
                    if let Err(why) = self.os.speaker.show(&output) {
                        os::warn!("{}: the audio service does not take it: {why}", self.device.name);
                    }
                    self.output.replace(Some(output));
                }
                Chore::Part => drop(self.output.take().inspect(|output| self.os.speaker.hide(output))),
                Chore::Volume(volume) => {
                    let _ = self.remote.set_volume(self.link, ((volume * 127 + 50) / 100) as u8).await;
                }
                Chore::Turned(level) => {
                    let tell = |level: u8| {
                        let volume = (u32::from(level) * 100 + 63) / 127;
                        match self.output.borrow().as_ref().filter(|_| own) {
                            Some(output) => self.os.speaker.turned(output, volume),
                            None => self.stream.borrow().iter().for_each(|stream| self.os.speaker.level(stream, volume)),
                        }
                    };
                    tell(level);
                    // Наушники сообщают о перемене один раз, и просить их надо снова. Пока просим, ручку могли повернуть ещё: в ответе —
                    // громкость, какая она сейчас.
                    if own
                        && let Ok(now) = self.remote.follow(self.link).await
                        && now != level
                    {
                        tell(now);
                    }
                }
            }
        }
    }

    // ---- Мы играем, наушники слушают ----

    async fn play(&self) -> Done {
        let end = &self.ends[OUT];
        // Отказов подряд. Служба audio ждёт шесть секунд и отдаёт звук другому выходу, а вернёт, когда мы сами придём за ним.
        let mut refused = 0;
        loop {
            let look = || self.output.borrow().clone().filter(|output| (output.wanted() || refused != 0) && passed(self.rest.get()));
            let output = until(|| look().filter(|_| matches!(end.stage.get(), Stage::Open | Stage::Playing))).await;
            let name = [end.theirs.get() << 2];
            if end.stage.get() == Stage::Open {
                if let Err(why) = self.ask(START, &name).await {
                    if refused == 0 {
                        os::warn!("{} does not start to play: {why:?}", self.device.name);
                    }
                    self.rest.set(after(Duration::from_secs(1 << refused.min(4))));
                    refused += 1;
                    continue;
                }
                if end.stage.get() == Stage::Open {
                    end.stage.set(Stage::Playing);
                }
            }
            self.remote.plays(self.link, true);
            self.pour(end, &output, refused != 0).await;
            refused = 0;
            self.remote.plays(self.link, false);
            if end.stage.get() == Stage::Playing && self.ask(SUSPEND, &name).await.is_ok() && end.stage.get() == Stage::Playing {
                end.stage.set(Stage::Open);
            }
        }
    }
    /// Идёт ли музыка — туда или сюда.
    fn sounds(&self) -> bool {
        self.ends.iter().any(|end| end.stage.get() == Stage::Playing)
    }
    /// Слать звук, пока он нужен. `ask` — спросить, нужен ли.
    async fn pour(&self, end: &End, output: &Output, mut ask: bool) {
        let (format, Some(media)) = (end.format.get(), end.media.borrow().clone()) else { return };
        let Ok(media) = self.link.opened(media).await else { return };
        let mut encoder = Box::new(Encoder::new(format));
        let mut thrift = Thrift::new(format.bitpool, end.least.get());
        let frames_of = |format: &Format| (media.mtu().saturating_sub(13) / format.size()).clamp(1, 7); // до 20 мс в пакете
        let (mut frames, rate) = (frames_of(&format), u64::from(format.hertz()));
        let mut sound = vec![[0; 2]; frames * format.samples()];
        // Для журнала: сколько было провалов, когда о них сказали, ждали ли мы эфира, когда начали.
        let (mut gaps, mut told, mut waited, begun) = (0, 0, false, now());
        let (mut start, mut done, mut order, mut time) = (now(), 0, 0u16, 0u32);
        while (output.wanted() || ask) && end.stage.get() == Stage::Playing && !media.closed() {
            let due = start + done * 1_000_000 / rate;
            if now() < due {
                at(due).await;
                continue;
            }
            let backlog = self.link.backlog();
            if thrift.look(backlog, now()) {
                encoder.format.bitpool = thrift.now;
                frames = frames_of(&encoder.format);
                sound.resize(frames * format.samples(), [0; 2]);
            }
            if backlog >= 8 {
                waited = true;
                pause(Duration::from_millis(4)).await; // эфир занят: копить пакеты без меры незачем
                continue;
            }
            if now() > due + 200_000 {
                gaps += 1;
                if told == 0 || now() > told + 10_000_000 {
                    let why = if waited { "the air is busy" } else { "the processor is busy" };
                    os::warn!("{}: the sound broke off for {} ms, {why}", self.device.name, (now() - due) / 1000);
                    told = now();
                }
                (start, done) = (now(), 0); // догонять поздно: запас у наушников кончился, продолжим с этого места
            }
            waited = false;
            let count = sound.len();
            let late = self.late.get() + (backlog * count) as u32 * 1000 / rate as u32;
            if self.os.speaker.pull(output, late, bytes(&mut sound)).is_err() {
                break;
            }
            ask = false;
            // Заголовок RTP: версия, вид, номер пакета, время в отсчётах, номер источника. И сколько в пакете кадров.
            let mut packet = vec![0x80, 0x60];
            packet.extend(order.to_be_bytes());
            packet.extend(time.to_be_bytes());
            packet.extend([0, 0, 0, 1, frames as u8]);
            sound.chunks_exact(format.samples()).for_each(|sound| encoder.encode(sound, &mut packet));
            media.send(self.os, self.link, &packet);
            (order, time, done) = (order.wrapping_add(1), time.wrapping_add(count as u32), done + count as u64);
        }
        if gaps != 0 || thrift.lowest != thrift.most {
            let seconds = (now() - begun) / 1_000_000;
            os::info!("{}: played for {seconds} s, breaks: {gaps}, bits per frame: {} of {}", self.device.name, thrift.lowest, thrift.most);
        }
    }

    // ---- Телефон играет, мы слушаем ----

    fn hear(&self, packet: &[u8]) {
        let end = &self.ends[IN];
        if end.stage.get() != Stage::Playing {
            return;
        }
        let Some(mut data) = payload(packet) else { return };
        let mut sound = Vec::new();
        let mut decoder = self.decoder.borrow_mut();
        while !data.is_empty() {
            match decoder.decode(data, &mut sound) {
                Ok(size) => data = &data[size..],
                Err(_) => break, // дальше начала кадра не найти; услышат короткий провал
            }
        }
        let rate = end.format.get().hertz();
        let mut stream = self.stream.borrow_mut();
        if stream.as_ref().is_some_and(|stream| stream.rate != rate) {
            stream.take().inspect(|stream| self.os.speaker.close(stream));
        }
        let stream = stream.get_or_insert_with(|| Stream::new(rate, &self.device.name, (u32::from(self.remote.level.get()) * 100 + 63) / 127));
        self.os.speaker.write(stream, bytes(&mut sound));
    }
}

/// Кадры SBC из пакета RTP.
fn payload(packet: &[u8]) -> Option<&[u8]> {
    let mut rest = Bytes(packet);
    let head = rest.byte().ok()?;
    rest.take(11 + 4 * usize::from(head & 15)).ok()?;
    if head & 0x10 != 0 {
        rest.take(2).ok()?;
        let more = rest.big().ok()?;
        rest.take(usize::from(more) * 4).ok()?;
    }
    if head & 0x20 != 0 {
        let extra = usize::from(*rest.0.last()?); // довесок в конце; последний байт — его длина
        rest.0 = rest.0.get(..rest.0.len().checked_sub(extra)?)?;
    }
    let count = rest.byte().ok()?;
    (count & 0x80 == 0).then_some(rest.0) // старший разряд — кадр, разрезанный на куски: такой длины кадров у нас не бывает
}
/// Отсчёты как байты для службы audio.
fn bytes(sound: &mut [[i32; 2]]) -> &mut [u8] {
    // SAFETY: у чисел нет пустых мест, а у байтов — требований к адресу и значению.
    unsafe { slice::from_raw_parts_mut(sound.as_mut_ptr().cast(), size_of_val(sound)) }
}
