//! Поток одной программы: её запас отсчётов и как они превращаются в кадры выхода.
use crate::{
    even::Even,
    resample::{Filter, Frame},
};
use os::{
    Error, Request, Result, Sender,
    abi::*,
    alloc::{boxed::Box, string::String, sync::Arc, vec::Vec},
};

/// Столько кадров звук нарастает и стихает, когда его прерывают на полуслове: иначе был бы щелчок.
pub const FADE: usize = 128;

/// Запас: отсчёты лежат такими, какими их прислали.
struct Ring {
    data: Vec<u8>,
    start: usize,
    used: usize,
}
impl Ring {
    /// Свободное место одним куском, начиная с конца присланного.
    fn room(&mut self) -> &mut [u8] {
        let (size, end) = (self.data.len(), self.start + self.used);
        if end < size { &mut self.data[end..] } else { &mut self.data[end - size..self.start] }
    }
    fn free(&self) -> usize {
        self.data.len() - self.used
    }
    fn put(&mut self, mut from: &[u8]) -> usize {
        let whole = from.len().min(self.free());
        from = &from[..whole];
        while !from.is_empty() {
            let room = self.room();
            let size = room.len().min(from.len());
            room[..size].copy_from_slice(&from[..size]);
            from = &from[size..];
            self.used += size;
        }
        whole
    }
}

pub struct Stream {
    pub number: u32,
    pub client: u32,
    pub process: u32,
    pub from: String,
    pub title: String,
    pub events: Option<Sender>,
    /// На какой выход программа просила отдавать звук: постоянное имя, пусто — куда весь звук ОС. И куда он идёт на самом деле: номер.
    pub wish: String,
    pub place: u32,
    pub rate: u32,
    pub format: u32,
    /// Байтов в кадре.
    frame: usize,
    ring: Ring,

    /// `AUDIO_WAITS` и так далее.
    pub state: u32,
    /// Когда пришли первые кадры, которые ещё не начали играть.
    pub since: Option<u64>,
    /// Начать тихо: перед этим звук прервался. У живого потока — всегда: он начинается с середины.
    broken: bool,
    /// Громкость: потока и программы. И какая была в конце прошлого куска: к новой переходим плавно.
    pub level: u32,
    pub program: u32,
    gain: f32,
    /// Нормализатор, если программа о нём сказала.
    even: Option<Box<Even>>,

    /// Кадры, вынутые из запаса: соседи нынешнего места.
    near: Vec<Frame>,
    /// Место между двумя старыми кадрами, доли 2³².
    part: u32,
    /// Сколько старых кадров на один новый, доли 2³².
    step: u64,
    filter: Option<Arc<Filter>>,
    /// Для какой частоты выхода это посчитано.
    tuned: u32,
    /// Насколько запас живого потока в среднем полнее половины, в кадрах.
    drift: f32,

    /// Сколько кадров потока вынуто из запаса, сколько уже отдано выходу и когда прозвучит последний из них.
    taken: u64,
    pub passed: u64,
    pub heard: u64,
    pub missed: u32,
    /// Запись, которая ждёт места, и сколько из неё взято.
    pub waiting: Option<(Request, usize)>,
    pub drains: Vec<Request>,
}

/// Громкость 0–100 → множитель. Ухо слышит не разницу, а отношение, поэтому кубическая кривая: 50 — это вдвое тише на слух.
pub fn gain(level: u32) -> f32 {
    let part = level.min(100) as f32 / 100.0;
    part * part * part
}

