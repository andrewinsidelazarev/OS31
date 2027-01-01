//! Расставить список по порядку.
//!
//! В Rust сортировка есть готовая и быстрая, но для каждого списка и каждого способа сравнивать компилятор пишет её заново — по три
//! килобайта и больше. Сортируем мы в тридцати местах, вышло бы около ста килобайтов кода, а код лежит в той же памяти, что и страница.
//! Поэтому сортировка своя: общая часть у всех одна, а на каждый список приходится несколько десятков команд.
//!
//! Одинаковые остаются в прежнем порядке.
use alloc::vec::Vec;

/// `before(a, b)` — должен ли `a` стоять раньше `b`.
pub fn sort_by<T>(list: &mut [T], before: impl Fn(&T, &T) -> bool) {
    if list.len() > 20 {
        // Сначала узнаём, кто где должен стоять, не трогая сам список: для этого хватает номеров, а с ними работает одна функция на всех.
        let order = merged(list.len(), &|one, other| before(&list[one as usize], &list[other as usize]));
        for at in 0..list.len() {
            // Кто должен стоять здесь, мог уже уехать на освободившееся место: идём по следу.
            let mut from = order[at] as usize;
            while from < at {
                from = order[from] as usize;
            }
            list.swap(at, from);
        }
        return;
    }
    // Короткий список: каждый следующий ставим на его место среди уже стоящих.
    for last in 1..list.len() {
        let mut at = last;
        while at > 0 && before(&list[last], &list[at - 1]) {
            at -= 1;
        }
        if at < last {
            // SAFETY: оба номера внутри списка, at < last. Вынутый кладётся на место сразу, и отказать между этими шагами нечему.
            unsafe {
                let from = list.as_mut_ptr();
                let item = from.add(last).read();
                core::ptr::copy(from.add(at), from.add(at + 1), last - at);
                from.add(at).write(item);
            }
        }
    }
}
pub fn sort_by_key<T, K: PartialOrd>(list: &mut [T], key: impl Fn(&T) -> K) {
    sort_by(list, |one, other| key(one) < key(other));
}
/// Слияние: пары соседей, потом четвёрки, восьмёрки… Ответ: чей номер на каком месте стоит.
#[inline(never)]
fn merged(count: usize, before: &dyn Fn(u32, u32) -> bool) -> Vec<u32> {
    let mut from: Vec<u32> = (0..count as u32).collect();
    let mut to = from.clone();
    let mut width = 1;
    while width < count {
        for start in (0..count).step_by(2 * width) {
            let (middle, end) = ((start + width).min(count), (start + 2 * width).min(count));
            // Обе половины уже по порядку: списки часто приходят почти готовыми.
            if middle == end || !before(from[middle], from[middle - 1]) {
                to[start..end].copy_from_slice(&from[start..end]);
                continue;
            }
            let (mut left, mut right) = (start, middle);
            for place in &mut to[start..end] {
                let side = if left == middle || right < end && before(from[right], from[left]) { &mut right } else { &mut left };
                *place = from[*side];
                *side += 1;
            }
        }
        core::mem::swap(&mut from, &mut to);
        width *= 2;
    }
    from
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sorts_like_the_library() {
        let mut seed = 7u32;
        for count in [0, 1, 2, 3, 19, 20, 21, 22, 64, 100, 1000] {
            for spread in [1, 5, 100_000] {
                let list: Vec<(u32, u32)> = (0..count)
                    .map(|_| {
                        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        (seed >> 8) % spread
                    })
                    .enumerate()
                    .map(|(at, value)| (value, at as u32))
                    .collect();
                let (mut ours, mut theirs) = (list.clone(), list);
                sort_by_key(&mut ours, |one| one.0);
                theirs.sort_by_key(|one| one.0);
                assert_eq!(ours, theirs, "{count} из {spread}");
            }
        }
    }
}
