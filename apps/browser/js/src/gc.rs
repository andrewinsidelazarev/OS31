//! Уборка мусора: пометить всё, до чего можно дойти, остальное вернуть.
//!
//! Начала пути — «корни»: регистры, области видимости работающих функций, постоянные скомпилированных функций, встроенные объекты.
//! Ещё один корень — стек процессора. Встроенные функции на Rust держат значения в своих переменных и никому о них не докладывают,
//! поэтому стек просматривается целиком: всё, что похоже на адрес ячейки, считается ссылкой на неё.
use crate::{Vm, code::Memo, value::*};

/// Адрес где-то на вершине стека процессора.
#[inline(never)]
pub fn here() -> usize {
    let mark = 0u32;
    core::hint::black_box(&mark) as *const u32 as usize
}

impl Vm {
    #[inline(always)]
    pub fn mark(&mut self, value: Value) {
        if value.is_cell() && value.0 != 0 {
            self.heap.mark(value.0);
        }
    }
    /// Перепись живого: вид ячеек, сколько их и сколько байтов. Для отчётов.
    pub fn census(&mut self) -> alloc::vec::Vec<(&'static str, u32, u32)> {
        let _ = self.collect();
        const KINDS: [&str; 15] = ["free", "string", "rope", "symbol", "double", "bigint", "object", "slots", "elems", "shape", "props", "scope", "pair", "raw", "elems"];
        const CLASSES: [&str; 22] = [
            "{}", "array", "function", "native", "bound", "error", "wrapper", "date", "regexp", "map", "set", "weakmap", "weakref", "iterator", "generator", "promise", "proxy", "buffer", "typed", "view",
            "arguments", "host",
        ];
        let mut sums = alloc::collections::BTreeMap::<&'static str, (u32, u32)>::new();
        self.heap.each_live(&mut |cell, size| {
            let head = rd(cell);
            let name = match head as u8 {
                kind::OBJECT => CLASSES.get((head >> 16 & 0xFF) as usize).copied().unwrap_or("object"),
                kind::STRING if head & ATOM != 0 => "name",
                other => KINDS[other as usize],
            };
            let sum = sums.entry(name).or_default();
            *sum = (sum.0 + 1, sum.1 + size);
        });
        let mut list: alloc::vec::Vec<_> = sums.into_iter().map(|(name, (count, bytes))| (name, count, bytes)).collect();
        list.sort_by_key(|one| core::cmp::Reverse(one.2));
        list
    }
    /// Сколько байтов занято впустую: место про запас в списках элементов, значений и имён, таблицы поиска и пустые места в ячейках.
    pub fn spare_room(&mut self) -> alloc::vec::Vec<(&'static str, u32, u32)> {
        let _ = self.collect();
        let (mut elems, mut slots, mut props, mut tables, mut inside, mut tail) = ((0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0));
        self.heap.each_live(&mut |cell, size| {
            let head = rd(cell);
            let used = match head as u8 {
                kind::OBJECT => {
                    let shape = rd(cell + 4);
                    let (count, base, within) = (rd(shape + 12), rd(shape) >> 16 & 0xFF, rd(shape) >> 24);
                    inside = (inside.0 + 1, inside.1 + within.saturating_sub(count) * 4);
                    if rd(cell + 8) != 0 {
                        slots = (slots.0 + 1, slots.1 + (rd(rd(cell + 8) + 4) + within).saturating_sub(count) * 4);
                    }
                    (base + within) * 4
                }
                kind::DENSE => {
                    let bytes = 8 + rd(cell + 4) * 4;
                    elems = (elems.0 + 1, elems.1 + size.saturating_sub(bytes));
                    size
                }
                kind::ELEMS => {
                    elems = (elems.0 + 1, elems.1 + (rd(cell + 4) - rd(cell + 8)) * 4);
                    12 + rd(cell + 4) * 4
                }
                kind::SLOTS => 8 + rd(cell + 4) * 4,
                kind::PROPS => {
                    props = (props.0 + 1, props.1 + (rd(cell + 4) - rd(cell + 8)) * 5);
                    tables = (tables.0 + (rd(cell + 12) != 0) as u32, tables.1 + rd(cell + 12) * if rd(cell + 4) < 256 { 1 } else { 4 });
                    16 + rd(cell + 4) * 5 + rd(cell + 12) * if rd(cell + 4) < 256 { 1 } else { 4 }
                }
                _ => size,
            };
            tail = (tail.0 + 1, tail.1 + size.saturating_sub(used));
        });
        alloc::vec![
            ("elems", elems.0, elems.1),
            ("slots", slots.0, slots.1),
            ("inside", inside.0, inside.1),
            ("props", props.0, props.1),
            ("tables", tables.0, tables.1),
            ("tails", tail.0, tail.1),
        ]
    }
    /// Из чего состоят объекты и массивы: имена свойств или вид первых элементов — и сколько таких. Для отчётов.
    pub fn portraits(&mut self) -> alloc::vec::Vec<(alloc::string::String, u32, u32)> {
        use alloc::{format, string::String, vec::Vec};
        let _ = self.collect();
        let mut sums = alloc::collections::BTreeMap::<String, (u32, u32)>::new();
        let mut all = Vec::new();
        self.heap.each_live(&mut |cell, _| all.push(cell));
        let kind = |value: Value| match value {
            value if value.is_int() => "int",
            Value::UNDEF => "undef",
            Value::NULL => "null",
            Value::HOLE => "hole",
            value if value.is_bool() => "bool",
            value => match kind_of(value.0) {
                kind::STRING | kind::ROPE => "str",
                kind::OBJECT => match class_of(value.0) {
                    class::ARRAY => "arr",
                    class::PLAIN => "obj",
                    class::FUNCTION => "fn",
                    class::HOST => "host",
                    _ => "other",
                },
                _ => "cell",
            },
        };
        for cell in all {
            if kind_of(cell) != kind::OBJECT {
                continue;
            }
            let shape = rd(cell + 4);
            let (props, count) = (rd(shape + 8), rd(shape + 12));
            let (elements, slots) = (rd(cell + 12), rd(cell + 8));
            let size = |cell: u32| if cell == 0 { 0 } else { self.heap.cell_bytes(cell) };
            let bytes = 16 + size(elements) + size(slots);
            let name = match class_of(cell) {
                class::ARRAY => {
                    let length = data(cell, 0);
                    let have = if elements == 0 { 0 } else { rd(elements + 4) };
                    let first: Vec<_> = (0..have.min(4)).map(|index| kind(rdv(elements + 8 + index * 4))).collect();
                    format!("[{}] {}", if length < 8 { format!("{length}") } else { format!("{}+", length.next_power_of_two() / 2) }, first.join(","))
                }
                class::PLAIN => (0..count.min(7)).map(|index| rdv(props + 16 + index * 4)).filter(|key| key.is_cell()).map(|key| self.key_text(key)).collect::<Vec<_>>().join(","),
                _ => continue,
            };
            let sum = sums.entry(name).or_default();
            *sum = (sum.0 + 1, sum.1 + bytes);
        }
        let mut list: Vec<_> = sums.into_iter().map(|(name, (count, bytes))| (name, count, bytes)).collect();
        list.sort_by_key(|one| core::cmp::Reverse(one.2));
        list
    }
    /// Место, где можно убирать мусор. Ответ `Err` — памяти нет и после уборки.
    #[inline(never)]
    pub fn collect(&mut self) -> crate::Res<()> {
        self.heap.begin();
        self.roots();
        (self.hooks.trace)(self);
        loop {
            self.trace();
            if !(self.hooks.mates)(self) {
                break;
            }
        }
        self.forget();
        let room = (self.hooks.room)();
        self.heap.finish(room < 2 * crate::TIGHT);
        // Не ждём отказа следующей большой строки. Неактивные функции можно
        // перевести заново, пока их исходный текст ещё есть у компилятора.
        if room < 4 * crate::LAST {
            self.drop_code(1);
            self.pack_scripts(0);
        }
        // Чем меньше осталось до предела, тем чаще уборка: лучше потратить время, чем не поместиться. Начинать экономить нужно заранее:
        // место, которое куча уже заняла, редко удаётся вернуть. А вот свободные ячейки внутри взятых страниц ничего не стоят: пока
        // новое ложится в них, куча не растёт. Все они не подойдут — размеры разные, — поэтому считаем половину.
        let holes = self.heap.held().saturating_sub(self.heap.live) / 2;
        let left = (self.heap.limit.saturating_sub(self.heap.live) / 2).min(room / 8 + holes).max(256 << 10);
        self.quota = if self.eager > 0 { self.eager } else { (self.heap.live / 5).clamp(640 << 10, 1536 << 10).min(left) };
        let ready = self.heap.refill();
        if !ready || self.is_short() {
            // Последняя мера: выбросить то, что можно сделать заново, — потеряем время, но не страницу.
            // Перевод функций, которые звали только что, — в самую последнюю очередь: он нужен сразу же снова.
            (self.hooks.save)(self);
            self.drop_code(1);
            if self.is_short() {
                self.drop_code(0);
            }
        }
        if self.is_short() || !self.heap.refill() {
            self.over = true;
            return Err(crate::STOP);
        }
        Ok(())
    }
    /// Не поместится ли ещё такая ячейка? Тогда программу страницы останавливаем — на ближайшей проверке в `pause`. Спрашивать нужно перед
    /// каждой ячейкой, которая растёт вместе с данными: таблицей свойств, списком `Map`, длинным массивом или строкой.
    pub fn crowded(&mut self, bytes: usize) -> bool {
        if self.heap.room(bytes) {
            return false;
        }
        // Мусор мог ещё не убираться, а прямо здесь убирать нельзя: функция движка держит в руках значения, о которых уборка не знает.
        // Берём из остатка, который бережём на последний случай, и просим уборку на ближайшей проверке.
        if self.heap.squeeze(bytes) {
            self.heap.full = true;
            return false;
        }
        (self.over, self.heap.full) = (true, true);
        true
    }
    /// Приготовить место под большой кусок: если его нет, сначала убрать мусор. `false` — не помогло.
    ///
    /// Звать только там, где на руках нет ячеек, о которых движок не знает: аргументы вызова и `temps` он видит, остальное уборка заберёт.
    pub fn make_room(&mut self, bytes: usize) -> bool {
        self.heap.room(bytes) || self.save_memory().is_ok() && self.heap.room(bytes)
    }
    /// Освободить всё, что можно: убрать мусор и выбросить то, что делается заново.
    pub fn save_memory(&mut self) -> crate::Res<()> {
        (self.hooks.save)(self);
        self.drop_code(1);
        self.collect()
    }
    /// Перед распаковкой первой группы картинок при тесной памяти. Код функций
    /// можно перевести снова. Сохраняем работающие функции, обработчики и их данные.
    pub fn trim_for_pictures(&mut self) {
        self.drop_code(0);
        self.pack_scripts(0);
        let _ = self.collect();
    }
    /// Забыть перевод функций, которых не звали последние `idle` проверок (см. `rest`), кроме тех, что сейчас работают: понадобятся —
    /// переведутся снова.
    fn drop_code(&mut self, idle: u8) {
        let mut busy: alloc::vec::Vec<_> = self.frames.iter().map(|frame| frame.code).collect();
        crate::order::sort_by(&mut busy, |one, other| one < other);
        for info in self.functions.iter_mut() {
            let Some(code) = &info.code else { continue };
            let place: *const crate::code::Code = &**code;
            if info.idle >= idle && !code.keep && busy.binary_search(&place).is_err() {
                self.code_bytes -= code.bytes();
                info.code = None;
            }
        }
        self.shelf.clear();
    }
    /// Сколько ещё могут занять данные скриптов: свободное внутри кучи и то, что даст система.
    fn room(&self) -> usize {
        (self.hooks.room)() + self.heap.held().saturating_sub(self.heap.used())
    }
    /// Память кончается. Элементам страницы и картинкам пустое место внутри кучи не поможет, поэтому считаем и снаружи.
    pub fn is_short(&self) -> bool {
        self.heap.live > self.heap.limit || (self.hooks.room)() < crate::LAST || self.room() < 2 * crate::LAST
    }
    fn roots(&mut self) {
        // Регистры процессора тоже могут хранить адреса: сложим их на стек.
        let mut saved = [0usize; 32];
        spill(&mut saved);
        let from = core::hint::black_box(&saved) as *const _ as usize & !3;
        let mut at = from.min(here() & !3);
        while at < self.bottom {
            // SAFETY: это наш собственный стек, от вершины до места, где движок был создан.
            let word = unsafe { (at as *const u32).read_volatile() };
            if let Some(cell) = self.heap.owner(word) {
                self.heap.mark(cell);
            }
            at += 4;
        }
        for index in 0..self.top as usize {
            // В регистре мог остаться адрес того, чего уже нет: поэтому тоже через owner.
            if let Some(cell) = self.heap.owner(self.regs[index].0) {
                self.heap.mark(cell);
            }
        }
        let vm = self as *mut Vm;
        // SAFETY: пометка не меняет ни одного из этих списков.
        let me = unsafe { &*vm };
        for value in me.names.iter().chain(&me.letters).chain(&me.temps).chain(me.p.all()).chain(me.sym.all()) {
            self.mark(*value);
        }
        self.mark(me.empty);
        self.mark(me.global);
        self.mark(Value(me.array_shape));
        self.mark(Value(me.function_shape));
        for frame in &me.frames {
            for value in [frame.scope, frame.new_target, frame.extras, frame.generator] {
                self.mark(value);
            }
        }
        for one in &me.lexicals {
            self.mark(one.name);
            self.mark(one.value);
        }
        for (meta, _) in &me.own_metas {
            self.mark(meta.name);
        }
        for info in me.functions.iter() {
            if let Some(code) = &info.code {
                code.values().iter().for_each(|value| self.mark(*value));
            }
        }
        for info in &me.scripts {
            info.script.free.iter().for_each(|name| self.mark(*name));
            info.script.names().for_each(|name| self.mark(name));
        }
        for module in &me.modules {
            module.each_value(&mut |value| self.mark(value));
        }
        for env in me.envs.iter() {
            env.names.iter().for_each(|entry| self.mark(entry.0));
        }
        for job in &me.jobs {
            job.with.iter().for_each(|value| self.mark(*value));
        }
        for (source, flags) in me.regex_ids.keys() {
            self.mark(Value(*source));
            self.mark(Value(*flags));
        }
        for (key, symbol) in &me.registry {
            self.mark(*key);
            self.mark(*symbol);
        }
    }
    /// Пройти по всем ссылкам помеченных ячеек.
    pub fn trace(&mut self) {
        while let Some(cell) = self.heap.stack.pop() {
            let head = rd(cell);
            let span = |vm: &mut Vm, from: u32, count: u32| (0..count).for_each(|index| vm.mark(rdv(from + index * 4)));
            match head as u8 {
                kind::ROPE => span(self, cell + 8, 2),
                kind::SYMBOL => self.mark(rdv(cell + 4)),
                kind::OBJECT => {
                    let shape = rd(cell + 4);
                    span(self, cell + 4, 3);
                    let class = (head >> 16) as u8;
                    // У функции без `super` слов меньше, чем положено её виду.
                    let mut mask = CLASS_WORDS[class as usize].1 as u32 & ((1 << ((rd(shape) >> 16 & 0xFF) - 4)) - 1);
                    while mask != 0 {
                        self.mark(Value(data(cell, mask.trailing_zeros())));
                        mask &= mask - 1;
                    }
                    if class == class::WEAKREF {
                        self.weakrefs.push(cell);
                    }
                    let layout = rd(shape);
                    span(self, cell + (layout >> 16 & 0xFF) * 4, layout >> 24);
                }
                kind::SLOTS | kind::DENSE => span(self, cell + 8, rd(cell + 4)),
                kind::ELEMS => span(self, cell + 12, rd(cell + 8)),
                kind::SHAPE => {
                    self.mark(rdv(cell + 4));
                    self.mark(rdv(cell + 8));
                    self.mark(rdv(cell + 16));
                }
                kind::PROPS => (0..rd(cell + 8)).for_each(|index| self.mark(rdv(cell + 16 + index * 4))),
                kind::SCOPE => span(self, cell + 4, (head >> 16) + 1),
                kind::PAIR => span(self, cell + 4, 2),
                _ => {}
            }
        }
    }
    /// Пометка закончена. Те, кто помнил адреса, но не держал их, должны забыть умерших.
    fn forget(&mut self) {
        for cell in core::mem::take(&mut self.weakrefs) {
            let target = data(cell, 0);
            if target != 0 && !self.heap.marked(target) {
                set_data(cell, 0, 0);
            }
        }
        self.atoms.purge(&self.heap);
        self.moves.purge(&self.heap);
        self.plain = [0; 16];
        for info in self.functions.iter() {
            let Some(code) = &info.code else { continue };
            for memo in code.memos().iter() {
                let one = memo.get();
                if one.shape > 1 && (!self.heap.marked(one.shape) || one.holder != 0 && !self.heap.marked(one.holder)) {
                    memo.set(Memo::default());
                }
            }
        }
    }
}
/// Записать в память регистры, которые функция обязана сохранять: в них компилятор держит переменные тех, кто нас позвал.
#[cfg(target_arch = "x86_64")]
#[inline(never)]
fn spill(to: &mut [usize; 32]) {
    unsafe {
        core::arch::asm!(
            "mov [{0}], rbx", "mov [{0} + 8], rbp", "mov [{0} + 16], r12", "mov [{0} + 24], r13", "mov [{0} + 32], r14", "mov [{0} + 40], r15",
            "mov [{0} + 48], rsi", "mov [{0} + 56], rdi",
            "movups [{0} + 64], xmm6", "movups [{0} + 80], xmm7", "movups [{0} + 96], xmm8", "movups [{0} + 112], xmm9",
            "movups [{0} + 128], xmm10", "movups [{0} + 144], xmm11", "movups [{0} + 160], xmm12", "movups [{0} + 176], xmm13",
            "movups [{0} + 192], xmm14", "movups [{0} + 208], xmm15",
            in(reg) to.as_mut_ptr(), options(nostack));
    }
}
#[cfg(target_arch = "riscv32")]
#[inline(never)]
fn spill(to: &mut [usize; 32]) {
    unsafe {
        core::arch::asm!(
            "sw s0, 0({0})", "sw s1, 4({0})", "sw s2, 8({0})", "sw s3, 12({0})", "sw s4, 16({0})", "sw s5, 20({0})",
            "sw s6, 24({0})", "sw s7, 28({0})", "sw s8, 32({0})", "sw s9, 36({0})", "sw s10, 40({0})", "sw s11, 44({0})",
            in(reg) to.as_mut_ptr(), options(nostack));
    }
}