impl Stream {
    pub fn new(rate: u32, format: u32, ms: u32) -> Result<Stream> {
        let size = match format & 0xFF {
            AUDIO_S16 => 2,
            AUDIO_S32 | AUDIO_F32 => 4,
            _ => return Err(Error::BAD_VALUE),
        };
        if !(4000..=192_000).contains(&rate) || format & !(0xFF | AUDIO_MONO | AUDIO_LIVE) != 0 {
            return Err(Error::BAD_VALUE);
        }
        let frame = if format & AUDIO_MONO != 0 { size } else { size * 2 };
        let ms = if ms == 0 { 200 } else { ms.clamp(20, 1500) };
        let frames = (rate as usize * ms as usize / 1000).min(Stream::LARGEST / frame);
        // Не хватило памяти — откажем этой программе, а остальные играют дальше.
        let mut data = Vec::new();
        data.try_reserve_exact(frames * frame).map_err(|_| Error::NO_MEMORY)?;
        data.resize(frames * frame, 0);
        Ok(Stream {
            number: 0,
            client: 0,
            process: 0,
            from: String::new(),
            title: String::new(),
            events: None,
            wish: String::new(),
            place: 0,
            rate,
            format,
            frame,
            ring: Ring { data, start: 0, used: 0 },
            state: AUDIO_WAITS,
            since: None,
            broken: format & AUDIO_LIVE != 0,
            level: 100,
            program: 100,
            gain: 1.0,
            even: None,
            near: Vec::new(),
            part: 0,
            step: 1 << 32,
            filter: None,
            tuned: 0,
            drift: 0.0,
            taken: 0,
            passed: 0,
            heard: 0,
            missed: 0,
            waiting: None,
            drains: Vec::new(),
        })
    }
    /// Больше запаса не бывает, байтов: полторы секунды самого частого вида, 44100 Гц по восемь байтов на кадр.
    pub const LARGEST: usize = 512 * 1024;
    /// С таким запасом уже начинаем, мс: ждать большего — значит начинать песню позже, а остальное накопится на ходу.
    const START: usize = 400;

    pub fn size(&self) -> usize {
        self.ring.data.len()
    }
    pub fn frames(&self) -> u32 {
        (self.size() / self.frame) as u32
    }
    /// Ни одного кадра выходу ещё не отдано.
    pub fn fresh(&self) -> bool {
        self.taken == 0
    }
    pub fn live(&self) -> bool {
        self.format & AUDIO_LIVE != 0
    }
    pub fn whole(&self, bytes: usize) -> bool {
        bytes.is_multiple_of(self.frame)
    }
    pub fn count(&self, bytes: usize) -> u32 {
        (bytes / self.frame) as u32
    }
    /// Кадры потока, которые ещё не отданы выходу.
    pub fn queued(&self) -> usize {
        self.ring.used / self.frame + self.near.len().saturating_sub(self.before())
    }
    /// Столько кадров в `near` уже прозвучало: они — соседи слева.
    fn before(&self) -> usize {
        self.filter.as_ref().map_or(0, |filter| filter.size / 2 - 1)
    }
    /// Сколько кадров в `near` пришло от программы: пройденные, которые ещё нужны фильтру слева, и те, до которых очередь не дошла.
    fn real(&self) -> usize {
        self.before() + (self.taken - self.passed) as usize
    }
    /// Через сколько мс прозвучит кадр, который пришлют следующим. `wait` — через сколько мкс прозвучит тот, что сейчас уйдёт выходу.
    pub fn ahead(&self, wait: u64) -> u32 {
        (self.queued() as u64 * 1000 / u64::from(self.rate) + wait / 1000) as u32
    }
    fn goal(&self) -> f32 {
        gain(self.level) * gain(self.program)
    }

    // ---- Приём ----

    pub fn put(&mut self, data: &[u8], now: u64) -> usize {
        let done = self.ring.put(&data[..data.len() - data.len() % self.frame]);
        if done > 0 {
            self.since.get_or_insert(now);
        }
        done
    }
    /// Дочитать у программы запись, которая ждёт места. `wait` — как у [`ahead`](Stream::ahead).
    pub fn refill(&mut self, now: u64, wait: u64) {
        let Some((request, done)) = &mut self.waiting else { return };
        let left = request.in_size() - *done;
        // Не по кадру: каждый заход к чужой памяти стоит времени.
        if self.ring.free() < left.min(self.ring.data.len() / 4) {
            return;
        }
        while *done < request.in_size() && self.ring.free() > 0 {
            let room = self.ring.room();
            let size = room.len().min(request.in_size() - *done);
            match request.fetch(*done, &mut room[..size]) {
                Ok(size) if size > 0 && size % self.frame == 0 => {
                    self.ring.used += size;
                    *done += size;
                    self.since.get_or_insert(now);
                }
                _ => {
                    self.waiting = None; // программа не дождалась и ушла
                    return;
                }
            }
        }
        if *done == request.in_size()
            && let Some((request, done)) = self.waiting.take()
        {
            let _ = request.reply(0, [(done / self.frame) as u32, self.ahead(wait), 0, 0], &[]);
        }
    }
    /// Пора играть: накопилась половина запаса или больше ждать незачем.
    pub fn ready(&self, now: u64) -> bool {
        let second = self.rate as usize * self.frame;
        let most = if self.live() { usize::MAX } else { second * Stream::START / 1000 }; // эфиру нужна ровно половина: по ней он сверяет часы
        let half = (self.ring.data.len() / 2).min(most).max(second / 50).min(self.ring.data.len());
        self.state == AUDIO_WAITS
            && self.since.is_some_and(|since| self.ring.used >= half || !self.drains.is_empty() || !self.live() && now >= since + Stream::PATIENCE)
    }
    pub const PATIENCE: u64 = 20_000;

