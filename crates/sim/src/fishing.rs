//! Ловля на ходу, без объектов ресурсов (naval.md §9).

use crate::building::BuildingId;
use crate::economy::RES_FOOD;
use crate::fx::{Fx, V2};
use crate::naval::{port_point_of, random_water_at_radius, USAGE_FISHER};
use crate::world::{Order, World};

/// Диспетчер в состоянии Nothing (unit.inc/nothing.inc:585–588).
/// В пустой слот сначала попадает приказ, его исполнение начнётся
/// на следующем такте (miscext.script:608–610, 658–661).
pub(crate) fn run(w: &mut World) {
    for i in 0..w.units.len() {
        let u = &w.units[i];
        if !u.is_playable() || u.sm_ticks == 0 || w.classes[u.class as usize].usage != USAGE_FISHER
        {
            continue;
        }
        for _ in 0..u.sm_ticks {
            match w.units[i].order {
                Order::Idle => {
                    // _unit_OrderDoFishing, unit.script:4391–4404.
                    let angle = crate::projectile::random_unit(w) * 180;
                    let u = &mut w.units[i];
                    let order = Order::Fishing {
                        goal: Some(u.pos),
                        port: None,
                        remainder: 0,
                        angle,
                    };
                    crate::orders::add(u, order, false, true);
                }
                Order::Fishing { .. } => progress(w, i),
                _ => break,
            }
        }
    }
}

fn progress(w: &mut World, i: usize) {
    let u = &w.units[i];
    let Order::Fishing {
        goal,
        port,
        remainder,
        ..
    } = u.order
    else {
        return;
    };
    let (owner, pos) = (u.owner, u.pos);
    let class = &w.classes[u.class as usize];
    let stats = crate::upgrade::obj_base(w, owner, (false, u.class))
        .map_or(class.fishing, |base| base.fishing);
    // gc_ObjectEpsilonDistSqr = 0.0625 (unit.script:12067, 12086).
    let epsilon = Fx::ONE / 16;
    if u.fish_catch >= stats.capacity {
        // Сначала ограничиваем трюм, затем проверяем STO (unit.script:11947–11959).
        w.units[i].fish_catch = stats.capacity;
        let port = port
            .filter(|&id| w.building(id).is_some())
            .or_else(|| nearest_port(w, owner, pos));
        let Some(id) = port else {
            set_target(w, i, None, None);
            return;
        };
        // Удерживаем живой STO, но сдача возможна только своему игроку
        // (unit.script:11895–11904, 12021–12023).
        let Some(point) = port_point_of(w, id.index as usize)
            .filter(|_| w.buildings[id.index as usize].owner == owner)
        else {
            set_target(w, i, None, port);
            return;
        };
        // Радиус сдачи строго меньше 4 (unit.script:12033–12037).
        if (pos - point).len_sq() < Fx::from_num(4 * 4) {
            // Выдаётся текущая вместимость (unit.script:11993–11998).
            w.add_resource(owner, RES_FOOD, stats.capacity);
            w.stat_mut(owner).add_total(RES_FOOD, stats.capacity);
            w.units[i].fish_catch = 0;
            roam(w, i);
        } else if !w.units[i].walking || goal.is_none_or(|p| (p - point).len_sq() > epsilon) {
            set_target(w, i, Some(point), port);
        } else if let Order::Fishing { port: sto, .. } = &mut w.units[i].order {
            // Смена STO сама по себе не перезапускает движение (unit.script:11914, 12067).
            *sto = port;
        }
        return;
    }
    // При сбое поиска повторяем его на следующем такте (unit.script:12086–12107).
    if goal.is_none_or(|p| (p - pos).len_sq() <= epsilon)
        || u.stand_ticks as u32 > 2 * crate::TICK_RATE
    {
        roam(w, i);
    } else if u.walking && u.chase.is_none() {
        // Точные тысячные вместо усечения 0.06 в Q32.32. Дробная часть
        // принадлежит приказу и переживает разгрузку (unit.script:12113–12117).
        let amount = stats.rate * i64::from(class.sm_interval_ms) + i64::from(remainder);
        let u = &mut w.units[i];
        u.fish_catch += amount / 1000;
        if let Order::Fishing { remainder, .. } = &mut u.order {
            *remainder = (amount % 1000) as u16;
        }
    }
}

/// Обратный обход списка, при равенстве остаётся последняя верфь.
/// Сравниваем центры, а не точки воды (unit.script:11854–11887).
fn nearest_port(w: &World, owner: u8, pos: V2) -> Option<BuildingId> {
    w.ports
        .iter()
        .rev()
        .filter_map(|&id| w.building(id).map(|b| (id, b)))
        .filter(|(_, b)| b.built && b.owner == owner)
        .min_by_key(|(_, b)| (b.pos() - pos).len_sq())
        .map(|(id, _)| id)
}

fn roam(w: &mut World, i: usize) {
    let (pos, owner) = (w.units[i].pos, w.units[i].owner);
    // Один радиус на все попытки (unit.script:12005, 12039, 12090).
    let radius = (Fx::ONE / 2 + crate::projectile::random_unit(w)) * 15;
    let goal = random_water_at_radius(w, pos, radius, owner);
    set_target(w, i, goal, None);
}

fn set_target(w: &mut World, i: usize, target: Option<V2>, store: Option<BuildingId>) {
    if let Order::Fishing { goal, port, .. } = &mut w.units[i].order {
        *goal = target;
        *port = store;
    }
}
