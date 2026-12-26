//! Общая часть входа и выхода для зданий и паромов. Состояние коридора
//! уже хранит приказ. Точки проходим напрямую, без поиска по занятости.

use crate::fx::{Fx, V2};
use crate::world::World;

/// Следующий индекс на входе. Обходим от предпоследней точки к нулевой
/// (progress/progress.inc/nothing.inc:199-217). Каждую сравнивают с одной
/// и той же целью, а не с последней пройденной точкой. У парома точки
/// уже мировые (base = 0), у здания это смещения от центра.
pub(crate) fn entry_index(points: &[V2], base: V2, goal: V2, before: u8) -> Option<u8> {
    let epsilon = Fx::ONE / 1000; // dmscript.global:814, gc_epsilon
    let end = points.len().saturating_sub(1).min(before as usize);
    points[..end]
        .iter()
        .rposition(|&p| (base + p - goal).len_sq() > epsilon * epsilon)
        .map(|k| k as u8)
}

/// В точке 0 показать юнита с направлением ep[0] − ep[1]. Следующий шаг
/// уже идёт к точке 1 (progress/progress.inc/nothing.inc:241-265, 308-309).
pub(crate) fn start_exit(w: &mut World, i: usize, first: V2, second: V2) {
    let u = &mut w.units[i];
    u.pos = w.map.clamp(first);
    let dir = (first - second).norm();
    if dir != V2::ZERO {
        u.facing = dir;
    }
    u.walking = true;
}

/// В ядре принято проходить коридор без срезания углов. Значение тега 1
/// (progress/progress.inc/nothing.inc:215,239) в движке не установлено.
/// Возвращаем true после точного попадания в точку.
pub(crate) fn step_to(w: &mut World, i: usize, point: V2, dt: Fx) -> bool {
    let pos = w.units[i].pos;
    let step = crate::upgrade::speed_of(w, w.units[i].owner, w.units[i].class) * dt;
    let d = point - pos;
    let dist = d.len();
    w.units[i].walking = true;
    if dist <= step || dist == Fx::ZERO {
        w.units[i].pos = point;
        return true;
    }
    let dir = d.norm();
    w.units[i].pos = w.map.clamp(pos + dir.scale(step));
    w.units[i].facing = dir;
    false
}
