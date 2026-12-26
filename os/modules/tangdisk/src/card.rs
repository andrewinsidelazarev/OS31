//! Карта SD в режиме SPI: как её включить, читать и писать.
//!
//! Порядок команд и все меры против сбоев проверены на плате VDAC4 с ESP32-S3 (`sd_bridge_card.cpp` в прошивке, версия 0.1.198):
//!   — соседние блоки идут серией, CMD18 и CMD25. Серия остаётся открытой между вызовами: на каждый блок своя команда — в разы медленнее;
//!   — конца записи ждём до 5 с. Карта, которая перекладывает свою flash, вправе думать долго; брошенная посреди серии, она портит том;
//!   — карта сама сверяет суммы команд и блоков (CMD59), а записалось ли — её спрашивают после записи (CMD13);
//!   — карта пропала и нашлась — сверяем её номер (CID): в чужую карту таблицу файлов прежней не запишем.
use crate::bridge::{Bridge, Done, FRAME, HALF, Order};
use os::alloc::string::String;

pub const BLOCK: usize = 512;

const SLOW_KHZ: u32 = 400; // пока карта не включена, быстрее нельзя
const FAST_KHZ: u32 = 25_000;
const TOKEN_BYTES: u32 = 250_000; // столько байтов ждём начала блока: больше 0,1 с
const BUSY_BYTES: u32 = 1_000_000; // одно ожидание конца записи на полной скорости…
const SLOW_BUSY_BYTES: u32 = 25_000; // …и на 400 кГц
const BUSY_US: u64 = 5_000_000;
const START_US: u64 = 1_000_000;

// Ответ карты на команду, R1.
const READY: u8 = 0x00;
const IDLE: u8 = 0x01;
const UNKNOWN_COMMAND: u8 = 0x04;
const DAMAGED: u8 = 0x08; // команда дошла испорченной, карта её не исполняла
const SILENCE: u8 = 0xFF; // не ответ, а его отсутствие
/// Второй байт ответа на CMD13: ошибка, ошибка контроллера, памяти, запись закрыта, за концом карты.
const WRITE_FAULTS: u8 = 0xBC;
const TOKEN: u8 = 0xFE; // начало блока
const TOKEN_SERIES: u8 = 0xFC; // начало блока серии записи
const TOKEN_STOP: u8 = 0xFD;
const ACCEPTED: u8 = 0x05;

/// Сумма CRC16 блока, по байту за шаг.
pub fn crc16(data: &[u8]) -> u16 {
    static TABLE: [u16; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let (mut crc, mut bit) = ((i as u16) << 8, 0);
            while bit < 8 {
                crc = if crc & 0x8000 != 0 { crc << 1 ^ 0x1021 } else { crc << 1 };
                bit += 1;
            }
            table[i] = crc;
            i += 1;
        }
        table
    };
    data.iter().fold(0, |crc, &byte| crc << 8 ^ TABLE[usize::from((crc >> 8) as u8 ^ byte)])
}
/// Сумма CRC7 команды — уже с единицей в конце, как её ждёт карта.
fn crc7(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for byte in data {
        for bit in (0..8).rev() {
            let one = (byte >> bit ^ crc >> 6) & 1;
            crc = crc << 1 ^ one * 0x09;
        }
    }
    crc << 1 | 1
}

/// Открытая серия чтения.
#[derive(Clone, Copy)]
struct Reading {
    next: u32,
    /// В какую половину буфера ляжет блок `next`.
    word: u32,
    /// Мост его уже принимает.
    asked: bool,
}

pub struct Card {
    bridge: Bridge,
    divider: u32,
    fast: u32,
    /// Адрес в командах — номер блока, а не байта.
    by_blocks: bool,
    pub sectors: u32,
    /// Паспорт карты с её номером; нули — не прочитался.
    pub passport: [u8; 16],
    /// Карта сверяет суммы.
    guarded: bool,
    ready: bool,
    /// Перестала отвечать или не дописала: перед следующим делом включить её заново.
    lost: bool,
    reading: Option<Reading>,
    /// За этим блоком кончилось прошлое чтение: продолжение — почти наверняка тоже подряд.
    read_end: u32,
    /// Открытая серия записи: какой блок она ждёт.
    writing: Option<u32>,
    /// Не дописалось, а сказать об этом было некому: скажем при следующей записи или `sync`.
    owed: Option<&'static str>,
}

