//! Внешняя память программ. Единственный поток владеет всеми дескрипторами.
//! Драйверы отвечают за обмен и физические запреты, здесь только логические блоки.
#![no_std]
extern crate alloc;

use alloc::vec::Vec;
use core::{ops::Range, time::Duration};
use os::{Call, Error, FOREVER, Message, Port, Request, Result, Service, abi::*, crc32::crc32};

os::program!(main);

const PAGE: usize = XMEM_PAGE as usize;
const MAX_PAGES: usize = 4096;
// У Evo диск может занимать очередь десятки секунд. Ограничиваем ожидание одного
// вызова драйвера, чтобы за ним не остановились программы на другом устройстве.
const DEVICE_WAIT: Duration = Duration::from_secs(1);

#[derive(Default, Clone, Copy)]
struct Slot {
    owner: u32,
    client: u32,
    handle: u32,
    // None означает чистую страницу. Остатки прежнего владельца читать нельзя.
    sum: Option<u32>,
}

struct Device {
    id: u32,
    interface: &'static str,
    driver: Option<Service>,
    session: u32,
    map: Vec<u8>,
    slots: Vec<Slot>,
}

impl Device {
    fn new(id: u32, interface: &'static str) -> Self {
        Self { id, interface, driver: None, session: 0, map: Vec::new(), slots: Vec::new() }
    }

    fn invalidate(&mut self) {
        self.session = 0;
        self.map.clear();
        self.slots.clear();
    }

    fn refresh(&mut self) -> Result {
        if self.driver.is_none() {
            self.driver = Some(Service::open(self.interface)?);
        }
        let result = self.update();
        if result.is_err() {
            self.invalidate();
            self.driver = None;
        }
        result
    }

    fn update(&mut self) -> Result {
        let driver = self.driver.as_ref().ok_or(Error::ABSENT)?;
        let [count, page, id, epoch] = driver.call(Call::new(XMEM_DEVICE_INFO).timeout(DEVICE_WAIT))?.ret;
        let size = count as usize;
        if page != XMEM_PAGE || id != self.id || !(1..=MAX_PAGES).contains(&size) {
            return Err(Error::IO);
        }
        if self.session == epoch && self.map.len() == size {
            return Ok(());
        }
        // Даже при повторном открытии той же платы старая аренда не переносится.
        self.map.clear();
        self.slots.clear();
        self.map.try_reserve_exact(size).map_err(|_| Error::NO_MEMORY)?;
        self.slots.try_reserve_exact(size).map_err(|_| Error::NO_MEMORY)?;
        self.map.resize(size, 0);
        self.slots.resize(size, Slot::default());
        let reply = driver.call(Call::new(XMEM_DEVICE_MAP).timeout(DEVICE_WAIT).args([epoch, 0, 0, 0]).receive(&mut self.map))?;
        if reply.size != size {
            return Err(Error::IO);
        }
        for role in &mut self.map {
            *role &= if epoch == 0 { XMEM_ROLE as u8 } else { (XMEM_ROLE | XMEM_AVAILABLE) as u8 };
        }
        self.session = epoch;
        Ok(())
    }

    fn info(&self) -> [u32; 4] {
        let total = self.map.iter().filter(|v| **v & XMEM_AVAILABLE as u8 != 0).count();
        let used = self.slots.iter().filter(|s| s.handle != 0).count();
        [total as u32, (total - used) as u32, XMEM_PAGE, self.session]
    }

    fn alloc(&mut self, process: u32, client: u32, handle: u32, count: u32) -> Result {
        let [total, free, ..] = self.info();
        if self.session == 0 {
            return Err(Error::NO_MEDIA);
        }
        let mine = self.slots.iter().filter(|s| s.handle != 0 && s.owner == process).count() as u32;
        // Квота общая для всех соединений процесса. Проверяем до изменения карты.
        if count > free || mine + count > (total / 4).max(1) {
            return Err(Error::NO_SPACE);
        }
        let mut left = count;
        for (role, slot) in self.map.iter().zip(&mut self.slots) {
            if role & XMEM_AVAILABLE as u8 != 0 && slot.handle == 0 {
                *slot = Slot { owner: process, client, handle, sum: None };
                left -= 1;
                if left == 0 {
                    return Ok(());
                }
            }
        }
        unreachable!()
    }

    fn release(&mut self, client: u32, handle: Option<u32>) {
        for slot in &mut self.slots {
            if slot.client == client && handle.is_none_or(|id| id == slot.handle) {
                *slot = Slot::default();
            }
        }
    }

    fn transfer(&mut self, req: &Request, page: &mut [u8]) -> Result<Range<usize>> {
        let [handle, index, skip, _] = req.arg();
        let offset = skip as usize;
        let write = req.code() == XMEM_WRITE;
        let count = if write { req.in_size() } else { req.out_size() };
        if offset >= PAGE || !(1..=PAGE - offset).contains(&count) || (write && req.out_size() != 0) || (!write && req.in_size() != 0) {
            return Err(Error::BAD_VALUE);
        }
        let (physical, slot) =
            self.slots.iter_mut().enumerate().filter(|(_, s)| s.client == req.client() && s.handle == handle).nth(index as usize).ok_or(Error::BAD_VALUE)?;
        let args = [physical as u32, self.session, 0, 0];
        let driver = self.driver.as_ref().ok_or(Error::ABSENT)?;
        let wanted = offset..offset + count;
        if !write || count != PAGE {
            if let Some(sum) = slot.sum {
                let read = driver.call(Call::new(XMEM_DEVICE_READ).timeout(DEVICE_WAIT).args(args).receive(page))?;
                if read.size != PAGE || crc32(0, page) != sum {
                    return Err(Error::IO);
                }
            } else {
                page.fill(0);
            }
        }
        if !write {
            return Ok(wanted);
        }
        if req.fetch(0, &mut page[wanted])? != count {
            return Err(Error::BAD_VALUE);
        }
        let new_sum = crc32(0, page);
        driver.call(Call::new(XMEM_DEVICE_WRITE).timeout(DEVICE_WAIT).args(args).send(page))?;
        slot.sum = Some(new_sum);
        Ok(0..0)
    }
}

