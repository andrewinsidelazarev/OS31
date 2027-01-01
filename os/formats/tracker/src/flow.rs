//! Переходы по песне: повтор строк, прыжок на другое место порядка, выход из узора. Сам переход случается после строки, а здесь его
//! готовят. Тем же кодом песню обходит `scan.rs`: иначе он посчитал бы её длину не так, как она играет.
use crate::{
    player::Flow,
    song::{Module, flow, quirk},
};

impl Flow {
    /// Повтор строк. Ноль — здесь начало повтора, иначе — вернуться к началу столько раз.
    pub fn repeat(&mut self, song: &Module, track: usize, row: usize, times: i32) {
        let Some((own_start, own_count)) = self.loops.get_mut(track) else { return };
        let start = if song.flows(flow::ONE_TARGET) { &mut self.start } else { own_start };
        let count = if song.flows(flow::ONE_COUNT) { &mut self.count } else { own_count };
        if times == 0 {
            *start = Some(row);
            if song.has(quirk::FAST_BUGS) {
                self.to_row = row; // ошибка Fasttracker 2: следующий узор начнётся с этой же строки
            }
            return;
        }
        let from = *start.get_or_insert(0);
        if *count == 0 {
            *count = times;
            self.running += 1;
        } else {
            *count -= 1;
            if *count == 0 {
                self.running -= 1;
                if song.flows(flow::END_ADVANCES) {
                    *start = Some(row + 1);
                }
                return;
            }
        }
        self.loop_to = Some(from);
        if self.break_row && song.flows(if self.jump.is_some() { flow::LOOP_UNDOES_JUMP } else { flow::LOOP_UNDOES_BREAK }) {
            (self.break_row, self.jump) = (false, None);
        }
    }
    /// Прыгнуть на это место порядка.
    pub fn jump_to(&mut self, song: &Module, order: usize) {
        if song.flows(flow::LOOP_STOPS_JUMP) && self.loop_to.is_some() {
            return;
        }
        (self.break_row, self.jump) = (true, Some(order));
        if !song.flows(flow::JUMP_KEEPS_ROW) {
            self.to_row = 0;
        }
    }
    /// Уйти из узора: следующий начать с этой строки.
    pub fn leave(&mut self, song: &Module, row: usize) {
        if song.flows(flow::LOOP_STOPS_BREAK) && self.loop_to.is_some() {
            return;
        }
        (self.break_row, self.to_row) = (true, row);
    }
}
