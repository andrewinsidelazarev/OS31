//! Регистры микросхем OPL: какие голоса, операторы и клавиши в них записаны.
//!
//! OPL собирает звук из ОПЕРАТОРОВ — генераторов синуса со своей огибающей. Голос — это пара операторов: первый сдвигает фазу второго, и из
//! простого синуса выходит сложный звук; это и есть частотная модуляция, FM. Семья большая, а устроена одинаково:
//!   OPL (YM3526, Y8950) и OPL2 (YM3812) — девять голосов; у OPL2, кроме синуса, ещё три волны;
//!   OPL3 (YMF262, YMF278B)              — восемнадцать голосов, стерео, восемь волн, и пары голосов можно связать в голос из четырёх операторов;
//!   OPLL (YM2413, VRC7)                 — девять голосов, но инструменты зашиты в самой микросхеме, а свой можно задать только один.
//! Голоса с седьмого по девятый умеют стать пятью ударными.

#[derive(Clone, Copy, PartialEq)]
pub enum Make {
    Opl,
    Opl2,
    Opl3,
    Opll,
    /// Та же OPLL, но с другими инструментами: она стояла в картриджах Konami.
    Vrc7,
}
impl Make {
    pub fn voices(self) -> usize {
        match self {
            Make::Opl3 => 18,
            Make::Vrc7 => 6, // без последних трёх и без ударных
            _ => 9,
        }
    }
    /// Инструменты внутри, а регистров всего 64.
    pub fn small(self) -> bool {
        matches!(self, Make::Opll | Make::Vrc7)
    }
}

/// Оператор, каким его описывают регистры. Затухание везде считаем долями по 3/32 дБ.
#[derive(Clone, Copy, Default)]
pub struct Tone {
    /// Три бита октавы и десять бит частоты.
    pitch: u32,
    /// Множитель частоты, вдвое больше настоящего: бывает и половина.
    multiple: u32,
    /// Насколько оператор тише полной громкости.
    pub total: u32,
    /// До какого уровня он затухает, пока нажата клавиша.
    pub sustain: u32,
    /// Скорости огибающей: по одной на `Stage`.
    pub rates: [u8; 5],
    pub tremolo: bool,
    pub vibrato: bool,
    pub wave: u8,
}
impl Tone {
    /// На сколько сдвигается фаза за отсчёт. `bend` — вибрато.
    pub fn step(&self, bend: i32) -> u32 {
        let bend = if self.vibrato { bend * (self.pitch >> 7 & 7) as i32 >> 1 } else { 0 };
        let pitch = ((self.pitch & 0x3FF) << 2).wrapping_add_signed(bend) & 0xFFF;
        (pitch << (self.pitch >> 10 & 7) >> 2) * self.multiple >> 1
    }
}

