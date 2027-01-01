//! Круги, в которых синтезатор проводит почти всё время: полсотни голосов по 44 100 отсчётов в секунду. Одна лишняя команда здесь — это
//! два миллиона команд в секунду, поэтому всё, что можно, сделано за один проход и без проверок внутри.
//!
//! Высоту меняем, читая запись быстрее или медленнее, и между её отсчётами ведём плавную кривую через четыре соседних (Катмулла — Рома).
//! Множители этой кривой зависят только от места между отсчётами; для [`TURNS`] мест они посчитаны заранее. Поэтому один отсчёт — это
//! четыре целых умножения, а не десяток дробных команд, каждая из которых ждёт предыдущую.
use os::float::fma;

/// Место в записи внутри куска: сколько отсчётов от его начала — в старших 12 битах, доля следующего — в остальных.
pub const PART: u32 = 20;
/// Столько мест между двумя отсчётами.
const TURNS: usize = 1 << 10;
/// Единица в таблице множителей: на столько громче выходит отсчёт из круга.
pub const ONE: f32 = 16384.0;

static CURVE: [[i16; 4]; TURNS] = curve();
const fn curve() -> [[i16; 4]; TURNS] {
    let (mut table, mut at) = ([[0; 4]; TURNS], 0);
    while at < TURNS {
        // Место t — от 0 до 1, берём середину своей доли: t = (2·at + 1) / 2048. Множители — кубические многочлены от него. Считаем в
        // целых, и всё здесь больше настоящего в 2048³ · 2 = 2³⁴ раз, а единица таблицы — 2¹⁴: остаётся сдвинуть на 20.
        let (t, whole) = (2 * at as i64 + 1, 2 * TURNS as i64);
        let (t1, t2, t3) = (t * whole * whole, t * t * whole, t * t * t);
        let [a, c, d] = [2 * t2 - t1 - t3, 4 * t2 + t1 - 3 * t3, t3 - t2];
        let [a, c, d] = [rounded(a), rounded(c), rounded(d)];
        table[at] = [a, 16384 - a - c - d, c, d]; // вместе — ровно единица: тихая ровная запись не должна дрожать
        at += 1;
    }
    table
}
const fn rounded(sum: i64) -> i16 {
    ((sum + (1 << 19)) >> 20) as i16
}

/// Отсчёт на этом месте.
#[inline(always)]
fn read(near: &[i16; 4], place: u32) -> f32 {
    let part = &CURVE[(place >> (PART - 10)) as usize % TURNS];
    let [a, b, c, d] = [0, 1, 2, 3].map(|at| i32::from(near[at]) * i32::from(part[at]));
    (a + b + c + d) as f32
}
/// Самый первый отсчёт куска: с него начинает фильтр, который включили посреди звука.
pub fn first(data: &[i16], place: u32) -> f32 {
    data.first_chunk().map_or(0.0, |near| read(near, place))
}
/// Откуда читать, как быстро и как громко: всё, что круг продвигает от отсчёта к отсчёту.
pub struct Walk<'a> {
    pub data: &'a [i16],
    pub place: u32,
    pub step: u32,
    pub gain: f32,
    pub slope: f32,
}
impl Walk<'_> {
    /// Хватит ли записи на столько отсчётов. Место только растёт, поэтому довольно посмотреть на последнее.
    fn check(&self, count: usize) {
        let last = u64::from(self.place) + u64::from(self.step) * count.saturating_sub(1) as u64;
        assert!(last >> 32 == 0 && (last >> PART) as usize + 4 <= self.data.len());
    }
    /// Прибавить запись к `bus`; `shape` — фильтр.
    #[inline(always)]
    fn each(&mut self, bus: &mut [f32], mut shape: impl FnMut(f32) -> f32) {
        for to in bus {
            let Some(near) = self.data[(self.place >> PART) as usize..].first_chunk() else { return };
            *to = fma(shape(read(near, self.place)), self.gain, *to);
            self.gain += self.slope;
            self.place = self.place.wrapping_add(self.step);
        }
    }
}

