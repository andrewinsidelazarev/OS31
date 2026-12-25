//! Список дисков сервера: Проводник спрашивает его, когда открывают `\\vdac4`.
//!
//! Это вызов процедуры по сети (DCE/RPC) к службе Windows `srvsvc`: «перечисли общие папки», «расскажи о папке»,
//! «расскажи о сервере». Вопрос пишут в «канал» — файл с именем srvsvc на особом диске IPC$ — и оттуда же читают ответ.
use crate::{info::Disk, wire::*};
use os::{
    abi::OS_TITLE,
    alloc::{string::String, vec::Vec},
};

const SRVSVC: [u8; 16] = [0xC8, 0x4F, 0x32, 0x4B, 0x70, 0x16, 0xD3, 0x01, 0x12, 0x78, 0x5A, 0x47, 0xBF, 0x6E, 0xE1, 0x88];
const NDR: [u8; 16] = [0x04, 0x5D, 0x88, 0x8A, 0xEB, 0x1C, 0xC9, 0x11, 0x9F, 0xE8, 0x08, 0x00, 0x2B, 0x10, 0x48, 0x60];
const NO_SUCH_SHARE: u32 = 2310;

#[derive(Default)]
pub struct Pipe {
    question: Vec<u8>,
    answer: Vec<u8>,
}
impl Pipe {
    pub fn write(&mut self, data: &[u8], disks: &[Disk], server: &str) -> Done {
        if self.question.len() + data.len() > 0x1_0000 {
            return Err(INVALID_PARAMETER);
        }
        self.question.extend_from_slice(data);
        // Вопрос мог прийти не целиком: его размер — в заголовке.
        while self.question.len() >= 16 {
            let size = usize::from(u16_at(&self.question, 8)?);
            if size < 16 {
                return Err(INVALID_PARAMETER);
            }
            if self.question.len() < size {
                break;
            }
            let one: Vec<u8> = self.question.drain(..size).collect();
            let reply = answer(&one, disks, server);
            self.answer.extend(reply);
        }
        Ok(())
    }
    /// Ответ, сколько поместится, и всё ли это.
    pub fn read(&mut self, room: usize) -> Done<(Vec<u8>, bool)> {
        if self.answer.is_empty() {
            return Err(PIPE_EMPTY);
        }
        let part = self.answer.drain(..room.min(self.answer.len())).collect();
        Ok((part, self.answer.is_empty()))
    }
}

/// Сообщение: заголовок и тело.
fn packet(kind: u8, call: u32, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::from([5, 0, kind, 3, 0x10, 0, 0, 0]);
    out.p16(16 + body.len() as u16);
    out.p16(0);
    out.p32(call);
    out.extend_from_slice(body);
    out
}
fn fault(call: u32, context: u16, why: u32) -> Vec<u8> {
    let mut body = Vec::new();
    body.p32(0);
    body.p16(context);
    body.p16(0);
    body.p32(why);
    body.p32(0);
    packet(3, call, &body)
}

fn answer(question: &[u8], disks: &[Disk], server: &str) -> Vec<u8> {
    let call = u32_at(question, 12).unwrap_or(0);
    let context = u16_at(question, 20).unwrap_or(0);
    match question[2] {
        11 | 14 => bind(question, call).unwrap_or_else(|_| fault(call, 0, 0x1C01_000B)),
        0 if question[3] & 3 == 3 => match procedure(u16_at(question, 22).unwrap_or(0), question.get(24..).unwrap_or(&[]), disks, server) {
            Ok(result) => {
                let mut body = Vec::new();
                body.p32(result.len() as u32);
                body.p16(context);
                body.p16(0);
                body.extend_from_slice(&result);
                packet(2, call, &body)
            }
            Err(why) => fault(call, context, why),
        },
        _ => fault(call, context, 0x1C01_000B), // вопрос из нескольких частей: наши умещаются в одну
    }
}

/// Знакомство: какую службу и какой способ записи чисел клиент хочет. Каждому предложению — свой ответ.
fn bind(question: &[u8], call: u32) -> Done<Vec<u8>> {
    let mut body = Vec::new();
    for at in [16, 18] {
        body.p16(u16_at(question, at)?.min(4280)); // размер одной части ответа и вопроса
    }
    body.p32(1);
    body.p16(13);
    body.extend_from_slice(b"\\PIPE\\srvsvc\0");
    body.align(0, 4);
    let count = question.get(24).copied().ok_or(INVALID_PARAMETER)?;
    body.extend_from_slice(&[count, 0, 0, 0]);
    let mut at = 28;
    for _ in 0..count {
        let ways = usize::from(question.get(at + 2).copied().ok_or(INVALID_PARAMETER)?);
        let right = part(question, at + 4, 16)? == SRVSVC && (0..ways).any(|way| part(question, at + 24 + 20 * way, 16) == Ok(&NDR));
        at += 24 + 20 * ways;
        if right {
            body.p32(0);
            body.extend_from_slice(&NDR);
            body.p32(2);
        } else {
            body.p16(2); // отказ
            body.p16(2); // такой способ записи не поддержан
            body.zeros(20);
        }
    }
    Ok(packet(12, call, &body))
}

