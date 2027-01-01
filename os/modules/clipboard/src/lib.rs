//! Служба clipboard: буфер обмена, один на всю систему (`abi/clipboard.h`).
//!
//! ЗАЧЕМ ОТДЕЛЬНАЯ СЛУЖБА. «Копировать» говорят в одной программе, «вставить» — в другой. Если бы скопированное помнила сама
//! программа, вставить его можно было бы только в ней же, и только пока она открыта. Поэтому оно лежит здесь: служба работает
//! всегда, и спросить её может любая программа.
//!
//! КАК УСТРОЕНА. В памяти — одно содержимое: что это (текст или список файлов), сами байты и номер. Номер растёт с каждым новым
//! содержимым: программа, которая запомнила номер, по нему видит, то же ли лежит в буфере, что в прошлый раз. Кто хочет знать о
//! переменах сразу, отдаёт свой порт (`CLIPBOARD_WATCH`) и получает событие.
//!
//! ЧЕГО ЗДЕСЬ НЕТ. Буфер не пишется на диск: после перезагрузки он пуст. Права на вызовы не нужны — см. `abi/clipboard.h`.
#![no_std]

use os::{Error, Message, Port, Request, Result, Watchers, abi::*, alloc::vec::Vec};

os::program!(main);

struct Clipboard {
    /// Что лежит: `CLIPBOARD_TEXT` или `CLIPBOARD_FILES`, к файлам бывает добавлено `CLIPBOARD_CUT`. 0 — буфер пуст.
    kind: u32,
    data: Vec<u8>,
    /// Номер содержимого: с каждым новым — на единицу больше.
    number: u32,
    watchers: Watchers,
}
impl Clipboard {
    fn serve(&mut self, mut request: Request, data: &[u8]) {
        let [what, ..] = request.arg();
        let _ = match request.code() {
            CLIPBOARD_PUT => match self.put(what, data) {
                Ok(()) => request.reply(0, [self.number, 0, 0, 0], &[]),
                Err(why) => request.refuse(why),
            },
            CLIPBOARD_GET => {
                // Список файлов годится и тому, кто просит текст: это те же пути, каждый на своей строке.
                let have = self.kind & CLIPBOARD_KIND;
                let fits = what == 0 || what == have || (what == CLIPBOARD_TEXT && have == CLIPBOARD_FILES);
                if fits && have != 0 {
                    request.reply(0, [self.kind, self.data.len() as u32, self.number, 0], &self.data)
                } else {
                    request.reply(0, [0, 0, self.number, 0], &[])
                }
            }
            CLIPBOARD_WATCH => match self.watchers.add(&mut request) {
                Ok(()) => request.reply(0, [0; 4], &[]),
                Err(why) => request.refuse(why),
            },
            _ => request.refuse(Error::NO_OPERATION),
        };
    }
    /// Положить новое содержимое вместо прежнего. Пустое — очистить буфер.
    fn put(&mut self, what: u32, data: &[u8]) -> Result {
        let kind = what & CLIPBOARD_KIND;
        let cut = what & CLIPBOARD_CUT != 0;
        // Вырезать можно только файлы; других пометок и других видов содержимого не бывает.
        if !matches!(kind, CLIPBOARD_TEXT | CLIPBOARD_FILES) || what & !(CLIPBOARD_KIND | CLIPBOARD_CUT) != 0 || (cut && kind != CLIPBOARD_FILES) {
            return Err(Error::BAD_VALUE);
        }
        if data.len() > CLIPBOARD_LIMIT as usize {
            return Err(Error::TOO_BIG);
        }
        // И текст, и пути — это UTF-8: проверяем здесь один раз, чтобы каждой программе не приходилось проверять самой.
        if core::str::from_utf8(data).is_err() {
            return Err(Error::BAD_VALUE);
        }
        self.kind = if data.is_empty() { 0 } else { what };
        self.data.clear();
        self.data.extend_from_slice(data);
        self.number = self.number.wrapping_add(1);
        self.watchers.tell(CLIPBOARD_EV_CHANGED, [self.kind, self.number, 0, 0]);
        Ok(())
    }
}

fn main() -> Result {
    let calls = Port::serve("clipboard")?;
    let mut it = Clipboard { kind: 0, data: Vec::new(), number: 0, watchers: Watchers::new() };
    // Место под самое большое содержимое, какое могут прислать: одно на всю жизнь службы.
    let mut buffer = os::alloc::vec![0; CLIPBOARD_LIMIT as usize + 1];
    loop {
        match calls.receive(&mut buffer, os::FOREVER) {
            Ok(Message::Request(request, data)) => it.serve(request, data),
            // Подписчик закончил работу: его порта больше нет.
            Ok(Message::Gone(client)) => it.watchers.gone(client),
            _ => {}
        }
    }
}