/// Инструменты YM2413 и VRC7: пятнадцать обычных, потом ударные. В самих микросхемах их не прочитать: числа подобрали на слух Дэвид Вьенс и
/// Юбер Ламонтань и отдали всем.
const OPLL: [[u8; 8]; 18] = [
    [0x71, 0x61, 0x1E, 0x17, 0xEF, 0x7F, 0x00, 0x17], // скрипка
    [0x13, 0x41, 0x1A, 0x0D, 0xF8, 0xF7, 0x23, 0x13], // гитара
    [0x13, 0x01, 0x99, 0x00, 0xF2, 0xC4, 0x11, 0x23], // рояль
    [0x31, 0x61, 0x0E, 0x07, 0x98, 0x64, 0x70, 0x27], // флейта
    [0x22, 0x21, 0x1E, 0x06, 0xBF, 0x76, 0x00, 0x28], // кларнет
    [0x31, 0x22, 0x16, 0x05, 0xE0, 0x71, 0x0F, 0x18], // гобой
    [0x21, 0x61, 0x1D, 0x07, 0x82, 0x8F, 0x10, 0x07], // труба
    [0x23, 0x21, 0x2D, 0x14, 0xFF, 0x7F, 0x00, 0x07], // орган
    [0x41, 0x61, 0x1B, 0x06, 0x64, 0x65, 0x10, 0x17], // валторна
    [0x61, 0x61, 0x0B, 0x18, 0x85, 0xFF, 0x81, 0x07], // синтезатор
    [0x13, 0x01, 0x83, 0x11, 0xFA, 0xE4, 0x10, 0x04], // клавесин
    [0x17, 0x81, 0x23, 0x07, 0xF8, 0xF8, 0x22, 0x12], // вибрафон
    [0x61, 0x50, 0x0C, 0x05, 0xF2, 0xF5, 0x29, 0x42], // бас синтезатора
    [0x01, 0x01, 0x54, 0x03, 0xC3, 0x92, 0x03, 0x02], // контрабас
    [0x41, 0x41, 0x89, 0x03, 0xF1, 0xE5, 0x11, 0x13], // электрогитара
    [0x01, 0x01, 0x18, 0x0F, 0xDF, 0xF8, 0x6A, 0x6D], // большой барабан
    [0x01, 0x01, 0x00, 0x00, 0xC8, 0xD8, 0xA7, 0x48], // хай-хэт и малый барабан
    [0x05, 0x01, 0x00, 0x00, 0xF8, 0xAA, 0x59, 0x55], // том и тарелка
];
const VRC7: [[u8; 8]; 15] = [
    [0x03, 0x21, 0x05, 0x06, 0xC8, 0x81, 0x42, 0x27], // звонкий колокольчик
    [0x13, 0x41, 0x14, 0x0D, 0xF8, 0xF7, 0x23, 0x12], // гитара
    [0x31, 0x11, 0x08, 0x08, 0xFA, 0xC2, 0x28, 0x22], // электропиано
    [0x31, 0x61, 0x0C, 0x07, 0xF8, 0x64, 0x60, 0x27], // флейта
    [0x22, 0x21, 0x1E, 0x06, 0xFF, 0x76, 0x00, 0x28], // кларнет
    [0x02, 0x01, 0x05, 0x00, 0xAC, 0xF2, 0x03, 0x02], // синтезатор
    [0x21, 0x61, 0x1D, 0x07, 0x82, 0x8F, 0x10, 0x07], // труба
    [0x23, 0x21, 0x22, 0x17, 0xFF, 0x73, 0x00, 0x17], // орган
    [0x15, 0x11, 0x25, 0x00, 0x41, 0x71, 0x00, 0xF1], // колокола
    [0x95, 0x01, 0x10, 0x0F, 0xB8, 0xAA, 0x50, 0x02], // вибрафон с дрожью
    [0x17, 0xC1, 0x5E, 0x07, 0xFA, 0xF8, 0x22, 0x12], // вибрафон
    [0x71, 0x23, 0x11, 0x06, 0x65, 0x74, 0x10, 0x16], // оркестр
    [0x01, 0x02, 0xD3, 0x05, 0xF3, 0x92, 0x83, 0xF2], // безладовый бас
    [0x61, 0x63, 0x0C, 0x00, 0xA4, 0xFF, 0x30, 0x06], // бас синтезатора
    [0x21, 0x62, 0x0D, 0x00, 0xA1, 0xFF, 0x50, 0x08], // плавный звук
];

