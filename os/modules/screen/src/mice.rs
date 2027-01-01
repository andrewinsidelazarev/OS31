//! Мыши: у каждой свои кнопки и своя мерка движения.
use os::{Event, abi::*, alloc::vec::Vec, input::Devices};

/// Как человек привык пользоваться мышью.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Habits {
    /// Скорость указателя, от 1 до 9; быстрое движение уводит дальше.
    pub speed: i32,
    pub accel: bool,
    /// Колесо крутят в обратную сторону; строк за его щелчок.
    pub reverse: bool,
    pub lines: i32,
    /// Мышь в левой руке: главная кнопка — правая.
    pub left_hand: bool,
}

struct Mouse {
    number: u32,
    buttons: u32,
    /// Шаг крупный: мышь Evo рассчитана на экран в 256 точек.
    coarse: bool,
    /// Недоданные доли точки.
    rest: (i32, i32),
}
#[derive(Default)]
pub struct Mice(Vec<Mouse>);

/// Что сделали мышами: сдвиг в точках экрана, колесо, кнопки, нажатые на всех вместе.
#[derive(Default)]
pub struct Move {
    pub by: (i32, i32),
    /// Мышь назвала место сама, `INPUT_EV_PLACE`: доля экрана, 65536 — весь.
    pub to: Option<(i32, i32)>,
    pub wheel: i32,
    /// На сколько строк прокрутить.
    pub lines: i32,
    pub buttons: u32,
}

impl Mice {
    /// Событие `INPUT_EV_MOUSE` или `INPUT_EV_PLACE`.
    pub fn moved(&mut self, devices: &Devices, event: &Event, habits: &Habits) -> Move {
        let [number, shift, rest, _] = event.arg;
        let half = |word: u32| i32::from(word as u16 as i16);
        let i = self.0.iter().position(|mouse| mouse.number == number).unwrap_or_else(|| {
            if self.0.len() == 8 {
                self.0.remove(0); // столько мышей сразу не бывает: забываем самую давнюю
            }
            let coarse = devices.list().any(|device| device.number == number && device.marks & INPUT_COARSE != 0);
            self.0.push(Mouse { number, buttons: 0, coarse, rest: (0, 0) });
            self.0.len() - 1
        });
        let mouse = &mut self.0[i];
        mouse.buttons = rest >> 16 & 0xFF;
        let go = |counts, rest: &mut i32| far(counts, mouse.coarse, habits, rest);
        let (by, to) = if event.code == INPUT_EV_PLACE {
            ((0, 0), Some(((shift & 0xFFFF) as i32, (shift >> 16) as i32)))
        } else {
            ((go(half(shift), &mut mouse.rest.0), go(half(shift >> 16), &mut mouse.rest.1)), None)
        };
        let buttons = self.0.iter().fold(0, |all, mouse| all | mouse.buttons);
        let buttons = if habits.left_hand { buttons & !3 | (buttons & 1) << 1 | buttons >> 1 & 1 } else { buttons };
        let small = |value: i32| value.clamp(-127, 127); // в событии на это по восемь разрядов
        let wheel = if habits.reverse { -half(rest) } else { half(rest) };
        Move { by, to, wheel: small(wheel), lines: small(wheel * habits.lines), buttons }
    }
    pub fn detached(&mut self, number: u32) {
        self.0.retain(|mouse| mouse.number != number);
    }
    /// События потерялись: кто что держит, неизвестно.
    pub fn release(&mut self) {
        self.0.iter_mut().for_each(|mouse| mouse.buttons = 0);
    }
    pub fn forget(&mut self) {
        self.0.clear();
    }
}
/// Сдвиг мыши — в точки экрана: медленное движение точно, быстрое далеко. Из недоданных долей точки медленное движение и складывается.
fn far(counts: i32, coarse: bool, habits: &Habits, rest: &mut i32) -> i32 {
    // Во сколько раз дальше, в четвертях.
    let gain = match counts.abs() {
        _ if !habits.accel => {
            if coarse {
                12
            } else {
                5
            }
        }
        0..=2 if coarse => 8,
        _ if coarse => 16,
        0..=3 => 3,
        4..=8 => 5,
        _ => 8,
    };
    let whole = counts * gain * habits.speed + *rest;
    *rest = whole % 20;
    whole / 20
}
