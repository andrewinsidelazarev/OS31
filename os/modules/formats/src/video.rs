//! Индекс и состояние декодера остаются в модуле формата. Служба передаёт один кадр
//! прямо в память клиента, после чего модуль ждёт следующего номера (в том числе на паузе).
use os::{Error, Request, Result, video::About, abi::VIDEO_PACKET};

#[derive(Default)]
pub struct Film {
    pub about: About,
    pub waiting: Option<Request>,
    reading: Option<Request>,
    failed: Option<Error>,
}
impl Film {
    pub fn read(&mut self, request: Request) {
        let frame = request.arg()[1];
        let mut start = || {
            if let Some(why) = self.failed {
                return Err(why);
            }
            if frame >= self.about.frames {
                return Err(Error::BAD_VALUE);
            }
            let module = self.waiting.take().ok_or(Error::BUSY)?;
            module.reply(0, [frame, 0, 0, 0], &[])
        };
        match start() {
            Ok(()) => self.reading = Some(request),
            Err(why) => drop(request.refuse(why)),
        }
    }

    pub fn put(&mut self, request: Request, data: &[u8], scratch: &mut [u8]) {
        let Some(client) = self.reading.take() else {
            let _ = request.refuse(Error::BAD_VALUE);
            return;
        };
        let frame = client.arg()[1];
        let sound = self.about.sound_bytes(frame);
        let size = request.in_size();
        let rgb = request.arg()[2];
        let only = client.arg()[2] == 1;
        let mut copy = || -> Result {
            if request.arg()[1] != frame || size <= sound {
                return Err(Error::BAD_VALUE);
            }
            if size > VIDEO_PACKET as usize || (if only { sound } else { size }) > client.out_size() {
                return Err(Error::TOO_BIG);
            }
            if rgb != 0 {
                let stride = ((rgb & 65535) * 2).next_multiple_of(4);
                if stride.checked_mul(rgb >> 16) != Some((size - sound) as u32) {
                    return Err(Error::BAD_VALUE);
                }
            }
            if only {
                // Модуль уже восстановил кадр V31. Следующий может ссылаться на него,
                // но лишние сотни килобайт RGB565 в память программы не отправляем.
                let part = scratch.get_mut(..sound).ok_or(Error::TOO_BIG)?;
                if sound > 0 && (request.fetch(0, part)? != sound || client.store(0, part)? != sound) {
                    return Err(Error::BAD_VALUE);
                }
                Ok(())
            } else {
                super::pass(&request, data, &client, 0, scratch)
            }
        };
        match copy() {
            Ok(()) if only => drop(client.reply(0, [sound as u32, 0, 0, 0], &[])),
            Ok(()) => drop(client.reply(0, [sound as u32, (size - sound) as u32, rgb, 0], &[])),
            Err(why) => drop(client.refuse(why)),
        }
        self.waiting = Some(request);
    }

    pub fn over(&mut self, why: Error) {
        self.failed = Some(why);
        for pending in [self.waiting.take(), self.reading.take()].into_iter().flatten() {
            let _ = pending.refuse(why);
        }
    }
}
