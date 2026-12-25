//! Ответы, которые уходят не сразу: «скажи, когда в папке что-то изменится», «подожду, пока файл освободят».
//!
//! Повод ответить может дать поток другого клиента, и под замками. Поэтому готовые ответы складывают сюда, а отправляет их
//! тот же поток, закончив своё дело и отпустив замки.
use crate::{
    share::Guest,
    wire::{Done, Put},
};
use core::time::Duration;
use os::{
    Mutex,
    alloc::{sync::Arc, vec::Vec},
};

/// Чем подписывать сообщения этого клиента.
#[derive(Clone)]
pub struct Signer {
    pub key: [u8; 16],
    /// AES-CMAC вместо HMAC-SHA256.
    pub aes: bool,
}
impl Signer {
    fn sum(&self, parts: &[&[u8]]) -> [u8; 16] {
        if self.aes {
            crate::hash::cmac(&self.key, parts)
        } else {
            let long = crate::hash::hmac_sha256(&self.key, parts);
            core::array::from_fn(|i| long[i])
        }
    }
    pub fn sign(&self, message: &mut [u8]) {
        message[16] |= 8; // SMB2_FLAGS_SIGNED
        message[48..64].fill(0);
        let sum = self.sum(&[message]);
        message[48..64].copy_from_slice(&sum);
    }
    pub fn check(&self, message: &[u8]) -> bool {
        message.len() >= 64 && crate::share::same(&self.sum(&[&message[..48], &[0; 16], &message[64..]]), &message[48..64])
    }
}

/// Кому и на что ответить.
pub struct Later {
    pub guest: Arc<Guest>,
    pub command: u16,
    pub message: u64,
    /// Номер, под которым клиенту обещали ответ.
    pub id: u64,
    pub session: u64,
    pub signer: Option<Signer>,
}
static READY: Mutex<Vec<(Arc<Guest>, Vec<u8>)>> = Mutex::new(Vec::new());

impl Later {
    /// Ответ готов: уйдёт при ближайшем `deliver`. Пустое тело — сообщение об ошибке.
    pub fn answer(self, status: u32, body: &[u8]) {
        let packet = self.packet(status, body);
        READY.lock().push((self.guest, packet));
    }
    /// Отправить сейчас же: «принято, ответ будет позже».
    pub fn promise(&self) -> Done {
        let packet = self.packet(crate::wire::PENDING, &[]);
        self.guest.socket.send(&packet, SEND).map_err(crate::wire::status_of)
    }
    fn packet(&self, status: u32, body: &[u8]) -> Vec<u8> {
        let body = if body.is_empty() { &[9, 0, 0, 0, 0, 0, 0, 0, 0] } else { body };
        let mut out = Vec::with_capacity(4 + 64 + body.len());
        out.extend_from_slice(&((64 + body.len()) as u32).to_be_bytes());
        out.extend_from_slice(b"\xFESMB\x40\0\0\0");
        out.p32(status);
        out.p16(self.command);
        // Кредит на следующий вопрос отдаём вместе с обещанием, а не с самим ответом: он может прийти через час.
        out.p16(u16::from(status == crate::wire::PENDING));
        out.p32(3); // это ответ, и он отложенный
        out.p32(0);
        out.p64(self.message);
        out.p64(self.id);
        out.p64(self.session);
        out.zeros(16);
        out.extend_from_slice(body);
        if let Some(signer) = &self.signer {
            signer.sign(&mut out[4..]);
        }
        out
    }
}

pub const SEND: Duration = Duration::from_secs(60);

/// Отправить всё, что готово. Чужой клиент, который ничего не принимает, задержит нас ненадолго и лишится связи.
pub fn deliver() {
    let ready = core::mem::take(&mut *READY.lock());
    for (guest, packet) in ready {
        if guest.socket.send(&packet, Duration::from_secs(5)).is_err() {
            guest.socket.close();
        }
    }
}