impl Card {
    pub fn new(bridge: Bridge) -> Card {
        Card {
            bridge,
            divider: 0,
            fast: 0,
            by_blocks: false,
            sectors: 0,
            passport: [0; 16],
            guarded: false,
            ready: false,
            lost: false,
            reading: None,
            read_end: u32::MAX,
            writing: None,
            owed: None,
        }
    }
    /// Работает ли в Tang ядро ОС.
    pub fn here(&self) -> bool {
        self.bridge.here()
    }
    pub fn ready(&self) -> bool {
        self.ready
    }
    /// Карты больше нет.
    pub fn forget(&mut self) {
        (self.ready, self.reading, self.writing, self.owed) = (false, None, None, None);
    }
    /// Имя, которое дал карте изготовитель: две буквы — кто сделал, пять — что.
    pub fn name(&self) -> String {
        self.passport[1..8].iter().map(|&byte| if byte.is_ascii_graphic() { char::from(byte) } else { ' ' }).collect::<String>().trim().into()
    }

    // ---- Команды ----

    fn speed(&mut self, divider: u32, selected: bool) -> Done {
        self.divider = divider;
        self.bridge.control(divider, selected)
    }
    fn send(&mut self, bytes: &[u8]) -> Done<u8> {
        self.bridge.aim(0, FRAME)?;
        self.bridge.put(0, bytes)?;
        self.bridge.run(Order::Send, bytes.len() as u32).map(|answer| answer.byte)
    }
    /// Первый байт карты, который не 0xFF; промолчала — `SILENCE`.
    fn answer(&self, limit: u32) -> Done<u8> {
        for _ in 0..2 {
            let answer = self.bridge.run(Order::Wait, limit)?;
            if answer.late {
                return Ok(SILENCE);
            }
            if answer.byte != SILENCE {
                return Ok(answer.byte);
            }
            // 0xFF без отметки «не дождались» значит, что пропал сам приказ: повторить
        }
        Err("the card bridge does not hear")
    }
    fn once(&mut self, index: u8, argument: u32) -> Done<u8> {
        let [a, b, c, d] = argument.to_be_bytes();
        let mut frame = [0xFF, 0x40 | index, a, b, c, d, 0]; // 0xFF впереди — восемь тактов после прошлого ответа
        frame[6] = crc7(&frame[1..6]);
        self.send(&frame)?;
        self.answer(16)
    }
    fn command(&mut self, index: u8, argument: u32) -> Done<u8> {
        let mut answer = self.once(index, argument)?;
        for _ in 0..2 {
            if answer == SILENCE || answer & DAMAGED == 0 {
                break;
            }
            answer = self.once(index, argument)?;
        }
        Ok(answer)
    }
    /// Команда чтения или записи: у неё в аргументе место на карте.
    fn at(&mut self, index: u8, block: u32) -> Done {
        let answer = self.command(index, if self.by_blocks { block } else { block * BLOCK as u32 })?;
        if answer == SILENCE {
            self.lost = true;
        }
        if answer == READY { Ok(()) } else { Err("the card refused the command") }
    }
    /// Дождаться, пока карта освободится. Нужны два байта 0xFF подряд: один она вправе выдать и между ответом и «занята».
    fn free(&mut self) -> Done {
        let limit = if self.divider == self.fast { BUSY_BYTES } else { SLOW_BUSY_BYTES };
        let start = os::clock_us();
        loop {
            if !self.bridge.run(Order::Busy, limit)?.late && self.bridge.run(Order::Fill, 1)?.byte == 0xFF {
                return Ok(());
            }
            if os::clock_us() - start > BUSY_US {
                return Err("the card stays busy");
            }
        }
    }
    /// Прекратить серию: CMD12. За командой идёт байт мусора, потом ответ и «занята».
    fn stop(&mut self) -> Done<u8> {
        let mut work = || {
            self.send(&[0xFF, 0x40 | 12, 0, 0, 0, 0, 0x61])?;
            self.bridge.run(Order::Fill, 1)?;
            let answer = self.answer(16)?;
            self.free()?;
            Ok(answer)
        };
        let done = work();
        if done.is_err() {
            self.lost = true;
        }
        done
    }

