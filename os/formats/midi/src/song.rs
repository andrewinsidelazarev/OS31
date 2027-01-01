//! Песня целиком: молчаливый проход при открытии, игра и перемотка.
use crate::{
    bank::Bank,
    effects::Effects,
    limit::Limiter,
    loud::Meter,
    play::{FULL, Player, State},
    smf::Score,
    voice::Mix,
};
use os::{
    Error, Result,
    alloc::{boxed::Box, vec::Vec},
    codec::{Source, add},
    float,
};

/// Сколько отсчётов банка держим в памяти, не больше: их двенадцать мегабайтов.
const SAMPLES: usize = 6 << 20;
/// После последнего звука песня идёт ещё столько секунд: доигрывает отзвук. В конце он плавно пропадает.
pub const TAIL: f32 = 1.5;
/// Тише этого — уже не звук: −70 дБ.
const QUIET: f32 = 1e-7;
/// Молча идём кусками по одной пятидесятой секунды.
const STEPS: u32 = 50;
/// Меток для перемотки. Набралось столько — выбрасываем каждую вторую, а следующие ставим вдвое реже.
const MARKS: usize = 32;
/// Самых громких мест, которые проигрываем по-настоящему ещё до начала, сколько секунд между ними и сколько каждое длится. Немного звука
/// перед ним — чтобы успели отозваться эффекты.
const PLACES: usize = 6;
const APART: f32 = 2.0;
const PLACE: f32 = 0.15;
const BEFORE: f32 = 0.05;
/// Самый громкий пик песни — на полдецибела выше предела ограничителя: он лишь подстраховывает. Раньше ему оставляли два с половиной, и в
/// песне, где громкие удары идут подряд, он прижимал и отпускал звук по нескольку раз в секунду — это слышно как лёгкий хрип.
const PEAK: f32 = 0.95;
/// Усиление с выключенным нормализатором: одно на все песни. Запас как у обычных синтезаторов — и громкая песня играет, не упираясь в предел.
const PLAIN: f32 = 0.65;

