//! M4-ridge-fire §4. Сечение билинейной поверхности по пути выстрела.
//! Прямой огонь проверяется при выборе цели и при ударе, полёт — по шагам.

use crate::class::WeaponClass;
use crate::weapon::{Propagation, WEAPON_NONE, W_SHOTMUSKET};
use crate::{Fx, Map, World, V2};

/// Абсолютная высота на отрезке, в том числе на части полной дуги.
#[derive(Clone, Copy)]
pub(crate) struct Arc {
    pub start: Fx,
    pub end: Fx,
    pub apex: Fx,
}

impl Arc {
    pub fn height(self, t: Fx) -> Fx {
        self.start + (self.end - self.start) * t + self.apex * 4 * t * (Fx::ONE - t)
    }
}

/// Пересекаем только линии внутри карты. Снаружи обе крайние вершины
/// совпадают благодаря клампингу Map::height_at_vertex.
struct Axis {
    start: Fx,
    delta: Fx,
    next: i32,
    limit: i32,
    step: i32,
}

impl Axis {
    fn new(start: Fx, end: Fx, size: u32) -> Self {
        let limit = size as i32;
        let delta = end - start;
        let (next, step) = if delta > Fx::ZERO {
            ((start.floor().to_num::<i32>() + 1).max(0), 1)
        } else {
            ((start.ceil().to_num::<i32>() - 1).min(limit), -1)
        };
        Self {
            start,
            delta,
            next,
            limit,
            step,
        }
    }

    fn crossing(&self) -> Fx {
        if self.delta == Fx::ZERO || self.next < 0 || self.next > self.limit {
            return Fx::ONE;
        }
        let distance = Fx::from_num(self.next) - self.start;
        if distance.abs() >= self.delta.abs() {
            Fx::ONE
        } else {
            distance / self.delta
        }
    }
}

/// Отрицательный просвет внутри одного тайла. Концы и середина задают
/// квадратный полином. На плоском тайле дуга вогнута, достаточно концов.
fn negative_sample(map: &Map, a: V2, b: V2, arc: Arc, left: Fx, right: Fx, c: Fx) -> Option<Fx> {
    let mid = (left + right) / 2;
    let (x, z) = Map::tile_of(a + (b - a).scale(mid));
    let h = map.height_at_vertex(x, z);
    if map.height_at_vertex(x + 1, z) == h
        && map.height_at_vertex(x, z + 1) == h
        && map.height_at_vertex(x + 1, z + 1) == h
    {
        return (arc.height(right) < h).then_some(right);
    }
    let clearance = |t| arc.height(t) - map.height_at(a + (b - a).scale(t));
    let e = clearance(right);
    if e < Fx::ZERO {
        return Some(right);
    }
    let m = clearance(mid);
    if m < Fx::ZERO {
        return Some(mid);
    }
    let a2 = (e + c - m * 2) * 2;
    let a1 = e - c - a2;
    if a2 <= Fx::ZERO || a1 >= Fx::ZERO || -a1 >= a2 * 2 {
        return None;
    }
    let u = -a1 / (a2 * 2);
    let t = left + (right - left) * u;
    (clearance(t) < Fx::ZERO).then_some(t)
}

/// Доля первого контакта с землёй. Для прямого огня нужен только факт
/// перекрытия. Касание при нулевом просвете пропускаем (M4-ridge-fire §4.3).
pub(crate) fn contact(map: &Map, a: V2, b: V2, arc: Arc, locate: bool) -> Option<Fx> {
    if a == b {
        return None;
    }
    let delta = b - a;
    let clearance = |t| arc.height(t) - map.height_at(a + delta.scale(t));
    let mut x = Axis::new(a.x, b.x, map.width());
    let mut z = Axis::new(a.y, b.y, map.height());
    let mut tx = x.crossing();
    let mut tz = z.crossing();
    let mut left = Fx::ZERO;
    while left < Fx::ONE {
        let right = tx.min(tz);
        let c = clearance(left);
        if c < Fx::ZERO {
            return Some(left);
        }
        if let Some(mut high) = negative_sample(map, a, b, arc, left, right, c) {
            if !locate {
                return Some(high);
            }
            while high.to_bits() - left.to_bits() > 1 {
                let mid = (left + high) / 2;
                if clearance(mid) < Fx::ZERO {
                    high = mid;
                } else {
                    left = mid;
                }
            }
            return Some(high);
        }
        if tx == right {
            x.next += x.step;
            tx = x.crossing();
        }
        if tz == right {
            z.next += z.step;
            tz = z.crossing();
        }
        left = right;
    }
    None
}

