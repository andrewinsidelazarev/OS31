//! Звуковая плата: микросхемы песни, их память и общая громкость.
use crate::{
    adpcm::Adpcm,
    fm::Fm,
    loud::Limiter,
    regs::Make,
    sketch::Sketch,
    smooth::{EDGE, Flow, Smooth},
    waves::{Memory, Waves},
    yamaha::converter,
};
use os::{
    Result,
    alloc::{format, string::String, vec::Vec},
    codec::room,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Opl,
    /// Y8950: OPL и записанный звук.
    MsxAudio,
    Opl2,
    Opl3,
    /// YMF278B: OPL3 и волны.
    Opl4,
    Opll,
    Vrc7,
}
impl Kind {
    pub fn make(self) -> Make {
        match self {
            Kind::Opl | Kind::MsxAudio => Make::Opl,
            Kind::Opl2 => Make::Opl2,
            Kind::Opl3 | Kind::Opl4 => Make::Opl3,
            Kind::Opll => Make::Opll,
            Kind::Vrc7 => Make::Vrc7,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Kind::Opl => "YM3526 (OPL)",
            Kind::MsxAudio => "Y8950 (MSX-AUDIO)",
            Kind::Opl2 => "YM3812 (OPL2)",
            Kind::Opl3 => "YMF262 (OPL3)",
            Kind::Opl4 => "YMF278B (OPL4)",
            Kind::Opll => "YM2413 (OPLL)",
            Kind::Vrc7 => "VRC7",
        }
    }
    /// На сколько микросхема делит свои такты, чтобы получить отсчёт FM.
    fn divider(self) -> u32 {
        match self {
            Kind::Opl3 => 288,
            Kind::Opl4 => 684,
            _ => 72,
        }
    }
    /// Сколько памяти бывает у микросхемы: ОЗУ и ПЗУ.
    pub fn memory(self) -> [usize; 2] {
        match self {
            Kind::MsxAudio => [0x4_0000, 0],
            Kind::Opl4 => [Memory::RAM as usize; 2],
            _ => [0; 2],
        }
    }
}
/// Микросхема песни: какая и сколько тактов в секунду она делает.
#[derive(Clone, Copy)]
pub struct Part {
    pub kind: Kind,
    pub clock: u32,
}
impl Part {
    /// Отсчётов FM в секунду.
    pub fn rate(&self) -> u32 {
        self.clock / self.kind.divider()
    }
}
/// «2 × YM3812 (OPL2)», «Y8950 + YM2413»: у разных микросхем — одни номера, иначе надпись не поместится.
pub fn names(parts: &[Part]) -> String {
    let mut text = String::new();
    let same = parts.iter().all(|part| part.kind == parts[0].kind);
    for (i, part) in parts.iter().enumerate() {
        let count = parts.iter().filter(|other| other.kind == part.kind).count();
        if parts[..i].iter().any(|other| other.kind == part.kind) {
            continue;
        }
        let (plus, times) = (if text.is_empty() { "" } else { " + " }, if count > 1 { format!("{count} × ") } else { String::new() });
        let name = part.kind.name();
        text += &format!("{plus}{times}{}", if same { name } else { name.split(' ').next().unwrap_or(name) });
    }
    text
}
/// Насколько громко микросхема номер `number` слышна слева и справа. Две OPL или OPL2 — это стерео старых звуковых карт: одна слева, вторая справа.
pub fn shares(parts: &[Part], number: usize) -> [f32; 2] {
    // Старые микросхемы тише новых вдвое, а OPL4 — такая же, как OPL3.
    let kind = parts[number].kind;
    let loud = if kind.make() == Make::Opl3 { 2.0 } else { 4.0 };
    let pair = |first: usize| matches!(kind, Kind::Opl | Kind::Opl2) && parts.get(first).is_some_and(|other| other.kind == kind);
    if pair(number + 1) {
        [loud, 0.0]
    } else if number > 0 && pair(number - 1) {
        [0.0, loud]
    } else {
        [loud; 2]
    }
}

