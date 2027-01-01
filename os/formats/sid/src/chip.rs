//! Микросхема SID, 6581 или 8580: три голоса, у каждого генератор и огибающая, и один фильтр на всех.
//!
//! ВРЕМЯ. Огибающие идут по тактам процессора: песни меняют их регистры когда угодно, и важен каждый такт. Но между записями в регистры считать
//! их по одному такту незачем: прибавляем сразу всё, что прошло. Волны считаем каждые четыре такта, четверть миллиона точек в секунду, а в отсчёт
//! звука идёт среднее пяти-шести: так на высоких нотах не появляется лишних призвуков. Фильтр работает уже с отсчётами.
//!
//! Уровни, кривые фильтра и смешанные волны — из проигрывателя cRSID (файл LICENSE.cRSID рядом): автор снимал их с настоящих микросхем.
use crate::c64::STEP;
use core::f32::consts::PI;
use os::{Result, alloc::vec::Vec, codec::room, float};

/// Где слышно микросхему.
#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Left,
    Right,
    Middle,
}

/// Тактов между шагами огибающей для шестнадцати скоростей.
const PERIODS: [u16; 16] = [9, 32, 63, 95, 149, 220, 267, 313, 392, 977, 1954, 3126, 3907, 11720, 19532, 31251];
/// Счётчик скорости у микросхемы пятнадцать битов. Скорость сделали меньше, чем он уже насчитал, — он пройдёт полный круг: так устроен
/// знаменитый «сбой ADSR», на который авторы песен рассчитывали.
const CIRCLE: u32 = 0x8000;

/// Во сколько раз спад медленнее роста: чем тише, тем медленнее. Так по прямой получается похожее на экспоненту.
fn slowness(level: u8) -> u8 {
    match level {
        0 => 1,
        1..=6 => 30,
        7..=14 => 16,
        15..=26 => 8,
        27..=54 => 4,
        55..=93 => 2,
        _ => 1,
    }
}

/// Огибающая голоса.
#[derive(Clone, Copy, Default)]
struct Envelope {
    level: u8,
    /// Клавиша нажата.
    held: bool,
    /// Громкость растёт.
    rises: bool,
    /// Ноль ещё не достигнут: дойдя до него, огибающая замирает.
    alive: bool,
    counter: u32,
    slow: u8,
}
impl Envelope {
    /// Прошло столько тактов; регистры всё это время были такими.
    fn pass(&mut self, mut ticks: u32, control: u8, attack_decay: u8, sustain_release: u8) {
        let held = control & 1 != 0;
        if held != self.held {
            (self.held, self.rises) = (held, held);
            self.alive |= held;
        }
        loop {
            let speed = if self.rises {
                attack_decay >> 4
            } else if self.held {
                attack_decay & 15
            } else {
                sustain_release & 15
            };
            let period = u32::from(PERIODS[usize::from(speed)]);
            let wait = if self.counter < period { period - self.counter } else { CIRCLE - self.counter + period };
            if ticks < wait {
                self.counter = (self.counter + ticks) % CIRCLE;
                return;
            }
            ticks -= wait;
            self.counter = 0;
            self.step(sustain_release);
        }
    }
    fn step(&mut self, sustain_release: u8) {
        if !self.rises {
            self.slow = self.slow.wrapping_add(1);
            if self.slow != slowness(self.level) {
                return;
            }
        }
        self.slow = 0;
        if !self.alive {
            return;
        }
        if self.rises {
            self.level = self.level.wrapping_add(1);
            self.rises = self.level != 0xFF;
        } else if !self.held || self.level != (sustain_release >> 4) * 0x11 {
            self.level = self.level.wrapping_sub(1);
            self.alive = self.level != 0;
        }
    }
}