#[derive(Clone)]
pub struct Regs {
    pub make: Make,
    /// Вторая половина есть только у OPL3: её голоса — с десятого по восемнадцатый.
    pub bytes: [u8; 512],
}
impl Regs {
    pub fn new(make: Make) -> Regs {
        Regs { make, bytes: [0; 512] }
    }
    /// Номер регистра во всей микросхеме. Пока у OPL3 не включили новые возможности, она прикидывается старой OPL2: вторая половина закрыта,
    /// кроме регистра, который их включает.
    pub fn index(&self, half: u8, register: u8) -> usize {
        let index = usize::from(register);
        if half != 0 && self.make == Make::Opl3 && (self.modern() || register == 5) { index | 0x100 } else { index }
    }
    /// Новые возможности OPL3 включены.
    pub fn modern(&self) -> bool {
        self.bytes[0x105] & 1 != 0
    }
    /// Регистр голоса: `group` — его номер у первого голоса.
    fn of(&self, group: usize, voice: usize) -> usize {
        usize::from(self.bytes[voice / 9 * 256 + group + voice % 9])
    }
    /// Голос — первый из двух, связанных в один из четырёх операторов.
    pub fn four(&self, voice: usize) -> bool {
        const LINKED: [usize; 6] = [0, 1, 2, 9, 10, 11];
        self.make == Make::Opl3 && LINKED.iter().position(|&first| first == voice).is_some_and(|bit| self.bytes[0x104] >> bit & 1 != 0)
    }
    /// Голос — второй из таких двух: сам он не звучит, его операторы забрал первый.
    pub fn taken(&self, voice: usize) -> bool {
        voice % 9 >= 3 && self.four(voice - 3)
    }
    /// Голоса с седьмого по девятый стали ударными.
    pub fn drums(&self) -> bool {
        self.make != Make::Vrc7 && self.bytes[if self.make.small() { 0x0E } else { 0xBD }] & 0x20 != 0
    }
    /// Глубокая ли дрожь громкости (тремоло) и высоты (вибрато).
    pub fn deep(&self) -> [bool; 2] {
        [7, 6].map(|bit| self.make.small() || self.bytes[0xBD] >> bit & 1 != 0)
    }
    /// Слышно ли голос слева и справа.
    pub fn sides(&self, voice: usize) -> [bool; 2] {
        let sides = self.of(0xC0, voice);
        [4, 5].map(|bit| !(self.make == Make::Opl3 && self.modern()) || sides >> bit & 1 != 0)
    }
    /// Как связаны операторы. 0 — первый сдвигает второго, 1 — звучат оба; у голоса из четырёх — ещё и второй бит, от второй пары.
    pub fn link(&self, voice: usize) -> u8 {
        if self.make.small() {
            return 0;
        }
        let one = |voice| (self.of(0xC0, voice) & 1) as u8;
        one(voice) | if self.four(voice) { one(voice + 3) << 1 } else { 0 }
    }
    /// Какие операторы голоса слышны сами, а не сдвигают других: по биту на оператор.
    pub fn heard(&self, voice: usize) -> u8 {
        let link = usize::from(self.link(voice));
        if self.four(voice) {
            [8, 9, 10, 13][link]
        } else if self.drums() && matches!(voice, 7 | 8) {
            3
        } else {
            [2, 3][link]
        }
    }
    /// На сколько разрядов убавить первый оператор, когда он сдвигает сам себя. `None` — не сдвигает.
    pub fn feedback(&self, voice: usize) -> Option<u32> {
        let force = if self.make.small() { u32::from(self.patch(voice)[3]) & 7 } else { (self.of(0xC0, voice) >> 1 & 7) as u32 };
        (force != 0).then(|| 10 - force)
    }
    /// Инструмент голоса OPLL.
    fn patch(&self, voice: usize) -> [u8; 8] {
        match self.of(0x30, voice) >> 4 {
            _ if self.drums() && voice >= 6 => OPLL[15 + voice - 6],
            0 => core::array::from_fn(|i| self.bytes[i]), // свой: его задают первые восемь регистров
            number if self.make == Make::Vrc7 => VRC7[number - 1],
            number => OPLL[number - 1],
        }
    }
    pub fn tone(&self, voice: usize, operator: usize) -> Tone {
        // Сначала — четыре числа о звуке, в том виде, в каком их хранит OPL: признаки и множитель; уровень; атака и спад; удержание и отпускание.
        let (raw, pitch, wave, split);
        if self.make.small() {
            let patch = self.patch(voice);
            let volume = self.of(0x30, voice);
            let level = usize::from(patch[2 + operator]);
            // Громкость слышного оператора — в регистре голоса, а у первого — в инструменте.
            let quiet = if operator == 1 {
                (volume & 15) * 4
            } else if self.drums() && voice >= 7 {
                (volume >> 4) * 4
            } else {
                level & 63
            };
            raw = [usize::from(patch[operator]), quiet | [0, 2, 1, 3][level >> 6] << 6, usize::from(patch[4 + operator]), usize::from(patch[6 + operator])];
            pitch = (self.of(0x20, voice) & 15) << 9 | self.of(0x10, voice) << 1;
            wave = patch[3] >> (3 + operator) & 1;
            split = 0;
        } else {
            let place = voice / 9 * 256 + voice % 9 / 3 * 8 + voice % 3 + 3 * operator;
            raw = [0x20, 0x40, 0x60, 0x80].map(|group| usize::from(self.bytes[group + place]));
            let owner = if self.taken(voice) { voice - 3 } else { voice };
            pitch = (self.of(0xB0, owner) & 31) << 8 | self.of(0xA0, owner);
            wave = match self.make {
                Make::Opl2 if self.bytes[1] & 0x20 != 0 => self.bytes[0xE0 + place] & 3,
                Make::Opl3 => self.bytes[0xE0 + place] & if self.modern() { 7 } else { 3 },
                _ => 0,
            };
            split = self.bytes[8] >> 6 & 1;
        }
        let [flags, level, fast, slow] = raw.map(|value| value as u32);
        let (pitch, octave) = (pitch as u32, pitch as u32 >> 10);
        // Высокие ноты тише: на 1,5, 3 или 6 дБ за октаву.
        const HIGH: [u32; 16] = [0, 24, 32, 37, 40, 43, 45, 47, 48, 50, 51, 52, 53, 54, 55, 56];
        let slope = [0, 2, 1, 3][level as usize >> 6];
        let quieter = if slope == 0 { 0 } else { HIGH[(pitch >> 6 & 15) as usize].saturating_sub(8 * (7 - octave)) << slope };
        // И затухают они быстрее.
        let extra = (octave << 1 | pitch >> (9 - split) & 1) >> if flags & 0x10 != 0 { 0 } else { 2 };
        let rate = |raw: u32| if raw == 0 { 0 } else { (raw * 4 + extra).min(63) as u8 };
        let (hold, release, sustain) = (flags & 0x20 != 0, rate(slow & 15), slow >> 4);
        // У OPLL отпущенная нота затухает по-своему: скорость из инструмента идёт в дело, только если он держит звук.
        let last = if !self.make.small() {
            release
        } else if self.of(0x20, voice) & 0x20 != 0 {
            20
        } else if hold {
            release
        } else {
            28
        };
        let depress = 48; // спад перед новой нотой, только у OPLL
        // Множители 11, 13 и 14 микросхема не умеет: выходят 10, 12 и 15.
        let multiple = (flags & 14 | 0xC2AA >> (flags & 15) & 1) * 2;
        Tone {
            pitch,
            multiple: multiple.max(1),
            total: ((level & 63) << 3) + quieter,
            sustain: (sustain | (sustain + 1) & 16) << 5,
            rates: [rate(fast >> 4), rate(fast & 15), if hold { 0 } else { release }, last, depress],
            tremolo: flags & 0x80 != 0,
            vibrato: flags & 0x40 != 0,
            wave,
        }
    }
    /// Записать число и рассказать `key`, что стало с клавишами: голос, его операторы по биту на каждый, нажаты ли и не ударные ли это.
    pub fn set(&mut self, index: usize, value: u8, mut key: impl FnMut(usize, u8, u8, bool)) {
        let Some(byte) = self.bytes.get_mut(index) else { return };
        *byte = value;
        let small = self.make.small();
        if index == if small { 0x0E } else { 0xBD } {
            let keys = if value & 0x20 != 0 { value } else { 0 };
            let bit = |bit: u8| keys >> bit & 1;
            key(6, 3, bit(4) * 3, true);
            key(7, 3, bit(0) | bit(3) << 1, true);
            key(8, 3, bit(2) | bit(1) << 1, true);
        } else if index & 0xF0 == if small { 0x20 } else { 0xB0 } && index & 15 < 9 {
            let voice = (index >> 8) * 9 + (index & 15);
            let keys = if value & if small { 0x10 } else { 0x20 } != 0 { 3 } else { 0 };
            if !self.taken(voice) {
                key(voice, 3, keys, false);
                if self.four(voice) {
                    key(voice + 3, 3, keys, false);
                }
            }
        }
    }
}