/// Прибавлять отсчёты микросхемы к общему звуку: сколько её слышно слева и справа, говорят `shares`.
fn add(out: &mut [[f32; 2]], shares: [f32; 2]) -> impl FnMut(usize, [f32; 2]) + '_ {
    move |at, sound| {
        out[at][0] += sound[0] * shares[0];
        out[at][1] += sound[1] * shares[1];
    }
}

struct Chip {
    part: Part,
    shares: [f32; 2],
    fm: Fm,
    flow: Flow<2>,
    smooth: Smooth,
    waves: Option<(Waves, Flow<2>, Smooth)>,
    adpcm: Option<Adpcm>,
}
pub struct Board {
    chips: Vec<Chip>,
    raw: Vec<[i32; 2]>,
    limiter: Limiter,
    pub rate: u32,
}
impl Board {
    /// `rate` — сколько отсчётов в секунду нужно нам. `needs` — сколько памяти у каждой микросхемы песня займёт своими звуками: ОЗУ и ПЗУ. Берём
    /// ровно столько: у большинства песен своих звуков нет, а две пустые памяти OPL4 — это четыре мегабайта, которых не хватит соседям.
    pub fn new(parts: &[Part], needs: &[[usize; 2]], rate: u32) -> Result<Board> {
        let mut board = Board { chips: Vec::new(), raw: Vec::new(), limiter: Limiter::new(rate), rate };
        for (number, &part) in parts.iter().enumerate() {
            // Выше половины нашей частоты звук не пускаем, даже если микросхема делает отсчёты чаще нас.
            let smooth = |own: u32| Smooth::sound(EDGE * (rate as f32 / own as f32).min(1.0));
            let [ram, rom] = needs[number];
            let (mut waves, mut adpcm) = (None, None);
            if part.kind == Kind::Opl4 {
                let mut chip = Waves::new();
                chip.memory = Memory { rom: room(rom)?, ram: room(ram)? };
                waves = Some((chip, Flow::new(rate), smooth(part.clock / 768)));
            } else if part.kind == Kind::MsxAudio {
                adpcm = Some(Adpcm::new(room(part.kind.memory()[0])?));
            }
            board.chips.push(Chip {
                part,
                shares: shares(parts, number),
                fm: Fm::new(part.kind.make()),
                flow: Flow::new(rate),
                smooth: smooth(part.rate()),
                waves,
                adpcm,
            });
        }
        Ok(board)
    }
    pub fn gain(&mut self, gain: f32) {
        self.limiter.gain(gain);
    }
    pub fn even(&mut self, on: bool) {
        self.limiter.even(on);
    }
    /// Всё как после включения, только память микросхем остаётся.
    pub fn reset(&mut self) {
        for chip in &mut self.chips {
            (chip.fm, chip.flow) = (Fm::new(chip.part.kind.make()), Flow::new(self.rate));
            if let Some((waves, flow, _)) = &mut chip.waves {
                let memory = core::mem::take(&mut waves.memory);
                (*waves, *flow) = (Waves::new(), Flow::new(self.rate));
                waves.memory = memory;
            }
            if let Some(adpcm) = &mut chip.adpcm {
                *adpcm = Adpcm::new(core::mem::take(&mut adpcm.memory));
            }
        }
        self.limiter.reset();
    }
    /// Всё ПЗУ OPL4 сразу. Отдают его насовсем: второй копии двух мегабайтов в памяти быть не должно.
    pub fn stock(&mut self, chip: usize, sounds: Vec<u8>) {
        if let Some((waves, ..)) = &mut self.chips[chip].waves {
            waves.memory.rom = sounds;
        }
    }
    /// Звуки для микросхемы: в ПЗУ или в ОЗУ с этого места.
    pub fn load(&mut self, chip: usize, rom: bool, place: usize, data: &[u8]) {
        let chip = &mut self.chips[chip];
        let memory = match (&mut chip.waves, &mut chip.adpcm) {
            (Some((waves, ..)), _) if rom => &mut waves.memory.rom,
            (Some((waves, ..)), _) => &mut waves.memory.ram,
            (_, Some(adpcm)) if !rom => &mut adpcm.memory,
            _ => return,
        };
        if let Some(to) = memory.get_mut(place..) {
            let size = data.len().min(to.len());
            to[..size].copy_from_slice(&data[..size]);
        }
    }
    /// `half` — половина микросхемы: вторая есть у OPL3, третья — волны OPL4.
    pub fn set(&mut self, chip: usize, half: u8, register: u8, value: u8) {
        let chip = &mut self.chips[chip];
        if half == 2 {
            // Пока новые возможности OPL4 не включили, волновая часть не отвечает.
            if chip.fm.regs.bytes[0x105] & 2 != 0
                && let Some((waves, ..)) = &mut chip.waves
            {
                waves.set(register, value);
            }
            return;
        }
        match &mut chip.adpcm {
            Some(adpcm) if matches!(register, 0x07 | 0x09..=0x12 | 0x15..=0x17) => adpcm.set(register - 7, value),
            Some(adpcm) if register == 8 => {
                adpcm.set(1, value & 0x0F);
                chip.fm.set(0, 8, value & 0xC0);
            }
            _ => chip.fm.set(half, register, value),
        }
    }
    /// Песню перемотали: ноты, взятые давно, должны не зазвучать заново, а продолжиться.
    pub fn settle(&mut self, sketches: &[Sketch]) {
        for (chip, sketch) in self.chips.iter_mut().zip(sketches) {
            chip.fm.settle(|voice, operator| sketch.state(voice, operator));
        }
    }
    /// Следующий кусок звука — прибавить к `out`.
    pub fn play(&mut self, out: &mut [[f32; 2]]) {
        const ONE: f32 = 1.0 / 32768.0;
        for chip in &mut self.chips {
            let need = chip.flow.need(chip.part.clock, chip.part.kind.divider(), out.len());
            self.raw.clear();
            self.raw.resize(need, [0; 2]);
            chip.fm.play(&mut self.raw);
            let raw = self.raw.iter();
            match chip.part.kind {
                Kind::Opl3 | Kind::Opl4 => chip.flow.feed(raw.map(|sides| sides.map(|side| side as f32 * ONE))),
                // Мелодия и ударные выходят порознь, каждая — через свои девять бит.
                Kind::Opll | Kind::Vrc7 => chip.flow.feed(raw.map(|&[tune, drums]| [(tune * 128 / 9 + drums * 128 / 9) as f32 * ONE; 2])),
                _ => chip.flow.feed(raw.map(|&[sum, _]| [converter(sum + chip.adpcm.as_mut().map_or(0, |adpcm| adpcm.next() >> 11)) as f32 * ONE; 2])),
            }
            let Some((waves, flow, smooth)) = &mut chip.waves else {
                chip.flow.play(&chip.smooth, add(out, chip.shares));
                continue;
            };
            let [fm, sound] = waves.mix().map(|part| [part[0] * chip.shares[0], part[1] * chip.shares[1]]);
            chip.flow.play(&chip.smooth, add(out, fm));
            let need = flow.need(chip.part.clock, 768, out.len());
            self.raw.clear();
            self.raw.resize(need, [0; 2]);
            waves.play(&mut self.raw);
            flow.feed(self.raw.iter().map(|sides| sides.map(|side| side as f32 * ONE)));
            flow.play(smooth, add(out, sound));
        }
    }
    /// Усилить и прижать пики.
    pub fn finish(&mut self, sound: &mut [[f32; 2]]) {
        self.limiter.play(sound);
    }
}
