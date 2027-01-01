//! Модулю видео служба говорит номер кадра, когда программа за ним приходит.
use super::{Host, Job, Source};
use crate::{Call, Error, Result, Service, abi::*, video::About};
use alloc::vec::Vec;

pub trait Video {
    fn about(&self) -> About;
    /// В начало пустого packet записать звук F32 стерео, за ним — картинку для службы picture.
    /// Вернуть размер готового кадра RGB565 или 0 для файла картинки.
    fn frame(&mut self, source: &mut Source, number: u32, packet: &mut Vec<u8>) -> Result<u32>;
}

pub fn videos<V: Video>(open: impl Fn(&Job, &mut Source) -> Result<V>) -> Result {
    let host = Host(Service::open("codec.video")?);
    while let Some(job) = host.next()? {
        let mut source = Source::new(&host, &job);
        let done = (|| {
            let mut film = open(&job, &mut source)?;
            let About { frames, ticks, scale, rate } = film.about();
            let fps = ticks | scale << 16;
            let mut number = host.0.call(Call::new(CODEC_VIDEO_HEAD).args([job.id, frames, fps, rate]))?.ret[0];
            let mut packet = Vec::new();
            loop {
                if number >= frames {
                    return Err(Error::BAD_VALUE);
                }
                packet.clear();
                let size = film.frame(&mut source, number, &mut packet)?;
                number = host.0.call(Call::new(CODEC_VIDEO_PUT).args([job.id, number, size, 0]).send(&packet))?.ret[0];
            }
        })();
        host.done(job.id, source.health().and(done));
    }
    Ok(())
}
