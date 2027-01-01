//! Песня музыкального редактора: каждый тик проигрыватель заполняет регистры, а мы пишем те, что переменились.
use super::{Chips, HOUR, Length, Put, Score, Step, Track};
use crate::{
    memory::Memory,
    players::{Chip, KINDS, Kind, Opened, Player, SHAPE, pt3},
};
use os::alloc::{boxed::Box, rc::Rc, vec, vec::Vec};

/// Прерываний у ZX Spectrum пятьдесят в секунду: на них музыку и писали.
const RATE: u32 = 50;
/// Файл испорчен дальше этого тика — сыграем то, что цело; раньше — это не песня.
const ENOUGH: u32 = RATE * 5;

struct Editor {
    memory: Rc<Memory>,
    player: Box<dyn Player>,
    chips: Vec<Chip>,
    /// Что микросхемы уже знают. `None` — ничего: первый тик пишет всё.
    known: Vec<Option<[u8; 14]>>,
}
impl Clone for Editor {
    fn clone(&self) -> Editor {
        Editor { memory: self.memory.clone(), player: self.player.copy(), chips: self.chips.clone(), known: self.known.clone() }
    }
}
impl Editor {
    fn new(memory: Rc<Memory>, player: Box<dyn Player>) -> Editor {
        let count = player.chips();
        Editor { memory, player, chips: vec![Chip::new(); count], known: vec![None; count] }
    }
    /// Длина: проигрываем песню молча, пока она не пойдёт с повтора.
    fn length(&self) -> Option<Length> {
        if let Some(found) = self.player.own_length(&self.memory, HOUR * RATE) {
            return found;
        }
        let (mut run, mut begins, mut place) = (self.clone(), [None; 256], -1);
        self.memory.broken();
        for tick in 0..=HOUR * RATE {
            let step = run.tick(&mut |_, _, _| {});
            match step {
                Step::Broken => return (tick >= ENOUGH).then_some(Length { ticks: tick, again: 0, ends: true }),
                Step::Again => {
                    let begin = begins.get(run.player.place() as usize).copied().flatten();
                    return Some(Length { ticks: tick, again: begin.unwrap_or(0), ends: false });
                }
                Step::Go => {}
            }
            if run.player.place() != place {
                place = run.player.place();
                if let Some(begin) = begins.get_mut(place as usize) {
                    *begin = begin.or(Some(tick));
                }
            }
        }
        None
    }
}
impl Score for Editor {
    fn tick(&mut self, put: Put) -> Step {
        let again = self.player.tick(&self.memory, &mut self.chips);
        if self.memory.broken() {
            return Step::Broken;
        }
        for (number, (chip, known)) in self.chips.iter_mut().zip(&mut self.known).enumerate() {
            for (register, &value) in chip.regs.iter().enumerate() {
                let news = match (register, known.as_ref()) {
                    (SHAPE, _) => chip.shape,
                    (_, Some(known)) => known[register] != value,
                    (_, None) => true,
                };
                if news {
                    put(number, register as u8, value);
                }
            }
            chip.shape = false;
            *known = Some(chip.regs);
        }
        if again { Step::Again } else { Step::Go }
    }
    fn copy(&self) -> Box<dyn Score> {
        Box::new(self.clone())
    }
}

/// Дорожка для уже открытой песни. Нужна и тем файлам, внутри которых лежит песня другого формата.
pub fn track(memory: &Rc<Memory>, opened: Opened) -> Option<Track> {
    let editor = Editor::new(memory.clone(), opened.player);
    let (length, chips) = (editor.length()?, Chips::Ay(editor.chips.len()));
    Track::new(editor, chips, RATE, length, opened.title, opened.author)
}
fn try_kind(kind: &Kind, bytes: &[u8]) -> Option<Vec<Track>> {
    let mut memory = Memory::new(bytes.to_vec());
    let first = (kind.open)(&mut memory)?;
    let memory = Rc::new(memory);
    let mut tracks = vec![track(&memory, first)?];
    // Две песни Pro Tracker 3 подряд в одном файле: вторая — для второй микросхемы.
    if kind.id == "pt3" && tracks[0].chips == Chips::Ay(1) {
        let second = pt3::second(&memory).and_then(|base| pt3::open_at(&memory, base)).and_then(|second| track(&memory, second));
        tracks.extend(second.filter(|second| second.chips == Chips::Ay(1)));
    }
    Some(tracks)
}
/// Открыть песню. `id` — чья она, если судить по имени файла. Имя бывает неверным, а редактор мы узнаём и сами.
pub fn open(id: &str, bytes: &[u8]) -> Option<Vec<Track>> {
    let named = KINDS.iter().filter(|kind| kind.id == id);
    let others = KINDS.iter().filter(|kind| kind.id != id && kind.strict);
    named.chain(others).find_map(|kind| try_kind(kind, bytes))
}
