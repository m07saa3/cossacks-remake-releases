//! Приказ ОХРАНЫ — `gc_obj_order_type_guard = 18` (`dmscript.global:648`),
//! кирпич N-K19.
//!
//! Охрана в оригинале — не стойка, а ПРИКАЗ С ЦЕЛЬЮ: юнит ходит за
//! охраняемым объектом и дерётся только у него под боком. Три части:
//!
//! 1. **раздача** — `_player_OrderUnitsToGuard` (`player.script:2399-2444`):
//!    выделение сортируется по дистанции до цели, приказ получают не больше
//!    `gc_MaxGuardOrderCount = 2` подходящих юнитов, и они выпадают из
//!    выделения ([`recipients`]);
//! 2. **сопровождение** — ветка `gc_obj_order_type_guard` диспетчера приказов
//!    (`miscext.script:491-579`): две дистанционные ветки, цель-здание и
//!    цель-юнит ([`run`]);
//! 3. **влияние на бой** — рукопашник в охране ищет цель в
//!    `min(searchradius, 2.5)` (`unit.script:5473-5474`) и не гонится дальше
//!    `3.75` (`:8085-8086`); эта половина живёт в [`crate::combat`].
//!
//! Разбор и расхождения — `docs/design/nk19-guard-order.md`.

use crate::fx::{Fx, V2};
use crate::map::Map;
use crate::world::{Order, Target, UnitId, World};

/// `gc_MaxGuardOrderCount = 2` (`dmscript.global:158`) — сколько юнитов
/// выделения получат приказ охраны за один клик (`ind >= gc_MaxGuardOrderCount
/// → break`, `player.script:2430-2431`). Комментарий оригинала «take 3 nearest
/// guards» (`:2414`) числу противоречит: константа равна двум, и она главнее.
pub const MAX_GUARDS: usize = 2;

/// `mindst := 1` для цели-ЗДАНИЯ, стоящей в коллизии (`miscext.script:508`).
fn min_dist_collision() -> Fx {
    Fx::ONE
}

/// `maxdst := 1.5` — там же (`miscext.script:509`).
fn max_dist_collision() -> Fx {
    Fx::from_num(3) / 2
}

/// `mindst := 2` для цели-здания ВНЕ коллизии (`miscext.script:518`).
fn min_dist_open() -> Fx {
    Fx::from_num(2)
}

/// `maxdst := 3` — там же (`miscext.script:519`).
fn max_dist_open() -> Fx {
    Fx::from_num(3)
}

/// Цель-ЮНИТ: порогов max/min у неё нет вовсе — охранник трогается, как только
/// дистанция `>= 1.5` (`miscext.script:552`).
fn unit_follow_dist() -> Fx {
    Fx::from_num(3) / 2
}

/// Цель-ЮНИТ: точка, куда идёт охранник, — в `0.5` от цели В СТОРОНУ САМОГО
/// охранника (`dist := 0.5`, `_misc_VectorLerpDist(dx, dy, px, py, dist, ...)`,
/// `miscext.script:554-556`).
fn unit_stand_off() -> Fx {
    Fx::ONE / 2
}

/// Гистерезис смены целевой точки: `gc_objectEpsilonDist*2 = 0.5`
/// (`gc_objectEpsilonDist = 0.25`, `dmscript.global:817`; сравнение —
/// `miscext.script:536` у здания и `:563` у юнита). Пока юнит ИДЁТ, новая
/// точка принимается, только если она уехала дальше этого от старой.
fn stp_epsilon() -> Fx {
    Fx::ONE / 2
}

/// Шаг выборки при поиске точки выхода из коллизии — половина полуклетки
/// (полуклетка = 0.5 тайла). Нашей замене движковой `TraceLineQuadTreeExt`
/// (`miscext.script:513`) шаг нужен мельче клетки, иначе трасса перепрыгнет
/// через свободную полуклетку.
fn trace_step() -> Fx {
    Fx::ONE / 4
}

/// Потолок числа выборок трассы: 64 шага по 0.25 = 16 тайлов. Это больше
/// самого большого футпринта в поставке, а цена прохода ограничена.
const TRACE_MAX_STEPS: i32 = 64;

