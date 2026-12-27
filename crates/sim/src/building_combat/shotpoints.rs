use crate::{Fx, V2};

/// misc.script:1500–1512,5963–6003, weapon.script:1086–1114.
/// Открытый сектор от +X к +Z. Все интервалы зданий уже 180°.
/// Сравниваем точные произведения Q32.32, чтобы не округлять границы.
pub(super) fn contains([min, max]: [Fx; 2], delta: V2) -> bool {
    let cross = |a: V2, b: V2| {
        i128::from(a.x.to_bits()) * i128::from(b.y.to_bits())
            - i128::from(a.y.to_bits()) * i128::from(b.x.to_bits())
    };
    let ray = |deg: Fx| crate::rotate::rotate_y(Fx::ONE, -deg);
    cross(ray(min), delta) > 0 && cross(delta, ray(max)) > 0
}

/// weapon.script:1116–1118. Один бросок на узел, даже при одной точке.
pub(super) fn choose(mut mask: u32, random: Fx) -> usize {
    let rank = (random * i64::from(mask.count_ones())).to_num::<usize>();
    for _ in 0..rank {
        mask &= mask - 1;
    }
    mask.trailing_zeros() as usize
}
