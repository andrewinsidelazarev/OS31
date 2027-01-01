//! Преобразования: сдвиг, поворот, масштаб — одной таблицей из шести чисел.
use super::{
    props::{Prop, p},
    value::{COMMA, Unit, Val},
    word::w,
};
use crate::float::{cos, sin};

/// Точка (x, y) переходит в (a·x + c·y + e, b·x + d·y + f).
pub type Matrix = [f32; 6];
pub const SAME: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// Сначала `inner`, потом `outer`.
pub fn join(outer: &Matrix, inner: &Matrix) -> Matrix {
    [
        outer[0] * inner[0] + outer[2] * inner[1],
        outer[1] * inner[0] + outer[3] * inner[1],
        outer[0] * inner[2] + outer[2] * inner[3],
        outer[1] * inner[2] + outer[3] * inner[3],
        outer[0] * inner[4] + outer[2] * inner[5] + outer[4],
        outer[1] * inner[4] + outer[3] * inner[5] + outer[5],
    ]
}
pub fn apply(m: &Matrix, x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}
/// Обратное преобразование; у сплющенного в линию его нет.
pub fn back(m: &Matrix) -> Option<Matrix> {
    let size = m[0] * m[3] - m[1] * m[2];
    if size.abs() < 1e-9 {
        return None;
    }
    let (a, b, c, d) = (m[3] / size, -m[1] / size, -m[2] / size, m[0] / size);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}
/// Отдельные свойства `translate`, `rotate`, `scale` и общее `transform`.
pub fn of(prop: Prop, val: &Val, width: f32, height: f32) -> Matrix {
    let parts = val.parts();
    let size = |at: usize, base: f32| parts.get(at).and_then(|part| part.length(base)).unwrap_or(0.0);
    let number = |at: usize| parts.get(at).map(|part| if let Val::Dim(number, Unit::Percent) = part { number / 100.0 } else { part.number().unwrap_or(1.0) });
    match prop {
        p::translate => [1.0, 0.0, 0.0, 1.0, size(0, width), size(1, height)],
        p::scale => {
            let across = number(0).unwrap_or(1.0);
            [across, 0.0, 0.0, number(1).unwrap_or(across), 0.0, 0.0]
        }
        p::rotate => {
            let angle = parts.iter().find_map(|part| if let Val::Dim(number, Unit::Deg) = part { Some(number.to_radians()) } else { None }).unwrap_or(0.0);
            [cos(angle), sin(angle), -sin(angle), cos(angle), 0.0, 0.0]
        }
        _ => matrix(val, width, height),
    }
}
/// `translate(-50%, 0) rotate(45deg)`: проценты считаются от размеров самого элемента.
pub fn matrix(val: &Val, width: f32, height: f32) -> Matrix {
    let mut result = SAME;
    for part in val.parts() {
        let Val::Func(func) = part else { continue };
        let mut args = func.args.iter().filter(|arg| **arg != COMMA);
        let mut raw = [0.0f32; 6];
        let mut count = 0;
        for (place, arg) in raw.iter_mut().zip(&mut args) {
            let base = if count == 0 && func.name != w::translate_y { width } else { height };
            *place = match arg {
                Val::Dim(number, Unit::Deg) => number.to_radians(),
                Val::Dim(number, Unit::Percent) if matches!(func.name, w::scale | w::scale_x | w::scale_y) => number / 100.0,
                arg => arg.length(base).unwrap_or(0.0),
            };
            count += 1;
        }
        let [x, y, ..] = raw;
        let turn = |angle: f32| [cos(angle), sin(angle), -sin(angle), cos(angle), 0.0, 0.0];
        let slope = |angle: f32| sin(angle) / cos(angle);
        let one = match func.name {
            w::translate | w::translate_3d => [1.0, 0.0, 0.0, 1.0, x, y],
            w::translate_x => [1.0, 0.0, 0.0, 1.0, x, 0.0],
            w::translate_y => [1.0, 0.0, 0.0, 1.0, 0.0, x],
            w::scale | w::scale_3d => [x, 0.0, 0.0, if count > 1 { y } else { x }, 0.0, 0.0],
            w::scale_x => [x, 0.0, 0.0, 1.0, 0.0, 0.0],
            w::scale_y => [1.0, 0.0, 0.0, x, 0.0, 0.0],
            w::rotate | w::rotate_z => {
                let spin = turn(x);
                if count == 3 {
                    // В SVG поворот бывает вокруг точки: `rotate(45 10 10)`.
                    let (cx, cy) = (raw[1], raw[2]);
                    join(&join(&[1.0, 0.0, 0.0, 1.0, cx, cy], &spin), &[1.0, 0.0, 0.0, 1.0, -cx, -cy])
                } else {
                    spin
                }
            }
            w::skew => [1.0, slope(y), slope(x), 1.0, 0.0, 0.0],
            w::skew_x => [1.0, 0.0, slope(x), 1.0, 0.0, 0.0],
            w::skew_y => [1.0, slope(x), 0.0, 1.0, 0.0, 0.0],
            w::matrix => raw,
            _ => SAME,
        };
        result = join(&result, &one);
    }
    result
}
