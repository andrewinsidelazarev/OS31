//! Служба audio глазами Bluetooth. Наушники для неё — выход: она отдаёт им смешанный звук всех программ. Телефон — наоборот, поток, такой же,
//! как у проигрывателя.
use crate::run::stir;
use core::cell::{Cell, RefCell};
use os::{
    Answer, Call, Error, Port, Result, Service,
    abi::*,
    alloc::{rc::Rc, string::String, vec::Vec},
};

pub struct Speaker {
    /// Службы audio может и не быть: тогда звука просто нет.
    service: RefCell<Option<Service>>,
    /// Сюда приходит «начинай», «хватит» и громкость.
    pub port: Port,
    outputs: RefCell<Vec<Rc<Output>>>,
}

/// Наушники или колонка.
pub struct Output {
    id: String,
    name: String,
    kind: u32,
    rate: u32,
    /// Громкость они меняют сами.
    own: bool,
    /// Номер у службы audio; 0 — ещё не показаны ей.
    number: Cell<u32>,
    /// Звук нужен.
    wanted: Cell<bool>,
    /// Громкость, которую наушникам ещё не сообщили.
    pub volume: Cell<Option<u32>>,
}
impl Output {
    pub fn wanted(&self) -> bool {
        self.wanted.get()
    }
    /// Служба audio о нём знает.
    pub fn shown(&self) -> bool {
        self.number.get() != 0
    }
    fn lost(&self) {
        self.number.set(0);
        self.wanted.set(false);
    }
}
/// Звук с телефона.
pub struct Stream {
    pub rate: u32,
    title: String,
    number: Cell<u32>,
    level: Cell<u32>,
}

impl Speaker {
    pub fn new() -> Result<Speaker> {
        Ok(Speaker { service: RefCell::default(), port: Port::new()?, outputs: RefCell::default() })
    }
    fn call(&self, call: Call) -> Result<Answer> {
        let mut service = self.service.borrow_mut();
        if service.is_none() {
            *service = Some(Service::open("audio")?);
        }
        let done = service.as_ref().ok_or(Error::ABSENT)?.call(call);
        if done.as_ref().err() == Some(&Error::RESTARTED) {
            self.outputs.borrow().iter().for_each(|output| output.lost()); // службу запустили заново: она никого не помнит
        }
        done
    }

    // ---- Выход ----

    pub fn output(&self, id: String, name: &str, ears: bool, rate: u32, own: bool) -> Rc<Output> {
        let kind = if ears { AUDIO_HEADPHONES } else { AUDIO_SPEAKER };
        let output = Rc::new(Output { id, name: name.into(), kind, rate, own, number: Cell::new(0), wanted: Cell::new(false), volume: Cell::new(None) });
        self.outputs.borrow_mut().push(output.clone());
        output
    }
    /// Показать выход службе audio, если она его ещё не знает.
    pub fn show(&self, output: &Output) -> Result {
        if output.shown() {
            return Ok(());
        }
        let rate = if output.rate == 44100 { PCM_RATE_44100 } else { PCM_RATE_48000 };
        let words = [output.id.as_bytes(), &output.name.as_bytes()[..output.name.floor_char_boundary(AUDIO_TITLE_SIZE as usize - 1)]].join(&0);
        let own = if output.own { AUDIO_OWN_VOLUME } else { 0 };
        let show = || self.call(Call::new(AUDIO_ATTACH).args([output.kind, rate, own, 0]).send(&words).events_to(&self.port));
        let answer = show().or_else(|why| if why == Error::RESTARTED { show() } else { Err(why) })?;
        output.number.set(answer.ret[0]);
        output.volume.set(Some(answer.ret[1]));
        stir();
        Ok(())
    }
    pub fn hide(&self, output: &Rc<Output>) {
        self.outputs.borrow_mut().retain(|other| !Rc::ptr_eq(other, output));
        if output.shown() {
            let _ = self.call(Call::new(AUDIO_DETACH).args([output.number.replace(0), 0, 0, 0]));
        }
    }
    /// Взять следующие кадры; прозвучат они через `late` мс. `STOPPED` — звук больше не нужен.
    pub fn pull(&self, output: &Output, late: u32, sound: &mut [u8]) -> Result {
        let done = self.call(Call::new(AUDIO_PULL).args([output.number.get(), late, 0, 0]).receive(sound));
        if done.is_err() {
            output.wanted.set(false); // понадобится — служба скажет
        }
        done.map(drop)
    }
    /// Громкость сменили кнопками на самих наушниках.
    pub fn turned(&self, output: &Output, volume: u32) {
        let _ = self.call(Call::new(AUDIO_TURNED).args([output.number.get(), volume, 0, 0]));
    }
    /// Событие от службы audio.
    pub fn told(&self, code: u32, number: u32, value: u32) {
        let outputs = self.outputs.borrow();
        let Some(output) = outputs.iter().find(|output| output.number.get() == number && number != 0) else { return };
        match code {
            AUDIO_EV_START => output.wanted.set(true),
            AUDIO_EV_STOP => output.wanted.set(false),
            AUDIO_EV_VOLUME => output.volume.set(Some(value)),
            _ => {}
        }
        stir();
    }
    /// Служба audio упала. Запустят её заново — выходы покажутся ей сами.
    pub fn gone(&self) {
        let _ = self.call(Call::new(AUDIO_STREAMS)); // первый вызов после перезапуска только сообщает о нём
        self.outputs.borrow().iter().for_each(|output| output.lost());
        stir();
    }

    // ---- Поток ----

    /// Отдать службе звук, который прислал телефон. Поток открывается сам.
    pub fn write(&self, stream: &Stream, sound: &[u8]) {
        for _ in 0..2 {
            if stream.number.get() == 0 {
                let title = &stream.title.as_bytes()[..stream.title.floor_char_boundary(AUDIO_TITLE_SIZE as usize - 1)];
                let open = Call::new(AUDIO_OPEN).args([stream.rate, AUDIO_S32 | AUDIO_LIVE, 240, 0]).send(title);
                let Ok(answer) = self.call(open) else { continue };
                stream.number.set(answer.ret[0]);
                self.level(stream, stream.level.get());
            }
            match self.call(Call::new(AUDIO_WRITE).args([stream.number.get(), AUDIO_NOW, 0, 0]).send(sound)) {
                Ok(_) => return, // не поместилось — значит, запас полон, и терять уже нечего
                Err(_) => stream.number.set(0),
            }
        }
    }
    pub fn level(&self, stream: &Stream, level: u32) {
        stream.level.set(level);
        if stream.number.get() != 0 {
            let _ = self.call(Call::new(AUDIO_LEVEL).args([stream.number.get(), level, 0, 0]));
        }
    }
    pub fn close(&self, stream: &Stream) {
        if stream.number.get() != 0 {
            let _ = self.call(Call::new(AUDIO_CLOSE).args([stream.number.replace(0), 0, 0, 0]));
        }
    }
}
impl Stream {
    pub fn new(rate: u32, title: &str, level: u32) -> Stream {
        Stream { rate, title: title.into(), number: Cell::new(0), level: Cell::new(level) }
    }
}
