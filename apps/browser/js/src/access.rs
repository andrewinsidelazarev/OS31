//! Обращения к свойствам с памятью о прошлом поиске.
//!
//! Команда `x.name` почти всегда видит объекты одной формы. В первый раз свойство ищется по всем правилам, и рядом с командой
//! записывается: «у такой формы оно лежит там-то». Дальше достаточно сравнить форму.
use crate::{Res, Vm, code::*, objects::*, strings::*, value::*};
use core::cell::Cell;

/// Где значение лежит относительно начала объекта `holder`.
fn place_of(holder: u32, at: u32) -> u32 {
    let slots = rd(holder + 8);
    if slots != 0 && at >= slots && at < slots + 8 + rd(slots + 4) * 4 { (at - slots - 8) / 4 | OUTSIDE } else { (at - holder) / 4 }
}
#[inline(always)]
pub fn at_place(holder: u32, place: u32) -> u32 {
    let index = place & 0xFFFF;
    if place & OUTSIDE == 0 { holder + index * 4 } else { rd(holder + 8) + 8 + index * 4 }
}

impl Vm {
    /// Берёт ли `with (object)` это имя себе. Объект вправе отказаться от некоторых своих имён: так массивы прячут новые методы от
    /// старых программ.
    pub fn with_has(&mut self, object: Value, name: Value) -> Res<bool> {
        if !self.has_property(object, name)? {
            return Ok(false);
        }
        let hidden = self.get(object, self.sym.unscopables)?;
        Ok(!hidden.is_object() || {
            let hidden = self.get(hidden, name)?;
            !self.truth(hidden)
        })
    }
    /// Свойство, которое память уже знает. `None` — искать по-настоящему.
    #[inline(always)]
    pub fn known(&self, object: Value, memo: &Cell<Memo>) -> Option<Value> {
        if !object.is_object() {
            return None;
        }
        let one = memo.get();
        if one.shape != shape_of(object.0) || one.place & PAIRED != 0 {
            return None;
        }
        if one.holder == 0 && one.place & NOTHING == 0 {
            return Some(rdv(at_place(object.0, one.place)));
        }
        if one.epoch != self.epoch {
            return None;
        }
        Some(if one.place & NOTHING != 0 { Value::UNDEF } else { rdv(at_place(one.holder, one.place)) })
    }
    #[inline(never)]
    pub fn get_field(&mut self, object: Value, key: Value, memo: &Cell<Memo>) -> Res<Value> {
        // Длина массива — не обычное свойство: она хранится в самом массиве, и запоминать её место незачем.
        if object.is_class(class::ARRAY) && key == self.n(N::length) {
            return Ok(self.uint(data(object.0, 0)));
        }
        let start = if object.is_object() {
            object.0
        } else if object.is_string() {
            if key == self.n(N::length) {
                return Ok(Value::int(length(object) as i32));
            }
            self.p.string.0
        } else {
            match self.primitive_proto(object) {
                Some(proto) => proto,
                None => return self.get(object, key),
            }
        };
        #[cfg(feature = "tally")]
        {
            let one = memo.get();
            let why = if !object.is_object() {
                "primitive"
            } else if one.shape == 0 {
                "new"
            } else if one.shape != shape_of(start) {
                if has(shape_of(start), UNIQUE) { "unique start" } else { "other shape" }
            } else if one.place & PAIRED != 0 {
                "getter"
            } else if one.epoch != self.epoch {
                "epoch"
            } else {
                "?"
            };
            self.tally.event(alloc::format!("read: {why}"));
        }
        let one = memo.get();
        if one.shape == shape_of(start) && (one.holder == 0 || one.epoch == self.epoch) && one.place & NOTHING == 0 {
            // Сюда приходят функции get и свойства простых значений.
            let holder = if one.holder == 0 { start } else { one.holder };
            let value = rdv(at_place(holder, one.place));
            if one.place & PAIRED == 0 {
                return Ok(value);
            }
            let getter = rdv(value.0 + 4);
            return if getter == Value::UNDEF { Ok(getter) } else { self.call(getter, object, &[]) };
        }
        if key.is_int() {
            return self.get(object, key);
        }
        let mut at = start;
        let mut simple = !has(start, EXOTIC);
        loop {
            if class_of(at) == class::PROXY {
                return self.proxy_get(at, key, object);
            }
            if let Some(own) = self.own(at, key) {
                let paired = own.flags & ACC != 0;
                let shape = shape_of(start);
                if own.at != 0 && (at == start || simple && !has(shape, UNIQUE)) {
                    let place = place_of(at, own.at) | if paired { PAIRED } else { 0 };
                    memo.set(Memo { shape, holder: if at == start { 0 } else { at }, place, epoch: self.epoch });
                }
                if !paired {
                    return Ok(own.value);
                }
                let getter = rdv(own.value.0 + 4);
                return if getter == Value::UNDEF { Ok(getter) } else { self.call(getter, object, &[]) };
            }
            simple &= !has(at, EXOTIC);
            let proto = proto_of(at);
            if !proto.is_cell() {
                let shape = shape_of(start);
                if simple && !has(shape, UNIQUE) {
                    memo.set(Memo { shape, holder: 0, place: NOTHING, epoch: self.epoch });
                }
                return Ok(Value::UNDEF);
            }
            at = proto.0;
        }
    }
    /// Записать туда, где это свойство лежало в прошлый раз. `false` — искать по-настоящему.
    #[inline(always)]
    pub fn store_known(&mut self, object: Value, value: Value, memo: &Cell<Memo>) -> bool {
        if !object.is_object() {
            return false;
        }
        let one = memo.get();
        if one.shape != shape_of(object.0) {
            return false;
        }
        if one.place & ADDED == 0 {
            wrv(at_place(object.0, one.place), value);
            return true;
        }
        if one.epoch != self.epoch || rd(object.0) & (NOEXT | LAZY | IS_PROTO | EXOTIC) != 0 {
            return false;
        }
        if one.place & OUTSIDE != 0 {
            let slots = rd(object.0 + 8);
            if slots == 0 || one.place & 0xFFFF >= rd(slots + 4) {
                return false;
            }
        }
        wr(object.0 + 4, one.holder);
        wrv(at_place(object.0, one.place), value);
        true
    }
    #[inline(never)]
    pub fn set_field(&mut self, object: Value, key: Value, value: Value, memo: &Cell<Memo>, strict: bool) -> Res<()> {
        if object.is_object() && !has(object.0, EXOTIC) && !key.is_int() && class_of(object.0) != class::PROXY {
            let own = self.own(object.0, key);
            let shape = shape_of(object.0);
            match own {
                Some(own) if own.flags & (W | ACC) == W && own.at != 0 => {
                    wrv(own.at, value);
                    memo.set(Memo { shape, holder: 0, place: place_of(object.0, own.at), epoch: 0 });
                    return Ok(());
                }
                None => {
                    if self.set(object, key, value)? {
                        self.learn_added(object, key, shape, memo);
                        return Ok(());
                    }
                    return self.refuse(object, key, strict);
                }
                _ => {}
            }
        }
        if !self.set(object, key, value)? {
            return self.refuse(object, key, strict);
        }
        Ok(())
    }
    /// Объект только что получил новое свойство. Если это был обычный переход к следующей форме, запомнить его.
    ///
    /// Форма могла смениться и по другой причине: записью занимался сеттер из прототипа и завёл у объекта своё свойство. Его место —
    /// не место `key`.
    fn learn_added(&mut self, object: Value, key: Value, before: u32, memo: &Cell<Memo>) {
        let after = shape_of(object.0);
        if after == before || has(before, UNIQUE) || has(after, UNIQUE) || rd(after + 16) != before || has(object.0, IS_PROTO) {
            return;
        }
        let at = slot(object.0, rd(before + 12));
        if self.own(object.0, key).is_none_or(|own| own.at != at) {
            return;
        }
        memo.set(Memo { shape: before, holder: after, place: place_of(object.0, at) | ADDED, epoch: self.epoch });
    }
    #[inline(never)]
    pub fn init_field(&mut self, object: Value, key: Value, value: Value, memo: &Cell<Memo>) {
        let before = shape_of(object.0);
        self.put(object, key, value, ALL);
        self.learn_added(object, key, before, memo);
    }
    #[cold]
    pub fn refuse(&mut self, object: Value, key: Value, strict: bool) -> Res<()> {
        if !strict {
            return Ok(());
        }
        let name = self.key_text(key);
        let what = self.about(object);
        if object.is_object() && has(object.0, NOEXT) && self.own(object.0, key).is_none() {
            return Err(self.type_error(&alloc::format!("Cannot add property {name}, object is not extensible")));
        }
        if !object.is_object() {
            return Err(self.type_error(&alloc::format!("Cannot create property '{name}' on {what}")));
        }
        if self.own(object.0, key).is_none_or(|own| own.flags & ACC != 0) {
            return Err(self.type_error(&alloc::format!("Cannot set property {name} of {what} which has only a getter")));
        }
        Err(self.type_error(&alloc::format!("Cannot assign to read only property '{name}' of {what}")))
    }