    // ---- Включение ----

    /// Включить карту. Она могла остаться посреди любой работы: ESP перезапускается, а у карты питание своё.
    pub fn open(&mut self) -> Done {
        self.forget();
        self.bridge.forget();
        self.lost = false;
        self.read_end = u32::MAX;
        let guarded = core::mem::take(&mut self.guarded); // CMD0 выключит и проверку сумм
        let khz = self.bridge.clock()?;
        let divider = |target: u32| khz.div_ceil(2 * target).max(1) - 1;
        self.fast = divider(FAST_KHZ);
        self.bridge.finish()?; // занятый мост приказов не слышит
        self.speed(divider(SLOW_KHZ).min(255), false)?;
        self.bridge.aim(0, FRAME)?;
        self.bridge.run(Order::Fill, 10)?; // 80 тактов невыбранной карте — так положено
        self.speed(self.divider, true)?;
        let opened = self.wake(guarded).and_then(|()| {
            // Не каждая карта и не каждый провод держат полную скорость: не читается паспорт — вдвое медленнее.
            let mut measured = Err("");
            for _ in 0..3 {
                self.speed(self.fast, true)?;
                measured = self.measure();
                if measured.is_ok() {
                    break;
                }
                self.fast = self.fast * 2 + 1;
            }
            measured
        });
        if opened.is_err() {
            self.release();
        }
        self.ready = opened.is_ok();
        opened
    }
    fn wake(&mut self, guarded: bool) -> Done {
        let mut answer = SILENCE;
        for round in 0..2 {
            self.free()?; // занятая карта не слышит и «стопа»
            self.send(&[0xFF, TOKEN_STOP])?; // осталась серия записи — закрыть; иначе карта этот байт пропустит
            self.bridge.run(Order::Fill, 1)?;
            let _ = self.free();
            if round > 0 && guarded {
                // Могла ждать и одиночный блок. Блок из 0xFF с неверной суммой она отвергнет — но только если суммы сверяет.
                self.send(&[0xFF, TOKEN])?;
                self.bridge.run(Order::Fill, FRAME)?;
                self.answer(8)?;
                let _ = self.free();
            }
            // Серия чтения: карта шлёт блоки, пока не остановят. Молчит 40 мс — серии нет.
            if self.answer(2000)? != SILENCE {
                let _ = self.stop();
            }
            for _ in 0..10 {
                answer = self.command(0, 0)?;
                if answer == IDLE {
                    break;
                }
            }
            if answer == IDLE {
                break;
            }
        }
        match answer {
            IDLE => {}
            SILENCE => return Err("no card in the slot"),
            _ => return Err("the card does not start"),
        }
        let modern = match self.command(8, 0x1AA)? {
            IDLE => {
                let mut echo = [0; 4];
                self.bridge.run(Order::Fill, 4)?;
                self.bridge.get(0, &mut echo)?;
                if echo[2] & 0x0F != 1 || echo[3] != 0xAA {
                    return Err("the card refuses 3.3 V");
                }
                true
            }
            answer if answer & UNKNOWN_COMMAND != 0 => false,
            _ => return Err("the card gives a strange answer"),
        };
        self.guarded = (0..2).any(|_| self.command(59, 1).is_ok_and(|answer| answer <= IDLE)); // бывает, соглашается со второго раза
        let start = os::clock_us();
        loop {
            // Повторять — вместе с CMD55: испорченная команда её отменяет.
            let answer = match self.command(55, 0)? {
                READY | IDLE => self.once(41, if modern { 0x4000_0000 } else { 0 })?,
                other => other,
            };
            if answer == READY {
                break;
            }
            if answer == SILENCE || answer != IDLE && answer & DAMAGED == 0 || os::clock_us() - start > START_US {
                return Err("the card does not become ready");
            }
        }
        self.by_blocks = false;
        if modern {
            let mut state = [0; 4];
            if self.command(58, 0)? != READY {
                return Err("the card gives a strange answer");
            }
            self.bridge.run(Order::Fill, 4)?;
            self.bridge.get(0, &mut state)?;
            self.by_blocks = state[0] & 0x40 != 0;
        }
        if !self.by_blocks && self.command(16, BLOCK as u32)? != READY {
            return Err("the card refuses blocks of 512 bytes");
        }
        Ok(())
    }
    /// Объём и паспорт.
    fn measure(&mut self) -> Done {
        let csd = self.register(9)?;
        let number = |from: usize, to: usize| (from..to).fold(0u32, |sum, i| sum << 8 | u32::from(csd[i]));
        self.sectors = if csd[0] >> 6 == 1 {
            ((number(7, 10) & 0x3F_FFFF) + 1) * 1024
        } else {
            let (size, times) = (number(6, 9) >> 6 & 0xFFF, number(9, 11) >> 7 & 7);
            (size + 1) << (times + 2 + u32::from(csd[5] & 0x0F) - 9)
        };
        self.passport = self.register(10).unwrap_or_default();
        Ok(())
    }
    fn register(&mut self, index: u8) -> Done<[u8; 16]> {
        for _ in 0..3 {
            let mut raw = [0; 18];
            if self.command(index, 0)? != READY {
                continue;
            }
            self.bridge.aim(0, 18)?;
            let answer = self.bridge.run(Order::Block, TOKEN_BYTES)?;
            if !answer.late && answer.byte == TOKEN {
                self.bridge.get(0, &mut raw)?;
                if crc16(&raw) == 0 {
                    return Ok(raw[..16].try_into().unwrap_or_default());
                }
            }
        }
        Err("the card does not describe itself")
    }
    /// Карта слышит команды. Потерянную включаем заново — если это она же.
    fn usable(&mut self) -> Done {
        if !self.ready {
            return Err("no card in the slot");
        }
        if !self.lost {
            return Ok(());
        }
        let (passport, sectors) = (self.passport, self.sectors);
        let opened = self.open();
        let known = passport != [0; 16] && self.passport != [0; 16];
        if opened.is_ok() && (self.sectors != sectors || known && self.passport != passport) {
            self.forget();
            return Err("another card is in the slot");
        }
        opened
    }
    /// Карта на месте? Заодно кончает открытые серии: стоять в них без дела ей незачем.
    pub fn check(&mut self) -> Done {
        self.rest();
        if self.lost || self.command(13, 0)? == SILENCE {
            self.lost = true;
            return self.usable();
        }
        self.bridge.run(Order::Fill, 1).map(drop) // второй байт ответа
    }
    fn release(&mut self) {
        let _ = self.speed(self.divider, false);
        let _ = self.bridge.run(Order::Fill, 1);
    }

