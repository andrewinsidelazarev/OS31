//! Очередь: что играть и в каком порядке.
//!
//! Очередь принадлежит плееру, а не папке: в ней песни с разных дисков, и одна и та же песня может стоять несколько раз. Поэтому у каждой
//! записи свой номер, и по нему, а не по месту, помнится, какая сейчас играет: записи переставляют, пока музыка звучит.
use os::{
    alloc::{string::String, vec::Vec},
    playlist::{called, is_station, is_web},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Repeat {
    #[default]
    No,
    /// Весь список по кругу.
    All,
    /// Одну песню.
    One,
}
/// Подписи песни. Пусто — в файле их нет.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    /// Секунды; 0 — неизвестно.
    pub length: u32,
    /// Для каких карт Evo эта музыка: `EVO_CARD_...`, 0 — ни для каких. `None` — подписи от библиотеки, а она этого не знает.
    pub cards: Option<u32>,
}
/// Записанный звук. Ради карт заглядывать в такой файл незачем: ни одна его не сыграет. Зато только в нём и бывает обложка.
const RECORDED: [&str; 12] = ["mp3", "flac", "ogg", "opus", "wav", "wave", "aif", "aiff", "aac", "m4a", "m4b", "m4r"];
pub fn recorded(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, tail)| RECORDED.iter().any(|one| one.eq_ignore_ascii_case(tail)))
}
/// Песня, которую кладут в очередь. Подписи могут быть уже известны — от библиотеки.
#[derive(Clone, Debug)]
pub struct Fresh {
    pub path: String,
    pub tags: Option<Tags>,
}
pub struct Item {
    pub id: u32,
    pub path: String,
    /// `None` — ещё не прочитаны.
    pub tags: Option<Tags>,
    /// Почему её не сыграть: ключ слов. Такую песню очередь пропускает.
    pub fault: Option<&'static str>,
    /// Станция это или файл. Известно с тех пор, как эту запись играли; до того судим по адресу.
    pub live: Option<bool>,
}
impl Item {
    /// Название, а если его нет — имя файла или адрес станции.
    pub fn title(&self) -> &str {
        self.tags.as_ref().map(|tags| tags.title.as_str()).filter(|title| !title.is_empty()).unwrap_or(called(&self.path))
    }
    /// Прямой эфир: длины у него нет.
    pub fn on_air(&self) -> bool {
        self.live.unwrap_or_else(|| is_station(&self.path))
    }
    /// Есть ли что узнать из самого файла. Библиотека знает о записанном звуке всё, что нам нужно; а название из файла-списка приходит без длины.
    pub fn unread(&self) -> bool {
        self.tags.as_ref().is_none_or(|tags| tags.cards.is_none() && !is_web(&self.path) && (tags.length == 0 || !recorded(&self.path)))
    }
    /// Прочитали подписи самой песни: они вернее прежних. Но названия в файле может и не быть — тогда остаётся то, как её назвал список.
    pub fn learn(&mut self, mut tags: Tags) {
        if tags.title.is_empty()
            && let Some(before) = self.tags.take()
        {
            tags.title = before.title;
        }
        self.tags = Some(tags);
    }
    /// Вместо названия — имя файла: сокращают его иначе.
    pub fn nameless(&self) -> bool {
        self.tags.as_ref().is_none_or(|tags| tags.title.is_empty())
    }
}

#[derive(Default)]
pub struct Queue {
    pub items: Vec<Item>,
    /// Номер последней положенной записи.
    last: u32,
    /// Которая играет. Её могли и убрать из очереди: тогда `None`, а `gap` — место, где она стояла.
    pub now: Option<u32>,
    gap: usize,
    pub repeat: Repeat,
    /// Порядок «вперемешку»: номера всех записей. Пусто — играем подряд.
    mixed: Vec<u32>,
    pub shuffle: bool,
    dice: u32,
    /// Сколько раз меняли состав или порядок записей: сменилось — очередь пора записать.
    pub edits: u32,
}
impl Queue {
    /// Музыка для каких карт Evo здесь лежит — среди песен, в которые уже заглянули.
    pub fn cards(&self) -> u32 {
        self.items.iter().filter_map(|item| item.tags.as_ref()?.cards).fold(0, |all, cards| all | cards)
    }
    pub fn find(&self, id: u32) -> Option<usize> {
        self.items.iter().position(|item| item.id == id)
    }
    pub fn item(&mut self, id: u32) -> Option<&mut Item> {
        self.items.iter_mut().find(|item| item.id == id)
    }
    /// Место играющей.
    pub fn here(&self) -> Option<usize> {
        self.now.and_then(|id| self.find(id))
    }
    /// Случайное число меньше `most`.
    fn random(&mut self, most: usize) -> usize {
        let mut dice = if self.dice == 0 { os::clock_us() as u32 | 1 } else { self.dice };
        dice ^= dice << 13;
        dice ^= dice >> 17;
        dice ^= dice << 5;
        self.dice = dice;
        dice as usize % most.max(1)
    }
    /// Перемешать: каждая оставшаяся с равным правом может оказаться на любом месте.
    fn stir<T>(&mut self, list: &mut [T]) {
        for at in (1..list.len()).rev() {
            let other = self.random(at + 1);
            list.swap(at, other);
        }
    }
    /// Собрать порядок «вперемешку» заново: играющая — первой.
    fn remix(&mut self) {
        let mut order: Vec<u32> = self.items.iter().map(|item| item.id).filter(|id| Some(*id) != self.now).collect();
        self.stir(&mut order);
        order.splice(0..0, self.now.filter(|now| self.find(*now).is_some()));
        self.mixed = order;
    }
    pub fn set_shuffle(&mut self, on: bool) {
        self.shuffle = on;
        self.gap = 0;
        if on { self.remix() } else { self.mixed.clear() }
    }

