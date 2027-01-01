//! Служба netinput: клавиатура и мышь компьютера, который стоит в той же домашней сети. Для ОС это ещё одни клавиатура и мышь, такие же, как
//! у Evo или Bluetooth: службе `input` всё равно, откуда они. Есть они, пока компьютер на связи; ушёл — всё, что на них держали, отпущено.
//!
//! Кого пускают, как знакомятся и чем закрыт разговор — в `modules/common/guest.rs`. Порт — `INPUT_NET_PORT`.
//! На компьютере — `tools/hands.py`.
//!
//! КАДРЫ. Компьютер говорит, плата делает по порядку:
//!   0 — что нажато и куда сдвинуто: `struct input_item` подряд (`abi/input.h`), а вместо номера устройства — его вид, `INPUT_KEYBOARD` или
//!       `INPUT_MOUSE`: номера знает только плата;
//!   1 — язык ввода: метка, `ru`. Такого языка нет — остаётся прежний;
//!   2 — «я здесь» и вопрос «всё ли сделано». Плата отвечает таким же кадром, а в нём — метка нынешнего языка. Ответ пришёл — значит, всё
//!       сказанное раньше служба `input` уже получила.
#![no_std]
use core::time::Duration;
use os::{
    Call, Error, Result, Service,
    abi::*,
    clock_us,
    input::Devices,
    net::{Net, Socket},
};

#[path = "../../common/guest.rs"]
mod guest;
use guest::{ALIVE, SPEAK, Talk};

os::program!(main);

const ITEMS: u8 = 0;
const LANGUAGE: u8 = 1;
const ITEM: usize = size_of::<input_item>();
/// Что показано службе `input`. Имена — для списков в «Настройках».
const KINDS: [(u32, &str); 2] = [(INPUT_KEYBOARD, "Network keyboard"), (INPUT_MOUSE, "Network mouse")];

fn main() -> Result {
    let (net, update, input, devices) = (Net::open()?, Service::open("update")?, Service::open("input")?, Devices::open()?);
    loop {
        let open = |socket: os::alloc::sync::Arc<Socket>, from, guest| {
            os::info!("{from}: the keyboard and the mouse are connected");
            match talk(&socket, &update, &mut Hands::new(&input), &devices, guest) {
                // Компьютер закончил и закрыл связь: так кончается каждый разговор.
                Ok(()) | Err(Error::IO) => os::info!("{from}: the keyboard and the mouse are disconnected"),
                Err(why) => os::info!("{from}: the keyboard and the mouse are disconnected: {why}"),
            }
            socket.close();
        };
        let _ = guest::welcome(&net, &update, ("input", INPUT_NET_PORT), || false, open); // служба net запущена заново — откроем порт ещё раз
        os::sleep(Duration::from_secs(1));
    }
}

/// Клавиатура и мышь, показанные службе `input`.
struct Hands<'a> {
    input: &'a Service,
    /// Их номера, в порядке `KINDS`; 0 — службе её не показать.
    numbers: [u32; KINDS.len()],
}
impl Hands<'_> {
    fn new(input: &Service) -> Hands<'_> {
        let mut hands = Hands { input, numbers: [0; KINDS.len()] };
        hands.show();
        hands
    }
    fn show(&mut self) {
        let _ = self.input.call(Call::new(INPUT_LANGUAGE)); // первый вызов после перезапуска службы только сообщает о нём
        for (number, (kind, name)) in self.numbers.iter_mut().zip(KINDS) {
            let answer = self.input.call(Call::new(INPUT_ATTACH).args([kind, 0, 0, 0]).send(name.as_bytes()));
            *number = answer.map_or(0, |answer| answer.ret[0]);
        }
    }
    fn feed(&mut self, items: &[u8]) -> Result {
        for _ in 0..2 {
            let mut data = items.to_vec();
            for item in data.chunks_exact_mut(ITEM) {
                let (device, _) = item.split_at_mut(4);
                let number = KINDS.iter().position(|(kind, _)| kind.to_le_bytes() == *device).map_or(0, |place| self.numbers[place]);
                device.copy_from_slice(&number.to_le_bytes());
            }
            match self.input.call(Call::new(INPUT_FEED).send(&data)) {
                Err(Error::RESTARTED) => self.show(), // служба ввода упала и запущена заново: показать ей всё ещё раз
                other => return other.map(drop),
            }
        }
        Err(Error::RESTARTED)
    }
}
impl Drop for Hands<'_> {
    fn drop(&mut self) {
        for number in self.numbers {
            let _ = self.input.call(Call::new(INPUT_DETACH).args([number, 0, 0, 0]));
        }
    }
}

/// Делать, что говорит компьютер, пока он на связи.
fn talk(socket: &Socket, update: &Service, hands: &mut Hands, devices: &Devices, mut guest: Talk) -> Result {
    let (code, mut checked) = (guest.code(), clock_us());
    loop {
        match guest.hears.receive(socket)? {
            (ITEMS, items) => hands.feed(&items)?,
            (LANGUAGE, mark) => {
                if let Some(layout) = devices.layouts().iter().find(|layout| layout.mark.as_bytes() == mark) {
                    devices.set_language(layout.number)?;
                }
            }
            (ALIVE, _) => {
                let mark = devices.mark().or_else(|_| devices.mark())?; // первый вызов мог лишь сообщить о перезапуске службы
                socket.send(&guest.speaks.close(ALIVE, mark.as_bytes()), SPEAK)?;
            }
            _ => {}
        }
        if clock_us() - checked > 2_000_000 {
            checked = clock_us();
            if !Talk::valid(&code, update) {
                return Err(Error::DENIED);
            }
        }
    }
}