/// Волна голоса.
#[derive(Clone, Copy, Default)]
enum Form {
    /// Волна не выбрана: выход держит последний уровень.
    #[default]
    Hold,
    /// Уровень прямо из старшего байта частоты: так песни играют записанный звук.
    Level(u32),
    Triangle,
    Saw,
    Pulse,
    Noise,
    /// Две-три волны сразу: они портят друг друга, и что выйдет, проще измерить, чем посчитать. С какого места таблицы и есть ли в смеси
    /// прямоугольная волна и треугольник.
    Mix {
        table: usize,
        pulse: bool,
        triangle: bool,
    },
    /// Шум вместе с другой волной глохнет.
    Silence,
}

/// Куда идёт голос.
#[derive(Clone, Copy, Default, PartialEq)]
enum Way {
    #[default]
    Nowhere,
    Plain,
    Filter,
}

/// Настройка голоса: всё, что можно вычислить из регистров заранее.
#[derive(Clone, Copy, Default)]
struct Voice {
    /// Шаг фазы за точку волны.
    step: u32,
    form: Form,
    /// Генератор остановлен.
    test: bool,
    /// Начинать волну заново вместе с соседним голосом и переворачивать треугольник по его фазе.
    sync: bool,
    ring: bool,
    /// Где прямоугольная волна меняет знак, 0–4095.
    width: u32,
    way: Way,
}

/// Генератор голоса.
#[derive(Clone, Copy)]
struct Oscillator {
    phase: u32,
    /// Регистр сдвига, из которого получается шум.
    noise: u32,
    /// Последний уровень волны, 0–65535.
    out: u32,
    /// Ещё столько тактов треугольник не трогает выход: его включили только затем, чтобы сдвинуть фазу.
    hold: i32,
}

/// Полный круг фазы и её старший бит.
const TURN: u32 = 1 << 24;
const HALF: u32 = TURN / 2;
/// Точек волны в отсчёте — не больше.
const MOST: usize = 40;

/// Смешанные волны: пила с треугольником, прямоугольная с треугольником, с пилой и со всеми. По 4096 уровней.
static WAVES: [u8; 4 * 4096] = *include_bytes!("waves.bin");

/// У старой микросхемы лестница резисторов в огибающей кривая.
#[rustfmt::skip]
static OLD_LEVELS: [u8; 256] = [
    0, 2, 3, 4, 5, 6, 7, 9, 9, 11, 11, 13, 13, 15, 16, 18,
    17, 19, 20, 21, 22, 23, 24, 26, 26, 28, 28, 30, 30, 32, 33, 35,
    33, 35, 36, 37, 38, 39, 40, 42, 42, 44, 44, 46, 46, 48, 49, 51,
    50, 52, 53, 54, 55, 56, 57, 59, 59, 61, 61, 63, 63, 65, 66, 68,
    64, 66, 66, 68, 68, 70, 71, 73, 73, 74, 75, 77, 77, 79, 80, 82,
    81, 83, 83, 85, 85, 87, 88, 90, 90, 91, 92, 94, 94, 96, 97, 99,
    97, 98, 99, 101, 101, 103, 104, 106, 105, 107, 108, 110, 110, 112, 113, 115,
    114, 115, 116, 118, 118, 120, 121, 123, 122, 124, 125, 127, 127, 129, 130, 132,
    123, 125, 126, 128, 128, 130, 131, 133, 132, 134, 135, 137, 137, 139, 140, 141,
    140, 142, 143, 145, 145, 147, 148, 150, 149, 151, 152, 154, 154, 156, 157, 158,
    156, 158, 159, 161, 161, 163, 164, 165, 165, 167, 168, 170, 170, 172, 172, 174,
    173, 175, 176, 178, 178, 180, 181, 182, 182, 184, 185, 187, 187, 189, 189, 191,
    187, 189, 190, 192, 192, 194, 194, 196, 196, 198, 199, 200, 201, 202, 203, 205,
    204, 206, 207, 209, 209, 211, 211, 213, 213, 215, 216, 217, 218, 219, 220, 222,
    220, 222, 223, 225, 225, 227, 227, 229, 229, 231, 232, 233, 234, 235, 236, 238,
    237, 239, 240, 242, 242, 244, 244, 246, 246, 248, 249, 250, 251, 252, 253, 255,
];