    // ---- Нормализатор ----

    /// Включить или выключить; `flags` — `AUDIO_EVEN_...`. Меряет он и выключенный: включат — громкость песни уже известна.
    pub fn level_out(&mut self, on: bool, flags: u32) {
        let late = self.waiting.as_ref().map_or(0, |(request, done)| request.in_size() - done);
        let end = self.taken + ((self.ring.used + late) / self.frame) as u64;
        let even = self.even.get_or_insert_with(|| Box::new(Even::new(self.rate, self.taken)));
        even.turn(on);
        if flags & AUDIO_EVEN_SONG != 0 {
            even.song(end, flags & AUDIO_EVEN_READY != 0);
        }
    }
    /// На сколько дБ он меняет громкость сейчас.
    pub fn evened(&self) -> f32 {
        self.even.as_ref().map_or(0.0, |even| even.gain())
    }
    /// Измерить присланное, которое ещё не звучало. За один раз — понемногу, чтобы не задержать звук, но вчетверо быстрее, чем оно играет;
    /// `count` кадров выхода прозвучат сейчас, `sound` — место для работы.
    fn look(&mut self, count: usize, sound: &mut Vec<Frame>) {
        let Some(even) = &mut self.even else { return };
        if even.measured < self.taken {
            even.skip(self.taken); // звук перескочил вперёд
        }
        let first = self.rate as usize * Stream::START / 1000;
        let most = if even.measured == self.taken { first } else { ((count as u64 * self.step >> 32) as usize + 16) * 4 };
        let done = (even.measured - self.taken) as usize;
        let mut left = (self.ring.used / self.frame).saturating_sub(done).min(most);
        while left > 0 {
            let at = (self.ring.start + (even.measured - self.taken) as usize * self.frame) % self.ring.data.len();
            let piece = left.min((self.ring.data.len() - at) / self.frame).min(256);
            sound.clear();
            decode(self.format, &self.ring.data[at..at + piece * self.frame], sound);
            even.measure(sound);
            left -= piece;
        }
    }
    /// Кадры потока с `at` — с ровной громкостью.
    fn smooth(&mut self, sound: &mut [Frame], at: u64) {
        if let Some(even) = &mut self.even {
            even.apply(sound, at, self.tuned);
        }
    }

    // ---- Отдача ----

