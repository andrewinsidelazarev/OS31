//! Службы погоды и справочник мест: как каждую спросить и как понять её ответ.
//!
//! Все службы отвечают на один и тот же вопрос — «что с погодой в точке с такими координатами» — но каждая своими словами:
//! у одной небо записано числом по таблице метеорологов (WMO), у другой — числом по собственной таблице. Здесь ответ любой
//! службы превращается в одну и ту же запись `weather_report`, и остальная ОС о различиях не знает. Добавить службу — значит
//! написать два её правила (адрес запроса и разбор ответа) и строку в списке [`SOURCES`].
//!
//! Как спрашивать Open-Meteo и что она отвечает, взято из прошивки ESP32-S3 (`src/weather_service.cpp`, `weather_parse.cpp`):
//! на ней стоит заставка с погодой для Wild Commander.
use os::json::Json;
use os::{
    abi::*,
    alloc::{format, string::String, vec::Vec},
    time::Date,
};

/// Место: координаты в десятитысячных долях градуса.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Point {
    pub latitude: i32,
    pub longitude: i32,
}
/// Что известно самой ОС и нужно при разборе: который час по Гринвичу и пояс на часах ОС, секунды.
#[derive(Clone, Copy)]
pub struct Clocks {
    pub now: u32,
    pub zone: i32,
}
/// Служба погоды.
pub struct Source {
    /// Значение настройки `weather.source`.
    pub key: &'static str,
    pub title: &'static str,
    pub site: &'static str,
    /// Имя сервера и правило, по какому адресу на нём спрашивать.
    pub host: &'static str,
    pub path: fn(Point) -> String,
    pub read: fn(&Json, Clocks) -> Option<weather_report>,
}
/// Первая — та, что работает, пока человек не выбрал другую.
pub static SOURCES: [Source; 2] = [
    Source { key: "open-meteo", title: "Open-Meteo", site: "open-meteo.com", host: "api.open-meteo.com", path: meteo_path, read: meteo_read },
    Source { key: "wttr.in", title: "wttr.in", site: "wttr.in", host: "wttr.in", path: wttr_path, read: wttr_read },
];
/// Справочник мест: его держит Open-Meteo, а берёт он названия из открытой базы GeoNames.
pub const PLACES_HOST: &str = "geocoding-api.open-meteo.com";

/// Координата для адреса запроса: градусы с двумя знаками после точки, то есть с точностью около километра. Точнее службам
/// погоды не нужно, а нам незачем говорить.
pub fn degrees(value: i32) -> String {
    let hundredths = (value + if value < 0 { -50 } else { 50 }) / 100;
    format!("{}{}.{:02}", if hundredths < 0 { "-" } else { "" }, hundredths.abs() / 100, hundredths.abs() % 100)
}
/// Округлить до целого: `as` просто отбрасывает дробь, и −0,6 стало бы нулём.
fn round(value: f64) -> i32 {
    (value + if value < 0.0 { -0.5 } else { 0.5 }) as i32
}
/// Величина в десятых долях, как она лежит в записи: 2,34 мм → 23.
fn tenths(value: Option<f64>) -> u16 {
    round(value.unwrap_or(0.0).max(0.0) * 10.0).clamp(0, 0xFFFE) as u16
}
fn degree(value: f64) -> i8 {
    round(value).clamp(-128, 127) as i8
}
/// День недели по числу дней от 1 января 1970 года: это был четверг, а у нас понедельник — ноль.
fn weekday(days: u32) -> u8 {
    ((days + 3) % 7) as u8
}

// ---- Open-Meteo ----