/// Резонанс фильтра: на сколько он глушит сам себя, 4096 — целиком. Старая и новая микросхемы.
#[rustfmt::skip]
const RESONANCE: [[i32; 16]; 2] = [
    [0x168F, 0x168F, 0x168F, 0x168F, 0x168F, 0x168F, 0x1555, 0x1249, 0x1000, 0xE38, 0xCCC, 0xBA2, 0xAAA, 0x9D8, 0x924, 0x888],
    [0x16A0, 0x14BF, 0x1306, 0x1172, 0x1000, 0xEAC, 0xD74, 0xC56, 0xB50, 0xA5F, 0x983, 0x8B9, 0x800, 0x756, 0x6BA, 0x62B],
];

/// Громкость новой микросхемы, когда регистром громкости играют запись в восемь битов: в ход идут и биты фильтра. Измерил Pex «Mahoney» Tufvesson,
/// таблицы отдал всем: https://livet.se/mahoney/timeline.php. Полная громкость — 16384.
#[rustfmt::skip]
static EIGHT_BITS: [i16; 256] = [
    4863, 5606, 6359, 7102, 7910, 8662, 9407, 10148, 11083, 11838, 12577, 13320, 14143, 14877, 15619, 16384,
    4859, 4158, 3466, 2775, 2045, 1362, 680, 7, -814, -1489, -2147, -2803, -3515, -4162, -4805, -5449,
    4863, 5595, 6333, 7071, 7865, 8597, 9343, 10071, 10988, 11725, 12465, 13192, 13987, 14732, 15459, 16191,
    4857, 4160, 3471, 2782, 2052, 1374, 699, 24, -796, -1460, -2125, -2777, -3474, -4132, -4771, -5410,
    4860, 5619, 6377, 7137, 7960, 8712, 9472, 10234, 11180, 11935, 12706, 13453, 14271, 15034, 15794, 16543,
    4855, 4183, 3513, 2848, 2140, 1482, 828, 172, -620, -1263, -1907, -2545, -3217, -3850, -4481, -5098,
    4859, 5608, 6356, 7103, 7912, 8659, 9406, 10156, 11092, 11834, 12584, 13337, 14137, 14884, 15644, 16380,
    4854, 4184, 3518, 2854, 2148, 1493, 842, 194, -604, -1241, -1882, -2518, -3191, -3816, -4446, -5066,
    4860, 4850, 4840, 4828, 4817, 4806, 4795, 4784, 4773, 4760, 4748, 4739, 4725, 4714, 4703, 4689,
    4850, 3395, 1945, 513, -1018, -2432, -3829, -5215, -6933, -8294, -9645, -10993, -12430, -13744, -15064, -16384,
    4857, 4842, 4829, 4812, 4796, 4783, 4767, 4751, 4732, 4721, 4702, 4688, 4673, 4656, 4642, 4628,
    4850, 3401, 1963, 537, -983, -2386, -3784, -5153, -6860, -8223, -9558, -10893, -12334, -13636, -14939, -16246,
    4860, 4865, 4873, 4881, 4886, 4894, 4901, 4905, 4915, 4924, 4928, 4934, 4942, 4952, 4953, 4961,
    4851, 3422, 2004, 599, -899, -2281, -3658, -5013, -6688, -8031, -9371, -10668, -12084, -13394, -14660, -15942,
    4856, 4858, 4862, 4866, 4870, 4870, 4873, 4878, 4878, 4882, 4886, 4886, 4888, 4894, 4894, 4897,
    4849, 3431, 2022, 627, -870, -2236, -3601, -4958, -6616, -7948, -9278, -10596, -11972, -13272, -14569, -15809,
];