pub struct Tune {
    pub player: Player,
    effects: Effects,
    limiter: Limiter,
    mix: Box<Mix>,
    /// Усиление, которое подобрал нормализатор, и выключен ли он.
    gain: f32,
    pub plain: bool,
    /// Кадров в песне вместе с хвостом.
    pub end: u64,
    marks: Vec<State>,
    /// Сколько кадров между метками.
    space: u64,
    /// Фильтр, который убирает постоянную составляющую: прошлые вход и выход.
    still: [[f32; 2]; 2],
    hold: f32,
    volume: f32,
}
impl Tune {
    pub fn open(score: Score, file: &mut Source, rate: u32) -> Result<Tune> {
        let bank = Bank::open(file)?;
        let mut player = Player::new(score, bank, rate)?;
        // Памяти нет — берём записи грубее: песня зазвучит глуше, но зазвучит.
        let mut most = SAMPLES;
        while let Err(why) = player.bank.load(file, most) {
            most /= 2;
            if why != Error::NO_MEMORY || most < SAMPLES >> 5 {
                return Err(why);
            }
        }
        let mix = Mix::new();
        let mut tune = Tune {
            effects: Effects::new(player.rate)?,
            limiter: Limiter::new(player.rate),
            player,
            mix,
            gain: 1.0,
            plain: false,
            end: 0,
            marks: Vec::new(),
            space: u64::from(rate) * 5,
            still: [[0.0; 2]; 2],
            hold: 1.0 - core::f32::consts::TAU * 5.0 / rate as f32,
            volume: 1.0,
        };
        tune.listen(rate)?;
        Ok(tune)
    }
    /// Поставить метку: с неё песню можно продолжить.
    fn mark(&mut self) -> Result {
        let state = &self.player.state;
        os::spare(size_of_val(&state.voices[..]) + size_of_val(&state.channels[..]))?;
        add(&mut self.marks, state.clone())
    }
    /// Пройти песню молча.
    fn listen(&mut self, rate: u32) -> Result {
        let mut meter = Meter::new(rate);
        let mut places: Vec<(f32, u64)> = Vec::new();
        let mut last = 0;
        self.mark()?;
        // Ноты, которые забыли отпустить, у иных инструментов звучат вечно: дальше десяти секунд после конца не ждём.
        let most = u64::from(self.player.score.end) * u64::from(rate) / u64::from(crate::smf::UNITS) + u64::from(rate) * 10;
        while !self.player.over() && self.player.state.frame < most {
            let (time, power) = self.player.skip(rate / STEPS)?;
            meter.add(power, 0.0, time);
            let frame = self.player.state.frame;
            // Держим самые громкие места; из соседних — одно.
            let start = frame - u64::from(time);
            let near = |place: &(f32, u64)| start < place.1 + (APART * rate as f32) as u64;
            match places.iter().rposition(near) {
                Some(place) if places[place].0 >= power => {}
                Some(place) => places[place] = (power, start),
                None => add(&mut places, (power, start))?,
            }
            if power > QUIET {
                last = frame;
            }
            if frame >= self.space * self.marks.len() as u64 {
                if self.marks.len() == MARKS {
                    let mut even = false;
                    self.marks.retain(|_| {
                        even = !even;
                        even
                    });
                    self.space *= 2;
                }
                if frame >= self.space * self.marks.len() as u64 {
                    self.mark()?;
                }
            }
        }
        if last == 0 {
            return Err(Error::BAD_VALUE); // ни одного звука
        }
        self.end = last + (TAIL * rate as f32) as u64;
        // Пиков в этом проходе не видно, а мощность голосов — лишь примерная: они складываются как попало, и к ним прибавятся эффекты.
        // Поэтому самые громкие места проигрываем про себя по-настоящему.
        places.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let (mut peak, mut guess, mut real) = (0.0f32, 0.0, 0.0);
        for &(_, start) in places.iter().take(PLACES) {
            self.seek(start.saturating_sub((BEFORE * rate as f32) as u64))?;
            let until = start + (PLACE * rate as f32) as u64;
            while self.player.state.frame < until.min(self.end) {
                let count = self.make(1.0)?;
                for one in &self.mix.dry[..count] {
                    peak = peak.max(one[0].abs()).max(one[1].abs());
                    real += one[0] * one[0] + one[1] * one[1];
                }
                guess += self.player.powers().iter().sum::<f32>() * count as f32;
            }
        }
        self.gain = (meter.gain() * float::sqrt(guess / real.max(1e-9))).min(PEAK / peak);
        self.seek(0)
    }
    /// Во сколько раз усиливаем сейчас.
    pub fn gain(&self) -> f32 {
        if self.plain { PLAIN } else { self.gain }
    }
    /// Перейти к этому кадру.
    pub fn seek(&mut self, frame: u64) -> Result {
        let frame = frame.min(self.end);
        let mark = self.marks.iter().rposition(|mark| mark.frame <= frame).unwrap_or(0);
        self.player.state = self.marks[mark].clone();
        while self.player.state.frame < frame {
            let left = (frame - self.player.state.frame).min(self.player.rate as u64 / u64::from(STEPS));
            self.player.skip(left as u32)?;
        }
        self.effects.clear();
        self.limiter.reset();
        self.still = [[0.0; 2]; 2];
        self.player.state.ordered = true;
        self.volume = self.player.state.volume[1];
        Ok(())
    }
    /// Следующий кусок звука. Пустой — песня кончилась.
    pub fn more(&mut self) -> Result<&[[f32; 2]]> {
        if self.player.state.frame >= self.end {
            return Ok(&[]);
        }
        let count = self.make(self.gain())?;
        let sound = &mut self.mix.dry[..count];
        self.limiter.play(sound);
        Ok(sound)
    }
    /// Кусок звука до ограничителя: ноты, эффекты и громкость.
    fn make(&mut self, gain: f32) -> Result<usize> {
        let count = self.player.play(&mut self.mix)?;
        if core::mem::take(&mut self.player.state.ordered) {
            self.effects.order(&self.player.state.orders);
        }
        self.effects.play(&mut self.mix, count);
        let sound = &mut self.mix.dry[..count];
        let left = self.end.saturating_sub(self.player.state.frame) as f32 / (TAIL / 2.0 * self.player.rate);
        // Общая громкость песни меняется плавно, за один кусок.
        let to = self.player.state.volume[1] * left.min(1.0);
        let step = (to - self.volume) / count as f32;
        for one in sound.iter_mut() {
            self.volume += step;
            for side in 0..2 {
                let input = one[side];
                let output = input - self.still[0][side] + self.hold * self.still[1][side];
                (self.still[0][side], self.still[1][side]) = (input, output);
                one[side] = output * self.volume * gain / FULL;
            }
        }
        Ok(count)
    }
}