/// Параметры процедуры. Числа выровнены по четыре байта, строка — три числа и буквы.
struct Args<'a>(&'a [u8], usize);
impl Args<'_> {
    fn number(&mut self) -> Result<u32, u32> {
        self.1 = self.1.next_multiple_of(4);
        self.1 += 4;
        u32_at(self.0, self.1 - 4).map_err(|_| 0x6F7) // «неверные данные»
    }
    fn string(&mut self) -> Result<String, u32> {
        let (_, _, count) = (self.number()?, self.number()?, self.number()? as usize);
        let size = count.checked_mul(2).ok_or(0x6F7u32)?;
        self.1 += size;
        let found = part(self.0, self.1 - size, size).and_then(text).map_err(|_| 0x6F7u32)?;
        Ok(found.trim_end_matches('\0').into())
    }
    /// Строка, которой может и не быть.
    fn option(&mut self) -> Result<Option<String>, u32> {
        if self.number()? == 0 { Ok(None) } else { self.string().map(Some) }
    }
}

/// Поле записи о диске: число или строка. Строки в ответе идут после всех записей.
enum Field<'a> {
    Number(u32),
    Text(&'a str),
}
struct Share<'a> {
    name: &'a str,
    remark: &'a str,
    kind: u32,
    /// Показывать ли в списке: диск ОС открывается, но обычно не показан.
    listed: bool,
}
impl<'a> Share<'a> {
    fn fields(&self, level: u32) -> Vec<Field<'a>> {
        use Field::*;
        match level {
            0 => [Text(self.name)].into(),
            1 => [Text(self.name), Number(self.kind), Text(self.remark)].into(),
            _ => [Text(self.name), Number(self.kind), Text(self.remark), Number(0), Number(u32::MAX), Number(0), Text(self.name), Text("")].into(),
        }
    }
}
fn records(out: &mut Vec<u8>, records: &[Vec<Field>]) {
    let mut mark = 0x2_0010; // указатель здесь — любое число, лишь бы не ноль
    for field in records.iter().flatten() {
        match field {
            Field::Number(number) => out.p32(*number),
            Field::Text(_) => {
                mark += 4;
                out.p32(mark);
            }
        }
    }
    for field in records.iter().flatten() {
        if let Field::Text(text) = field {
            let count = text.encode_utf16().count() as u32 + 1;
            [count, 0, count].iter().for_each(|&number| out.p32(number));
            out.text(text);
            out.p16(0);
            out.align(0, 4);
        }
    }
}

fn procedure(number: u16, args: &[u8], disks: &[Disk], server: &str) -> Result<Vec<u8>, u32> {
    let mut shares: Vec<Share> = disks.iter().map(|disk| Share { name: &disk.name, remark: &disk.label, kind: 0, listed: disk.listed }).collect();
    shares.push(Share { name: "IPC$", remark: "", kind: 0x8000_0003, listed: true });
    if !matches!(number, 15 | 16 | 21) {
        return Err(0x1C01_0002); // такой процедуры нет
    }
    let mut args = Args(args, 0);
    let mut out = Vec::new();
    args.option()?; // имя сервера: оно наше
    match number {
        15 => {
            // NetrShareEnum: перечислить
            let (level, _) = (args.number()?, args.number()?);
            if level > 2 {
                return Err(0x1C01_0002);
            }
            if args.number()? != 0 {
                args.number()?;
                args.number()?;
            }
            args.number()?;
            let resume = args.number()?;
            shares.retain(|share| share.listed);
            out.p32(level);
            out.p32(level);
            out.p32(0x2_0004);
            out.p32(shares.len() as u32);
            out.p32(0x2_0008);
            out.p32(shares.len() as u32);
            records(&mut out, &shares.iter().map(|share| share.fields(level)).collect::<Vec<_>>());
            out.p32(shares.len() as u32);
            out.p32(if resume != 0 { 0x2_000C } else { 0 });
            if resume != 0 {
                out.p32(0);
            }
            out.p32(0);
        }
        16 => {
            // NetrShareGetInfo: об одном
            let name = args.string()?;
            let level = args.number()?;
            if level > 2 {
                return Err(0x1C01_0002);
            }
            let found = shares.iter().find(|share| share.name.to_lowercase() == name.to_lowercase());
            out.p32(level);
            out.p32(if found.is_some() { 0x2_0004 } else { 0 });
            if let Some(share) = found {
                records(&mut out, &[share.fields(level)]);
            }
            out.p32(if found.is_some() { 0 } else { NO_SUCH_SHARE });
        }
        _ => {
            // 21, NetrServerGetInfo: о сервере
            let level = args.number()?;
            if level != 101 {
                return Err(0x1C01_0002);
            }
            use Field::*;
            out.p32(level);
            out.p32(0x2_0004);
            records(&mut out, &[[Number(500), Text(server), Number(10), Number(0), Number(0x9003), Text(OS_TITLE)].into()]);
            out.p32(0);
        }
    }
    Ok(out)
}