    /// Выход играет с частотой `rate`.
    pub fn tune(&mut self, rate: u32, filter: impl FnOnce(f32, f32) -> Arc<Filter>) {
        if core::mem::replace(&mut self.tuned, rate) == rate {
            return;
        }
        self.step = (u64::from(self.rate) << 32) / u64::from(rate);
        self.part = 0;
        self.near.clear();
        self.filter =
            (self.rate != rate || self.live()).then(|| filter(self.rate as f32 / rate as f32, if self.rate < 40_000 && self.rate < rate { 0.94 } else { 1.0 }));
        self.near.resize(self.before(), [0.0; 2]); // до начала звука была тишина
        self.passed = self.taken; // кадры, что лежали в прежнем фильтре, уже не прозвучат: иначе счёт никогда не дошёл бы до конца песни
    }
    /// Вынуть из запаса до `count` кадров.
    fn take(&mut self, count: usize) {
        let mut left = (count * self.frame).min(self.ring.used);
        self.taken += (left / self.frame) as u64;
        while left > 0 {
            let ring = &mut self.ring;
            let piece = left.min(ring.data.len() - ring.start);
            decode(self.format, &ring.data[ring.start..ring.start + piece], &mut self.near);
            ring.start = (ring.start + piece) % ring.data.len();
            ring.used -= piece;
            left -= piece;
        }
    }
    /// Заполнить `out` кадрами потока без громкости. Возвращает, сколько вышло.
    fn render(&mut self, out: &mut [Frame]) -> usize {
        let Some(filter) = self.filter.clone() else {
            self.take(out.len().saturating_sub(self.near.len()));
            let count = out.len().min(self.near.len());
            out[..count].copy_from_slice(&self.near[..count]);
            self.near.drain(..count);
            self.passed += count as u64;
            return count;
        };
        let mut step = self.step;
        if self.live() {
            // Часы той стороны идут чуть быстрее или медленнее наших. Запас растёт — играем быстрее, не больше чем на полпроцента.
            let half = (self.frames() / 2) as f32;
            self.drift += (self.queued() as f32 - half - self.drift) * (out.len() as f32 / 65536.0).min(1.0);
            step = step.saturating_add_signed((step as f32 * 0.005 * (self.drift / half).clamp(-1.0, 1.0)) as i64);
        }
        if self.ring.used > 0 {
            self.near.truncate(self.real()); // звук продолжается: тишина, что стояла после прежнего конца, не нужна
        }
        let end = u64::from(self.part) + step * (out.len() as u64 - 1);
        self.take(((end >> 32) as usize + filter.size).saturating_sub(self.near.len()));
        if self.ring.used == 0 && self.passed < self.taken {
            // После последнего кадра — тишина. Без неё конец песни остался бы в фильтре: он ждёт соседей справа, а их не будет. Счёт прозвучавшего
            // не дошёл бы до конца, и проигрыватель ждал бы его вечно, вместо того чтобы начать следующую песню.
            self.near.resize(self.real() + filter.size / 2, [0.0; 2]);
        }
        let (mut place, mut count) = (u64::from(self.part), 0);
        for new in out.iter_mut() {
            let old = (place >> 32) as usize;
            if old + filter.size > self.near.len() {
                break;
            }
            *new = filter.at(&self.near[old..], place as u32);
            place += step;
            count += 1;
        }
        let old = ((place >> 32) as usize).min(self.near.len());
        self.near.drain(..old);
        self.part = place as u32;
        self.passed = (self.passed + old as u64).min(self.taken); // тишина в конце — не его кадры
        count
    }
    /// Прибавить свои кадры к общей сумме. `false` — играть больше нечего.
    pub fn play(&mut self, sum: &mut [Frame], spare: &mut Vec<Frame>) -> bool {
        self.look(sum.len(), spare);
        spare.clear();
        spare.resize(sum.len(), [0.0; 2]);
        let at = self.passed;
        let count = self.render(spare);
        self.smooth(&mut spare[..count], at);
        let short = count < sum.len();
        if core::mem::take(&mut self.broken) {
            ramp(&mut spare[..count.min(FADE)], 0.0, 1.0);
        }
        if short && self.drains.is_empty() {
            // Программа не успела прислать: стихнуть, а не оборваться.
            ramp(&mut spare[count.saturating_sub(FADE)..count], 1.0, 0.0);
            self.broken = true;
        }
        self.add(&spare[..count], sum);
        !short
    }
    fn add(&mut self, sound: &[Frame], sum: &mut [Frame]) {
        let (old, new) = (self.gain, self.goal());
        self.gain = new;
        if old == new && new == 1.0 {
            sum.iter_mut().zip(sound).for_each(|(sum, one)| *sum = [sum[0] + one[0], sum[1] + one[1]]);
            return;
        }
        let slope = (new - old) / sound.len().max(1) as f32;
        for (i, (sum, one)) in sum.iter_mut().zip(sound).enumerate() {
            let gain = old + slope * i as f32;
            *sum = [sum[0] + one[0] * gain, sum[1] + one[1] * gain];
        }
    }
    /// Звук обрывают: сложить в `tail` его затихающий хвост.
    pub fn cut(&mut self, tail: &mut [Frame; FADE]) {
        if self.state == AUDIO_PLAYS && !self.broken {
            let mut last = [[0.0; 2]; FADE];
            let at = self.passed;
            let count = self.render(&mut last);
            self.smooth(&mut last[..count], at);
            ramp(&mut last[..count], 1.0, 0.0);
            self.add(&last[..count], tail);
            self.broken = true;
        }
    }
    /// Живой звук пришёл с избытком: `size` байтов уже не помещаются. Так бывает в начале и после заминки в эфире. Без старого можно обойтись:
    /// выбросить столько, чтобы запас снова стал наполовину полным. Один плавный переход к свежему звуку почти не слышен. Полный же запас терял бы
    /// часть каждой следующей записи, и щёлкало бы много секунд, пока лишнее не разойдётся.
    pub fn leap(&mut self, size: usize, tail: &mut [Frame; FADE]) {
        if size <= self.ring.free() {
            return;
        }
        let heard = self.state == AUDIO_PLAYS && !self.broken;
        self.cut(tail);
        let keep = (self.ring.data.len() / 2).saturating_sub(size) / self.frame * self.frame;
        let extra = self.ring.used.saturating_sub(keep);
        self.ring.start = (self.ring.start + extra) % self.ring.data.len();
        self.ring.used -= extra;
        self.taken += (extra / self.frame) as u64;
        self.passed += (extra / self.frame) as u64;
        self.drift = 0.0;
        self.missed = self.missed.saturating_add(heard.into());
    }
    pub fn forget(&mut self) {
        (self.ring.start, self.ring.used) = (0, 0);
        self.near.iter_mut().for_each(|frame| *frame = [0.0; 2]);
        self.near.truncate(self.before());
        self.since = None;
        (self.taken, self.passed) = (0, 0);
        self.drift = 0.0;
        if let Some(even) = &mut self.even {
            even.forget();
        }
        if self.state == AUDIO_PLAYS {
            self.state = AUDIO_WAITS;
        }
    }
    /// Кончились отсчёты.
    pub fn dry(&mut self, now: u64) {
        self.state = AUDIO_WAITS;
        self.since = (self.ring.used > 0).then_some(now);
        if self.drains.is_empty() {
            self.missed = self.missed.saturating_add(1);
        }
    }
    /// Ответить тем, кто ждёт конца звука.
    pub fn finish(&mut self, now: u64) {
        if self.state == AUDIO_WAITS && self.ring.used == 0 && self.waiting.is_none() && now >= self.heard {
            self.broken = self.live();
            for request in self.drains.drain(..) {
                let _ = request.reply(0, [0; 4], &[]);
            }
        }
    }
    /// Потока больше нет: никто не должен ждать ответа вечно.
    pub fn refuse(&mut self) {
        let waiting = self.waiting.take().map(|(request, _)| request);
        for request in waiting.into_iter().chain(self.drains.drain(..)) {
            let _ = request.refuse(Error::STOPPED);
        }
    }
}

