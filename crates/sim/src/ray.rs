//! Препятствие на линии огня — `_misc_IsBuildingInRay`
//! (`data/scripts/lib/misc.script:2241-2380`).
//!
//! Оригинал шагает по скан-сетке вдоль луча (`:2308-2377`), у каждой пройденной
//! ячейки проверяет соседей 3×3 и для каждого объекта ячейки делает
//! ТРЁХМЕРНЫЙ raycast по AABB меша (`GetGameObjectRayCastAABBByHandle`,
//! `:2352`, либо `…CustAABB…` при `aabb.buse`, `:2345`). Блокирует не всякий
//! объект, а тот, что прошёл четыре гейта подряд:
//!
//! * это не сам стрелок — `goHnd<>ignoreHnd` (`:2328`);
//! * это ЗДАНИЕ или объект среды с `media = water` (`:2337`);
//! * это НЕ враг: `(enemyplmask and myplmask) = 0` (`:2339`) — то есть свои,
//!   союзники и нейтралы мешают, а враг НЕ мешает;
//! * это НЕ стена: `not gObjProp[cid, id].bwall` (`:2341`).
//!
//! Что перенесено иначе (долг назван в `docs/design/nk84-building-attack-point.md`
//! §4):
//!
//! 1. **Тест плоский, а не трёхмерный.** Высот у наших зданий нет вовсе, а луч
//!    оригинала идёт на `y+0.5` над землёй с обоих концов (`unit.script:8531`)
//!    — на такой высоте любое здание своим AABB перекрыто. Плоский тест
//!    «отрезок × прямоугольник» даёт тот же ответ везде, кроме перестрелки
//!    через обрыв.
//! 2. **Прямоугольник — габарит ФУТПРИНТА, а не меша.** Меш шире коллизии
//!    (свесы крыш), поэтому наш прямоугольник чуть у́же оригинального.
//! 3. **Шага по сетке нет: перебираются все живые здания.** Ответ функции —
//!    только «мешает / не мешает» (хэндл читает лишь лог-сообщение,
//!    `unit.script:8536-8552`), а геометрический тест точнее шага, который
//!    у оригинала может проскочить угол дальнего прямоугольника.
//! 4. **Материального гейта ячейки (`mmask`, `:2307`) нет.** Это не гейт
//!    ОБЪЕКТА, а пред-фильтр ЯЧЕЙКИ скан-сетки: маска ячейки — ИЛИ материалов
//!    всех её объектов, поэтому здание любого материала блокирует, стоит
//!    рядом оказаться дереву. Переносить его как гейт объекта было бы
//!    ошибкой.
//! 5. Объектов среды `media = water` (`:2337`) у нас нет ни одного.

use crate::building::{BuildingClass, BuildingId};
use crate::fx::{Fx, V2};
use crate::world::World;

/// Габарит футпринта здания в мировых координатах: `(min, max)`.
///
/// Полуклетка `k` занимает `[k/2, k/2 + 1/2]` (`map::consts::half_cell_center`
/// даёт её центр `k/2 + 1/4`).
pub(crate) fn footprint_aabb(bc: &BuildingClass, anchor: (i32, i32)) -> (V2, V2) {
    let half = Fx::ONE / 2;
    let mut min = (i32::MAX, i32::MAX);
    let mut max = (i32::MIN, i32::MIN);
    for (cx, cz) in bc.footprint.cells_at(anchor) {
        min = (min.0.min(cx), min.1.min(cz));
        max = (max.0.max(cx), max.1.max(cz));
    }
    (
        V2::new(Fx::from_num(min.0) * half, Fx::from_num(min.1) * half),
        V2::new(
            Fx::from_num(max.0 + 1) * half,
            Fx::from_num(max.1 + 1) * half,
        ),
    )
}

