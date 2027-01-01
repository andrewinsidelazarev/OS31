//! Почтовый ящик окна. Очередь порта в ядре короткая, 32 события, а человек печатает и тогда, когда программа занята: сохраняет файл,
//! открывает картинку. Раньше лишнее просто пропадало, и вместе с ним — буквы. Теперь то, что не поместилось, ждёт здесь своей очереди.

use os::{
    Error, Sender,
    abi::{SCREEN_EV_MOUSE, SCREEN_EV_WINDOWS},
    alloc::collections::VecDeque,
};

/// Столько событий ждёт: двести с лишним нажатий. Больше — программа зависла, и копить дальше незачем.
const LIMIT: usize = 512;
/// Всё, кроме нажатых кнопок: щелчок, двойной щелчок, колесо. Такое движение мыши складывать с соседним нельзя.
const DEED: u32 = !0xFF;

type Letter = (u32, [u32; 4]);

pub struct Mailbox {
    port: Sender,
    late: VecDeque<Letter>,
}
impl Mailbox {
    pub fn new(port: Sender) -> Mailbox {
        Mailbox { port, late: VecDeque::new() }
    }
    /// Отдать событие или поставить его в хвост. `false` — ему нет места.
    pub fn post(&mut self, code: u32, arg: [u32; 4]) -> bool {
        self.flush();
        if self.late.is_empty() {
            match self.port.post(code, arg) {
                Err(Error::FULL) => {}
                sent => return sent.is_ok(),
            }
        }
        // «Список окон изменился» — одного раза хватит: читать его всё равно будут заново.
        if code == SCREEN_EV_WINDOWS && self.late.back().is_some_and(|(kind, _)| *kind == code) {
            return true;
        }
        // Мышь шлёт события часто. Два движения подряд с одними и теми же кнопками — одно: важно, где указатель сейчас.
        if let Some((_, last)) = self
            .late
            .back_mut()
            .filter(|(kind, last)| (*kind, code) == (SCREEN_EV_MOUSE, SCREEN_EV_MOUSE) && last[0] == arg[0] && last[2] == arg[2] && arg[2] & DEED == 0)
        {
            *last = arg;
            return true;
        }
        if self.late.len() == LIMIT || self.late.try_reserve(1).is_err() {
            return false;
        }
        self.late.push_back((code, arg));
        true
    }
    /// Отдать, сколько возьмут. `true` — кто-то ещё ждёт.
    pub fn flush(&mut self) -> bool {
        while let Some((code, arg)) = self.late.front() {
            match self.port.post(*code, *arg) {
                Err(Error::FULL) => return true,
                Ok(_) => drop(self.late.pop_front()),
                // Порта больше нет: и события никому не нужны.
                Err(_) => self.late.clear(),
            }
        }
        false
    }
}
