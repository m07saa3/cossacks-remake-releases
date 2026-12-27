//! Ремонт зданий крестьянами (`sim.repair`), спека building-combat.md §8.
//!
//! Та же машина, что стройка, но удар даёт ПЛОСКИЕ 20 hp независимо от maxhp и
//! buildtime, и ремонт БЕСПЛАТЕН.

use sim::building::Footprint;
use sim::class::USAGE_PEASANT;
use sim::construction::REPAIR_HP;
use sim::{BuildingClass, Command, Map, Order, UnitClass, World, NUM_RESOURCES, V2};

const PEASANT: u16 = 0;
const SOLDIER: u16 = 1;

fn classes() -> Vec<UnitClass> {
    let mut cs = sim::scenario::m1_classes();
    let mut peasant = cs[0].clone();
    peasant.sid = "peaaus".into();
    peasant.usage = USAGE_PEASANT;
    peasant.weapon = None;
    let mut soldier = cs.remove(0);
    soldier.sid = "pikeman".into();
    vec![peasant, soldier]
}

/// Здание с точками строителя (4×4, чтобы точек хватало) и высоким maxhp.
fn hall() -> BuildingClass {
    BuildingClass::simple("hall", 5_000, Footprint::rect(4, 4))
}

fn world() -> World {
    let mut w = World::new(9, Map::open(48, 48), classes()).with_building_classes(vec![hall()]);
    w.set_resources(0, [10_000; NUM_RESOURCES]);
    w
}

/// Поставить достроенное здание и повредить его до `hp`.
fn damaged(w: &mut World, hp: i32) -> sim::BuildingId {
    let id = w
        .place_building_forced(0, 0, Map::tile_center(20, 20))
        .expect("здание");
    let maxhp = w.building(id).unwrap().hp; // построено на maxhp
    w.damage_building(id, maxhp - hp);
    assert_eq!(w.building(id).unwrap().hp, hp);
    id
}

fn point_of(w: &World, id: sim::BuildingId, i: usize) -> V2 {
    let b = w.building(id).unwrap();
    b.builder_point(&w.building_classes[b.class as usize], i)
        .unwrap()
}

/// §8.2: удар ремонта даёт ровно `gc_gameplay_repairhp = 20` hp, независимо от
/// maxhp (в отличие от стройки, где `deltahp = round(maxhp·delta)`).
#[test]
fn repair_hit_gives_flat_twenty_hp() {
    let mut w = world();
    let id = damaged(&mut w, 1_000);
    let p = w.spawn(0, PEASANT, point_of(&w, id, 0));
    w.step(&[Command::Repair {
        units: vec![p],
        target: id,
    }]);
    // Крестьянин уже на точке — встал в режим ремонта.
    assert!(matches!(
        w.unit(p).unwrap().order,
        Order::Build { working: true, .. }
    ));
    // Отследить первый скачок hp: он ровно +20.
    let start = w.building(id).unwrap().hp;
    let mut ticks = 0;
    loop {
        w.step(&[]);
        ticks += 1;
        let hp = w.building(id).unwrap().hp;
        if hp != start {
            assert_eq!(hp - start, REPAIR_HP, "плоские 20 hp за удар");
            break;
        }
        assert!(ticks < 50, "удар ремонта так и не пришёл");
    }
}

/// §8.2: ремонт БЕСПЛАТЕН — казна не трогается ни на один удар.
#[test]
fn repair_is_free() {
    let mut w = world();
    let before = w.resources(0);
    let id = damaged(&mut w, 1_000);
    let p = w.spawn(0, PEASANT, point_of(&w, id, 0));
    w.step(&[Command::Repair {
        units: vec![p],
        target: id,
    }]);
    for _ in 0..100 {
        w.step(&[]);
    }
    assert!(w.building(id).unwrap().hp > 1_000, "ремонт идёт");
    assert_eq!(w.resources(0), before, "ни одного ресурса не списано");
}

/// Ремонт доводит hp до maxhp и снимает приказ (`hp >= maxhp`,
/// unit.script:9443-9455).
#[test]
fn repair_caps_at_maxhp_and_finishes() {
    let mut w = world();
    let id = damaged(&mut w, 4_950); // 50 hp до полного = 3 удара (20+20+20→cap)
    let p = w.spawn(0, PEASANT, point_of(&w, id, 0));
    w.step(&[Command::Repair {
        units: vec![p],
        target: id,
    }]);
    let mut ticks = 0;
    while w.building(id).unwrap().hp < 5_000 {
        w.step(&[]);
        ticks += 1;
        assert!(ticks < 100, "не дочинил");
    }
    assert_eq!(w.building(id).unwrap().hp, 5_000, "ровно maxhp, не выше");
    // Ещё несколько тиков — приказ снят, крестьянин свободен.
    for _ in 0..10 {
        w.step(&[]);
    }
    assert!(
        matches!(w.unit(p).unwrap().order, Order::Idle),
        "приказ ремонта снят на maxhp"
    );
}