// Компилятор ставит команды одного отсчёта подряд, и дробные, которым нужен ответ предыдущей через три такта, простаивают — треть
// времени. Поэтому круги по четыре отсчёта написаны командами процессора: дробная часть отсчёта идёт вперемешку с чтением следующего.
// Rust в этом файле считает то же самое: им кончаем кусок, если отсчётов не кратно четырём, и им же играем на ПК.

/// Прочитать один отсчёт: четыре соседних, умноженных на свои множители. Ответ — в `$one`. Между командами вставлены чужие: `$own` — то,
/// что осталось сделать с прошлым отсчётом. Читать только основные строки: место → адрес, множители → адрес, шаг, восемь загрузок,
/// четыре умножения, сумма.
#[cfg(target_arch = "riscv32")]
macro_rules! point {
    ($one:literal, $a:expr, $b:expr, $c:expr, $d:expr, $e:expr, $f:expr, $g:expr, $h:expr, $i:expr, $j:expr) => {
        concat!(
            "srli {p}, {place}, 20\n",
            "srli {q}, {place}, 7\n",
            $a,
            "sh1add {p}, {p}, {data}\n",
            "and {q}, {q}, {mask}\n",
            $b,
            "add {place}, {place}, {step}\n",
            "add {q}, {q}, {curve}\n",
            $c,
            "lh {r0}, 0({p})\n",
            "lh {r1}, 2({p})\n",
            $d,
            "lh {r2}, 4({p})\n",
            "lh {r3}, 6({p})\n",
            $e,
            "lh {p}, 0({q})\n",
            "lh {r5}, 2({q})\n",
            $f,
            "lh {r6}, 4({q})\n",
            "lh {q}, 6({q})\n",
            $g,
            "mul {r0}, {r0}, {p}\n",
            "mul {r1}, {r1}, {r5}\n",
            $h,
            "mul {r2}, {r2}, {r6}\n",
            "mul {r3}, {r3}, {q}\n",
            $i,
            "add {r0}, {r0}, {r1}\n",
            "add {r2}, {r2}, {r3}\n",
            $j,
            "add {r0}, {r0}, {r2}\n",
            "fcvt.s.w ",
            $one,
            ", {r0}\n",
        )
    };
}
/// Круг по четыре отсчёта. `$tail` — макрос, который делает с прочитанным всё остальное: дорожка стоит на `$at` байтов дальше `to`.
#[cfg(target_arch = "riscv32")]
macro_rules! four {
    ($walk:ident, $bus:ident, $tail:ident, { $($more:tt)* }) => {{
        let whole = $bus.len() & !3;
        if whole > 0 {
            let to = $bus.as_mut_ptr();
            // SAFETY: читаем внутри `data` — это проверил check(), — и пишем в первые `whole` мест дорожки.
            unsafe {
                core::arch::asm!(
                    "2:",
                    point!("{one}", "", "", "", "", "", "", "", "", "", ""),
                    $tail!(point "0"),
                    $tail!(point "4"),
                    $tail!(point "8"),
                    $tail!(last),
                    "bne {to}, {end}, 2b",
                    to = inout(reg) to => _, end = in(reg) to.add(whole), data = in(reg) $walk.data.as_ptr(), curve = in(reg) CURVE.as_ptr(),
                    mask = in(reg) (TURNS - 1) << 3, step = in(reg) $walk.step, place = inout(reg) $walk.place, p = out(reg) _, q = out(reg) _,
                    r0 = out(reg) _, r1 = out(reg) _, r2 = out(reg) _, r3 = out(reg) _, r5 = out(reg) _, r6 = out(reg) _,
                    one = out(freg) _, old = out(freg) _, gain = inout(freg) $walk.gain, slope = in(freg) $walk.slope, $($more)*
                    options(nostack)
                );
            }
        }
        &mut $bus[whole..]
    }};
}