/// Пересекает ли отрезок `from → to` прямоугольник `[min, max]`.
///
/// Разделяющая ось без единого деления (важно для Q32.32): всё домножено на 2,
/// поэтому `m2` — удвоенный вектор от центра прямоугольника к центру отрезка,
/// `e2` — удвоенная полудлина сторон, а `d` — полный вектор отрезка. Три оси:
/// X, Y и нормаль к отрезку.
fn segment_hits_box(from: V2, to: V2, min: V2, max: V2) -> bool {
    let d = to - from;
    let m2 = V2::new(from.x + to.x - min.x - max.x, from.y + to.y - min.y - max.y);
    let e2 = V2::new(max.x - min.x, max.y - min.y);
    let (adx, ady) = (d.x.abs(), d.y.abs());
    if m2.x.abs() > e2.x + adx || m2.y.abs() > e2.y + ady {
        return false;
    }
    (m2.x * d.y - m2.y * d.x).abs() <= e2.x * ady + e2.y * adx
}

/// Параметр `t ∈ [0, 1]` ВХОДА трёхмерного отрезка `from → to` в короб
/// `[min, max]` (метод «плит»: пересечение интервалов по каждой оси).
/// `Some(0)` — начало отрезка уже внутри; `None` — отрезок короба не
/// задевает. Нужен «пробою» снаряда ([`crate::impact`]): точка входа — наш
/// аналог `OctreeRayCastIntersect` (`projectile.inc/nothing.inc:56`).
///
/// Оси в порядке `[x, z, высота]`: первые две — плоскость мира (у нас это
/// `V2.x`/`V2.y`), третья — высота над землёй.
///
/// Деления Q32.32 здесь безопасны: `d` — шаг снаряда за тик (доли тайла
/// … единицы тайлов), нулевая компонента отсекается до деления.
pub(crate) fn segment_box_entry(
    from: [Fx; 3],
    to: [Fx; 3],
    min: [Fx; 3],
    max: [Fx; 3],
) -> Option<Fx> {
    let mut t0 = Fx::ZERO;
    let mut t1 = Fx::ONE;
    for k in 0..3 {
        let (f, dd, lo, hi) = (from[k], to[k] - from[k], min[k], max[k]);
        if dd == Fx::ZERO {
            if f < lo || f > hi {
                return None;
            }
            continue;
        }
        let ta = (lo - f) / dd;
        let tb = (hi - f) / dd;
        let (ta, tb) = if ta <= tb { (ta, tb) } else { (tb, ta) };
        t0 = t0.max(ta);
        t1 = t1.min(tb);
        if t0 > t1 {
            return None;
        }
    }
    Some(t0)
}

/// План корпуса из [`crate::UnitClass::custom_aabb`] — `(min, max)` в
/// ЛОКАЛЬНЫХ осях модели `(x, z)`; высота лежит в `[2]`/`[3]` и здесь не
/// участвует. Обёртка ради того, чтобы порядок ключей файла
/// (`minx, maxx, miny, maxy, minz, maxz`) разбирался в одном месте.
pub(crate) fn hull_plan(b: [Fx; 6]) -> (V2, V2) {
    (V2::new(b[0], b[4]), V2::new(b[1], b[5]))
}

/// Высота корпуса из [`crate::UnitClass::custom_aabb`]: `[miny, maxy]`.
pub(crate) fn hull_height(b: [Fx; 6]) -> [Fx; 2] {
    [b[2], b[3]]
}

/// Локальные оси корпуса корабля для [`segment_hits_box`]/[`segment_box_entry`]
/// против `CustomAABB` (`[minx, maxx, minz, maxz]`, см. [`ship_in_ray`]):
/// x — поперёк корпуса, z — вдоль, лицо в −Z.
pub(crate) fn ship_local(u: &crate::world::Unit) -> impl Fn(V2) -> V2 + '_ {
    let mut dir = u.facing.norm();
    if dir == V2::ZERO {
        dir = V2::new(Fx::ONE, Fx::ZERO);
    }
    let perp = V2::new(-dir.y, dir.x);
    move |p: V2| {
        let r = p - u.pos;
        V2::new(r.x * perp.x + r.y * perp.y, -(r.x * dir.x + r.y * dir.y))
    }
}