    // ───────── По номеру или вычисленному имени ─────────

    #[inline(never)]
    pub fn get_elem(&mut self, object: Value, key: Value) -> Res<Value> {
        if object.is_nullish() {
            let what = if object == Value::NULL { "null" } else { "undefined" };
            let name = match self.to_key(key) {
                Ok(key) => self.key_text(key),
                Err(_) => alloc::string::String::new(),
            };
            return Err(self.type_error(&alloc::format!("Cannot read properties of {what} (reading '{name}')")));
        }
        let key = self.to_key(key)?;
        self.get(object, key)
    }
    #[inline(never)]
    pub fn set_elem(&mut self, object: Value, key: Value, value: Value, strict: bool) -> Res<()> {
        let key = self.to_key(key)?;
        if object.is_class(class::ARRAY) && key.is_int() && rd(object.0) & (NOEXT | FROZEN | SPARSE | EXOTIC) == 0 {
            // Прототип с номерами-свойствами бывает только в проверочных программах: пишем сразу.
            let index = key.as_int() as u32;
            self.store_element(object.0, index, value);
            if index >= data(object.0, 0) {
                set_data(object.0, 0, index + 1);
            }
            return Ok(());
        }
        if self.set(object, key, value)? { Ok(()) } else { self.refuse(object, key, strict) }
    }