/// Без фильтра: отсчёт · громкость + дорожка.
#[cfg(target_arch = "riscv32")]
macro_rules! plain_tail {
    (point $at:literal) => {
        point!(
            "{one}",
            concat!("flw {old}, ", $at, "({to})\n"),
            "fmadd.s {old}, {one}, {gain}, {old}\n",
            "fadd.s {gain}, {gain}, {slope}\n",
            "",
            concat!("fsw {old}, ", $at, "({to})\n"),
            "",
            "",
            "",
            "",
            ""
        )
    };
    (last) => {
        "flw {old}, 12({to})\naddi {to}, {to}, 16\nfmadd.s {old}, {one}, {gain}, {old}\nfadd.s {gain}, {gain}, {slope}\nfsw {old}, -4({to})"
    };
}
/// С фильтром: формула — у [`still`].
#[cfg(target_arch = "riscv32")]
macro_rules! still_tail {
    (point $at:literal) => {
        point!(
            "{one}", "fmadd.s {out}, {speed}, {four}, {place_of}\n", "fmul.s {one}, {one}, {a}\n", concat!("flw {old}, ", $at, "({to})\n"), "fadd.s {out}, {out}, {one}\n",
            "fadd.s {speed}, {speed}, {one}\n", "fmadd.s {old}, {out}, {gain}, {old}\n", "fnmsub.s {speed}, {pull}, {out}, {speed}\n", "fmsub.s {place_of}, {keep}, {out}, {one}\n",
            "fadd.s {gain}, {gain}, {slope}\n", concat!("fsw {old}, ", $at, "({to})\n")
        )
    };
    (last) => {
        concat!(
            "fmadd.s {out}, {speed}, {four}, {place_of}\nfmul.s {one}, {one}, {a}\nflw {old}, 12({to})\naddi {to}, {to}, 16\nfadd.s {out}, {out}, {one}\nfadd.s {speed}, {speed}, {one}\n",
            "fadd.s {next}, {gain}, {slope}\nfmadd.s {old}, {out}, {gain}, {old}\nfnmsub.s {speed}, {pull}, {out}, {speed}\nfmsub.s {place_of}, {keep}, {out}, {one}\nfmv.s {gain}, {next}\nfsw {old}, -4({to})"
        )
    };
}
/// То же, но множители на каждом отсчёте сдвигаются. Эти сложения никого не ждут: они идут, пока читается свой же отсчёт.
#[cfg(target_arch = "riscv32")]
macro_rules! moving_tail {
    (point $at:literal) => {
        point!(
            "{one}", "fadd.s {a}, {a}, {a_step}\nfmadd.s {out}, {speed}, {four}, {place_of}\n", "fadd.s {pull}, {pull}, {pull_step}\n", "fmul.s {one}, {one}, {a}\nfadd.s {keep}, {keep}, {keep_step}\n",
            concat!("flw {old}, ", $at, "({to})\n"), "fadd.s {out}, {out}, {one}\nfadd.s {speed}, {speed}, {one}\n", "", "fmadd.s {old}, {out}, {gain}, {old}\nfnmsub.s {speed}, {pull}, {out}, {speed}\n",
            "fmsub.s {place_of}, {keep}, {out}, {one}\n", "fadd.s {gain}, {gain}, {slope}\n", concat!("fsw {old}, ", $at, "({to})\n")
        )
    };
    (last) => {
        concat!(
            "fadd.s {a}, {a}, {a_step}\nfmadd.s {out}, {speed}, {four}, {place_of}\nfadd.s {pull}, {pull}, {pull_step}\nfadd.s {keep}, {keep}, {keep_step}\nfmul.s {one}, {one}, {a}\nflw {old}, 12({to})\n",
            "addi {to}, {to}, 16\nfadd.s {out}, {out}, {one}\nfadd.s {speed}, {speed}, {one}\nfadd.s {next}, {gain}, {slope}\nfmadd.s {old}, {out}, {gain}, {old}\n",
            "fnmsub.s {speed}, {pull}, {out}, {speed}\nfmsub.s {place_of}, {keep}, {out}, {one}\nfmv.s {gain}, {next}\nfsw {old}, -4({to})"
        )
    };
}

