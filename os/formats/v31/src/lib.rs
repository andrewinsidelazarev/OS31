//! V31. За заголовком сразу идут пакеты. Индекс в конце нужен только при перемотке файла.
#![no_std]
mod blocks;
#[path = "../../mp3/src/layer3.rs"]
mod layer3;
#[path = "../../mp3/src/tables.rs"]
mod tables;

mod film;
use os::{Result, alloc::vec::Vec, codec::{Source, Video}, video::About};

os::program!(main);

fn main() -> Result {
    os::codec::videos(|_, source| film::open(source))
}

impl Video for film::Film {
    fn about(&self) -> About {
        self.about
    }
    fn frame(&mut self, source: &mut Source, number: u32, packet: &mut Vec<u8>) -> Result<u32> {
        self.packet(source, number, packet)
    }
}