/// Кому из списка достанется приказ охраны — `_player_OrderUnitsToGuard`
/// (`player.script:2399-2444`) без сетевой части.
///
/// ```text
/// for i := list.GetCount-1 downto 0 do                       // :2406-2413
///    tag(goHnd) := VectorDistance(go, trg);
/// _misc_SortListByTagFloat(list, 0, list.GetCount-1);        // :2414
/// for i := 0 to list.GetCount-1 do                           // :2415
///    if (pobj <> nil)                                        // :2419
///    and bbuilt and (not bbuilding) and (not bcapture) then  // :2422
///       bstandground := False;                               // :2424
///       if bClearOrders then _unit_ClearOrders(goHnd);       // :2425-2426
///       _unit_OrderGuard(goHnd, trgHnd);                     // :2427
///       ind := ind+1;  if ind >= gc_MaxGuardOrderCount then break;  // :2429-2431
/// ```
///
/// Функция ЧИСТАЯ и публичная нарочно: клиенту она нужна той же, что ядру —
/// после клика `G` он обязан снять выделение ровно с тех юнитов, которым
/// приказ достался (`SetGameObjectPickedByHandle(goHnd, False)`,
/// `player.script:2435-2441`), а второй копии алгоритма в клиенте быть не
/// должно (тот же приём, что у [`crate::wall::line_cells`]).
///
/// Четыре буквальности оригинала:
///
/// 1. **сортировка — дословная** `_misc_SortListByTagFloat`
///    ([`crate::formation::sort_by_tag`], `misc.script:1825-1884`): она НЕ
///    устойчива, серия равных дистанций переворачивается. Ключ у нас —
///    КВАДРАТ дистанции: сравнение в сортировке одно (`tag > tag1`), а
///    возведение неотрицательных чисел в квадрат его не меняет — зато не
///    нужен корень;
/// 2. **гейт `bcapture`**: крестьянин (он же захватчик) охранять не может
///    вовсе (`:2422`);
/// 3. **цель может быть в списке**: проверка `goHnd <> trgHnd` в оригинале
///    ЗАКОММЕНТИРОВАНА (`:2419`), то есть юнит имеет право охранять сам себя;
/// 4. **владельца юнита процедура не проверяет** — как и
///    `_player_OrderUnitsToAttackPoint`; чужие юниты в списке отсекает
///    сетевой слой (`net::host`, `owned(units)`).
///
/// Гейт ЦЕЛИ («не враг») сидит в обработчике клика (`onmousedown.inc:398`), а
/// не в раздаче; у нас он здесь, потому что ядро — единственная точка правды
/// и для команды, и для курсора клиента.
pub fn recipients(w: &World, units: &[UnitId], target: Target) -> Vec<UnitId> {
    let (Some(tpos), Some(towner)) = (w.target_pos(target), w.target_owner(target)) else {
        return Vec::new();
    };
    // Тег = дистанция до цели (`:2412`), список — весь, без отбора: гейты
    // применяются ПОСЛЕ сортировки, поэтому негодный юнит всё равно занимает
    // своё место в порядке.
    let mut list: Vec<(UnitId, Fx)> = units
        .iter()
        .map(|id| {
            let d2 = w.unit(*id).map_or(Fx::MAX, |u| (u.pos - tpos).len_sq());
            (*id, d2)
        })
        .collect();
    crate::formation::sort_by_tag(&mut list, |(_, d)| d);
    let mut out: Vec<UnitId> = Vec::new();
    for (id, _) in list {
        // `pobj <> nil` (`:2419`) + `bbuilt` (`:2422`). Поля «достроен» у
        // юнита у нас нет (юнит рождается готовым), а «объект существует и
        // играбелен» — это [`crate::world::Unit::is_playable`]: спрятанный в
        // шахте юнит охранять не идёт.
        let Some(u) = w.unit(id) else { continue };
        if !u.is_playable() {
            continue;
        }
        // `not bbuilding` (`:2422`) выполняется тождественно: здания у нас
        // лежат в другом массиве и в `units` попасть не могут.
        if w.classes[u.class as usize].bcapture {
            continue;
        }
        // `(myplmask and enemyplmask(цели)) = 0` (`onmousedown.inc:398`):
        // охранять можно кого угодно, кроме врага.
        if w.is_enemy(u.owner, towner) {
            continue;
        }
        out.push(id);
        if out.len() >= MAX_GUARDS {
            break;
        }
    }
    out
}