/// На сколько фильтр двигается за отсчёт при каждой из 2048 частот среза: старая и новая микросхемы, 4096 — целиком.
pub struct Curves([Vec<u16>; 2]);
impl Curves {
    pub fn new(rate: u32) -> Result<Curves> {
        // Старая: до 192 — почти без изменений, дальше по 8,3 Гц на шаг. Новая — ровно по 6 Гц.
        Ok(Curves([curve(rate, 225.75, 8.2932, 192)?, curve(rate, 12.0, 6.0, 0)?]))
    }
}
/// Первая частота, шаг и сколько первых значений одинаковы.
fn curve(rate: u32, first: f64, step: f64, same: usize) -> Result<Vec<u16>> {
    // Фильтр каждый отсчёт проходит долю 1 − e^(−2πf/rate). Частоты идут ровно, поэтому каждая следующая степень — прошлая, умноженная на одно число.
    let power = |hertz: f64| {
        let x = -core::f64::consts::TAU * hertz / f64::from(rate);
        (1..16).rev().fold(1.0, |sum, n| 1.0 + sum * x / f64::from(n))
    };
    let (mut now, by) = (power(first), power(step));
    let mut curve = room(2048)?;
    for (index, to) in curve.iter_mut().enumerate() {
        if index > same {
            now *= by;
        }
        *to = (4096.0 * (1.0 - now)) as u16;
    }
    Ok(curve)
}

/// Во сколько раз ухо слышит мощность этой частоты сильнее, чем мощность тысячи герц: два фильтра из BS.1770, правила измерения громкости.
fn ear(hertz: f32) -> f32 {
    let (high, low) = (hertz / 1682.0, hertz / 38.1);
    let (high, low) = (high * high, low * low);
    // Верх громче в полтора раза, а низ пропадает.
    let (up, own, cut) = (1.0 - 1.585 * high, 1.0 - high, 1.0 - low);
    (up * up + 3.165 * high) / (own * own + 2.0 * high) * low * low / (cut * cut + 3.996 * low)
}

/// Простой фильтр низких частот перед тем, как из точек волны взять отсчёт звука: 18 кГц.
#[derive(Clone, Default)]
struct Smooth {
    now: i32,
    before: i32,
}
impl Smooth {
    /// Среднее всех точек отсчёта.
    fn play(&mut self, points: &[i32]) -> i32 {
        let mut sum = 0;
        for point in points {
            let before = core::mem::replace(&mut self.before, self.now);
            self.now += (point + self.now * 3 - before * 4) >> 3;
            sum += self.now;
        }
        sum / points.len() as i32
    }
}

#[derive(Clone)]
pub struct Chip {
    /// Где её регистры в окне ввода-вывода.
    base: usize,
    old: bool,
    side: Side,
    /// В регистры писали: настройку голосов пора прочесть заново.
    changed: bool,
    /// Сколько раз песня меняла громкость с прошлого наброска.
    turns: u32,
    voices: [Voice; 3],
    envelopes: [Envelope; 3],
    /// До какого такта доведены огибающие.
    clock: u32,
    oscillators: [Oscillator; 3],
    /// Поднялся ли у третьего голоса старший бит фазы на последней точке: первый голос начинает волну заново по нему.
    rise: bool,
    plain: Smooth,
    filtered: Smooth,
    low: i32,
    band: i32,
    /// Сглаженная громкость, 4096 — единица: быстрые её скачки — это записанный звук, он идёт отдельно.
    volume: i32,
    /// Постоянная составляющая восьмибитной записи.
    middle: Option<i32>,
}