struct Pool {
    devices: [Device; 2],
    last: u32,
}

impl Pool {
    fn new() -> Self {
        Self { devices: [Device::new(XMEM_EVO, "evo"), Device::new(XMEM_SPRAM, "xmem.spram")], last: 0 }
    }

    fn select(&mut self, driver: u32, req: &Request) -> Result<(usize, u32)> {
        let count = req.arg()[0];
        let allocate = req.code() == XMEM_ALLOC;
        if allocate && (count == 0 || count as usize > MAX_PAGES) {
            return Err(Error::BAD_VALUE);
        }
        let mut reason = Error::BAD_VALUE;
        let mut offline = None;
        let mut full = false;
        for (i, device) in self.devices.iter_mut().enumerate() {
            if driver != XMEM_AUTO && device.id != driver {
                continue;
            }
            if let Err(why) = device.refresh() {
                if reason == Error::BAD_VALUE || why != Error::ABSENT {
                    reason = why
                }
                continue;
            }
            if device.session == 0 {
                offline.get_or_insert(i);
                continue;
            }
            if !allocate {
                if driver == XMEM_AUTO && device.info()[1] == 0 {
                    full = true;
                    offline = Some(i);
                    continue;
                }
                return Ok((i, 0));
            }
            let handle = self.last.checked_add(1).ok_or(Error::NO_SPACE)?;
            match device.alloc(req.process(), req.client(), handle, count) {
                Ok(()) => {
                    self.last = handle;
                    return Ok((i, handle));
                }
                Err(Error::NO_SPACE) => full = true,
                Err(why) => return Err(why),
            }
        }
        if !allocate && let Some(i) = offline {
            return Ok((i, 0));
        }
        Err(if full {
            Error::NO_SPACE
        } else if offline.is_some() {
            Error::NO_MEDIA
        } else {
            reason
        })
    }

    fn serve(&mut self, req: &Request, buffer: &mut Vec<u8>) -> Result<([u32; 4], Range<usize>)> {
        let [first, driver, ..] = req.arg();
        if matches!(req.code(), XMEM_INFO | XMEM_ALLOC | XMEM_MAP) {
            let (i, handle) = self.select(driver, req)?;
            let device = &self.devices[i];
            if req.code() == XMEM_ALLOC {
                return Ok(([handle, device.session, device.id, 0], 0..0));
            }
            if req.code() == XMEM_INFO {
                return Ok((device.info(), 0..0));
            }
            let size = device.map.len();
            if req.out_size() < size {
                return Err(Error::TOO_BIG);
            }
            buffer.clear();
            buffer.try_reserve_exact(size).map_err(|_| Error::NO_MEMORY)?;
            buffer.extend(device.map.iter().zip(&device.slots).map(|(&role, slot)| if slot.handle != 0 { role | XMEM_TAKEN as u8 } else { role }));
            return Ok((device.info(), 0..size));
        }
        if !matches!(req.code(), XMEM_FREE | XMEM_READ | XMEM_WRITE) {
            return Err(Error::NO_OPERATION);
        }
        let owns = |d: &Device| first != 0 && d.slots.iter().any(|s| s.handle == first && s.owner == req.process() && s.client == req.client());
        let device = self.devices.iter_mut().find(|d| owns(d)).ok_or(Error::BAD_HANDLE)?;
        device.refresh()?;
        if !owns(device) {
            return Err(Error::BAD_HANDLE);
        }
        if req.code() == XMEM_FREE {
            device.release(req.client(), Some(first));
            return Ok(([0; 4], 0..0));
        }
        buffer.clear();
        buffer.try_reserve_exact(PAGE).map_err(|_| Error::NO_MEMORY)?;
        buffer.resize(PAGE, 0);
        let range = device.transfer(req, buffer)?;
        Ok(([0; 4], range))
    }

    fn release(&mut self, client: u32, handle: Option<u32>) {
        for device in &mut self.devices {
            device.release(client, handle)
        }
    }
}

fn main() -> Result {
    let port = Port::serve("xmem")?;
    let mut pool = Pool::new();
    let mut buffer = Vec::new();
    loop {
        match port.receive(&mut [], FOREVER) {
            Ok(Message::Gone(client)) => pool.release(client, None),
            Ok(Message::Request(req, _)) if !req.given_up() => {
                let client = req.client();
                let allocate = req.code() == XMEM_ALLOC;
                match pool.serve(&req, &mut buffer) {
                    Ok((ret, range)) => {
                        if req.reply(0, ret, &buffer[range]).is_err() && allocate {
                            pool.release(client, Some(ret[0]));
                        }
                    }
                    Err(why) => {
                        let _ = req.refuse(why);
                    }
                }
            }
            _ => {}
        }
    }
}
