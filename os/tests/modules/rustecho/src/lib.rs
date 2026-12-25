//! Служба echo на Rust: проверка гоняет её теми же вызовами, что и службу на C++.
#![no_std]
use os::{Error, FOREVER, Message, Port, Request, Result, Sender, abi::*, alloc::vec::Vec, files::Files};
#[path = "../../echo.rs"]
mod echo;

os::program!(main);

fn main() -> Result {
    let port = Port::serve("echo.rust")?;
    let (mut gone, mut events, mut silent) = (0, None::<Sender>, Vec::new());
    let mut buffer = [0; 8192];
    loop {
        match port.receive(&mut buffer, FOREVER) {
            Ok(Message::Request(request, first)) if request.code() == echo::COPY => {
                let done = if first.is_empty() { Ok(0) } else { request.store(0, first) };
                copy_rest(request, done, first.len(), &mut buffer);
            }
            Ok(Message::Request(request, _)) if request.code() == echo::SILENT => silent.push(request),
            Ok(Message::Request(request, _)) => answer(request, &mut events, gone),
            Ok(Message::Gone(client)) => {
                gone += 1;
                silent.retain(|request: &Request| request.client() != client);
            }
            Ok(Message::Event(_)) | Err(_) => {}
        }
    }
}

/// Вернуть клиенту его же данные: начало уже отправлено, остальное не поместилось в буфер сразу.
fn copy_rest(request: Request, sent: Result<usize>, mut done: usize, buffer: &mut [u8]) {
    while sent.is_ok() && done < request.in_size() {
        let Ok(part) = request.fetch(done, buffer) else { break };
        if request.store(done, &buffer[..part]).is_err() {
            break;
        }
        done += part;
    }
    let arg = request.arg();
    let _ = request.reply(7, arg, &[]);
}

fn answer(mut request: Request, events: &mut Option<Sender>, gone: u32) {
    let mut ret = request.arg();
    let _ = match request.code() {
        echo::WHO => {
            ret[0] = request.kind();
            let sent = request.store(0, request.from().as_bytes());
            sent.and_then(|_| request.reply(0, ret, &[]))
        }
        echo::CRASH => unsafe {
            (0x5000_0000 as *mut u32).write_volatile(1);
            Ok(())
        },
        echo::SLOW => {
            os::sleep(core::time::Duration::from_millis(ret[0].into()));
            request.reply(0, ret, &[])
        }
        echo::POST => {
            if let Some(sender) = request.take_sender() {
                *events = Some(sender);
            }
            match events {
                Some(sender) => {
                    for i in 0..request.arg()[0] {
                        let sent = sender.post(100 + i, [i, 1, 2, 3]);
                        ret[0] = sent.map_or_else(|why| why.code() as u32, |()| 0);
                    }
                    request.reply(0, ret, &[])
                }
                None => request.refuse(Error::BAD_VALUE),
            }
        }
        echo::COUNT => request.reply(0, [gone, 0, 0, 0], &[]),
        echo::RIGHT => {
            ret[..2].copy_from_slice(&[request.has_right("spawn").into(), request.has_right("spaw").into()]);
            request.reply(0, ret, &[])
        }
        echo::DISK => match disk() {
            Ok(steps) => request.reply(steps, ret, &[]),
            Err(why) => request.refuse(why),
        },
        _ => Ok(()), // не ответили сами — клиент получит NO_OPERATION
    };
}

/// Запись файлов: на `/sys` её разрешают только службам. Возвращает, сколько шагов сошлось.
fn disk() -> Result<u32> {
    let files = Files::open()?;
    let (folder, first, second) = ("/sys/rust-проверка", "/sys/rust-проверка/один.txt", "/sys/rust-проверка/два.txt");
    for path in [first, second, folder] {
        let _ = files.remove(path); // мог остаться, если плату сбросили посреди прошлой проверки
    }
    let mut steps = 0;
    let mut step = |right: bool| if right { steps += 1 } else { os::error!("диск: не сошлось после шага {steps}") };
    files.create_folder(folder)?;
    step(files.create_folder(folder) == Err(Error::EXISTS));
    let text: Vec<u8> = (0..10_000u32).map(|i| (i * 7 + (i >> 8)) as u8).collect();
    let file = files.file(first, FILES_FOR_WRITE | FILES_FOR_READ | FILES_NEW)?;
    file.write_at(0, &text)?;
    file.write_at(5_000, b"rust")?;
    file.sync()?;
    let mut part = [0; 6];
    step(file.read_at(4_999, &mut part)? == 6 && part[1..5] == *b"rust" && part[0] == text[4_999] && part[5] == text[5_004]);
    file.resize(9_000)?;
    file.close()?;
    let info = files.info(first)?;
    step(!info.folder && info.marks == 0 && info.size == 9_000);
    step(files.file(first, FILES_FOR_WRITE | FILES_NEW).err() == Some(Error::EXISTS));
    files.file(second, FILES_FOR_WRITE | FILES_CREATE)?.close()?;
    step(files.list(folder)?.len() == 2);
    files.rename(first, second)?;
    let whole = files.read(second)?;
    step(whole.len() == 9_000 && whole[..5_000] == text[..5_000] && whole[5_004..] == text[5_004..9_000]);
    step(files.list(folder)?.iter().map(|(name, _)| name.as_str()).eq(["два.txt"]));
    step(files.remove(folder).is_err()); // папка не пуста
    files.remove(second)?;
    files.remove(folder)?;
    step(files.info(folder) == Err(Error::NOT_FOUND));
    Ok(steps)
}