impl Chip {
    pub fn new(base: usize, old: bool, side: Side) -> Chip {
        let oscillator = Oscillator { phase: 0, noise: 0x7F_FFFF, out: 0, hold: 0 };
        Chip {
            base,
            old,
            side,
            changed: true,
            turns: 0,
            voices: Default::default(),
            envelopes: Default::default(),
            clock: 0,
            oscillators: [oscillator; 3],
            rise: false,
            plain: Smooth::default(),
            filtered: Smooth::default(),
            low: 0,
            band: 0,
            volume: 0,
            middle: None,
        }
    }
    pub fn has(&self, at: usize) -> bool {
        (self.base..self.base + 0x20).contains(&at)
    }
    /// Сейчас в регистр `at` запишут новое число.
    pub fn touch(&mut self, written: &[u8; 0x1000], at: usize, clock: u32) {
        let register = at - self.base;
        self.turns += u32::from(register == 0x18);
        // Управление голосом и огибающая: до этого такта действовали прежние числа.
        if register < 21 && register % 7 >= 4 {
            self.catch_up(written, clock);
        }
        self.changed = true;
    }
    /// Довести огибающие до этого такта.
    pub fn catch_up(&mut self, written: &[u8; 0x1000], clock: u32) {
        let ticks = clock.wrapping_sub(self.clock);
        self.clock = clock;
        if ticks == 0 {
            return;
        }
        let registers = written[self.base..].chunks_exact(7);
        for (envelope, voice) in self.envelopes.iter_mut().zip(registers) {
            envelope.pass(ticks, voice[4], voice[5], voice[6]);
        }
    }
    /// Волна и огибающая третьего голоса.
    pub fn wave(&self) -> u8 {
        (self.oscillators[2].out >> 8) as u8
    }
    pub fn envelope(&self) -> u8 {
        self.envelopes[2].level
    }
    pub fn levels(&self) -> impl Iterator<Item = u8> {
        self.envelopes.iter().map(|envelope| envelope.level)
    }

    /// Прочесть настройку голосов из регистров.
    fn tune(&mut self, registers: &[u8], real: bool) {
        self.changed = false;
        let (filter, mode) = (registers[0x17], registers[0x18]);
        for (number, (voice, registers)) in self.voices.iter_mut().zip(registers.chunks_exact(7)).enumerate() {
            let &[low, high, width_low, width_high, control, _, _] = registers else { continue };
            *voice = Voice {
                step: u32::from(u16::from_le_bytes([low, high])) * 4,
                form: match control >> 4 {
                    0 if real && control == 1 => Form::Level(u32::from(high) << 8),
                    0 => Form::Hold,
                    1 => Form::Triangle,
                    2 => Form::Saw,
                    4 => Form::Pulse,
                    3 => Form::Mix { table: 0, pulse: false, triangle: false },
                    5 => Form::Mix { table: 0x1000, pulse: true, triangle: true },
                    6 => Form::Mix { table: 0x2000, pulse: true, triangle: false },
                    7 => Form::Mix { table: 0x3000, pulse: true, triangle: false },
                    8 => Form::Noise,
                    _ => Form::Silence,
                },
                test: control & 8 != 0,
                sync: control & 2 != 0,
                ring: control & 4 != 0,
                width: u32::from(u16::from_le_bytes([width_low, width_high & 15])),
                way: if filter >> number & 1 != 0 {
                    Way::Filter
                } else if number == 2 && mode & 0x80 != 0 {
                    Way::Nowhere // третий голос отключают, когда нужна только его волна
                } else {
                    Way::Plain
                },
            };
        }
    }