/// Тик сопровождения — ветка `gc_obj_order_type_guard` диспетчера приказов
/// (`miscext.script:491-579`).
///
/// ```text
/// if GetGameObjectPlayableObjectByHandle(trgHnd) then           // :493
///    if bbuilding(цель) then
///       bCollision := GetMapCollisionTag(dx, dy, True) <> 0     // :505
///       если да:  mindst := 1;  maxdst := 1.5                   // :508-509
///                 rf := TraceLineQuadTreeExt(цель → охранник)   // :513
///       если нет: mindst := 2;  maxdst := 3;  rf := цель        // :518-522
///       dst := |охранник − rf|
///       if dst > maxdst then  (сменить STP на rf)               // :524-544
///       else if dst < mindst then move_idle                     // :546-548
///    else
///       if |охранник − цель| >= 1.5 then                        // :552
///          new := lerp(цель → охранник, 0.5); (сменить STP)     // :554-571
///    _unit_SetSTO(hnd, trgHnd)                                  // :574
/// else
///    _unit_ClearOrders(hnd)                                     // :578
/// ```
///
/// «Сменить STP» в обеих ветках стои́т под одним и тем же гистерезисом
/// (`:527-538`, `:558-565`): точка принимается, если юнит СТОИТ
/// (`gc_statetag_move_idle`) либо новая точка отличается от старой больше чем
/// на `gc_objectEpsilonDist*2`.
///
/// Чего здесь нет: `_unit_SetSTO(hnd, trgHnd)` (`:574`). STO оригинала — это
/// «объект, на который юнит наведён», у нас же [`crate::world::Unit::chase`] —
/// исключительно БОЕВАЯ цель, и записать в неё дружественного охраняемого
/// значило бы отправить охранника его убивать. Наблюдаемого следствия у STO в
/// этой ветке нет: движение ведёт STP, а бой — [`crate::combat`].
pub(crate) fn run(w: &mut World) {
    for i in 0..w.units.len() {
        if !w.units[i].is_playable() {
            continue;
        }
        let Order::Guard {
            target,
            goal,
            moving,
        } = w.units[i].order
        else {
            continue;
        };
        // `GetGameObjectPlayableObjectByHandle(trgHnd)` (`:493`): цель умерла
        // или спряталась внутрь здания — приказ сносится ЦЕЛИКОМ, вместе с
        // очередью (`_unit_ClearOrders`, `:578`), а не «завершается».
        if !w.target_playable(target) {
            crate::orders::clear_orders(&mut w.units[i]);
            continue;
        }
        let pos = w.units[i].pos;
        let Some(tpos) = w.target_pos(target) else {
            continue;
        };
        let (new_goal, new_moving) = match target {
            Target::Building(_) => building_branch(&w.map, pos, tpos, goal, moving),
            Target::Unit(_) => unit_branch(pos, tpos, goal, moving),
        };
        if let Order::Guard { goal, moving, .. } = &mut w.units[i].order {
            *goal = new_goal;
            *moving = new_moving;
        }
    }
}

/// Ветка цели-ЗДАНИЯ (`miscext.script:502-549`). Возвращает новую пару
/// «точка похода, идём ли».
fn building_branch(map: &Map, pos: V2, tpos: V2, goal: V2, moving: bool) -> (V2, bool) {
    let collision = map.blocked_at(tpos);
    let (mind, maxd, rf) = if collision {
        (
            min_dist_collision(),
            max_dist_collision(),
            trace_out(map, tpos, pos),
        )
    } else {
        (min_dist_open(), max_dist_open(), tpos)
    };
    let dst = (pos - rf).len();
    if dst > maxd {
        change_stp(rf, goal, moving)
    } else if dst < mind {
        // `_unit_SetTagStates(hnd, gc_statetag_move_idle)` (`:547-548`) —
        // подошёл достаточно близко, встал. Точка остаётся прежней: её
        // перезапишет следующий выход за `maxdst`.
        (goal, false)
    } else {
        // Между mindst и maxdst диспетчер не делает НИЧЕГО: юнит либо
        // продолжает идти к прежней точке, либо продолжает стоять.
        (goal, moving)
    }
}