fn meteo_path(at: Point) -> String {
    format!(
        "/v1/forecast?latitude={}&longitude={}&current=temperature_2m,weather_code,is_day,wind_speed_10m,precipitation,surface_pressure\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_sum,sunrise,sunset&timezone=auto&forecast_days={WEATHER_DAYS}&timeformat=unixtime",
        degrees(at.latitude),
        degrees(at.longitude)
    )
}
/// Небо по таблице метеорологов (WMO 4677, как её сокращает Open-Meteo).
fn meteo_sky(code: f64) -> u8 {
    (match round(code) {
        0 | 1 => WEATHER_CLEAR,
        2 => WEATHER_PARTLY,
        3 => WEATHER_CLOUDY,
        45 | 48 => WEATHER_FOG,
        51..=55 => WEATHER_DRIZZLE,
        56 | 57 | 66 | 67 => WEATHER_SLEET,
        61..=65 | 80..=82 => WEATHER_RAIN,
        71..=77 | 85 | 86 => WEATHER_SNOW,
        95..=99 => WEATHER_STORM,
        _ => WEATHER_CLOUDY,
    }) as u8
}
/// Время в этом ответе — секунды по Гринвичу; минуты от местной полуночи получаются прибавлением пояса места.
fn minutes(time: Option<f64>, zone: i32) -> u16 {
    time.map_or(WEATHER_UNKNOWN as u16, |time| ((time as i64 + i64::from(zone)).rem_euclid(86400) / 60) as u16)
}
fn meteo_read(answer: &Json, _: Clocks) -> Option<weather_report> {
    let zone = round(answer.get("utc_offset_seconds").number()?);
    let (now, daily) = (answer.get("current"), answer.get("daily"));
    let mut report = weather_report {
        temperature: round(now.get("temperature_2m").number()?).clamp(-99, 99) as i16,
        sky: meteo_sky(now.get("weather_code").number()?),
        day: u8::from(now.get("is_day").number() != Some(0.0)),
        wind: tenths(now.get("wind_speed_10m").number()),
        rain: tenths(now.get("precipitation").number()),
        pressure: now.get("surface_pressure").number().map_or(WEATHER_UNKNOWN as u16, |pressure| round(pressure) as u16),
        sunrise: minutes(daily.get("sunrise").at(0).number(), zone),
        sunset: minutes(daily.get("sunset").at(0).number(), zone),
        zone,
        measured: now.get("time").number().unwrap_or(0.0) as u32,
        ..weather_report::default()
    };
    for (number, time) in daily.get("time").list().iter().take(WEATHER_DAYS as usize).enumerate() {
        let part = |name: &str| daily.get(name).at(number).number();
        // Начало суток записано по Гринвичу; с поясом места это его местная полночь.
        let local = (time.number()? as i64 + i64::from(zone)).max(0) as u32;
        let date = Date::of(local);
        let (Some(low), Some(high)) = (part("temperature_2m_min"), part("temperature_2m_max")) else { break };
        report.days[number] = weather_day {
            day: date.day as u8,
            month: date.month as u8,
            weekday: weekday(local / 86400),
            sky: meteo_sky(part("weather_code").unwrap_or(3.0)),
            low: degree(low),
            high: degree(high),
            rain: tenths(part("precipitation_sum")),
        };
        report.count = number as u16 + 1;
    }
    Some(report)
}

// ---- wttr.in ----