fn ramp(sound: &mut [Frame], from: f32, to: f32) {
    let step = (to - from) / sound.len().max(1) as f32;
    for (i, frame) in sound.iter_mut().enumerate() {
        let gain = from + step * (i as f32 + 0.5);
        *frame = [frame[0] * gain, frame[1] * gain];
    }
}

fn decode(format: u32, bytes: &[u8], out: &mut Vec<Frame>) {
    match (format & 0xFF, format & AUDIO_MONO != 0) {
        (AUDIO_S16, mono) => frames(bytes, mono, out, |b: [u8; 2]| f32::from(i16::from_le_bytes(b)) / 32768.0),
        (AUDIO_S32, mono) => frames(bytes, mono, out, |b: [u8; 4]| i32::from_le_bytes(b) as f32 / 2_147_483_648.0),
        (_, mono) => frames(bytes, mono, out, |b: [u8; 4]| {
            let value = f32::from_le_bytes(b);
            if value.abs() <= 16.0 { value } else { 0.0 } // бесконечность и «не число» испортили бы звук всем
        }),
    }
}
fn frames<const N: usize>(bytes: &[u8], mono: bool, out: &mut Vec<Frame>, sample: impl Fn([u8; N]) -> f32) {
    let (samples, _) = bytes.as_chunks::<N>();
    if mono {
        out.extend(samples.iter().map(|&one| [sample(one); 2]));
    } else {
        out.extend(samples.as_chunks::<2>().0.iter().map(|&[left, right]| [sample(left), sample(right)]));
    }
}