/// `_misc_IsBuildingInRay` (`misc.script:2241`): нашлось ли на отрезке
/// `from → to` НЕ вражеское НЕ стеновое здание, кроме `ignore`.
///
/// `owner` — игрок стрелка (`gPlayer[obj.pl].enemyplmask`, `:2300`);
/// `ignore` — индекс самого стрелка в `World::buildings`, если стреляет
/// здание (`ignoreHnd`, `:2328`).
///
/// Нулевой отрезок препятствием не считается: у оригинала весь проход закрыт
/// гейтом `VectorLength(dir) > 0` (`:2248`).
pub(crate) fn building_in_ray(
    w: &World,
    owner: u8,
    ignore: Option<u32>,
    from: V2,
    to: V2,
) -> Option<BuildingId> {
    if from == to {
        return None;
    }
    for j in 0..w.buildings.len() {
        let b = &w.buildings[j];
        if !b.alive || ignore == Some(j as u32) {
            continue;
        }
        // «Свой» = НЕ враг (`:2339`): союзник и нейтрал мешают так же, как своё.
        if w.is_enemy(owner, b.owner) {
            continue;
        }
        let bc = &w.building_classes[b.class as usize];
        // `not gObjProp[cid, id].bwall` (`:2341`) — стены луч не держат.
        if bc.is_wall() {
            continue;
        }
        let (min, max) = footprint_aabb(bc, b.anchor);
        if segment_hits_box(from, to, min, max) {
            return Some(BuildingId {
                index: j as u32,
                generation: b.generation,
            });
        }
    }
    None
}

/// Союзный КОРАБЛЬ на линии огня — вторая половина `_misc_IsBuildingInRay`
/// (`misc.script:2337`: `bBuilding or media = water`), кирпич N-K81b.
///
/// Корпус — `CustomAABB` объекта (`gCustomObjPoints[cid][id].aabb`, `:2343-2346`,
/// [`crate::UnitClass::custom_aabb`]) в ЛОКАЛЬНЫХ осях модели. Мировой курс
/// корпуса — [`crate::world::Unit::facing`]; локальная продольная ось —
/// модельная Z (у всех девяти корпусов `maxz − minz` — самый длинный
/// размер), «лицо» модели — локальная −Z, как у сухопутных
/// ([`crate::rotate::unit_dir_from_roll`]); поперечная — модельная X. Отрезок
/// переводится в эти оси и проверяется против прямоугольника
/// ([`segment_hits_box`]), высота опущена (луч идёт на +0.5 у обоих концов,
/// `unit.script:7690`, и уровень лежит внутри `miny..maxy` у всех корпусов).
///
/// `fishboat` не держит луч НАМЕРЕННО: нули в `CustomAABB` («leave true, so
/// ships would ignore fishboats in friendonline check», `objcustom.cfg:26607`)
/// дают вырожденный прямоугольник — [`segment_hits_box`] его не задевает.
///
/// `ignore` — индекс самого стрелка (`ignoreHnd = goHnd`, `:2328`): корабль с
/// собственным корпусом обязан не видеть себя.
pub(crate) fn ship_in_ray(
    w: &World,
    owner: u8,
    ignore: Option<u32>,
    from: V2,
    to: V2,
) -> Option<crate::world::UnitId> {
    if from == to {
        return None;
    }
    for j in 0..w.units.len() {
        let u = &w.units[j];
        if !u.is_playable() || ignore == Some(j as u32) {
            continue;
        }
        let c = &w.classes[u.class as usize];
        if !c.is_water() {
            continue;
        }
        let Some(b) = c.custom_aabb else {
            continue;
        };
        let (bmin, bmax) = hull_plan(b);
        if bmin.x == bmax.x || bmin.y == bmax.y {
            continue; // вырожденный корпус (fishboat)
        }
        if w.is_enemy(owner, u.owner) {
            continue;
        }
        let local = ship_local(u);
        if segment_hits_box(local(from), local(to), bmin, bmax) {
            return Some(crate::world::UnitId {
                index: j as u32,
                generation: u.generation,
            });
        }
    }
    None
}