/// Целое здание ремонт не принимает: приказ снимается на первом же тике
/// (`hp >= maxhp`).
#[test]
fn healthy_building_rejects_repair() {
    let mut w = world();
    let id = w
        .place_building_forced(0, 0, Map::tile_center(20, 20))
        .expect("здание");
    let p = w.spawn(0, PEASANT, point_of(&w, id, 0));
    w.step(&[Command::Repair {
        units: vec![p],
        target: id,
    }]);
    // Приказ не прижился — цель не повреждена.
    assert!(matches!(w.unit(p).unwrap().order, Order::Idle));
}

/// Спека `walls.md` §12.6: темп ремонта — 20 hp за период удара 137/16 тика
/// (0.428125 с), то есть **46.7 hp/с** одним крестьянином. Замер оригинала —
/// 20 hp / 0.429 с ≈ 46.6 hp/с (`observed-timings.md` §4.1.1); ближе целым
/// числом шестнадцатых тика при такте 50 мс не подойти.
#[test]
fn repair_rate_is_twenty_hp_per_hit_period() {
    let mut w = world();
    let id = damaged(&mut w, 1_000);
    let p = w.spawn(0, PEASANT, point_of(&w, id, 0));
    w.step(&[Command::Repair {
        units: vec![p],
        target: id,
    }]);
    // Дождаться первого удара — с него и считаем ровно 200 тиков (10 с).
    let start_hp = w.building(id).unwrap().hp;
    while w.building(id).unwrap().hp == start_hp {
        w.step(&[]);
    }
    let base = w.building(id).unwrap().hp;
    for _ in 0..200 {
        w.step(&[]);
    }
    let gained = w.building(id).unwrap().hp - base;
    // 200 тиков / (137/16) = 23.36 периода ⇒ 23 удара по 20 hp.
    assert_eq!(gained, 23 * REPAIR_HP, "23 удара за 10 с");
    assert_eq!(gained % REPAIR_HP, 0, "hp растёт только целыми ударами");
}

/// Спека `walls.md` §12.8 п.25: ПКМ по НЕДОСТРОЮ — это не ремонт, а обычная
/// достройка: `bRepair := TObj(pobj).bbuilt` (onmousedown.inc:730), а удар по
/// недострою идёт по `buildtime`, а не по 20 hp
/// (onaclanimationreachedconstruct.inc:26-41).
#[test]
fn repair_click_on_a_foundation_builds_it_by_buildtime() {
    let mut w = world();
    let id = w
        .place_foundation(0, 0, Map::tile_center(20, 20))
        .expect("фундамент");
    let p = w.spawn(0, PEASANT, point_of(&w, id, 0));
    w.step(&[Command::Repair {
        units: vec![p],
        target: id,
    }]);
    // Приказ есть, и он ТИПА «строить» — недострой чинить нечем.
    assert!(
        matches!(w.unit(p).unwrap().order, Order::Build { repair: false, .. }),
        "приказ стройки, а не ремонта: {:?}",
        w.unit(p).unwrap().order
    );
    let start = w.building(id).unwrap().hp;
    let mut ticks = 0;
    loop {
        w.step(&[]);
        ticks += 1;
        let hp = w.building(id).unwrap().hp;
        if hp != start {
            // `deltahp = round(maxhp · 1.15 / buildtime_arg)` — у `hall`
            // это заведомо не 20 hp ремонта.
            assert_ne!(hp - start, REPAIR_HP, "это стройка, а не ремонт");
            break;
        }
        assert!(ticks < 50, "удар так и не пришёл");
    }
    assert!(w.building(id).unwrap().build_progress > sim::Fx::ZERO);
}