pub(crate) fn immediate(w: &World, wp: &WeaponClass) -> bool {
    wp.weapon_type != WEAPON_NONE
        && w.weapons
            .get(wp.weapon_type as usize)
            .is_some_and(|wt| wt.propagation == Propagation::Immediate)
}

/// Высота прицеливания по объекту (+.5, unit.script:7690,8267,8531) или
/// по поверхности. Вода меняет высоту концов, препятствием остаётся грунт.
pub(crate) fn blocked(map: &Map, from: V2, start: Fx, aim: V2, point: bool) -> bool {
    let end = map.surface_height_at(aim) + if point { Fx::ZERO } else { Fx::ONE / 2 };
    contact(
        map,
        from,
        aim,
        Arc {
            start,
            end,
            apex: Fx::ZERO,
        },
        false,
    )
    .is_some()
}

pub(crate) fn unit_blocked(
    w: &World,
    i: usize,
    slot: u8,
    wp: &WeaponClass,
    aim: V2,
    point: bool,
) -> bool {
    if !immediate(w, wp) {
        return false;
    }
    let u = &w.units[i];
    let muzzle = if wp.weapon_type == W_SHOTMUSKET {
        // source.pfx:170–174, pfx/fx.tree:63–98. Смещения первого слота.
        let offset = match (slot, w.class_of(u).sid.as_str()) {
            (0, "dragoon" | "dragoonpol") => Fx::lit("0.33"),
            (
                0,
                "kingmusketeer" | "dragoon18fra" | "dragoon18net" | "dragoon18pie" | "lightcavalry"
                | "dragoon18" | "dragoon18dip" | "lightcavalrydip",
            ) => Fx::lit("0.375"),
            _ => Fx::ZERO,
        };
        Fx::lit("0.775") + offset
    } else {
        Fx::ONE / 2
    };
    blocked(
        &w.map,
        u.pos,
        w.map.surface_height_at(u.pos) + muzzle,
        aim,
        point,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(height: i32) -> Arc {
        Arc {
            start: Fx::from_num(height),
            end: Fx::from_num(height),
            apex: Fx::ZERO,
        }
    }

    #[test]
    fn diagonal_minimum_and_tangent_in_one_tile() {
        let mut map = Map::open(4, 4);
        map.set_height(1, 2, Fx::from_num(4));
        map.set_height(2, 1, Fx::from_num(4));
        let a = V2::from_int(1, 1);
        let b = V2::from_int(2, 2);
        for (a, b) in [(a, b), (b, a)] {
            let t = contact(&map, a, b, level(1), true).unwrap();
            assert!(t > Fx::ZERO && t < Fx::ONE / 2);
            assert!(contact(&map, a, b, level(2), true).is_none());
            assert!(contact(&map, a, b, level(1), false).is_some());
        }
        assert!(contact(&map, a, a, level(0), true).is_none());
        let near = a + V2::new(Fx::ONE / 16, Fx::ONE / 16);
        assert!(contact(&map, a, near, level(1), true).is_none());
    }

    #[test]
    fn corner_crossing_and_clamped_edges() {
        let mut map = Map::open(4, 4);
        map.set_height(2, 2, Fx::from_num(3));
        let a = V2::from_int(0, 0);
        let b = V2::from_int(4, 4);
        assert!(contact(&map, a, b, level(1), true).is_some());
        assert!(contact(&map, b, a, level(1), true).is_some());
        assert!(contact(&map, a, b, level(3), true).is_none());
        map.set_height(0, 2, Fx::from_num(3));
        let edge = V2::from_int(-1, 4);
        assert!(contact(&map, V2::from_int(-1, 0), edge, level(1), true).is_some());
        assert!(contact(&map, edge, b, level(0), true).is_none());
    }

    #[test]
    fn slope_between_endpoints_and_narrow_peak() {
        let mut map = Map::open(16, 16);
        for x in 0..=16 {
            map.set_height(x, 5, Fx::from_num(x) / 4);
        }
        let a = V2::from_int(2, 5);
        let b = V2::from_int(14, 5);
        for (a, b) in [(a, b), (b, a)] {
            assert!(!blocked(
                &map,
                a,
                map.height_at(a) + Fx::lit("0.775"),
                b,
                true
            ));
            assert!(!blocked(
                &map,
                a,
                map.height_at(a) + Fx::lit("0.775"),
                b,
                false
            ));
        }
        map.set_height(8, 5, Fx::from_num(3));
        assert!(blocked(
            &map,
            a,
            map.height_at(a) + Fx::lit("0.775"),
            b,
            false
        ));
        map.set_height(2, 5, Fx::from_num(9));
        for x in 3..8 {
            map.set_height(x, 5, Fx::ZERO);
        }
        assert!(!blocked(
            &map,
            a,
            map.height_at(a) + Fx::lit("0.775"),
            b,
            false
        ));
    }
}