/// `_misc_IsBuildingInRay` целиком: сначала здания ([`building_in_ray`]),
/// затем союзные корабли ([`ship_in_ray`]). Порядок — наш: оригинал идёт по
/// скан-сетке и отдаёт первый встреченный объект, из скриптов этот порядок
/// не выводится; разница видна только когда на луче и здание, и корабль, и
/// тогда мы отвечаем зданием (более сильное следствие — снятие приказа).
pub(crate) fn obstacle_in_ray(
    w: &World,
    owner: u8,
    ignore_building: Option<u32>,
    ignore_unit: Option<u32>,
    from: V2,
    to: V2,
) -> Option<crate::world::Target> {
    if let Some(b) = building_in_ray(w, owner, ignore_building, from, to) {
        return Some(crate::world::Target::Building(b));
    }
    ship_in_ray(w, owner, ignore_unit, from, to).map(crate::world::Target::Unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::building::Footprint;

    /// Корпус союзного корабля держит луч, вражеского — нет, сам стрелок —
    /// нет, рыболов с нулевым `CustomAABB` — нет (`objcustom.cfg:26607`).
    #[test]
    fn allied_hull_blocks_the_ray_by_its_custom_aabb() {
        use crate::class::MEDIA_WATER;
        let mut classes = crate::scenario::m1_classes();
        let mut ship = classes[0].clone();
        ship.sid = "frigate".into();
        ship.media = MEDIA_WATER;
        // frigate: x ±0.7, y −0.4..0.9, z −2..3.2 (objcustom.cfg:26815-26822).
        ship.custom_aabb = Some([
            -Fx::from_num(7) / 10,
            Fx::from_num(7) / 10,
            -Fx::from_num(2) / 5,
            Fx::from_num(9) / 10,
            -Fx::from_num(2),
            Fx::from_num(16) / 5,
        ]);
        let mut boat = ship.clone();
        boat.sid = "fishboat".into();
        boat.custom_aabb = Some([Fx::ZERO; 6]);
        classes.push(ship);
        classes.push(boat);
        let (ship, boat) = ((classes.len() - 2) as u16, (classes.len() - 1) as u16);
        let mut w = World::new(1, crate::map::Map::open(64, 64), classes);
        let at = |x: i64, y: i64| V2::new(Fx::from_num(x), Fx::from_num(y));
        let from = at(10, 30);
        let to = at(40, 30);
        // Корпус поперёк линии: курс на север, длинная ось вдоль курса.
        let b = w.spawn(0, ship, at(25, 30));
        w.units[b.index as usize].facing = V2::new(Fx::ZERO, -Fx::ONE);
        assert_eq!(ship_in_ray(&w, 0, None, from, to), Some(b), "свой корпус");
        assert_eq!(
            ship_in_ray(&w, 0, Some(b.index), from, to),
            None,
            "сам стрелок"
        );
        assert_eq!(ship_in_ray(&w, 1, None, from, to), None, "вражеский");
        // Курс на восток: вдоль линии лежит длинная ось, ширина ±0.7 —
        // линия y = 30 всё равно внутри; сдвиг на 1 тайл поперёк — уже нет.
        w.units[b.index as usize].facing = V2::new(Fx::ONE, Fx::ZERO);
        assert_eq!(ship_in_ray(&w, 0, None, from, to), Some(b));
        assert_eq!(ship_in_ray(&w, 0, None, at(10, 31), at(40, 31)), None);
        w.kill(b);
        let f = w.spawn(0, boat, at(25, 30));
        assert_eq!(
            ship_in_ray(&w, 0, None, from, to),
            None,
            "нулевой корпус рыболова"
        );
        let _ = f;
    }

    fn fx(v: i64) -> Fx {
        Fx::from_num(v)
    }

    /// Прямоугольник `[1,2]×[1,2]`: отрезок сквозь него пересекает, отрезок
    /// мимо — нет, отрезок, кончившийся ДО него, — нет.
    #[test]
    fn segment_box_basics() {
        let (min, max) = (V2::new(fx(1), fx(1)), V2::new(fx(2), fx(2)));
        assert!(segment_hits_box(
            V2::new(fx(0), fx(0)),
            V2::new(fx(3), fx(3)),
            min,
            max
        ));
        // Параллельно, но в стороне.
        assert!(!segment_hits_box(
            V2::new(fx(0), fx(3)),
            V2::new(fx(3), fx(3)),
            min,
            max
        ));
        // Не дотянулся.
        assert!(!segment_hits_box(
            V2::new(fx(0), fx(0)),
            V2::new(Fx::ONE / 2, Fx::ONE / 2),
            min,
            max
        ));
        // Диагональ мимо угла: проходит через (0,2)-(2,0), угол (1,1) на ней.
        assert!(segment_hits_box(
            V2::new(fx(0), fx(2)),
            V2::new(fx(2), fx(0)),
            min,
            max
        ));
    }

    /// Точка входа: отрезок (0,1.5)→(4,1.5) входит в [1,2]² при t = 1/4;
    /// начало внутри — t = 0; мимо и «не дотянулся» — `None`; вертикальный
    /// (нулевая компонента) — по той же формуле. Третья ось (высота) здесь
    /// держится постоянной внутри короба.
    #[test]
    fn segment_box_entry_parameter() {
        let (min, max) = ([fx(1), fx(1), fx(0)], [fx(2), fx(2), fx(2)]);
        let mid = Fx::from_num(3) / 2;
        let seg = |ax: Fx, az: Fx, bx: Fx, bz: Fx| {
            segment_box_entry([ax, az, Fx::ONE], [bx, bz, Fx::ONE], min, max)
        };
        assert_eq!(seg(fx(0), mid, fx(4), mid), Some(Fx::ONE / 4));
        assert_eq!(seg(mid, mid, fx(4), mid), Some(Fx::ZERO));
        assert_eq!(seg(fx(0), fx(3), fx(4), fx(3)), None);
        assert_eq!(seg(fx(0), mid, Fx::ONE / 2, mid), None);
        assert_eq!(seg(mid, fx(0), mid, fx(2)), Some(Fx::ONE / 2));
        assert_eq!(seg(fx(3), fx(0), fx(3), fx(2)), None);
    }

    /// Третья ось работает как две первых: тот же отрезок в плане входит в
    /// короб `[1,2]²×[0,2]` на высоте 1 и не входит на высоте 3, а спуск с 3
    /// до 1 входит через КРЫШУ — в точке, где высота пересекла `maxy = 2`.
    #[test]
    fn height_axis_gates_the_entry() {
        let (min, max) = ([fx(1), fx(1), fx(0)], [fx(2), fx(2), fx(2)]);
        let mid = Fx::from_num(3) / 2;
        assert_eq!(
            segment_box_entry([fx(0), mid, Fx::ONE], [fx(4), mid, Fx::ONE], min, max),
            Some(Fx::ONE / 4),
            "пологий проходит сквозь"
        );
        assert_eq!(
            segment_box_entry([fx(0), mid, fx(3)], [fx(4), mid, fx(3)], min, max),
            None,
            "над крышей"
        );
        // Спуск 3 → 1 на длине 4: высота 2 достигнута на половине пути, то
        // есть позже входа в план (t = 1/4) — вход через крышу.
        assert_eq!(
            segment_box_entry([fx(0), mid, fx(3)], [fx(4), mid, Fx::ONE], min, max),
            Some(Fx::ONE / 2),
            "вход через крышу"
        );
    }

    /// Габарит футпринта 2×2 полуклетки при якоре (0,0): клетки (-1,-1)…(0,0),
    /// то есть мир `[-0.5, 0.5]²`.
    #[test]
    fn footprint_box_is_half_cells() {
        let mut bc = BuildingClass::simple("test", 100, Footprint::rect(2, 2));
        bc.bwall = false;
        let (min, max) = footprint_aabb(&bc, (0, 0));
        assert_eq!(min, V2::new(-Fx::ONE / 2, -Fx::ONE / 2));
        assert_eq!(max, V2::new(Fx::ONE / 2, Fx::ONE / 2));
    }
}
