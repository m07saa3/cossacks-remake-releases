//! Shift на приказах ПО ЗДАНИЮ: команда, которую собрал КЛИЕНТ, доезжает до
//! ядра очередным приказом, а не сносом очереди.
//!
//! Правило одно на все ветки ПКМ: `bClearOrders = (not GetGUIShiftStateShift)`
//! — закладка нового здания (`onmousedown.inc:253` →
//! `_player_ConstructBuildingList` → `player.script:1562`), достройка и ремонт
//! (`:730` → `_player_OrderUnitsToBuild` → `unit.script:9371`), вход в шахту
//! (`:737` → `_player_OrderUnitsToGoInside` → `player.script:1340`). Внутренняя
//! механика очереди проверена в ядре (`crates/sim/tests/construction.rs`); тут
//! проверяется ШОВ — [`client::logic::orders::queued`] отдаёт ровно тот
//! `Enqueue`, который ядро понимает.

use client::logic::orders::queued;
use sim::class::USAGE_PEASANT;
use sim::economy::RES_WOOD;
use sim::{BuildingClass, Command, Footprint, Map, Order, UnitClass, World, NUM_RESOURCES, V2};

const CLASS_PEASANT: u16 = 0;
const CLASS_HOUSE: u16 = 0;

/// Классы юнитов: крестьянин (`usage = gc_obj_usage_peasant`) — только он
/// умеет строить (`_unit_UnitsCanBuild`).
fn unit_classes() -> Vec<UnitClass> {
    let mut cs = sim::scenario::m1_classes();
    let mut peasant = cs.remove(0);
    peasant.sid = "peaaus".into();
    peasant.usage = USAGE_PEASANT;
    peasant.weapon = None;
    vec![peasant]
}

/// `aushou` (unit.script:2403), урезанный до того, что нужно тесту: цена и
/// маска, по которой считаются точки строителя.
fn house() -> BuildingClass {
    let mut c = BuildingClass::simple("aushou", 4000, Footprint::rect(2, 2));
    c.price = [0, 100, 100, 0, 0, 0];
    c.buildtime = 100;
    c.build_ticks = 625;
    c.cost_percent = 10_400;
    c
}

fn world() -> World {
    let mut w =
        World::new(9, Map::open(48, 48), unit_classes()).with_building_classes(vec![house()]);
    w.set_resources(0, [10_000; NUM_RESOURCES]);
    w
}

/// Последний живой слот зданий — только что заложенный котлован.
fn last_building(w: &World) -> sim::BuildingId {
    let (i, b) = w
        .buildings
        .iter()
        .enumerate()
        .rev()
        .find(|(_, b)| b.alive)
        .expect("фундамент не создан");
    sim::BuildingId {
        index: i as u32,
        generation: b.generation,
    }
}

/// Крестьянин с приказом идти; клиент шлёт Shift-закладку — движение остаётся
/// приказом №0, стройка ложится в слот 1, котлован всё равно ставится и цена
/// списывается (Shift на закладку не влияет, player.script:1490-1499).
#[test]
fn shift_construct_from_the_client_lands_behind_the_move() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(10, 10));
    w.step(&[Command::Move {
        units: vec![p],
        goal: Map::tile_center(10, 30),
        attack: false,
        dir: V2::ZERO,
    }]);

    let cmd = queued(Command::Construct {
        owner: 0,
        class: CLASS_HOUSE,
        pos: Map::tile_center(20, 20),
        builders: vec![p],
    });
    assert!(
        matches!(cmd, Command::Enqueue { .. }),
        "клиент обязан завернуть закладку в Enqueue, а собрал {cmd:?}"
    );
    w.step(&[cmd]);

    let u = w.unit(p).unwrap();
    assert!(
        matches!(u.order, Order::Move { .. }),
        "движение обязано остаться приказом №0, а там {:?}",
        u.order
    );
    assert!(
        matches!(sim::orders::slot(u, 1), Order::Build { .. }),
        "стройка обязана лечь в слот 1, а там {:?}",
        sim::orders::slot(u, 1)
    );
    assert_eq!(w.resources(0)[RES_WOOD as usize], 9_900, "цена списана");
    assert!(w.buildings.iter().any(|b| b.alive && !b.built));
}

