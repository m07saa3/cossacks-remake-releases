//! Самопоиск на воде (nothing.inc:268–336, unit.script:11184–11416).

use crate::building::{BuildingClass, BuildingId, USAGE_CENTER, USAGE_MINE, USAGE_TOWER};
use crate::class::{mmask, MATERIAL_BODY, MATERIAL_IRON};
use crate::fx::{Fx, V2};
use crate::grid::{ScanGrid, SCAN_CELL};
use crate::world::{types::ArtTarget, Order, Target, UnitId, World};

/// Вызывается в окно поиска после общих гейтов (nothing.inc:171–182).
pub(super) fn search(w: &mut World, i: usize, grid: &mut ScanGrid, ready: &mut bool) {
    let u = &w.units[i];
    let bot = w.is_bot(u.owner);
    // У бота без армейского приказа допустим и обычный ход. Человек ищет
    // на ходу только с режимом атаки (nothing.inc:194–232, 262).
    let allowed = match u.order {
        Order::Idle | Order::Guard { .. } => true,
        Order::Move {
            attack, runaway, ..
        } => !runaway && (bot || attack),
        Order::AttackPoint { .. } => bot,
        // Для attackobj даже пустую STO заменяет цель приказа (:259–261).
        _ => false,
    };
    if !allowed || u.chase.is_some() || u.attack_state.is_some() {
        return;
    }
    // Пауза уменьшается перед поиском (nothing.inc:87–91), у нас в фазе
    // attack. Остаток в один тик уже разрешает поиск в этом такте.
    if u.cooldown > 1 {
        if matches!(u.order, Order::AttackPoint { .. }) {
            // nothing.inc:330–336, только при пустой STO и action_none.
            crate::orders::finish(&mut w.units[i]);
        }
        return;
    }
    if matches!(u.order, Order::AttackPoint { .. }) {
        return;
    }
    if !*ready {
        grid.rebuild(&w.map, &w.units, &w.buildings);
        *ready = true;
    }
    let aim = choose(w, i, grid, bot);
    let u = &mut w.units[i];
    // nothing.inc:289–317, unit.script:127–138.
    u.art_target = aim;
    if let Some(aim) = aim {
        let order = match aim.target {
            Some(target) => Order::Attack {
                target,
                lock: false,
            },
            None => Order::AttackPoint { point: aim.pos },
        };
        // bDoFirst=True, bClearOrders=False, bLockTrg=False, static:=bai
        // (nothing.inc:284–288).
        crate::orders::add(u, order, false, true);
        if bot {
            u.static_orders |= 1;
        }
    }
}