/// Ветка цели-ЮНИТА (`miscext.script:550-573`).
fn unit_branch(pos: V2, tpos: V2, goal: V2, moving: bool) -> (V2, bool) {
    let delta = pos - tpos;
    if delta.len() < unit_follow_dist() {
        return (goal, moving);
    }
    // `_misc_VectorLerpDist(dx, dy, px, py, 0.5, newx, newy)` (`misc.script:
    // 502-510`): от ЦЕЛИ в сторону охранника на 0.5.
    let new = tpos + delta.norm().scale(unit_stand_off());
    change_stp(new, goal, moving)
}

/// Общий гистерезис смены целевой точки (`miscext.script:527-544` и
/// `:558-571`): точка меняется, если юнит стоит либо новая ушла дальше
/// `gc_objectEpsilonDist*2` от старой.
fn change_stp(new: V2, goal: V2, moving: bool) -> (V2, bool) {
    if !moving || (goal - new).len() > stp_epsilon() {
        (new, true)
    } else {
        (goal, moving)
    }
}

/// Замена движковой `TraceLineQuadTreeExt(dx, dy, px, py, prior, quadtree,
/// rnx, rny, rfx, rfy)` (`miscext.script:513`): точка, в которой луч из ЦЕНТРА
/// цели в сторону охранника ВЫХОДИТ из коллизии. Тела у функции в скриптах нет
/// (движок), поэтому берём наблюдаемое следствие: охранник здания встаёт в
/// 1…1.5 тайла от КРАЯ футпринта, а не от центра.
///
/// Идём по лучу шагом [`trace_step`] и возвращаем первую свободную выборку;
/// не нашлось (охранник сам стоит в коллизии либо трасса длиннее
/// [`TRACE_MAX_STEPS`]) — конец отрезка, как у оригинала при пустом
/// пересечении.
fn trace_out(map: &Map, from: V2, to: V2) -> V2 {
    let delta = to - from;
    let dist = delta.len();
    if dist == Fx::ZERO {
        return to;
    }
    let dir = delta.norm();
    let step = trace_step();
    let mut k = 1;
    while k <= TRACE_MAX_STEPS {
        let t = step * Fx::from_num(k);
        if t >= dist {
            break;
        }
        let p = from + dir.scale(t);
        if !map.blocked_at(p) {
            return p;
        }
        k += 1;
    }
    to
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Map;

    fn v(x: i64, y: i64) -> V2 {
        V2::new(Fx::from_num(x) / 8, Fx::from_num(y) / 8)
    }

    /// Карта 16x16 со сплошным блоком в тайле (8,8) — «здание» для трассы.
    fn map_with_block() -> Map {
        let mut m = Map::open(16, 16);
        m.set_blocked(8, 8, true);
        m
    }

    /// Цель-здание ВНЕ коллизии: `mindst = 2`, `maxdst = 3`
    /// (`miscext.script:518-519`). Дальше 3 — идём в саму точку цели, ближе 2 —
    /// встаём, между — ничего не меняется.
    #[test]
    fn building_branch_open_thresholds() {
        let map = Map::open(16, 16);
        let t = v(64, 64); // тайл (8,8), центр
                           // 4 тайла — дальше maxdst = 3: получаем точку и идём.
        let (goal, moving) = building_branch(&map, t + v(32, 0), t, V2::ZERO, false);
        assert!(moving);
        assert_eq!(goal, t, "точка похода — сама цель (rf := dx,dy, :521-522)");
        // 2.5 тайла — между mindst и maxdst: состояние не меняется.
        let (g2, m2) = building_branch(&map, t + v(20, 0), t, goal, true);
        assert_eq!((g2, m2), (goal, true));
        // 1.5 тайла — ближе mindst = 2: встаём (`move_idle`, :547-548).
        let (_, m3) = building_branch(&map, t + v(12, 0), t, goal, true);
        assert!(!m3);
    }

    /// Цель-здание В КОЛЛИЗИИ: `mindst = 1`, `maxdst = 1.5`
    /// (`miscext.script:508-509`), а дистанция считается до точки ВЫХОДА из
    /// коллизии, а не до центра.
    #[test]
    fn building_branch_collision_measures_from_the_edge() {
        let map = map_with_block();
        let t = Map::tile_center(8, 8);
        // Охранник в 2 тайлах от ЦЕНТРА: до края блока ~1.5, что не больше
        // maxdst = 1.5 — трогаться не с чего.
        let (_, moving) = building_branch(&map, t + v(16, 0), t, V2::ZERO, false);
        assert!(!moving, "2 тайла от центра = 1.5 от края: это не > maxdst");
        // В 3 тайлах от центра (2.5 от края) — идём.
        let (goal, moving) = building_branch(&map, t + v(24, 0), t, V2::ZERO, false);
        assert!(moving);
        let off = (goal - t).len();
        assert!(
            off > Fx::ZERO && off <= Fx::ONE,
            "точка выхода из коллизии рядом с краем блока, а она в {off}"
        );
    }

    /// Гистерезис `gc_objectEpsilonDist*2 = 0.5` (`miscext.script:536`,
    /// `:563`): идущему юниту точка меняется, только если она уехала дальше
    /// половины тайла; стоящему — всегда.
    #[test]
    fn stp_changes_only_past_the_epsilon() {
        let goal = v(80, 80);
        assert_eq!(change_stp(goal + v(4, 0), goal, true), (goal, true));
        // Идёт, новая точка в 0.25 тайла — не меняем.
        let (g, m) = change_stp(goal + v(2, 0), goal, true);
        assert_eq!((g, m), (goal, true));
        // Идёт, новая точка в 0.75 тайла — меняем.
        let (g, _) = change_stp(goal + v(6, 0), goal, true);
        assert_eq!(g, goal + v(6, 0));
        // Стои́т — принимаем любую.
        let (g, m) = change_stp(goal + v(1, 0), goal, false);
        assert_eq!((g, m), (goal + v(1, 0), true));
    }

    /// Цель-ЮНИТ: порог `1.5` (`miscext.script:552`) и точка в `0.5` от цели
    /// в сторону охранника (`:554-556`).
    #[test]
    fn unit_branch_follows_at_1_5_and_stands_at_0_5() {
        let t = v(80, 80);
        assert_eq!(
            unit_branch(t + v(12, 0), t, V2::ZERO, false),
            (t + v(4, 0), true)
        );
        // 1.25 тайла — меньше порога: ничего не происходит.
        let (g, m) = unit_branch(t + v(10, 0), t, V2::ZERO, false);
        assert_eq!((g, m), (V2::ZERO, false));
        // 4 тайла — идём в точку 0.5 от цели.
        let (g, m) = unit_branch(t + v(32, 0), t, V2::ZERO, false);
        assert!(m);
        assert_eq!(g, t + v(4, 0));
    }

    /// Трасса выхода из коллизии: первая свободная выборка на луче из центра
    /// блока в сторону охранника. Луч целиком в коллизии — конец отрезка.
    #[test]
    fn trace_out_leaves_the_blocked_cell() {
        let map = map_with_block();
        let t = Map::tile_center(8, 8);
        let out = trace_out(&map, t, t + v(40, 0));
        assert!(!map.blocked_at(out), "точка выхода свободна");
        assert!(
            (out - t).len() <= Fx::ONE,
            "и лежит у самого края блока 1x1"
        );
        // Охранник сам в коллизии: возвращается конец отрезка.
        let mut solid = Map::open(4, 4);
        for ty in 0..4 {
            for tx in 0..4 {
                solid.set_blocked(tx, ty, true);
            }
        }
        let a = Map::tile_center(1, 1);
        let b = Map::tile_center(2, 1);
        assert_eq!(trace_out(&solid, a, b), b);
    }
}
