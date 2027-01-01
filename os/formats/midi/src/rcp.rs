//! Песни программы Recomposer (RCP): на ней в Японии писали музыку для игр. Внутри то же, что в обычном файле MIDI, но записано короче: у ноты
//! сразу стоит длина, а повторы и ссылки на прошлые такты не раскрыты.
//!
//! ФАЙЛ. Заголовок: размер четвертной ноты, темп, восемь заготовленных особых сообщений. За ним дорожки, у каждой свой канал, сдвиг нот и
//! сдвиг по времени. Команда дорожки — четыре байта: что это, через сколько долей следующая и два числа. Меньше 0x80 — это нота, а числа —
//! её длина и сила удара.
//!
//! ПОВТОРЫ. Каждая дорожка повторяется сама по себе. Ноль и 255 раз — это «без конца»: так записана почти вся музыка игр. Самый длинный из
//! таких повторов — повтор всей песни. Когда все дорожки прошли свой круг хотя бы раз, песня стихает ([`Score::new`]).
//!
//! СИНТЕЗАТОРЫ. Для японских синтезаторов здесь есть свои команды. Мы понимаем те, что понял бы синтезатор General MIDI: Roland GS и Yamaha XG.
//! Остальные — для DX7, FB-01, MKS-7 и подобных — только занимают своё время.
//!
//! Формат описан по конвертеру rcm2smf (shingo45endo, лицензия MIT) и сверен с играми, у которых та же музыка есть и в записи микросхем.
use crate::smf::{Happens, Raw, Score, Specials, What};
use os::{
    Error, Result,
    alloc::{string::String, vec::Vec},
    codec::add,
    float,
};

pub const SIGN: &[u8] = b"RCM-PC98V2.0(C)COME ON MUSIC";
/// Где в файле заготовленные сообщения — по 48 байтов, из них половина — подпись, — и где первая дорожка.
const READY: usize = 0x406;
const TRACKS: usize = 0x586;
/// Заголовок дорожки.
const HEAD: usize = 44;
/// Больше команд, чем эта, дорожка не выполнит и за сутки: значит, она испорчена.
const MOST: u32 = 1 << 20;

/// Файл и то, что все дорожки пишут сообща.
struct File<'a> {
    data: &'a [u8],
    raw: Vec<Raw>,
    specials: Specials,
    /// Когда сменить темп: доля от темпа песни в 64-х и плавность. Собираем со всех дорожек: темп у них общий.
    tempos: Vec<(u64, u8, u8)>,
}

/// Повтор: первая его команда, сколько раз осталось сыграть, когда он начался и откуда туда пришли.
struct Loop {
    at: usize,
    left: Option<u8>,
    tick: i64,
    back: Option<usize>,
}
/// Дорожка на ходу.
struct Track<'a> {
    code: &'a [[u8; 4]],
    at: usize,
    /// Время в долях четвертной ноты. Бывает и меньше нуля: дорожку сдвинули назад.
    tick: i64,
    /// Играем по ссылке прошлый такт: сюда вернёмся, когда он кончится.
    back: Option<usize>,
    loops: Vec<Loop>,
    channel: Option<u8>,
    shift: i16,
    /// Какие ноты звучат: канал, клавиша и когда отпустить.
    down: Vec<(u8, u8, i64)>,
    /// Кому адресованы команды Roland и Yamaha: номер и модель, а потом — старшие байты адреса.
    roland: [u8; 4],
    yamaha: [u8; 4],
    /// Повтор без конца: сколько он длится.
    round: Option<i64>,
    over: bool,
    done: u32,
}