/// Прибавить к `bus` запись без фильтра.
#[inline(never)]
pub fn plain(mut walk: Walk, bus: &mut [f32]) {
    walk.check(bus.len());
    #[cfg(target_arch = "riscv32")]
    let bus = four!(walk, bus, plain_tail, {});
    walk.each(bus, |one| one);
}
/// С фильтром, который не меняется: таких большинство. `now` — его множители, `past` — память: скорость и место.
///
/// Фильтр — это грузик на пружине. Звук его толкает, пружина (`pull`) тянет назад, а `keep` говорит, какая доля движения остаётся после
/// трения. На бумаге такой фильтр обычно пишут короче: выход = вход·a − b·прошлый выход − c·позапрошлый. Но при низком срезе b почти −2, а
/// c почти 1, и всё дело в крошечной разнице между ними — дробное число её не удержит, и звон выходит на треть громче или тише, чем надо.
/// Здесь та же формула записана через сами эти крошечные разности: pull = (1 + b + c) / 4, keep = c.
#[inline(never)]
pub fn still(mut walk: Walk, bus: &mut [f32], now: [f32; 3], past: &mut [f32; 2]) {
    walk.check(bus.len());
    let ([a, pull, keep], [mut speed, mut place]) = (now, *past);
    #[cfg(target_arch = "riscv32")]
    let bus = four!(walk, bus, still_tail, {
        a = in(freg) a, pull = in(freg) pull, keep = in(freg) keep, four = in(freg) 4.0f32, speed = inout(freg) speed, place_of = inout(freg) place,
        out = out(freg) _, next = out(freg) _,
    });
    walk.each(bus, |one| step(one * a, pull, keep, &mut speed, &mut place));
    *past = [speed, place];
}
/// С фильтром, который ведёт огибающая: его множители на каждом отсчёте сдвигаются на `steps`.
#[inline(never)]
pub fn moving(mut walk: Walk, bus: &mut [f32], now: [f32; 3], steps: [f32; 3], past: &mut [f32; 2]) {
    walk.check(bus.len());
    let ([mut a, mut pull, mut keep], [a_step, pull_step, keep_step], [mut speed, mut place]) = (now, steps, *past);
    #[cfg(target_arch = "riscv32")]
    let bus = four!(walk, bus, moving_tail, {
        a = inout(freg) a, pull = inout(freg) pull, keep = inout(freg) keep, a_step = in(freg) a_step, pull_step = in(freg) pull_step, keep_step = in(freg) keep_step,
        four = in(freg) 4.0f32, speed = inout(freg) speed, place_of = inout(freg) place, out = out(freg) _, next = out(freg) _,
    });
    walk.each(bus, |one| {
        (a, pull, keep) = (a + a_step, pull + pull_step, keep + keep_step);
        step(one * a, pull, keep, &mut speed, &mut place)
    });
    *past = [speed, place];
}
/// Один шаг фильтра. `push` — вход, уже умноженный на свой множитель.
#[inline(always)]
fn step(push: f32, pull: f32, keep: f32, speed: &mut f32, place: &mut f32) -> f32 {
    let out = fma(*speed, 4.0, *place) + push;
    *speed = fma(-pull, out, *speed + push);
    *place = fma(keep, out, -push);
    out
}
/// Разлить дорожку: налево, направо и в первый из эффектов.
#[inline(never)]
pub fn pour(lane: &[f32], dry: &mut [[f32; 2]], send: &mut [f32], [left, right]: [f32; 2], level: f32) {
    for ((&one, to), send) in lane.iter().zip(dry).zip(send) {
        *to = [fma(one, left, to[0]), fma(one, right, to[1])];
        *send = fma(one, level, *send);
    }
}
/// То же, но в один эффект.
#[inline(never)]
pub fn send(lane: &[f32], to: &mut [f32], level: f32) {
    for (&one, to) in lane.iter().zip(to) {
        *to = fma(one, level, *to);
    }
}