/// Без Shift клиент шлёт ту же закладку как есть — очередь стирается
/// (`bClearOrders = True`).
#[test]
fn plain_construct_from_the_client_still_wipes_the_queue() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(10, 10));
    w.step(&[Command::Move {
        units: vec![p],
        goal: Map::tile_center(10, 30),
        attack: false,
        dir: V2::ZERO,
    }]);
    w.step(&[Command::Construct {
        owner: 0,
        class: CLASS_HOUSE,
        pos: Map::tile_center(20, 20),
        builders: vec![p],
    }]);
    let u = w.unit(p).unwrap();
    assert!(matches!(u.order, Order::Build { .. }));
    assert_eq!(sim::orders::len(u), 1, "движение обязано было исчезнуть");
}

/// Два Shift-приказа подряд доезжают до ядра В ПОРЯДКЕ ОТПРАВКИ: закладка
/// нового дома, затем достройка уже стоящего котлована.
#[test]
fn two_shift_orders_reach_the_core_in_order() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(10, 10));
    // Котлован, который крестьянин потом пойдёт достраивать (ставит его
    // ДРУГОЙ крестьянин, чтобы очередь первого была пуста).
    let other = w.spawn(0, CLASS_PEASANT, Map::tile_center(30, 30));
    w.step(&[Command::Construct {
        owner: 0,
        class: CLASS_HOUSE,
        pos: Map::tile_center(30, 32),
        builders: vec![other],
    }]);
    let site = last_building(&w);

    // Приказ 1 — Shift-движение (уже работавшая ветка), приказ 2 — Shift-
    // закладка, приказ 3 — Shift-достройка чужого котлована.
    w.step(&[queued(Command::Move {
        units: vec![p],
        goal: Map::tile_center(10, 20),
        attack: false,
        dir: V2::ZERO,
    })]);
    w.step(&[queued(Command::Construct {
        owner: 0,
        class: CLASS_HOUSE,
        pos: Map::tile_center(14, 14),
        builders: vec![p],
    })]);
    w.step(&[queued(Command::Build {
        units: vec![p],
        target: site,
    })]);

    let u = w.unit(p).unwrap();
    assert_eq!(sim::orders::len(u), 3, "три приказа обязаны стоять рядом");
    assert!(
        matches!(sim::orders::slot(u, 0), Order::Move { .. }),
        "слот 0: {:?}",
        sim::orders::slot(u, 0)
    );
    assert!(
        matches!(sim::orders::slot(u, 1), Order::Build { .. }),
        "слот 1: {:?}",
        sim::orders::slot(u, 1)
    );
    assert!(
        matches!(sim::orders::slot(u, 2), Order::Build { .. }),
        "слот 2: {:?}",
        sim::orders::slot(u, 2)
    );
    // Слоты 1 и 2 — РАЗНЫЕ стройки: сначала свой новый дом, потом чужой
    // котлован, порядок ровно тот, в котором клиент их отправил.
    assert_ne!(
        format!("{:?}", sim::orders::slot(u, 1)),
        format!("{:?}", sim::orders::slot(u, 2)),
        "второй Shift-приказ не должен был затереть первый"
    );
}

/// Цепочка котлованов: два Shift-клика по земле дают ДВА фундамента и два
/// приказа `Build` в очереди одного крестьянина — панель заново не
/// открывается (`onmousedown.inc:253-256`, спека `build-ghost.md` §6.2).
/// Условие «режим гаснет?» живёт в клиенте (`unitpanel::placing_ends`) и
/// проверено его тестами; тут — шов с ядром.
#[test]
fn two_shift_clicks_make_two_foundations_and_two_queued_orders() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(10, 10));
    for (i, tile) in [(20, 20), (24, 20)].into_iter().enumerate() {
        w.step(&[queued(Command::Construct {
            owner: 0,
            class: CLASS_HOUSE,
            pos: Map::tile_center(tile.0, tile.1),
            builders: vec![p],
        })]);
        assert_eq!(
            w.buildings.iter().filter(|b| b.alive && !b.built).count(),
            i + 1,
            "клик №{} обязан оставить свой котлован",
            i + 1
        );
    }
    let u = w.unit(p).unwrap();
    assert!(
        matches!(u.order, Order::Build { .. }),
        "первая стройка — приказ №0, а там {:?}",
        u.order
    );
    assert!(
        matches!(sim::orders::slot(u, 1), Order::Build { .. }),
        "вторая обязана встать В ХВОСТ, а там {:?}",
        sim::orders::slot(u, 1)
    );
    // Цена списана за оба котлована: Shift экономии не даёт
    // (второй дороже на `costpercent`, player.script:1490-1499).
    assert!(
        w.resources(0)[RES_WOOD as usize] < 9_900,
        "второй фундамент тоже оплачен: {}",
        w.resources(0)[RES_WOOD as usize]
    );
}
