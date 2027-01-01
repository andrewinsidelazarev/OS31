//! AVI профилей VDAC2 и VDAC4 из FTViewConvert. Перемотка по индексу AVI.
#![no_std]
#[path = "../../mp3/src/layer3.rs"]
mod layer3;
#[path = "../../mp3/src/tables.rs"]
mod tables;
#[path = "../../common/track.rs"]
mod track;

mod index;

use os::{Result, alloc::vec::Vec, codec::{Job, Source, Video}, video::About};
mod avi;

os::program!(main);


fn main() -> Result {
    os::codec::videos(|_: &Job, source: &mut Source| avi::open(source))
}

impl Video for avi::Avi {
    fn about(&self) -> About { self.about }
    fn frame(&mut self, source: &mut Source, number: u32, packet: &mut Vec<u8>) -> Result<u32> {
        self.frame(source, number, packet)
    }
}