    // ───────── Глобальные имена ─────────

    #[inline(always)]
    pub fn known_global(&self, memo: &Cell<Memo>) -> Option<Value> {
        let one = memo.get();
        if one.epoch != self.epoch {
            return None;
        }
        if one.shape == shape_of(self.global.0) {
            return Some(rdv(at_place(self.global.0, one.place)));
        }
        // Единица вместо формы — переменная из общего списка скриптов.
        (one.shape == 1).then(|| self.lexicals[one.place as usize].value)
    }
    /// Значение глобального имени; `None` — такого нет.
    #[inline(never)]
    pub fn global(&mut self, name: Value, memo: Option<&Cell<Memo>>) -> Res<Option<Value>> {
        if let Some(at) = self.lexicals.iter().position(|one| one.name == name) {
            let value = self.lexicals[at].value;
            if value == Value::HOLE {
                let name = self.key_text(name);
                return Err(self.reference_error(&alloc::format!("Cannot access '{name}' before initialization")));
            }
            if let Some(memo) = memo {
                memo.set(Memo { shape: 1, holder: 0, place: at as u32, epoch: self.epoch });
            }
            return Ok(Some(value));
        }
        let global = self.global;
        if let Some(own) = self.own(global.0, name) {
            if own.flags & ACC != 0 {
                let getter = rdv(own.value.0 + 4);
                return if getter == Value::UNDEF { Ok(Some(getter)) } else { self.call(getter, global, &[]).map(Some) };
            }
            if let (Some(memo), true) = (memo, own.at != 0) {
                memo.set(Memo { shape: shape_of(global.0), holder: 0, place: place_of(global.0, own.at), epoch: self.epoch });
            }
            return Ok(Some(own.value));
        }
        if self.has_property(global, name)? { self.get(global, name).map(Some) } else { Ok((self.hooks.named)(self, name)) }
    }
    #[inline(never)]
    pub fn set_global(&mut self, name: Value, value: Value, strict: bool) -> Res<()> {
        if let Some(at) = self.lexicals.iter().position(|one| one.name == name) {
            if self.lexicals[at].value == Value::HOLE {
                let name = self.key_text(name);
                return Err(self.reference_error(&alloc::format!("Cannot access '{name}' before initialization")));
            }
            if self.lexicals[at].fixed {
                return Err(self.type_error("Assignment to constant variable."));
            }
            self.lexicals[at].value = value;
            return Ok(());
        }
        let global = self.global;
        if strict && !self.has_property(global, name)? {
            let name = self.key_text(name);
            return Err(self.reference_error(&alloc::format!("{name} is not defined")));
        }
        if self.set(global, name, value)? { Ok(()) } else { self.refuse(global, name, strict) }
    }

