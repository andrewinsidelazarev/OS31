//! Проверка библиотеки os для Rust на самой плате. Программу запускает check; код завершения — итог.
#![no_std]
use core::{
    sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering::*},
    time::Duration,
};
use os::{
    Call, Error, Exit, FOREVER, Message, Mutex, Port, Process, Result, Service,
    abi::*,
    alloc::{boxed::Box, format, string::String, vec, vec::Vec},
    files::Files,
    settings::Settings,
    thread,
};
#[path = "../../echo.rs"]
mod echo;

static VICTIM: &[u8] = include_bytes!(concat!(env!("OS_BUILT"), "/victim.elf"));
static GOOD: AtomicU32 = AtomicU32::new(0);
static BAD: AtomicU32 = AtomicU32::new(0);

os::program!(main);

fn check(right: bool, rule: &str) {
    if right {
        os::info!("OK      Rust: {rule}");
    } else {
        os::error!("ОШИБКА  Rust: {rule}");
    }
    (if right { &GOOD } else { &BAD }).fetch_add(1, Relaxed);
}
fn ms(count: u64) -> Duration {
    Duration::from_millis(count)
}

fn main() -> Result<i32> {
    let what = os::arguments()?;
    match what.as_slice() {
        b"tests" => {}
        b"panic" => panic!("нарочно, число {}", what.len()),
        b"index" => return Ok(what[what.len()].into()), // за концом массива
        b"overflow" => return Ok(i32::MAX - 5 + what.len() as i32),
        b"stack" => return Ok(deep(1)),
        b"error" => return Err(Error::NOT_FOUND),
        _ => return Ok(what.len() as i32),
    }
    type Part = (&'static str, fn() -> Result);
    let parts: [Part; 7] = [
        ("память", heap),
        ("потоки", threads),
        ("ожидание", waiting),
        ("обмен", exchange),
        ("файлы", read_files),
        ("настройки", settings),
        ("процессы", processes),
    ];
    for (name, part) in parts {
        if let Err(why) = part() {
            check(false, &format!("{name}: {why}"));
        }
    }
    Ok((BAD.load(Relaxed) * 1000 + GOOD.load(Relaxed)) as i32)
}

#[allow(unconditional_recursion)]
fn deep(n: i32) -> i32 {
    let room = core::hint::black_box([n; 512]);
    deep(n + 1) + room[0]
}

#[repr(align(256))]
struct Wide([u8; 300]);

fn heap() -> Result {
    let mut list = Vec::new();
    (0..60_000u32).for_each(|i| list.push(i ^ 0x5A5A)); // растёт, переезжая с места на место
    check(list.iter().enumerate().all(|(i, &value)| value == i as u32 ^ 0x5A5A), "Vec растёт до 240 КБ и не портится");
    let wide: Vec<Box<Wide>> = (0..20).map(|i| Box::new(Wide([i; 300]))).collect();
    check(wide.iter().enumerate().all(|(i, w)| (&raw const **w as usize).is_multiple_of(256) && w.0.iter().all(|&b| b == i as u8)), "Box с выравниванием 256");
    drop(wide);
    for size in [1usize, 2000, 5000, 100_000] {
        drop(vec![0xEEu8; size]); // оставить в куче мусор
        if vec![0u8; size].iter().any(|&byte| byte != 0) {
            check(false, "новая память обнулена");
        }
    }
    let text: String = (0..500).map(|i| format!("{i},")).collect();
    check(text.len() == 1890 && text.ends_with("499,"), "String и format");
    let mut huge = Vec::<u8>::new();
    check(huge.try_reserve(64 << 20).is_err(), "памяти сверх описания не дают, программа цела");
    Ok(())
}

fn threads() -> Result {
    static WORD: AtomicU32 = AtomicU32::new(0);
    static BYTE: AtomicU8 = AtomicU8::new(0);
    static WIDE: AtomicU64 = AtomicU64::new(0);
    static LIST: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    let mut all = Vec::new();
    for number in 0..6u32 {
        all.push(thread::spawn(8192, 5, move || {
            let mut sum = 0.0f32;
            for i in 0..100_000 {
                WORD.fetch_add(1, Relaxed);
                BYTE.fetch_sub(1, AcqRel);
                if i % 4 == 0 {
                    WIDE.fetch_add(0x1_0000_0001, SeqCst);
                }
                if i % 100 == 0 {
                    LIST.lock().push(number);
                }
                sum = sum * 0.5 + number as f32;
            }
            sum
        })?);
    }
    let sums: Vec<f32> = all.into_iter().map(|thread| thread.join()).collect();
    check(sums.iter().enumerate().all(|(i, sum)| (sum - 2.0 * i as f32).abs() < 0.001), "шесть потоков вернули свои числа");
    check(WORD.load(SeqCst) == 600_000 && BYTE.load(SeqCst) == (600_000u32 as u8).wrapping_neg(), "атомарные слово и байт");
    check(WIDE.load(SeqCst) == 150_000 * 0x1_0000_0001, "атомарные 64 бита");
    let list = core::mem::take(&mut *LIST.lock());
    check((0..6).all(|n| list.iter().filter(|&&x| x == n).count() == 1000), "Mutex<Vec> из шести потоков");
    static DONE: AtomicU32 = AtomicU32::new(0);
    drop(thread::spawn(4096, 5, || {
        os::sleep(ms(20));
        DONE.store(1, Release);
    })?);
    check(DONE.load(Acquire) == 1, "брошенный поток дорабатывает до конца");
    let kept = Box::new(5);
    let odd = thread::spawn(4096, 99, move || *kept);
    check(odd.err() == Some(Error::BAD_VALUE), "неверный приоритет — ошибка");
    Ok(())
}

fn waiting() -> Result {
    static BELL: AtomicU32 = AtomicU32::new(0);
    check(os::wait(&BELL, 1, FOREVER) == Err(Error::CHANGED), "слово уже другое — CHANGED");
    let before = os::clock_us();
    let late = os::wait(&BELL, 0, Duration::from_micros(20_300));
    let took = os::clock_us() - before;
    check(late == Err(Error::TIMEOUT) && (20_300..25_000).contains(&took), "ожидание не короче просимого");
    let ringer = thread::spawn(4096, 5, || {
        os::sleep(ms(10));
        BELL.store(1, Release);
        os::wake(&BELL, 1)
    })?;
    while BELL.load(Acquire) == 0 {
        let _ = os::wait(&BELL, 0, ms(1000));
    }
    check(ringer.join() == Ok(1), "поток разбужен другим потоком");
    Ok(())
}

fn exchange() -> Result {
    let input: Vec<u8> = (0..100_000u32).map(|i| (i * 7 + (i >> 8)) as u8).collect();
    for name in ["echo", "echo.rust"] {
        let service = Service::open(name)?;
        let mut output = vec![0; input.len()];
        let answer = service.call(Call::new(echo::COPY).args([11, 12, 13, 14]).send(&input).receive(&mut output))?;
        check(answer.status == 7 && answer.ret == [11, 12, 13, 14] && answer.size == input.len() && input == output, &format!("{name}: 100 КБ туда и обратно"));
        check(service.call(Call::new(99)).err() == Some(Error::NO_OPERATION), &format!("{name}: неизвестная операция"));
        let slow = Call::new(echo::SLOW).args([60, 0, 0, 0]).timeout(ms(15));
        check(service.call(slow).err() == Some(Error::TIMEOUT), &format!("{name}: срок ожидания"));
        let port = Port::new()?;
        service.call(Call::new(echo::POST).args([3, 0, 0, 0]).events_to(&port))?;
        let mut got = Vec::new();
        while let Ok((from, Message::Event(event))) = os::receive_any(&mut [], ms(5)) {
            got.push((from == port.id(), event.code, event.arg[0]));
        }
        check(got == [(true, 100, 0), (true, 101, 1), (true, 102, 2)], &format!("{name}: события"));
    }
    check(Service::open("nothing").err() == Some(Error::ABSENT), "интерфейса нет ни у кого");
    check(Service::open("block.system").err() == Some(Error::DENIED), "интерфейса нет в описании");
    check(Port::serve("files").err() == Some(Error::DENIED), "чужой интерфейс не занять");
    Ok(())
}

fn read_files() -> Result {
    let files = Files::open()?;
    let (path, text) = ("/ram16/Проверка Rust.txt", "строка\n".repeat(700));
    let file = files.file(path, FILES_FOR_WRITE | FILES_NEW)?;
    file.write_at(0, text.as_bytes())?;
    file.close()?;
    check(files.info(path)?.size == text.len() as u64 && files.read(path)? == text.as_bytes(), "файл записан и прочитан целиком");
    files.remove(path)?;
    check(files.read("/sys/settings.txt").err() == Some(Error::DENIED), "файл с паролями программе не прочитать");
    check(files.list("/sys")?.iter().any(|(name, info)| name == "settings.txt" && !info.folder), "файл есть в списке папки");
    check(files.info("/sys/нет").err() == Some(Error::NOT_FOUND), "нет файла — NOT_FOUND");
    check(files.file("/sys/новый", FILES_FOR_WRITE | FILES_NEW).err() == Some(Error::DENIED), "программа не пишет на диск ОС");
    Ok(())
}

fn settings() -> Result {
    let settings = Settings::open()?;
    let port = Port::new()?;
    settings.watch("rusty.", &port)?;
    let value = format!("{} мкс\nс новой строкой", os::clock_us());
    settings.set("rusty.time", &value)?;
    check(settings.get("rusty.time")? == value, "настройка записана и прочитана");
    check(matches!(port.receive(&mut [], ms(500)), Ok(Message::Event(event)) if event.code == SETTINGS_CHANGED), "о перемене пришло событие");
    settings.set_secret("rusty.word", "тайна")?;
    let list = settings.list("rusty.")?;
    check(list.len() == 2 && list[1].key == "rusty.word" && list[1].value == "тайна" && list[1].secret && !list[0].secret, "список своих настроек");
    let other = settings.list("check.password")?;
    check(other.is_empty() || other[0].value.is_empty() && settings.get("check.password").err() == Some(Error::DENIED), "чужую тайную не прочитать");
    check(settings.set("network.wifi.name", "чужое") == Err(Error::DENIED), "чужую не изменить");
    settings.remove("rusty.time")?;
    settings.remove("rusty.word")?;
    check(settings.get("rusty.time").err() == Some(Error::NOT_FOUND), "настройка удалена");
    Ok(())
}

fn processes() -> Result {
    let run = |what: &str| Process::spawn(VICTIM, what.as_bytes(), "")?.wait(ms(3000));
    check(run("code")? == Exit::Code(42), "код завершения другой программы");
    check(matches!(run("read kernel")?, Exit::Fault { cause: 13, address: 0x2F01_0000, .. }), "её сбой виден целиком");
    let sleeper = Process::spawn(VICTIM, b"sleep", "")?;
    check(sleeper.wait(ms(20)) == Err(Error::TIMEOUT), "она ещё работает");
    sleeper.kill()?;
    check(sleeper.wait(ms(1000))? == Exit::Killed, "и снята");
    check(Process::spawn(b"not a module", b"", "").err() == Some(Error::BAD_MODULE), "не модуль не запускается");
    let mut names = (0..).map_while(os::module);
    check(names.any(|m| m.name() == "rustecho" && m.kind == OS_KIND_SERVICE && m.state == OS_MODULE_RUNNING), "служба на Rust есть в списке модулей");
    let memory = os::memory()?;
    check(memory.page_size == 4096 && memory.pages_free < memory.pages, "сведения о памяти");
    Ok(())
}