fn choose(w: &mut World, i: usize, grid: &ScanGrid, bot: bool) -> Option<ArtTarget> {
    let u = &w.units[i];
    let class = w.class_of(u);
    let owner = u.owner;
    let pos = u.pos;
    // unit.script:11198–11206. На воде берётся гладь, на суше — рельеф.
    let radius = if bot {
        crate::upgrade::max_attack_radius_of(w, owner, u.class)
    } else {
        class.search_radius()
    } + w.map.surface_height_at(pos).max(Fx::ZERO) * 2;
    let min = class.min_attack_radius();
    let min_sq = min * min;
    let max_sq = radius * radius;
    let clear_ray =
        |to| crate::ray::obstacle_in_ray(w, owner, None, Some(i as u32), pos, to).is_none();

    // Первая открытая башня в пределах 3/4 радиуса (unit.script:11246–11293).
    let tower_range = radius * 3 / 4;
    for &id in &w.towers {
        let Some(b) = w.building(id) else { continue };
        if !w.is_enemy(owner, b.owner)
            || (w.peace_mode() && w.territory().owner_at(b.pos()) != Some(owner as i8))
        {
            continue;
        }
        let d = (b.pos() - pos).len_sq();
        if d > min_sq && d < tower_range * tower_range && clear_ray(b.pos()) {
            return Some(ArtTarget {
                target: Some(Target::Building(id)),
                pos: b.pos(),
                distance_factor: Fx::ONE,
            });
        }
    }

    let (cx, cy) = ScanGrid::cell_of(pos);
    let (x0, y0, x1, y1) = grid.window(cx, cy, ScanGrid::ring_radius(radius));
    let mut best = None;
    let mut best_diff = 0;
    let mut nearest = None;
    let mut nearest_sq = max_sq;
    // unit.script:11298–11390. При равенстве остаётся первая ячейка.
    for x in x0..=x1 {
        for y in y0..=y1 {
            let center = V2::from_int(x * SCAN_CELL + SCAN_CELL / 2, y * SCAN_CELL + SCAN_CELL / 2); // misc.script:2004–2011
            let entries = grid.cell(x, y);
            if entries.is_empty() || (w.peace_mode() && !w.peace_cell_ok(owner, center)) {
                continue;
            }
            let mut enemy = 0;
            let mut ally = 0;
            for &entry in entries {
                let obj = object(w, entry);
                if !w.is_enemy(owner, obj.owner) {
                    ally += 1;
                    continue;
                }
                // Сравнение масок на НЕРАВЕНСТВО (unit.script:11326–11334).
                if !obj.capture && mmask(obj.material) != class.kmask {
                    enemy += if obj.water { 6 } else { 1 };
                }
                if let Target::Building(id) = obj.target {
                    let b = &w.buildings[id.index as usize];
                    let bc = &w.building_classes[b.class as usize];
                    let d = (b.pos() - pos).len_sq();
                    // Слот gWeapons[0] проверяет линию огня (weapon.script:56,314).
                    if d > min_sq
                        && d < nearest_sq
                        && eligible_building(bc)
                        && (class.slots()[0].weapon_type == crate::weapon::WEAPON_NONE
                            || clear_ray(b.pos()))
                    {
                        nearest = Some(obj.target);
                        nearest_sq = d;
                    }
                }
            }
            let diff = enemy - ally;
            let d = (center - pos).len_sq();
            if diff > best_diff
                && ((diff > 5 && ally < 30) || (enemy >= 1 && ally < 3))
                && d > min_sq
                && d < max_sq
            {
                best_diff = diff;
                best = Some(entries);
            }
        }
    }
    // Водная ветка unit.script:11392–11410 заменяет цель здания объектом
    // из лучшей ячейки. При пустом результате остаётся ближайшее здание.
    let target = best
        .and_then(|entries| in_cell(w, i, entries, bot))
        .or(nearest)?;
    let tower = target.building().is_some_and(|id| {
        w.building_classes[w.buildings[id.index as usize].class as usize].usage == USAGE_TOWER
    });
    Some(ArtTarget {
        target: Some(target),
        pos: w.target_pos(target)?,
        distance_factor: if tower { Fx::ONE } else { Fx::ONE / 2 },
    })
}

/// unit.script:11336–11352, gc_obj_usage_artdepo (dmscript.global:324).
fn eligible_building(bc: &BuildingClass) -> bool {
    const USAGE_ARTDEPO: i64 = 17;
    !bc.is_wall()
        && (!bc.bcapture
            || bc.bmarket
            || matches!(bc.usage, USAGE_CENTER | USAGE_MINE | USAGE_ARTDEPO))
}

struct Candidate {
    target: Target,
    owner: u8,
    material: u8,
    capture: bool,
    water: bool,
}

/// ScanGrid содержит только живые здания и играбельных юнитов.
fn object(w: &World, entry: u32) -> Candidate {
    if let Some(j) = ScanGrid::unit_of(entry) {
        let u = &w.units[j];
        let c = w.class_of(u);
        Candidate {
            target: Target::Unit(UnitId {
                index: j as u32,
                generation: u.generation,
            }),
            owner: u.owner,
            material: c.material,
            capture: c.bcapture,
            water: c.is_water(),
        }
    } else {
        let index = entry & !ScanGrid::BUILDING;
        let b = &w.buildings[index as usize];
        let c = &w.building_classes[b.class as usize];
        Candidate {
            target: Target::Building(BuildingId {
                index,
                generation: b.generation,
            }),
            owner: b.owner,
            material: c.material,
            capture: c.bcapture,
            water: false,
        }
    }
}

/// unit.script:4778–4830. Один бросок на ячейку, затем циклический обход.
fn in_cell(w: &mut World, i: usize, entries: &[u32], bot: bool) -> Option<Target> {
    let start = (crate::projectile::random_unit(w) * entries.len() as i64).to_num::<usize>();
    let u = &w.units[i];
    let class = w.class_of(u);
    for &entry in entries[start..].iter().chain(&entries[..start]) {
        let obj = object(w, entry);
        if class.can_kill(obj.material)
            && w.is_enemy(u.owner, obj.owner)
            && (bot || obj.water || matches!(obj.material, MATERIAL_BODY | MATERIAL_IRON))
        {
            return Some(obj.target);
        }
    }
    None
}