    // ---- Чтение ----

    pub fn read(&mut self, block: u32, data: &mut [u8]) -> Done {
        self.end_writing();
        self.usable()?;
        let count = (data.len() / BLOCK) as u32;
        let onward = block == self.read_end;
        self.read_end = u32::MAX;
        let mut done = 0;
        while done < count {
            let rest = &mut data[done as usize * BLOCK..];
            // Одиночный блок вразброс дешевле прочитать отдельно: серию пришлось бы сразу закрывать.
            if onward || count - done > 1 {
                done += self.read_series(block + done, rest, onward);
                if done == count {
                    break;
                }
            }
            self.close_reading();
            self.read_one(block + done, &mut data[done as usize * BLOCK..][..BLOCK])?;
            done += 1;
        }
        self.read_end = block + count;
        Ok(())
    }
    /// Блок из буфера моста. Сумма не сошлась — прочитать ещё раз: слово могла испортить линия, а в буфере оно целое.
    fn take(&self, word: u32, to: &mut [u8]) -> bool {
        let mut frame = [0; FRAME as usize];
        let whole = (0..2).any(|_| self.bridge.get(word, &mut frame).is_ok() && crc16(&frame) == 0);
        if whole {
            to.copy_from_slice(&frame[..BLOCK]);
        }
        whole
    }
    fn read_one(&mut self, block: u32, to: &mut [u8]) -> Done {
        let mut why = "the card does not give the data";
        for _ in 0..3 {
            self.usable()?;
            let mut work = || {
                self.at(17, block)?;
                self.bridge.aim(0, FRAME)?;
                let answer = self.bridge.run(Order::Block, TOKEN_BYTES)?;
                if answer.late || answer.byte != TOKEN {
                    return Err("the card does not give the data");
                }
                if self.take(0, to) { Ok(()) } else { Err("the data arrived damaged") }
            };
            match work() {
                Ok(()) => return Ok(()),
                Err(text) => why = text,
            }
        }
        Err(why)
    }
    /// Сколько блоков удалось прочитать подряд. `onward` — вероятно, попросят и следующие.
    fn read_series(&mut self, block: u32, to: &mut [u8], onward: bool) -> u32 {
        if self.reading.is_some_and(|series| series.next != block) {
            self.close_reading();
        }
        if self.reading.is_none() {
            self.reading = Some(Reading { next: block, word: 0, asked: false });
            if self.at(18, block).is_err() {
                self.close_reading(); // ответа не разобрали, а начать карта могла
                return 0;
            }
        }
        let Some(mut series) = self.reading else { return 0 };
        let (mut done, count) = (0, (to.len() / BLOCK) as u32);
        for to in to.chunks_exact_mut(BLOCK) {
            if !series.asked && self.bridge.fetch(series.word, TOKEN_BYTES).is_err() {
                break;
            }
            series.asked = false;
            if !self.bridge.finish().is_ok_and(|answer| !answer.late && answer.byte == TOKEN) {
                break;
            }
            let word = series.word;
            series.word ^= HALF;
            // Следующий блок — в другую половину буфера, пока забираем этот. За концом карты блоков нет.
            let more = (done + 1 < count || onward) && series.next + 1 < self.sectors;
            series.asked = more && self.bridge.fetch(series.word, TOKEN_BYTES).is_ok();
            if !self.take(word, to) {
                break;
            }
            done += 1;
            series.next += 1;
            if more && !series.asked {
                break; // просить снова нельзя: мост мог просьбу и выполнить
            }
        }
        self.reading = Some(series);
        if done < count || !series.asked {
            self.close_reading();
        }
        done
    }
    fn close_reading(&mut self) {
        if self.reading.take().is_some() {
            let _ = self.bridge.finish(); // мост может ещё принимать блок
            let _ = self.stop();
        }
    }