    /// Мощность голосов, слышимая ухом, и самый большой отсчёт, который они могут дать, — по регистрам, без самого звука.
    ///
    /// Волна — это основной тон и обертона, и у каждой формы их силы известны. Ухо слышит верх громче, чем низ, а фильтр часть обертонов
    /// убирает, поэтому складываем их по одному. Восьми хватает: с измеренной громкостью песни сходятся до децибела.
    pub fn sketch(&mut self, written: &[u8; 0x1000], clock: f32, real: bool) -> (f32, f32) {
        /// Выше этого не слышно почти ничего.
        const TOP: f32 = 16000.0;
        const MANY: usize = 8;
        let registers = &written[self.base..self.base + 0x20];
        if self.changed {
            self.tune(registers, real);
        }
        // Громкость меняли чаще, чем её меняют ноты: ею играют записанный звук. Обычная его мощность — на слух.
        const RECORD: f32 = 7.5e8;
        let mut all = if core::mem::take(&mut self.turns) > 5 { RECORD } else { 0.0 };
        let (mut peak, mode) = (0.0, registers[0x18]);
        let cut = f32::from(u16::from(registers[0x16]) << 3 | u16::from(registers[0x15]) & 7);
        let middle = if self.old { 225.75 + 8.2932 * (cut - 192.0).max(0.0) } else { 12.0 + 6.0 * cut };
        let resonance = RESONANCE[usize::from(!self.old)][usize::from(registers[0x17] >> 4)] as f32 / 4096.0;
        for (voice, envelope) in self.voices.iter().zip(&self.envelopes) {
            let level = if self.old { OLD_LEVELS[usize::from(envelope.level)] } else { envelope.level };
            let loud = f32::from(level) * f32::from(mode & 15) * 16.0;
            let hertz = voice.step as f32 / (STEP * TURN) as f32 * clock;
            if loud == 0.0 || voice.test || voice.way == Way::Nowhere || hertz == 0.0 {
                continue;
            }
            peak += loud;
            let mut sum = 0.0;
            for number in 1..=MANY {
                let number = number as f32;
                // Частота этого обертона и его мощность, когда вся волна — от −1 до 1.
                let (tone, power) = match voice.form {
                    Form::Triangle => (number, if number as u32 % 2 == 1 { 0.328 / (number * number * number * number) } else { 0.0 }),
                    Form::Saw => (number, 0.203 / (number * number)),
                    Form::Pulse => {
                        let wave = float::sin(PI * number * voice.width as f32 / 4096.0) / number;
                        (number, 0.811 * wave * wave)
                    }
                    Form::Mix { triangle: false, table: 0 | 0x3000, .. } => (number, 0.04),
                    Form::Mix { .. } => (number, 0.245 / (number * number)),
                    // Шум — не обертона, а все частоты подряд: делим их на восемь полос.
                    Form::Noise => {
                        let (new, share) = (16.0 * hertz, (number - 0.5) / MANY as f32);
                        let place = share * (TOP / new).min(1.0);
                        let wave = float::sin(PI * place) / (PI * place);
                        (place * 16.0, 0.667 * wave * wave * (TOP / new).min(1.0) / MANY as f32)
                    }
                    Form::Hold | Form::Level(_) | Form::Silence => break,
                };
                let hertz = hertz * tone;
                if hertz > TOP {
                    break;
                }
                let mut passed = 1.0;
                if voice.way == Way::Filter {
                    let place = hertz / middle;
                    let (low, band, high) = (f32::from(mode >> 4 & 1), f32::from(mode >> 5 & 1), f32::from(mode >> 6 & 1));
                    let (square, own) = (place * place, 1.0 - place * place);
                    let sides = low - high * square;
                    passed = (sides * sides + band * square) / (own * own + square * resonance * resonance).max(0.001);
                }
                sum += power * passed * ear(hertz);
            }
            all += loud * loud * sum;
        }
        (all * 2.0, peak)
    }

