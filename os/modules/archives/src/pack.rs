//! Один архив: его оглавление, открытые в нём файлы и поток, который за ними ходит.
//!
//! ПОТОК НУЖЕН, потому что архив отвечает долго: оглавление большого RAR с карты Evo читается секунды, а файл из середины непрерывного архива — и минуту.
//! Сама служба должна отвечать сразу (`abi/inside.h`), поэтому ждёт архива он. Замок `state` он берёт на миг: положить байты, посмотреть, чего ещё хотят.
//!
//! АРХИВ НЕ ДЕРЖИМ ОТКРЫТЫМ ВПРОК: открытый файл нельзя ни стереть, ни переписать. Через секунду после последнего чтения закрываем его, а оглавление
//! остаётся в памяти, и в папку архива можно вернуться сразу. Только большой файл держит архив, пока сам открыт: музыку читают понемногу, и каждый раз
//! распаковывать песню с начала — это всё дольше и дольше.
use crate::flow::Flow;
use core::{sync::atomic::Ordering::Relaxed, time::Duration};
use os::{
    Bell, Error, Mutex,
    alloc::{string::String, sync::Arc, vec, vec::Vec},
    archive::{Archive, CROWD, Tree},
};

/// Закрываем архив, если столько ничего не читали.
const REST: Duration = Duration::from_secs(1);
/// Файл побольше держит архив за собой, пока его читают: программа думает над прошлым куском, а отойди мы к другому файлу — этот пришлось бы
/// распаковывать с начала.
const STAY: Duration = Duration::from_millis(500);
/// Чаще этого проверяем, не ждёт ли другой архив места: столько спит и он (`os::archive`).
const PAUSE: Duration = Duration::from_millis(50);

/// Размер файла и когда он изменён: другие — значит, файл уже не тот.
pub type About = [u32; 3];

#[derive(Clone)]
pub enum Contents {
    /// Оглавление ещё читается.
    Opening,
    Ready(Arc<Tree>),
    Failed(Error),
}
pub struct State {
    pub contents: Contents,
    pub flows: Vec<Flow>,
    /// Архив больше не нужен: поток заканчивает.
    pub over: bool,
}
pub struct Pack {
    pub path: String,
    pub about: About,
    pub state: Mutex<State>,
    /// «Есть работа» — потоку.
    pub wish: Bell,
}
impl Pack {
    pub fn new(path: &str, about: About) -> Arc<Pack> {
        Arc::new(Pack { path: path.into(), about, state: Mutex::new(State { contents: Contents::Opening, flows: Vec::new(), over: false }), wish: Bell::new() })
    }
    pub fn stop(&self) {
        self.state.lock().over = true;
        self.wish.ring();
    }
    /// Поток. `news` — звонок самой службе: «посмотри, что нового».
    pub fn work(&self, news: &Bell) {
        let mut archive = Archive::new(&self.path);
        let contents = match archive.tree() {
            Ok(tree) => Contents::Ready(Arc::new(tree)),
            Err(why) => Contents::Failed(why),
        };
        self.state.lock().contents = contents;
        news.ring();
        let mut buffer = vec![0; 32768];
        // Какой файл распаковывался последним и когда.
        let (mut last, mut when) = (None, os::clock_us());
        loop {
            let heard = self.wish.count();
            let (next, held) = {
                let mut state = self.state.lock();
                if state.over {
                    break;
                }
                // Файл уже закрыт, и целым он может ещё понадобиться, но только пока открыт сам архив.
                let open = archive.is_open();
                state.flows.retain(|flow| !flow.numbers.is_empty() || flow.whole && open);
                (state.next(last), state.flows.iter().any(|flow| !flow.whole && !flow.done()))
            };
            let quiet = Duration::from_micros(os::clock_us() - when);
            match next {
                Next::Read(entry, at) => {
                    let got = archive.read(entry, at, &mut buffer);
                    // Другого файла с этим номером в архиве нет, а место у потоков разное: `put` чужие байты не возьмёт.
                    self.state.lock().flows.iter_mut().filter(|flow| flow.entry == entry).for_each(|flow| flow.put(at, got.map(|size| &buffer[..size])));
                    news.ring();
                    (last, when) = (Some(entry), os::clock_us());
                }
                Next::Wait if quiet < STAY => self.wish.wait(heard, STAY - quiet),
                Next::Wait => last = None,
                Next::Nothing if !archive.is_open() || held => self.wish.wait(heard, os::FOREVER),
                Next::Nothing if quiet < REST && CROWD.load(Relaxed) == 0 => self.wish.wait(heard, PAUSE.min(REST - quiet)),
                Next::Nothing => archive.close(),
            }
        }
        archive.close();
    }
}

enum Next {
    /// Распаковать файл с этого места.
    Read(u32, u64),
    /// Работа есть, но прежний файл ещё могут попросить дальше.
    Wait,
    Nothing,
}
impl State {
    fn next(&self, last: Option<u32>) -> Next {
        let wish = |flow: &Flow| flow.wish().map(|at| Next::Read(flow.entry, at));
        let mine = self.flows.iter().filter(|flow| Some(flow.entry) == last);
        if let Some(read) = mine.clone().find_map(wish) {
            return read;
        }
        match self.flows.iter().find_map(wish) {
            Some(_) if mine.clone().any(|flow| !flow.whole && !flow.done()) => Next::Wait,
            Some(read) => read,
            None => Next::Nothing,
        }
    }
}
