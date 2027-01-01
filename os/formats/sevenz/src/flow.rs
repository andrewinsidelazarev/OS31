//! Поток связки: преобразования, поставленные одно за другим. Каждое читает из предыдущего, а первое — из файла архива.
use crate::{
    filters::{Delta, Joined, X86},
    index::Bundle,
    lzma::Lzma,
};
use os::{Error, Result, alloc::boxed::Box, codec::Source};

/// Чем сделано преобразование.
pub enum Way {
    /// Не сжато.
    Copy,
    /// LZMA: разряды и словарь.
    Lzma([u8; 5]),
    /// LZMA2: словарь.
    Lzma2(u8),
    /// Разности с байтом, который стоял на столько раньше: так готовят звук и картинки.
    Delta(usize),
    /// Адреса переходов в программах для процессоров Intel: из «куда» сделано «откуда считать», чтобы лучше сжималось.
    X86,
    /// То же, но адреса вынуты в отдельные потоки: их четыре, и собираются они вместе.
    Joined,
    /// Закрыто паролем.
    Locked,
    Unknown,
}
impl Way {
    /// По номеру способа, его настройкам и числу входов.
    pub fn of(id: u64, about: &[u8], inputs: usize) -> Way {
        match (id, about, inputs) {
            (0, _, 1) => Way::Copy,
            (0x03_01_01, about, 1) => about.try_into().map_or(Way::Unknown, Way::Lzma),
            (0x21, &[dictionary], 1) => Way::Lzma2(dictionary),
            (0x03, &[distance], 1) => Way::Delta(usize::from(distance) + 1),
            (0x04 | 0x03_03_01_03, _, 1) => Way::X86,
            (0x03_03_01_1B, _, 4) => Way::Joined,
            (0x06_F1_07_01, ..) => Way::Locked,
            _ => Way::Unknown,
        }
    }
}

enum Kind {
    /// Байты архива с этого места.
    File(u64),
    Lzma(Box<Lzma>),
    Delta(Box<Delta>),
    X86(Box<X86>),
    Joined(Box<Joined>),
}
pub struct Flow {
    kind: Kind,
    /// Сколько байтов ещё обещано.
    left: u64,
}
impl Flow {
    /// Поток, который выходит из преобразования `number`. `deep` — сколько их уже собрано над ним: в испорченном архиве они могут замкнуться в кольцо.
    pub fn new(bundle: &Bundle, number: usize, deep: usize) -> Result<Flow> {
        let coder = bundle.coders.get(number).filter(|_| deep < 8).ok_or(Error::BAD_VALUE)?;
        let left = *bundle.sizes.get(number).ok_or(Error::BAD_VALUE)?;
        let first: usize = bundle.coders[..number].iter().map(|coder| coder.inputs).sum();
        let input = |i: usize| -> Result<Flow> {
            if let Some(joint) = bundle.joints.iter().find(|joint| joint.0 == first + i) {
                return Flow::new(bundle, joint.1, deep + 1);
            }
            let &(_, at, left) = bundle.packed.iter().find(|part| part.0 == first + i).ok_or(Error::BAD_VALUE)?;
            Ok(Flow { kind: Kind::File(at), left })
        };
        let kind = match &coder.way {
            Way::Copy => {
                let from = input(0)?;
                return if from.left < left { Err(Error::BAD_VALUE) } else { Ok(Flow { left, ..from }) };
            }
            Way::Lzma(about) => Kind::Lzma(Box::new(Lzma::one(input(0)?, about, left)?)),
            Way::Lzma2(dictionary) => Kind::Lzma(Box::new(Lzma::two(input(0)?, *dictionary, left)?)),
            Way::Delta(distance) => Kind::Delta(Box::new(Delta::new(input(0)?, *distance))),
            Way::X86 => Kind::X86(Box::new(X86::new(input(0)?)?)),
            Way::Joined => Kind::Joined(Box::new(Joined::new([input(0)?, input(1)?, input(2)?, input(3)?])?)),
            Way::Locked => return Err(Error::DENIED),
            Way::Unknown => return Err(Error::NO_OPERATION),
        };
        Ok(Flow { kind, left })
    }
    /// Следующие байты, сколько есть. Ноль — поток кончился. Обещано больше, чем нашлось, — `BAD_VALUE`: архив испорчен.
    pub fn read(&mut self, source: &mut Source, to: &mut [u8]) -> Result<usize> {
        let need = self.left.min(to.len() as u64) as usize;
        if need == 0 {
            return Ok(0);
        }
        let to = &mut to[..need];
        let got = match &mut self.kind {
            Kind::File(at) => {
                source.seek(*at);
                let got = source.read(to);
                source.health()?;
                *at += got as u64;
                got
            }
            Kind::Lzma(way) => way.read(source, to)?,
            Kind::Delta(way) => way.read(source, to)?,
            Kind::X86(way) => way.read(source, to)?,
            Kind::Joined(way) => way.read(source, to)?,
        };
        self.left -= got as u64;
        if got == 0 { Err(Error::BAD_VALUE) } else { Ok(got) }
    }
}