    /// Отсчёт звука из `steps` точек волны: левый и правый.
    pub fn play(&mut self, written: &[u8; 0x1000], curves: &Curves, steps: usize, real: bool) -> [i32; 2] {
        let registers = &written[self.base..self.base + 0x20];
        if self.changed {
            self.tune(registers, real);
        }
        let steps = steps.min(MOST);
        let (mut plain, mut filtered) = ([0; MOST], [0; MOST]);
        self.waves(&mut plain[..steps], &mut filtered[..steps]);
        let (plain, filtered) = (self.plain.play(&plain[..steps]), self.filtered.play(&filtered[..steps]));
        let ordinary = self.output(registers, curves, plain, filtered, real);
        if real && !self.old && eight_bits(registers) {
            // Громкость — сама запись. Среднее её значение не звук, а щелчок в начале: убираем.
            let level = i32::from(EIGHT_BITS[usize::from(registers[0x18])]) * 4 * 256;
            let middle = self.middle.get_or_insert(level);
            *middle += (level - *middle) / 512;
            let sound = level / 256 - *middle / 256;
            return match self.side {
                Side::Left => [sound * 2, 0],
                Side::Right => [0, sound * 2],
                Side::Middle => [sound; 2],
            };
        }
        self.middle = None;
        // Микросхемы стоят по бокам, но недалеко: на другой стороне их тоже слышно.
        let shift = ordinary >> 2;
        match self.side {
            Side::Left => [ordinary + shift, ordinary - shift],
            Side::Right => [ordinary - shift, ordinary + shift],
            Side::Middle => [ordinary; 2],
        }
    }

    /// Точки волн всех голосов: мимо фильтра и в фильтр.
    fn waves(&mut self, plain: &mut [i32], filtered: &mut [i32]) {
        // Сначала фазы: голоса зависят друг от друга, поэтому точка за точкой.
        let steps = plain.len();
        let mut phases = [[0u32; MOST]; 3];
        let before = self.oscillators.map(|oscillator| oscillator.phase);
        for step in 0..steps {
            for (number, voice) in self.voices.iter().enumerate() {
                let phase = &mut self.oscillators[number].phase;
                let old = *phase;
                *phase = if voice.test || voice.sync && self.rise { 0 } else { (old + voice.step) & (TURN - 1) };
                self.rise = *phase & !old & HALF != 0;
                phases[number][step] = *phase;
            }
        }
        let mut nowhere = [0; MOST];
        for (number, voice) in self.voices.iter().enumerate() {
            let envelope = self.envelopes[number].level;
            let loud = i32::from(if self.old { OLD_LEVELS[usize::from(envelope)] } else { envelope });
            let to = match voice.way {
                Way::Plain => &mut plain[..],
                Way::Filter => &mut filtered[..],
                Way::Nowhere => &mut nowhere[..steps],
            };
            // Старший бит фазы соседа: у первого голоса сосед — третий, и видит он его прошлую точку.
            let phase = &phases[number][..steps];
            let near = |step: usize| {
                let phase = match number {
                    0 if step == 0 => before[2],
                    0 => phases[2][step - 1],
                    _ => phases[number - 1][step],
                };
                if voice.ring { phase & HALF } else { 0 }
            };
            self.oscillators[number].play(voice, (before[number], phase), near, (loud, self.old), to);
        }
    }

    /// Фильтр и громкость: последнее, что делает микросхема.
    fn output(&mut self, registers: &[u8], curves: &Curves, plain: i32, filtered: i32, real: bool) -> i32 {
        const ONE: i32 = 4096;
        let (model, mode) = (usize::from(!self.old), registers[0x18]);
        let mut cut = i32::from(registers[0x16]) << 3 | i32::from(registers[0x15] & 7);
        if self.old {
            cut = (cut + (filtered * 105 >> 16)).clamp(0, 2047); // громкий звук сам сдвигает срез: за это 6581 и любят
        }
        let cut = i32::from(curves.0[model][cut as usize]);
        // Три выхода одного фильтра: верхние частоты, полоса вокруг среза и нижние. Песня складывает их как хочет.
        let high = filtered + self.band * RESONANCE[model][usize::from(registers[0x17] >> 4)] / ONE + self.low;
        self.band -= high * cut / ONE;
        self.low += self.band * cut / ONE;
        let mut sound = plain;
        for (bit, part) in [(0x40, -high), (0x20, -self.band), (0x10, self.low)] {
            if mode & bit != 0 {
                sound += part;
            }
        }
        let volume = i32::from(mode & 15);
        if !real {
            return sound * volume;
        }
        // Громкость меняют тысячи раз в секунду, чтобы сыграть запись по четыре бита. Плавную часть оставляем громкостью, а скачки
        // складываем со звуком: иначе они бы трещали, умножаясь на него.
        let jump = volume * ONE - self.volume;
        self.volume += jump / 1024;
        sound * (self.volume >> 12) + jump * 2
    }
}