    // ───────── Закрытые поля ─────────

    pub fn get_private(&mut self, object: Value, key: Value) -> Res<Value> {
        if object.is_object()
            && let Some((index, flags)) = find(shape_of(object.0), key)
        {
            let value = rdv(slot(object.0, index));
            if flags & ACC == 0 {
                return Ok(value);
            }
            let getter = rdv(value.0 + 4);
            if getter != Value::UNDEF {
                return self.call(getter, object, &[]);
            }
        }
        let name = self.key_text(key);
        Err(self.type_error(&alloc::format!("Cannot read private member {name} from an object whose class did not declare it")))
    }
    pub fn set_private(&mut self, object: Value, key: Value, value: Value) -> Res<()> {
        if object.is_object()
            && let Some((index, flags)) = find(shape_of(object.0), key)
        {
            let at = slot(object.0, index);
            if flags & (ACC | W) == W {
                wrv(at, value);
                return Ok(());
            }
            if flags & ACC != 0 && rdv(rd(at) + 8) != Value::UNDEF {
                return self.call(rdv(rd(at) + 8), object, &[value]).map(|_| ());
            }
        }
        let name = self.key_text(key);
        Err(self.type_error(&alloc::format!("Cannot write private member {name} to an object whose class did not declare it")))
    }
    /// `how`: 0 — поле, 1 — get, 2 — set, 3 — метод.
    pub fn init_private(&mut self, object: Value, key: Value, value: Value, how: u16) -> Res<()> {
        let had = find(shape_of(object.0), key).map(|(index, _)| rdv(slot(object.0, index)));
        match (how, had) {
            (1 | 2, Some(pair)) if pair.kind() == kind::PAIR => wrv(pair.0 + if how == 1 { 4 } else { 8 }, value),
            (_, Some(_)) => return Err(self.type_error("Cannot initialize the same private member twice on the same object")),
            (1, None) => {
                let pair = self.new_pair(value, Value::UNDEF);
                self.put_named(object.0, key, pair, ACC);
            }
            (2, None) => {
                let pair = self.new_pair(Value::UNDEF, value);
                self.put_named(object.0, key, pair, ACC);
            }
            _ => self.put_named(object.0, key, value, if how == 3 { 0 } else { W }),
        }
        Ok(())
    }

    // ───────── Копирование ─────────

    /// `{...source}` и остаток разбора `{a, ...rest}`: собственные видимые свойства, кроме названных.
    pub fn copy_from(&mut self, target: Value, source: Value, except: &[Value]) -> Res<()> {
        if source.is_nullish() {
            return Ok(());
        }
        let source = self.to_object(source)?;
        if class_of(source.0) != class::PROXY && !has(source.0, SPARSE | EXOTIC | LAZY) && rd(source.0 + 12) == 0 && class_of(source.0) == class::PLAIN {
            // Обычный объект: свойства — прямо по форме.
            let shape = shape_of(source.0);
            for index in 0..rd(shape + 12) {
                let props = rd(shape + 8);
                let (key, flags) = (rdv(name_at(props, index)), rd8(flags_at(props, index)));
                if key == Value::HOLE || flags & E == 0 || key.is_symbol() && has(key.0, PRIVATE) || except.contains(&key) {
                    continue;
                }
                let value = if flags & ACC == 0 { rdv(slot(source.0, index)) } else { self.get(source, key)? };
                self.put(target, key, value, ALL);
                if shape_of(source.0) != shape {
                    break; // функция get изменила сам объект: дальше по форме идти нельзя
                }
            }
            if shape_of(source.0) == shape {
                return Ok(());
            }
        }
        for key in self.own_keys(source)? {
            if except.contains(&key) {
                continue;
            }
            if let Some(own) = self.get_own(source, key)?
                && own.flags & E != 0
            {
                let value = self.get(source, key)?;
                self.put(target, key, value, ALL);
            }
        }
        Ok(())
    }
}