fn wttr_path(at: Point) -> String {
    format!("/{},{}?format=j1", degrees(at.latitude), degrees(at.longitude))
}
/// Небо по таблице World Weather Online: у wttr.in данные оттуда.
fn wttr_sky(code: f64) -> u8 {
    (match round(code) {
        113 => WEATHER_CLEAR,
        116 => WEATHER_PARTLY,
        119 | 122 => WEATHER_CLOUDY,
        143 | 248 | 260 => WEATHER_FOG,
        176 | 263 | 266 | 293 | 296 | 353 => WEATHER_DRIZZLE,
        299..=308 | 356 | 359 => WEATHER_RAIN,
        182 | 185 | 281 | 284 | 311..=320 | 350 | 362 | 365 | 374 | 377 => WEATHER_SLEET,
        179 | 227 | 230 | 323..=338 | 368 | 371 => WEATHER_SNOW,
        200 | 386..=395 => WEATHER_STORM,
        _ => WEATHER_CLOUDY,
    }) as u8
}
/// «07:37 AM» → минуты от полуночи.
fn wttr_minutes(text: Option<&str>) -> u16 {
    let read = |text: &str| {
        let (time, half) = text.trim().split_once(' ')?;
        let (hour, minute) = time.split_once(':')?;
        let (hour, minute): (u16, u16) = (hour.parse().ok()?, minute.parse().ok()?);
        let after_noon = half.eq_ignore_ascii_case("PM");
        (hour <= 12 && minute < 60).then_some((hour % 12 + if after_noon { 12 } else { 0 }) * 60 + minute)
    };
    text.and_then(read).unwrap_or(WEATHER_UNKNOWN as u16)
}
/// Часовой пояс места, секунды. Сама служба его не называет, но говорит, когда там восход и закат, — и долготу. Посередине между восходом и
/// закатом Солнце стоит выше всего, а по Гринвичу это случается в полдень минус четыре минуты на каждый градус долготы. Разница и есть пояс.
/// `month` — от 1: по месяцам полдень гуляет на четверть часа — Земля идёт вокруг Солнца неравномерно.
fn wttr_zone(sunrise: u16, sunset: u16, longitude: f64, month: u32) -> Option<i32> {
    const EARLY: [i32; 12] = [-9, -14, -9, 0, 4, 0, -6, -5, 5, 14, 15, 5];
    if sunrise >= sunset || !(-180.0..=180.0).contains(&longitude) {
        return None;
    }
    let noon = i32::from(sunrise + sunset) / 2;
    let zone = noon - 720 + round(longitude * 4.0) + EARLY.get(month as usize - 1)?;
    Some((zone + if zone < 0 { -15 } else { 15 }) / 30 * 1800)
}
fn wttr_read(answer: &Json, clocks: Clocks) -> Option<weather_report> {
    let now = answer.get("current_condition").at(0);
    let today = answer.get("weather").at(0).get("astronomy").at(0);
    let (sunrise, sunset) = (wttr_minutes(today.get("sunrise").text()), wttr_minutes(today.get("sunset").text()));
    let known = sunrise != WEATHER_UNKNOWN as u16 && sunset != WEATHER_UNKNOWN as u16;
    let longitude = answer.get("nearest_area").at(0).get("longitude").number().filter(|_| known);
    // Не вышло вычислить пояс — считаем, что место в поясе часов ОС: обычно так и есть.
    let zone = longitude.and_then(|longitude| wttr_zone(sunrise, sunset, longitude, Date::of(clocks.now).month)).unwrap_or(clocks.zone);
    let minute = ((i64::from(clocks.now) + i64::from(zone)).rem_euclid(86400) / 60) as u16;
    let mut report = weather_report {
        temperature: round(now.get("temp_C").number()?).clamp(-99, 99) as i16,
        sky: wttr_sky(now.get("weatherCode").number()?),
        day: u8::from(!known || (sunrise..sunset).contains(&minute)),
        wind: tenths(now.get("windspeedKmph").number()),
        rain: tenths(now.get("precipMM").number()),
        pressure: now.get("pressure").number().map_or(WEATHER_UNKNOWN as u16, |pressure| round(pressure) as u16),
        sunrise,
        sunset,
        zone,
        measured: clocks.now,
        ..weather_report::default()
    };
    for (number, day) in answer.get("weather").list().iter().take(WEATHER_DAYS as usize).enumerate() {
        // Число записано словами: «2026-12-27».
        let mut parts = day.get("date").text()?.split('-').map(|part| part.parse::<u32>().ok());
        let (Some(Some(year)), Some(Some(month)), Some(Some(date))) = (parts.next(), parts.next(), parts.next()) else { break };
        let Some(seconds) = (Date { year, month, day: date, hour: 0, minute: 0, second: 0 }).seconds() else { break };
        let (Some(low), Some(high)) = (day.get("mintempC").number(), day.get("maxtempC").number()) else { break };
        // Сутки у этой службы — восемь записей по три часа. Небо дня — то, что в полдень; осадки — сумма за все восемь.
        let hours = day.get("hourly").list();
        let noon = hours.iter().find(|hour| hour.get("time").text() == Some("1200")).or(hours.get(hours.len() / 2));
        report.days[number] = weather_day {
            day: date as u8,
            month: month as u8,
            weekday: weekday(seconds / 86400),
            sky: noon.and_then(|hour| hour.get("weatherCode").number()).map_or(WEATHER_CLOUDY as u8, wttr_sky),
            low: degree(low),
            high: degree(high),
            rain: tenths(Some(hours.iter().filter_map(|hour| hour.get("precipMM").number()).sum())),
        };
        report.count = number as u16 + 1;
    }
    Some(report)
}

// ---- Справочник мест ----

/// Адрес запроса к справочнику. `language` — на каком языке назвать найденное; `country` — искать только в этой стране.
pub fn places_path(name: &str, language: &str, country: &str, count: u32) -> String {
    let mut path = format!("/v1/search?name={}&count={count}&language={}&format=json", crate::web::quoted(name), crate::web::quoted(language));
    if !country.is_empty() {
        path.push_str(&format!("&countryCode={}", crate::web::quoted(country)));
    }
    path
}
/// Положить текст в поле записи: сколько поместится целых букв, и нуль в конце.
pub fn put(field: &mut [u8], text: &str) {
    let mut end = text.len().min(field.len() - 1);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    field[..end].copy_from_slice(&text.as_bytes()[..end]);
    field[end..].fill(0);
}
/// Найденные места. Ничего не нашлось — пустой список: справочник в этом случае не пишет слова `results` вовсе.
pub fn places_read(answer: &Json) -> Option<Vec<weather_place>> {
    if !matches!(answer, Json::Map(_)) {
        return None;
    }
    let mut all = Vec::new();
    for found in answer.get("results").list().iter().take(WEATHER_FOUND as usize) {
        let (Some(name), Some(latitude), Some(longitude)) = (found.get("name").text(), found.get("latitude").number(), found.get("longitude").number()) else {
            continue;
        };
        // «Область, страна». Область, названная так же, как само место, ничего не добавляет: «Москва, Москва, Россия».
        let region: Vec<&str> = ["admin1", "country"].iter().filter_map(|key| found.get(key).text()).filter(|part| !part.is_empty() && *part != name).collect();
        let mut place = weather_place { latitude: round(latitude * 10000.0), longitude: round(longitude * 10000.0), ..weather_place::default() };
        put(&mut place.name, name);
        put(&mut place.region, &region.join(", "));
        put(&mut place.country, found.get("country_code").text().unwrap_or(""));
        all.push(place);
    }
    Some(all)
}
