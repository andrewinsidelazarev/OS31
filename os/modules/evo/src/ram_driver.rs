//! Драйвер страниц Евы для xmem. Линия SPI_28 общая с дисками и звуком.
//! Состояние читается в приёмнике, физический обмен идёт в потоке приказов.
use crate::{
    Agent, Around,
    ram_map::{COUNT, FIRST, PAGE, ROLES},
};
use alloc::vec::Vec;
use os::{Error, Request, Result, abi::*};

const _: () = assert!(PAGE == XMEM_PAGE as usize);

fn session(agent: &Agent<Around>) -> u32 {
    let epoch = agent.session().number;
    if agent.ram_ready() && agent.session().number == epoch { epoch } else { 0 }
}

pub fn describe(agent: &Agent<Around>, req: Request) -> Result {
    let epoch = session(agent);
    let status = [ROLES.len() as u32, XMEM_PAGE, XMEM_EVO, epoch];
    if req.code() == XMEM_DEVICE_INFO {
        return req.reply(0, status, &[]);
    }
    if req.arg()[0] != epoch {
        return req.refuse(Error::CHANGED);
    }
    if req.out_size() < ROLES.len() {
        return req.refuse(Error::TOO_BIG);
    }
    let mut map = ROLES;
    if epoch != 0 {
        for code in &mut map[FIRST..FIRST + COUNT] {
            *code |= XMEM_AVAILABLE as u8;
        }
    }
    req.reply(0, status, &map)
}

fn transfer(agent: &Agent<Around>, req: &Request, data: &mut Vec<u8>) -> Result<usize> {
    let [page, epoch, ..] = req.arg();
    if !(FIRST..FIRST + COUNT).contains(&(page as usize)) {
        return Err(Error::BAD_VALUE);
    }
    if epoch == 0 || epoch != session(agent) {
        return Err(Error::CHANGED);
    }
    let read = req.code() == XMEM_DEVICE_READ;
    let result = if read {
        if req.out_size() != PAGE || req.in_size() != 0 {
            return Err(Error::BAD_VALUE);
        }
        agent.ram_read(page as u8, epoch, data)
    } else {
        if req.in_size() != PAGE || req.out_size() != 0 {
            return Err(Error::BAD_VALUE);
        }
        data.clear();
        data.try_reserve_exact(PAGE).map_err(|_| Error::NO_MEMORY)?;
        data.resize(PAGE, 0);
        if req.fetch(0, data)? != PAGE {
            return Err(Error::BAD_VALUE);
        }
        agent.ram_write(page as u8, epoch, data)
    };
    match result as u32 {
        EVO_OK if epoch != session(agent) => Err(Error::CHANGED),
        EVO_OK if !read => Ok(0),
        EVO_OK if data.len() == PAGE => Ok(PAGE),
        EVO_E_MEMORY => Err(Error::NO_MEMORY),
        EVO_E_SESSION | EVO_E_ORDER => Err(Error::CHANGED),
        _ => Err(Error::IO),
    }
}

pub fn serve(agent: &Agent<Around>, req: Request, data: &mut Vec<u8>) -> Result {
    match transfer(agent, &req, data) {
        Ok(size) => req.reply(0, [0; 4], &data[..size]),
        Err(why) => req.refuse(why),
    }
}