pub fn read(data: &[u8]) -> Result<Score> {
    let bad = Error::BAD_VALUE;
    let (head, _) = data.split_at_checked(TRACKS).ok_or(bad)?;
    let (base, tempo) = (u32::from(head[0x1E7]) << 8 | u32::from(head[0x1C0]), head[0x1C1]);
    if !(1..0x8000).contains(&base) || tempo == 0 {
        return Err(bad);
    }
    let mut file = File { data, raw: Vec::new(), specials: Specials::default(), tempos: Vec::new() };
    let mut tracks = tracks(data);
    for track in &mut tracks {
        track.run(&mut file, None)?;
    }
    // Первый круг кончился, когда кончился у всех.
    let end = tracks.iter().map(|track| track.tick).max().ok_or(bad)?.max(0);
    if let Some(round) = tracks.iter().filter_map(|track| track.round).max() {
        add(&mut file.raw, Raw { tick: (end - round).max(0) as u64, what: Happens::Again })?;
        add(&mut file.raw, Raw { tick: end as u64, what: Happens::Round })?;
        // Дальше песня стихает: дорожкам, которые повторяются, играть ещё столько секунд — сколько это долей при самом быстром темпе.
        let fastest = file.tempos.iter().map(|&(_, part, _)| part).max().unwrap_or(0).max(64);
        let beats = u32::from(tempo) * u32::from(fastest) / 64 * (crate::smf::FADE / crate::smf::UNITS) / 60 + 1;
        for track in tracks.iter_mut().filter(|track| track.round.is_some()) {
            track.run(&mut file, Some(end + i64::from(beats * base)))?;
        }
    }
    file.tempo(tempo, base)?;
    let mut score = Score::new(file.raw, base, file.specials)?;
    // Подписи японские, в кодировке Shift-JIS, которой ОС не знает: такую пропускаем, и песня останется под именем файла.
    score.title =
        core::str::from_utf8(&head[0x20..0x60]).ok().map(str::trim).filter(|title| !title.chars().any(char::is_control)).map_or(String::new(), String::from);
    Ok(score)
}

/// Дорожки, которые играют.
fn tracks(data: &[u8]) -> Vec<Track<'_>> {
    let (count, all) = (usize::from(data[0x1E6]), data[0x1C5] as i8);
    let mut found: Vec<(&[u8], &[[u8; 4]])> = Vec::new();
    let mut rest = &data[TRACKS..];
    while found.len() < if count == 0 { 18 } else { count } && rest.len() > HEAD && !rest.starts_with(b"RCFW") {
        let (head, code) = rest.split_at(HEAD);
        let size = usize::from(u16::from_le_bytes([head[0], head[1]])).saturating_sub(HEAD) / 4;
        let code = code.as_chunks().0;
        // Размер записан двумя байтами, а дорожка бывает и длиннее. Тогда она кончается там, где команда «конец».
        let size = match code.get(..size) {
            Some([.., last]) if last[0] == 0xFE => size,
            _ => code.iter().position(|command| command[0] == 0xFE).map_or(code.len(), |at| at + 1),
        };
        found.push((head, &code[..size]));
        rest = &rest[HEAD + 4 * size..];
    }
    // Сдвиг по времени — со знаком или без: старые версии программы писали его и так и так.
    let signed = count != 0 || found.iter().all(|(head, _)| (-99..=99).contains(&(head[6] as i8)));
    let playing = found.into_iter().filter(|(head, _)| head[7] & 1 == 0);
    let track = |(head, code): (&[u8], _)| Track {
        code,
        at: 0,
        tick: if signed { i64::from(head[6] as i8) } else { i64::from(head[6]) },
        back: None,
        loops: Vec::new(),
        channel: u8::try_from(head[4] as i8).ok().map(|channel| channel % 16),
        // Старший бит — «не сдвигать»: так помечают ударные. Остальные семь — число со знаком.
        shift: if head[5] & 0x80 != 0 { 0 } else { i16::from((head[5] << 1) as i8 >> 1) + i16::from(all) },
        down: Vec::new(),
        roland: [0x10, 0x16, 0, 0x10],
        yamaha: [0x10, 0x4C, 0, 0],
        round: None,
        over: false,
        done: 0,
    };
    playing.map(track).collect()
}