/// Песня играет запись в восемь битов: три голоса стоят на месте, два из них идут через фильтр, а в регистр громкости пишут отсчёты.
fn eight_bits(registers: &[u8]) -> bool {
    let voice = |at: usize| registers[at + 4] == 0x49 && registers[at + 6] >= 0xF0;
    voice(0) && voice(7) && voice(14) && registers[21] & 7 == 7 && registers[22] == 0xFF && registers[23] == 3
}

/// Точки волны одного голоса: фаза и номер точки — в уровень, уровень с громкостью `loud` — в `to`. Ответ — последний уровень.
#[inline(always)]
fn mix(phases: &[u32], loud: i32, to: &mut [i32], mut wave: impl FnMut(usize, u32) -> u32) -> u32 {
    let mut out = 0;
    for ((step, &phase), to) in phases.iter().enumerate().zip(to) {
        out = wave(step, phase);
        *to += (out as i32 - 0x8000) * loud / 2048;
    }
    out
}

impl Oscillator {
    /// Сыграть голос. `phases` — фаза в каждой точке, `was` — перед первой, `near` — старший бит фазы соседа.
    fn play(&mut self, voice: &Voice, (mut was, phases): (u32, &[u32]), near: impl Fn(usize) -> u32, (loud, old): (i32, bool), to: &mut [i32]) {
        let last = self.out;
        self.out = match voice.form {
            Form::Hold => mix(phases, loud, to, |_, _| last),
            Form::Silence => mix(phases, loud, to, |_, _| 0),
            Form::Level(level) => {
                self.hold = 24;
                mix(phases, loud, to, |_, _| level)
            }
            Form::Saw => mix(phases, loud, to, |_, phase| phase >> 8),
            Form::Pulse => mix(phases, loud, to, |_, phase| if voice.test || phase >> 12 >= voice.width { 0xFFFF } else { 0 }),
            Form::Triangle => {
                let (mut out, mut hold) = (last, self.hold);
                let last = mix(phases, loud, to, |step, phase| {
                    if hold > 0 {
                        hold -= 4;
                    } else {
                        let phase = phase ^ near(step);
                        out = (if phase & HALF != 0 { !phase } else { phase }) >> 7 & 0xFFFF;
                    }
                    out
                });
                self.hold = hold;
                last
            }
            Form::Noise => {
                let mut noise = self.noise;
                let last = mix(phases, loud, to, |_, phase| {
                    if (phase ^ was) & 0x10_0000 != 0 {
                        noise = (noise << 1 | (noise >> 22 ^ noise >> 17) & 1 | u32::from(voice.test)) & 0x7F_FFFF;
                    }
                    was = phase;
                    // Выход собран из восьми разных битов регистра.
                    (noise & 0x10_0000) >> 5
                        | (noise & 0x4_0000) >> 4
                        | (noise & 0x4000) >> 1
                        | (noise & 0x800) << 1
                        | (noise & 0x200) << 2
                        | (noise & 0x20) << 5
                        | (noise & 4) << 7
                        | (noise & 1) << 8
                });
                self.noise = noise;
                last
            }
            Form::Mix { table, pulse, triangle } => {
                let top = if old && !triangle { 0x7FF } else { 0xFFF }; // у старой микросхемы старший бит в смеси пропадает
                mix(phases, loud, to, |step, phase| {
                    if pulse && !voice.test && phase >> 12 < voice.width {
                        return 0;
                    }
                    let at = if triangle { phase ^ near(step) } else { phase } >> 12 & top;
                    u32::from(WAVES[table + at as usize]) << 8
                })
            }
        };
    }
}