    // ---- Запись ----

    pub fn write(&mut self, block: u32, data: &[u8]) -> Done {
        self.close_reading();
        self.read_end = u32::MAX;
        if self.writing.is_some_and(|next| next != block) {
            self.end_writing();
        }
        if let Some(why) = self.owed.take() {
            return Err(why);
        }
        self.usable()?;
        let mut done = 0;
        if data.len() > BLOCK || self.writing.is_some() {
            let continued = self.writing.is_some();
            let ended = self.write_series(block, data, &mut done);
            if ended.is_ok() {
                return Ok(());
            }
            if self.lost && (continued || done > 0) {
                return ended; // карта замолчала посреди серии: принятое она могла и не дописать
            }
        }
        for (i, one) in data.chunks_exact(BLOCK).enumerate().skip(done) {
            self.write_one(block + i as u32, one)?;
        }
        Ok(())
    }
    /// Кадр блока: пауза, маркер, данные и сумма.
    fn put(&self, word: u32, token: u8, data: &[u8]) -> Done {
        let mut frame = [0; BLOCK + 4];
        (frame[0], frame[1]) = (0xFF, token);
        frame[2..BLOCK + 2].copy_from_slice(data);
        frame[BLOCK + 2..].copy_from_slice(&crc16(data).to_be_bytes());
        self.bridge.put(word, &frame)
    }
    fn write_one(&mut self, block: u32, data: &[u8]) -> Done {
        let mut why = "the card did not take the data";
        for _ in 0..3 {
            self.usable()?;
            match self.attempt(block, data) {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(text) => why = text,
            }
        }
        Err(why)
    }
    /// Одна попытка записать один блок. `false` — карта его не взяла, но цела и слушает.
    fn attempt(&mut self, block: u32, data: &[u8]) -> Done<bool> {
        self.at(24, block)?;
        self.lost = true; // пока не доказано обратное: карта ждёт блок
        self.bridge.aim(0, FRAME)?;
        self.put(0, TOKEN, data)?;
        // Принимая блок, карта отвечает 0xFF. Остался ноль — ответ на саму команду: приказ мосту пропал, и блок не ушёл.
        if self.bridge.run(Order::Send, FRAME + 2)?.byte == 0 {
            self.bridge.run(Order::Send, FRAME + 2)?;
        }
        let answer = self.answer(8)?;
        if answer == SILENCE {
            return Err("the card did not take the data");
        }
        self.free()?;
        self.lost = false;
        Ok(answer & 0x1F == ACCEPTED && self.written()?)
    }
    /// Освободилась — но записала ли? Сбой самой записи карта сообщает только здесь.
    fn written(&mut self) -> Done<bool> {
        let answer = self.command(13, 0)?;
        let more = self.bridge.run(Order::Fill, 1)?.byte;
        if answer == SILENCE {
            self.lost = true;
            return Err("the card stopped answering");
        }
        // Команды такой карта не знает — спросить не у кого.
        Ok(answer & UNKNOWN_COMMAND != 0 || answer & DAMAGED == 0 && more & WRITE_FAULTS == 0)
    }
    /// Записать подряд. `done` — сколько блоков карта приняла.
    fn write_series(&mut self, block: u32, data: &[u8], done: &mut usize) -> Done {
        if self.writing.is_none() {
            self.at(25, block)?;
        }
        self.writing = Some(block);
        let ended = self.write_blocks(data, done);
        if self.writing.is_some() {
            self.writing = Some(block + *done as u32);
            if ended.is_err() {
                // Одним картам после отказа довольно маркера «стоп», другие ждут CMD12 — так в спецификации. Вне серии CMD12 не вредит.
                if self.close_writing().is_ok() && self.stop().is_ok_and(|answer| answer == SILENCE) {
                    self.lost = true;
                }
            }
        }
        ended
    }
    fn write_blocks(&mut self, data: &[u8], done: &mut usize) -> Done {
        let mut blocks = data.chunks_exact(BLOCK).peekable();
        let mut word = 0;
        if let Some(first) = blocks.peek() {
            self.put(word, TOKEN_SERIES, first)?;
        }
        while blocks.next().is_some() {
            self.bridge.aim(word, FRAME)?; // прочитает место обратно: иначе ушёл бы прошлый блок с верной суммой
            self.bridge.start(Order::Send, FRAME + 2)?;
            word ^= HALF;
            // Пока мост передаёт этот блок, готовим следующий — в другой половине буфера.
            let next = blocks.peek().map_or(Ok(()), |next| self.put(word, TOKEN_SERIES, next));
            self.bridge.finish()?; // дождаться и при неудаче: занятый мост приказов не слышит
            next?;
            let answer = self.answer(8)?;
            if answer == SILENCE {
                return Err("the card did not take the data");
            }
            if let Err(why) = self.free() {
                (self.lost, self.writing) = (true, None); // занятая карта «стопа» не услышит: серию бросаем
                return Err(why);
            }
            if answer & 0x1F != ACCEPTED {
                return Err("the card did not take the data");
            }
            *done += 1;
        }
        Ok(())
    }
    /// Закончить серию записи: «стоп», байт паузы и «занята», пока карта не допишет.
    fn close_writing(&mut self) -> Done {
        if self.writing.take().is_none() {
            return Ok(());
        }
        let mut work = || {
            self.free()?;
            self.send(&[0xFF, TOKEN_STOP])?;
            self.bridge.run(Order::Fill, 1)?;
            self.free()
        };
        let done = work();
        if done.is_err() {
            self.lost = true;
        }
        done
    }
    /// Закрыть серию записи и спросить карту, записала ли она.
    fn end_writing(&mut self) {
        if self.writing.is_some() {
            let done = self.close_writing().and_then(|()| self.written());
            let why = match done {
                Ok(true) => return,
                Ok(false) => "the card could not write",
                Err(why) => why,
            };
            self.owed = Some(why);
        }
    }
    /// Всё записанное — в карту.
    pub fn sync(&mut self) -> Done {
        self.end_writing();
        self.owed.take().map_or(Ok(()), Err)
    }
    /// Дел нет: закончить открытые серии.
    pub fn rest(&mut self) {
        if self.busy() && !self.here() {
            self.forget(); // в Tang уже другое ядро, моста по этим адресам нет
        }
        self.end_writing();
        self.close_reading();
    }
    /// Открыта ли серия.
    pub fn busy(&self) -> bool {
        self.writing.is_some() || self.reading.is_some()
    }
}