impl File<'_> {
    fn play(&mut self, tick: i64, what: What) -> Result {
        add(&mut self.raw, Raw { tick: tick.max(0) as u64, what: Happens::Plays(what) })
    }
    /// Особое сообщение. Байты больше 0x7F здесь — не числа, а «подставь»: длину ноты, силу, канал; начать и закончить проверочную сумму.
    fn special(&mut self, tick: i64, code: impl IntoIterator<Item = u8>, [gate, force, channel]: [u8; 3]) -> Result {
        let (mut whole, mut sum) = (Vec::new(), 0u8);
        for byte in code.into_iter().take_while(|&byte| byte != 0xF7) {
            let byte = match byte {
                0x80 => gate & 0x7F,
                0x81 => force & 0x7F,
                0x82 => channel,
                0x83 => {
                    sum = 0;
                    continue;
                }
                0x84 => 0x80u8.wrapping_sub(sum) & 0x7F,
                0x85.. => continue,
                _ => byte,
            };
            sum = sum.wrapping_add(byte);
            add(&mut whole, byte)?;
        }
        if whole.is_empty() {
            return Ok(());
        }
        add(&mut whole, 0xF7)?;
        match self.specials.add(&whole)? {
            Some(what) => self.play(tick, what),
            None => Ok(()),
        }
    }
    /// Темп всей песни: `usual` четвертей в минуту, а команды дорожек меняют его сразу или плавно.
    fn tempo(&mut self, usual: u8, base: u32) -> Result {
        self.tempos.sort_by_key(|&(tick, ..)| tick);
        let mut now = i32::from(usual);
        let mut set = |tick: u64, now: i32| add(&mut self.raw, Raw { tick, what: Happens::Tempo(60_000_000 / now.max(1) as u32) });
        set(0, now)?;
        for (number, &(tick, part, smooth)) in self.tempos.iter().enumerate() {
            let next = self.tempos.get(number + 1).map_or(u64::MAX, |next| next.0);
            let (from, to) = (now, i32::from(usual) * i32::from(part) / 64);
            // Чем больше число, тем короче разгон: от 255 долей по 1/48 четверти до пятнадцати. В самой программе это таблица.
            let steps = if smooth == 0 { 0 } else { (255.5 - 30.0 * float::log2(smooth.into())) as i32 };
            for step in (0..steps).step_by(2).chain([steps]) {
                let at = tick + u64::from(step as u32 * base / 48);
                if at >= next {
                    break; // новая команда отменяет прежнюю
                }
                now = if step == steps { to } else { from + (to - from) * step / steps };
                set(at, now)?;
            }
        }
        Ok(())
    }
}

