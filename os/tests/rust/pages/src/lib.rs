//! Проверка клиента на ядре-заменителе. Ответы службы задаёт test_xmem_sdk.py.
#![no_std]
use os::{
    Error, FOREVER, Message, Port, Result,
    abi::XMEM_EVO,
    alloc::vec,
    xmem::{Info, Memory, PAGE},
};

os::program!(main);

fn main() -> Result {
    let port = Port::serve("test.pages")?;
    loop {
        if let Message::Request(request, _) = port.receive(&mut [], FOREVER)? {
            let _ = match run(request.code(), request.arg()[0]) {
                Ok(()) => request.reply(0, [0; 4], &[]),
                Err(why) => request.refuse(why),
            };
        }
    }
}

fn run(code: u32, driver: u32) -> Result {
    let memory = Memory::open()?;
    let memory = if driver == 0 { memory } else { memory.with_driver(driver) };
    // С настоящей службой xmem на ПК. При выходе обе страницы должен вернуть Drop.
    if code == 6 {
        let pages = memory.alloc(2)?;
        pages.write(PAGE - 2, b"abcd")?;
        let mut got = [0xff; 6];
        pages.read(PAGE - 3, &mut got)?;
        return if got == *b"\0abcd\0" && pages.driver() == driver { Ok(()) } else { Err(Error::IO) };
    }
    if memory.info()? != (Info { total: 14, free: 8, page_size: PAGE, session: 31 }) {
        return Err(Error::IO);
    }
    if code == 5 {
        let mut map = [0; 8];
        let (info, size) = memory.map(&mut map)?;
        if info != (Info { total: 3, free: 1, page_size: PAGE, session: 32 }) || size != 4 || map != [3, 0x40, 0xc1, 0xff, 0, 0, 0, 0] {
            return Err(Error::IO);
        }
    }
    let pages = memory.alloc(3)?;
    let expected = if driver == 0 { XMEM_EVO } else { driver };
    if pages.len() != 3 * PAGE || pages.session() != 32 || pages.driver() != expected {
        return Err(Error::IO);
    }
    match code {
        1 => {
            let mut data = vec![0; PAGE + 5];
            for (i, byte) in data.iter_mut().enumerate() {
                *byte = i as u8;
            }
            pages.write(PAGE - 2, &data)?;
            data.fill(0);
            pages.read(PAGE - 2, &mut data)?;
            if data.iter().enumerate().any(|(i, &byte)| byte != i as u8) {
                return Err(Error::IO);
            }
        }
        2 | 5 => pages.free()?,
        3 => {
            pages.write(pages.len(), &[])?;
            pages.read(pages.len(), &mut [])?;
            if pages.write(pages.len() - 1, &[1, 2]) != Err(Error::BAD_VALUE)
                || pages.read(usize::MAX, &mut [0]) != Err(Error::BAD_VALUE)
                || pages.read(pages.len() + 1, &mut []) != Err(Error::BAD_VALUE)
                || Memory::open()?.alloc(0).err() != Some(Error::BAD_VALUE)
                || Memory::open()?.alloc(usize::MAX).err() != Some(Error::TOO_BIG)
            {
                return Err(Error::IO);
            }
        }
        4 => {
            let first = pages.read(PAGE - 1, &mut [0; 2]);
            if pages.write(0, &[1]) != Err(Error::BAD_HANDLE) {
                return Err(Error::IO);
            }
            first?;
        }
        _ => return Err(Error::BAD_VALUE),
    }
    Ok(())
}
