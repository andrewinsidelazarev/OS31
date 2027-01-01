//! Погода: служба `weather` (`abi/weather.h`). В описании модуля нужна строка `wants weather 1.0`.
use crate::{Call, Port, Result, Service, abi::*, bytes_of, bytes_of_mut};
use alloc::{format, string::String, vec, vec::Vec};
use core::time::Duration;

pub struct Weather(Service);

/// Прогноз и что о нём известно.
#[derive(Clone, Copy, Default)]
pub struct Forecast {
    /// `WEATHER_NO_PLACE`, `WEATHER_WAITING`, `WEATHER_GOOD` или `WEATHER_SILENT`.
    pub state: u32,
    /// Сам прогноз; `None` — его ещё нет.
    pub report: Option<weather_report>,
    /// Когда он получен: секунды с 1970 года по Гринвичу.
    pub when: u32,
    /// Номер службы погоды, от которой он, — как в [`Weather::sources`].
    pub source: u32,
}
/// Два прогноза равны, если равны все их числа: так видно, нужно ли перерисовывать.
impl PartialEq for Forecast {
    fn eq(&self, other: &Forecast) -> bool {
        let bytes = |forecast: &Forecast| forecast.report.map(|report| bytes_of(&[report]).to_vec());
        (self.state, self.when, self.source) == (other.state, other.when, other.source) && bytes(self) == bytes(other)
    }
}

/// Текст из поля записи: до первого нуля.
pub fn text(field: &[u8]) -> String {
    let end = field.iter().position(|&byte| byte == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

/// Температура, как её пишут: «+5°», «–12°», «0°». Одна на всю ОС: и для погоды, и для самой микросхемы. Минус — короткое тире: оно той же
/// ширины, что и плюс.
pub fn degrees(value: i32) -> String {
    match value {
        0 => String::from("0°"),
        1.. => format!("+{value}°"),
        _ => format!("–{}°", -value),
    }
}
/// То же с названием шкалы — там, где рядом нет ни облака, ни солнца и не сразу понятно, градусы чего это: «+47 °C».
pub fn celsius(value: i32) -> String {
    degrees(value).replace('°', " °C")
}

impl Weather {
    pub fn open() -> Result<Weather> {
        Service::open("weather").map(Weather)
    }
    /// Новый прогноз, другое место или служба погоды не ответила — в порт придёт `WEATHER_CHANGED`.
    pub fn watch(&self, port: &Port) -> Result {
        self.0.watch(WEATHER_WATCH, &[], port)
    }
    pub fn now(&self) -> Result<Forecast> {
        let mut report = [weather_report::default()];
        let answer = self.0.call(Call::new(WEATHER_NOW).receive(bytes_of_mut(&mut report)).timeout(Duration::from_millis(500)))?;
        let whole = answer.size == size_of::<weather_report>();
        Ok(Forecast { state: answer.ret[0], report: whole.then_some(report[0]), when: answer.ret[1], source: answer.ret[2] })
    }
    /// Найти место по названию. `language` — на каком языке ответить: «ru», «en». Ждёт ответа из интернета — секунды; звать
    /// из потока, которому можно ждать.
    pub fn find(&self, name: &str, language: &str) -> Result<Vec<weather_place>> {
        let mut all = vec![weather_place::default(); WEATHER_FOUND as usize];
        let letters = language.as_bytes();
        let code = if letters.len() == 2 { u32::from(letters[0]) | u32::from(letters[1]) << 8 } else { 0 };
        let call = Call::new(WEATHER_FIND).args([code, 0, 0, 0]).send(name.as_bytes()).receive(bytes_of_mut(&mut all)).timeout(Duration::from_secs(45));
        let found = self.0.call(call)?.ret[0] as usize;
        all.truncate(found);
        Ok(all)
    }
    /// Спросить прогноз сейчас, не дожидаясь часа.
    pub fn refresh(&self) -> Result {
        self.0.call(Call::new(WEATHER_REFRESH)).map(drop)
    }
    /// Службы погоды, из которых выбирает человек: первая — та, что работает, пока он не выбрал.
    pub fn sources(&self) -> Vec<weather_source> {
        let mut all = Vec::new();
        for number in 0..16 {
            let mut one = [weather_source::default()];
            if self.0.call(Call::new(WEATHER_SOURCES).args([number, 0, 0, 0]).receive(bytes_of_mut(&mut one))).is_err() {
                break;
            }
            all.push(one[0]);
        }
        all
    }
}
