//! Ввод: кадры INPUT для службы evoinput. Она просит «всё, начиная с такого-то», а если нового нет — ждёт.
use alloc::vec::Vec;
use os::{Error, Owner, Request, abi::*};

/// Последних кадров помним столько.
const COUNT: u32 = 64;
const LONGEST: usize = 63;

struct Waiter {
    request: Request,
    owner: Owner,
    from: u32,
}
pub struct Inputs {
    frames: [(u8, [u8; LONGEST]); COUNT as usize],
    /// Номер следующего кадра. Ноль занят: он значит «со следующего».
    next: u32,
    waiters: Vec<Waiter>,
}
impl Inputs {
    pub const fn new() -> Inputs {
        Inputs { frames: [(0, [0; LONGEST]); COUNT as usize], next: 1, waiters: Vec::new() }
    }
    fn push(&mut self, head: &[u8], rest: &[u8]) {
        let (size, frame) = &mut self.frames[(self.next % COUNT) as usize];
        *size = (head.len() + rest.len()) as u8;
        frame[..head.len()].copy_from_slice(head);
        frame[head.len()..][..rest.len()].copy_from_slice(rest);
        self.next = self.next.wrapping_add(1).max(1);
    }
    /// Кадр от Evo; пустой — новый сеанс: все клавиши отпущены.
    pub fn add(&mut self, data: &[u8]) {
        // Байты PS/2 длинного кадра делятся на несколько; джойстик и счётчики мыши в каждом те же, повтор им не вредит.
        let (head, codes) = data.split_at(data.len().min(4));
        if codes.is_empty() {
            self.push(head, &[]);
        }
        for part in codes.chunks(LONGEST - 4) {
            self.push(head, part);
        }
        for waiter in core::mem::take(&mut self.waiters) {
            self.give(waiter.request, waiter.from);
        }
    }
    pub fn ask(&mut self, request: Request) {
        if request.out_size() < 2 + LONGEST {
            let _ = request.refuse(Error::TOO_BIG);
            return;
        }
        let from = match request.arg()[0] {
            0 => self.next,
            from => from,
        };
        if from != self.next {
            return self.give(request, from);
        }
        self.waiters.retain(|waiter| !waiter.request.given_up());
        let owner = Owner::of(&request);
        if owner.may_take(self.waiters.iter().map(|waiter| waiter.owner), OS_CALL_LIMIT as usize) {
            self.waiters.push(Waiter { request, owner, from });
        } else {
            let _ = request.refuse(Error::FULL);
        }
    }
    pub fn forget(&mut self, client: u32) {
        self.waiters.retain(|waiter| waiter.request.client() != client);
    }
    fn give(&self, request: Request, mut from: u32) {
        let mut missed = 0;
        if self.next.wrapping_sub(from) > COUNT {
            missed = self.next.wrapping_sub(from) - COUNT;
            from = self.next - COUNT.min(self.next - 1);
        }
        let mut out = Vec::with_capacity(request.out_size().min(2048));
        while from != self.next {
            let (size, frame) = &self.frames[(from % COUNT) as usize];
            let size = usize::from(*size);
            if out.len() + 2 + size > out.capacity() {
                break;
            }
            out.extend([size as u8, 0]);
            out.extend_from_slice(&frame[..size]);
            from = from.wrapping_add(1).max(1);
        }
        let _ = request.reply(0, [from, missed, 0, 0], &out);
    }
}