impl Track<'_> {
    /// Идти до этого времени. `None` — пока дорожка не кончится или не пройдёт первый круг.
    fn run(&mut self, file: &mut File, until: Option<i64>) -> Result {
        while !self.over && until.is_none_or(|until| self.tick < until) {
            self.done += 1;
            if self.done > MOST {
                return Err(Error::BAD_VALUE);
            }
            self.release(file, self.tick)?;
            let command = self.code.get(self.at).copied().unwrap_or([0xFE; 4]);
            let [kind, step, a, b] = command;
            self.at += 1;
            match kind {
                0xFE => {
                    self.tick = self.down.iter().map(|note| note.2).max().unwrap_or(0).max(self.tick);
                    self.release(file, i64::MAX)?;
                    add(&mut file.raw, Raw { tick: self.tick.max(0) as u64, what: Happens::Ends })?;
                    self.over = true;
                }
                // Конец такта. Если играли его по ссылке, возвращаемся туда, где она стояла. Бывает и ссылка на ссылку: место возврата прежнее.
                0xFD => self.at = self.back.take().unwrap_or(self.at),
                0xFC => {
                    self.back.get_or_insert(self.at);
                    self.at = (usize::from(b) << 8 | usize::from(a & 0xFC)).checked_sub(HEAD).ok_or(Error::BAD_VALUE)? / 4;
                }
                0xF9 => add(&mut self.loops, Loop { at: self.at, left: None, tick: self.tick, back: self.back })?,
                0xF8 => {
                    let Some(one) = self.loops.last_mut() else { continue };
                    if matches!(step, 0 | 255) {
                        // Пустой повтор остановил бы время: дорожка на нём кончается.
                        if self.tick == one.tick {
                            self.at = usize::MAX;
                            continue;
                        }
                        (self.at, self.back) = (one.at, one.back);
                        self.round.get_or_insert(self.tick - one.tick);
                        if until.is_none() {
                            return Ok(());
                        }
                        continue;
                    }
                    let left = one.left.unwrap_or(step) - 1;
                    if left == 0 {
                        self.loops.pop();
                    } else {
                        one.left = Some(left);
                        (self.at, self.back) = (one.at, one.back);
                    }
                }
                // Подписи, знаки при ключе и продолжения чужих команд времени не занимают.
                0xF0.. => {}
                _ => {
                    self.play(file, command)?;
                    self.tick += i64::from(step);
                }
            }
        }
        Ok(())
    }
    /// Отпустить ноты, которым пора.
    fn release(&mut self, file: &mut File, now: i64) -> Result {
        while let Some(at) = self.down.iter().position(|note| note.2 <= now) {
            let (channel, key, end) = self.down.remove(at);
            file.play(end, What::Off { channel, key })?;
        }
        Ok(())
    }
    /// Нота или команда, которая занимает время.
    fn play(&mut self, file: &mut File, [kind, _, a, b]: [u8; 4]) -> Result {
        let tick = self.tick;
        match kind {
            0xE6 => {
                self.channel = a.checked_sub(1).map(|channel| channel % 16);
                return Ok(());
            }
            0xE7 if a > 0 => return add(&mut file.tempos, (tick.max(0) as u64, a, b)),
            _ => {}
        }
        let Some(channel) = self.channel else { return Ok(()) };
        let extra = [a, b, channel];
        let (first, second) = (a & 0x7F, b & 0x7F);
        let mut turn = |number, value| file.play(tick, What::Control { channel, number, value });
        match kind {
            0..0x80 => {
                let Some(key) = u8::try_from(i16::from(kind) + self.shift).ok().filter(|&key| key < 0x80 && a > 0 && second > 0) else { return Ok(()) };
                let end = tick + i64::from(a);
                if end <= 0 {
                    return Ok(()); // дорожку сдвинули назад, и нота вся осталась до начала песни
                }
                // Та же нота ещё звучит: это не новый удар, а продолжение.
                if let Some(same) = self.down.iter_mut().find(|note| (note.0, note.1) == (channel, key)) {
                    same.2 = end;
                    return Ok(());
                }
                add(&mut self.down, (channel, key, end))?;
                file.play(tick, What::On { channel, key, speed: second })
            }
            0x90..=0x97 => {
                let at = READY + 48 * usize::from(kind & 7) + 24;
                let ready = &file.data[at..at + 24];
                file.special(tick, ready.iter().copied(), extra)
            }
            0x98 => {
                let rest = self.code.get(self.at..).unwrap_or(&[]).iter().take_while(|next| next[0] == 0xF7);
                file.special(tick, rest.flat_map(|next| [next[2], next[3]]), extra)
            }
            0xD0 => Ok((self.yamaha[2], self.yamaha[3]) = (first, second)),
            0xD2 => Ok((self.yamaha[0], self.yamaha[1]) = (first, second)),
            0xD3 => {
                let [device, model, high, middle] = self.yamaha;
                file.special(tick, [0x43, device, model, high, middle, 0x80, 0x81], extra)
            }
            0xDD => Ok((self.roland[2], self.roland[3]) = (first, second)),
            0xDE => {
                let [device, model, high, middle] = self.roland;
                file.special(tick, [0x41, device, model, 0x12, 0x83, high, middle, 0x80, 0x81, 0x84], extra)
            }
            0xDF => Ok((self.roland[0], self.roland[1]) = (first, second)),
            0xE1 | 0xE2 => {
                let [high, low] = if kind == 0xE2 { [second, 0] } else { [0, second] };
                turn(0, high)?;
                turn(32, low)?;
                file.play(tick, What::Program { channel, number: first })
            }
            0xEA => file.play(tick, What::Press { channel, value: first }),
            0xEB => turn(first, second),
            0xEC => file.play(tick, What::Program { channel, number: first }),
            0xED => match u8::try_from(i16::from(first) + self.shift) {
                Ok(key @ 0..0x80) => file.play(tick, What::Touch { channel, key, value: second }),
                _ => Ok(()),
            },
            0xEE => file.play(tick, What::Bend { channel, value: u16::from(second) << 7 | u16::from(first) }),
            _ => Ok(()), // чужие синтезаторы и команды самой программе
        }
    }
}
