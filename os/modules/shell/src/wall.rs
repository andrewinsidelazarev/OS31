//! Обои: картинка на самом нижнем этаже, под значками и виджетами.
//!
//! Разбирает файл служба `pictures`, а здесь — свой поток: большая фотография читается секунды, и всё это время стол живой. Готовые
//! точки поток держит у себя. Окну не хватило памяти Tang — служба экрана забирает лист обоев (`SCREEN_SPARE`), и на столе остаётся цвет
//! темы; освободилось место — обои возвращаются сразу, диск для этого не нужен.
use os::{
    Error, Mutex, Result,
    alloc::string::String,
    picture::Picture,
    screen::{Rect, Screen, Steps},
    worker::Worker,
};

/// Ниже всех этажей, какие бывают у виджетов.
const FLOOR: i32 = -1_000_000;

/// Какими обои должны быть. Делать одно и то же дважды не страшно: всё, что уже так, остаётся как есть.
pub struct Job {
    /// Пусто — без обоев.
    pub path: String,
    pub size: (i32, i32),
    /// Показать целиком, а не заполнить весь экран.
    pub inside: bool,
    /// Цвет под прозрачным.
    pub under: u32,
    /// Который раз поднят экран: сменилось — прежнего листа уже нет.
    pub raised: u32,
    /// Файл в прошлый раз не прочитался — попробовать ещё раз.
    pub again: bool,
    /// Обои только что выбрали: о неудаче сказать.
    pub loud: bool,
}
pub struct Done {
    /// Обои есть. Даже если сейчас их место занято окнами.
    pub here: bool,
    /// Почему файл не прочитался, и надо ли об этом говорить.
    pub trouble: Option<(Error, String, bool)>,
}
pub static WALL: Worker<Job, Done> = Worker::new();

#[derive(Default)]
struct Kept {
    screen: Option<Screen>,
    path: String,
    size: (i32, i32),
    inside: bool,
    under: u32,
    raised: u32,
    picture: Option<Picture>,
    sheet: Option<u32>,
}
static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

pub fn wall(job: Job, tell: &dyn Fn(Done)) {
    let mut kept = KEPT.lock();
    let kept = kept.get_or_insert_default();
    if kept.raised != job.raised {
        kept.raised = job.raised;
        kept.sheet = None;
    }
    let recolored = kept.under != job.under && kept.picture.as_ref().is_some_and(|picture| picture.clear);
    let mut old = None; // прежние обои лежат, пока не готовы новые
    if kept.path != job.path || (kept.size, kept.inside) != (job.size, job.inside) || recolored || (job.again && kept.picture.is_none()) {
        old = kept.sheet.take();
        kept.picture = None; // сначала отдать память прежних
        let how = if job.inside { Picture::inside } else { Picture::cover };
        let read = |path: &str| how(path, job.size.0, job.size.1, job.under);
        let fresh = if job.path.is_empty() { Ok(None) } else { read(&job.path).map(Some) };
        let trouble = fresh.as_ref().err().map(|&error| (error, job.path.clone(), job.loud));
        kept.picture = fresh.unwrap_or(None);
        (kept.path, kept.size, kept.inside, kept.under) = (job.path, job.size, job.inside, job.under);
        tell(Done { here: kept.picture.is_some(), trouble });
    }
    if let Err(error) = kept.show(old)
        && error != Error::NO_MEMORY
    {
        os::warn!("cannot show the wallpaper: {error}"); // экран как раз поднимается: оболочка попросит снова
    }
}
impl Kept {
    /// Привести экран в согласие с тем, что есть.
    fn show(&mut self, mut old: Option<u32>) -> Result {
        let screen = match &self.screen {
            Some(screen) => screen,
            None => self.screen.insert(Screen::open()?),
        };
        // Картинка меньше экрана встаёт посередине; вокруг — цвет темы.
        let middle = |picture: &Picture| ((self.size.0 - picture.width) / 2, (self.size.1 - picture.height) / 2);
        let put = |number, picture: &Picture| {
            let (x, y) = middle(picture);
            screen.place(number, x, y, FLOOR)
        };
        let done = match &self.picture {
            Some(picture) if self.sheet.is_some_and(|number| put(number, picture).is_ok()) => Ok(()),
            Some(picture) => {
                self.sheet = None;
                // Рисуем за краем экрана, а на место ставим готовое. Для двух картинок сразу места может не быть.
                let at = Rect::new(self.size.0, 0, picture.width, picture.height);
                let mut place = screen.picture(FLOOR, at, true);
                if place == Err(Error::NO_MEMORY)
                    && let Some(number) = old.take()
                {
                    let _ = screen.close(number);
                    place = screen.picture(FLOOR, at, true);
                }
                place.and_then(|number| {
                    let shown = upload(screen, number, picture).and_then(|()| put(number, picture));
                    if shown.is_ok() {
                        self.sheet = Some(number);
                    } else {
                        let _ = screen.close(number);
                    }
                    shown
                })
            }
            None => Ok(()),
        };
        if let Some(number) = old {
            let _ = screen.close(number);
        }
        done
    }
}
fn upload(screen: &Screen, number: u32, picture: &Picture) -> Result {
    let stride = picture.stride();
    let rows = 8000 / stride;
    for (part, pixels) in picture.pixels.chunks(rows * stride).enumerate() {
        let mut steps = Steps::new();
        steps.pixels(Rect::new(0, (part * rows) as i32, picture.width, (pixels.len() / stride) as i32), pixels);
        screen.draw(number, &steps)?;
    }
    Ok(())
}