    /// Эти самые песни уже стоят в конце очереди: номера их записей.
    pub fn tail(&self, songs: &[Fresh]) -> Option<Vec<u32>> {
        let last = &self.items[self.items.len().checked_sub(songs.len())?..];
        last.iter().zip(songs).all(|(item, song)| item.path == song.path).then(|| last.iter().map(|item| item.id).collect())
    }
    /// Любая из этих записей: с неё начнут играть вперемешку.
    pub fn any(&mut self, ids: &[u32]) -> u32 {
        ids[self.random(ids.len())]
    }
    /// Положить песни на это место очереди. Ответ — номера записей.
    pub fn insert(&mut self, at: usize, fresh: Vec<Fresh>) -> Vec<u32> {
        self.edits += 1;
        let mut ids = Vec::with_capacity(fresh.len());
        let mut items = Vec::with_capacity(fresh.len());
        for one in fresh {
            self.last += 1;
            ids.push(self.last);
            items.push(Item { id: self.last, path: one.path, tags: one.tags, fault: None, live: None });
        }
        if self.now.is_none() && at < self.gap && !self.shuffle {
            self.gap += items.len();
        }
        let at = at.min(self.items.len());
        self.items.splice(at..at, items);
        if self.shuffle {
            // Новые встают куда попало, но после играющей: иначе до них не дошла бы очередь.
            for &id in &ids {
                let gap = self.gap.min(self.mixed.len());
                let from = self.now.and_then(|now| self.mixed.iter().position(|other| *other == now)).map_or(gap, |at| at + 1);
                let at = from + self.random(self.mixed.len() - from + 1);
                self.mixed.insert(at, id);
            }
        }
        ids
    }
    pub fn clear(&mut self) {
        self.edits += 1;
        self.items.clear();
        self.mixed.clear();
        (self.now, self.gap) = (None, 0);
    }
    pub fn remove(&mut self, id: u32) {
        let Some(at) = self.find(id) else { return };
        self.edits += 1;
        // Место считаем в том порядке, в котором песни играют.
        let place = if self.shuffle { self.mixed.iter().position(|other| *other == id).unwrap_or(0) } else { at };
        if self.now == Some(id) {
            (self.now, self.gap) = (None, place);
        } else if self.now.is_none() && place < self.gap {
            self.gap -= 1;
        }
        self.items.remove(at);
        self.mixed.retain(|other| *other != id);
    }
    /// Переставить запись: `to` — перед какой строкой она встанет, считая вместе с ней самой.
    pub fn shift(&mut self, id: u32, to: usize) {
        let Some(at) = self.find(id) else { return };
        self.edits += 1;
        let item = self.items.remove(at);
        let to = if to > at { to - 1 } else { to };
        self.items.insert(to.min(self.items.len()), item);
    }
    /// Один раз перемешать сами строки. Играющая становится первой: так до всех остальных дойдёт очередь.
    pub fn mix(&mut self) {
        self.edits += 1;
        let mut items = core::mem::take(&mut self.items);
        self.stir(&mut items);
        if let Some(at) = items.iter().position(|item| Some(item.id) == self.now) {
            items.swap(0, at);
        }
        self.items = items;
        self.gap = 0;
    }

    /// Играть теперь эту.
    pub fn play(&mut self, id: u32) {
        let end = self.now.is_some() && self.mixed.last().copied() == self.now;
        self.now = Some(id);
        if self.shuffle && end && self.mixed.first() == Some(&id) {
            self.remix(); // круг кончился: следующий пойдёт в другом порядке
        }
    }
    /// Какая запись соседняя: следующая или, если `back`, предыдущая. `alone` — песня кончилась сама, а не человек нажал кнопку: тогда «повтор
    /// одной песни» — это она же. Записи, которые не сыграть, пропускаются. `None` — дальше ничего нет.
    pub fn step(&self, back: bool, alone: bool) -> Option<u32> {
        let good = |id: u32| self.items.iter().any(|item| item.id == id && item.fault.is_none());
        if alone
            && self.repeat == Repeat::One
            && let Some(now) = self.now.filter(|now| good(*now))
        {
            return Some(now);
        }
        let line: Vec<u32> = if self.shuffle { self.mixed.clone() } else { self.items.iter().map(|item| item.id).collect() };
        let here = self.now.and_then(|now| line.iter().position(|id| *id == now));
        // Играющей в очереди нет — стоим между записями: перед той, что была за ней.
        let mut at = here.map_or(self.gap.min(line.len()) as isize - isize::from(!back), |at| at as isize);
        for _ in 0..line.len() {
            at += if back { -1 } else { 1 };
            if self.repeat == Repeat::All {
                at = at.rem_euclid(line.len() as isize);
            }
            let id = *usize::try_from(at).ok().and_then(|at| line.get(at))?;
            if good(id) {
                return Some(id);
            }
        }
        None
    }
    /// С чего начать, если ничего ещё не играло.
    pub fn first(&self) -> Option<u32> {
        let first =
            if self.shuffle { self.mixed.iter().copied().find(|id| self.items.iter().any(|item| item.id == *id && item.fault.is_none())) } else { None };
        first.or_else(|| self.items.iter().find(|item| item.fault.is_none()).map(|item| item.id))
    }
}