/// Чинят только крестьяне: боевой юнит приказа ремонта не получает
/// (player.script:1164, unit.script:9409).
#[test]
fn only_peasants_repair() {
    let mut w = world();
    let id = damaged(&mut w, 1_000);
    let s = w.spawn(0, SOLDIER, point_of(&w, id, 0));
    w.step(&[Command::Repair {
        units: vec![s],
        target: id,
    }]);
    assert!(
        matches!(w.unit(s).unwrap().order, Order::Idle),
        "солдату ремонт не назначается"
    );
    for _ in 0..50 {
        w.step(&[]);
    }
    assert_eq!(w.building(id).unwrap().hp, 1_000, "здание не чинилось");
}

// ---- Очередь приказов на ремонт (баг владельца 6) -----------------------

/// ПКМ по своему ДОСТРОЕННОМУ зданию — та же строка обработчика, что стройка:
/// `_player_OrderUnitsToBuild(gSelectedObjects, goHnd,
/// (not GetGUIShiftStateShift), (TObj(pobj).bbuilt), true)`
/// (onmousedown.inc:730). Значит Shift дописывает ремонт В ХВОСТ.
#[test]
fn shift_queues_the_repair_order() {
    let mut w = world();
    let id = damaged(&mut w, 1_000);
    let p = w.spawn(0, PEASANT, Map::tile_center(10, 30));
    w.step(&[Command::Move {
        units: vec![p],
        goal: Map::tile_center(10, 40),
        attack: false,
        dir: V2::ZERO,
    }]);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Repair { target: id },
    }]);
    let u = w.unit(p).unwrap();
    assert!(
        matches!(u.order, Order::Move { .. }),
        "движение обязано было уцелеть, а там {:?}",
        u.order
    );
    assert!(
        matches!(sim::orders::slot(u, 1), Order::Build { repair: true, .. }),
        "ремонт обязан был лечь в слот 1, а там {:?}",
        sim::orders::slot(u, 1)
    );
    // Наблюдаемое действие: пока идёт движение, hp не растёт.
    for _ in 0..40 {
        w.step(&[]);
    }
    assert_eq!(
        w.building(id).unwrap().hp,
        1_000,
        "ремонт начался, не дождавшись конца движения"
    );
}

/// M4-worker-stop. Shift меняет текущую работу, сохраняя ношу.
/// После конечного приказа рабочий остаётся на месте.
#[test]
fn shift_repair_or_move_replaces_active_gathering_without_returning() {
    for repair in [false, true] {
        let mut w = world();
        let id = damaged(&mut w, 4_980);
        let node = w.spawn_resource_node(sim::economy::RES_WOOD, Map::tile_center(14, 20), 1000);
        let p = w.spawn(0, PEASANT, Map::tile_center(14, 20));
        w.step(&[Command::Gather {
            units: vec![p],
            node,
        }]);
        for _ in 0..25 {
            w.step(&[]);
        }
        let carry = w.unit(p).unwrap().carry;
        assert!(carry.amount > 0 && !carry.full());
        let order = if repair {
            sim::OrderRequest::Repair { target: id }
        } else {
            sim::OrderRequest::Move {
                goal: Map::tile_center(10, 20),
                attack: false,
                dir: V2::ZERO,
            }
        };
        w.step(&[Command::Enqueue {
            units: vec![p],
            order,
        }]);
        let u = w.unit(p).unwrap();
        assert!(u.queue.is_empty() && !matches!(u.order, Order::Gather { .. }));
        let hits = w.node(node).unwrap().hits;
        for _ in 0..500 {
            w.step(&[]);
        }
        let u = w.unit(p).unwrap();
        assert_eq!(u.carry, carry);
        assert_eq!(w.node(node).unwrap().hits, hits);
        assert!(u.queue.is_empty() && !u.walking);
        if repair {
            assert_eq!(u.order, Order::Idle);
            assert_eq!(w.building(id).unwrap().hp, 5_000);
        } else {
            assert!(matches!(u.order, Order::Move { arrived: true, .. }));
        }
    }
}

/// ПКМ по зданию БЕЗ Shift по-прежнему стирает очередь.
#[test]
fn plain_repair_wipes_the_queue() {
    let mut w = world();
    let id = damaged(&mut w, 1_000);
    let p = w.spawn(0, PEASANT, Map::tile_center(10, 30));
    w.step(&[Command::Move {
        units: vec![p],
        goal: Map::tile_center(10, 40),
        attack: false,
        dir: V2::ZERO,
    }]);
    w.step(&[Command::Repair {
        units: vec![p],
        target: id,
    }]);
    let u = w.unit(p).unwrap();
    assert!(matches!(u.order, Order::Build { repair: true, .. }));
    assert_eq!(sim::orders::len(u), 1, "движение обязано было исчезнуть");
}
