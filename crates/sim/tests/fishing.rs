//! N-K85. Диспетчер, производство, движение, казна и статистика через World::step.

use sim::building::{BuildingClass, BuildingId, Footprint, USAGE_PORT};
use sim::class::{FishingStats, MEDIA_WATER};
use sim::economy::{RES_FOOD, RES_WOOD};
use sim::map::TAG_WATER;
use sim::naval::{self, USAGE_FISHER};
use sim::production::{self, ProduceEntry};
use sim::scenario::{self, CLASS_BOAT};
use sim::world::{Order, UnitId};
use sim::{classgen, saveload, snapshot, upgrade, Command, Fx, Map, World, NUM_RESOURCES, V2};

const FOOD: usize = RES_FOOD as usize;
const WOOD: usize = RES_WOOD as usize;
const BOAT: UnitId = UnitId {
    index: 0,
    generation: 0,
};
const PORT: BuildingId = BuildingId {
    index: 0,
    generation: 0,
};

fn coast() -> Map {
    let mut map = Map::open(64, 64);
    for z in 80..128 {
        for x in 0..128 {
            map.set_tag_both(x, z, TAG_WATER);
        }
    }
    map
}

fn replay() -> sim::replay::Replay {
    let mut r = scenario::water_march(6000, 7);
    r.map = coast();
    let c = &mut r.classes[CLASS_BOAT as usize];
    c.usage = USAGE_FISHER;
    c.media = MEDIA_WATER;
    c.weapon = None;
    c.weapons.clear();
    c.speed = Fx::from_num(3) / 5;
    c.price = [0, 600, 0, 0, 0, 0];
    c.cost_percent = 10_500;
    c.build_ticks = 800;
    c.fishing = FishingStats {
        rate: 12,
        capacity: 1000,
    };
    let mut port = BuildingClass::simple("eurpor", 2000, Footprint::rect(4, 4));
    port.usage = USAGE_PORT;
    port.farm = 150;
    port.produces = vec![ProduceEntry::new(CLASS_BOAT, 0, 0)];
    r.building_classes = vec![port];
    r.start_resources = vec![[10_000; NUM_RESOURCES]];
    r.commands = vec![
        (
            0,
            Command::PlaceBuilding {
                owner: 0,
                class: 0,
                pos: Map::tile_center(32, 32),
            },
        ),
        (
            1,
            Command::SetRally {
                buildings: vec![PORT],
                pos: Map::tile_center(5, 50),
            },
        ),
        (
            1,
            Command::Produce {
                buildings: vec![PORT],
                class: CLASS_BOAT,
                amount: 1,
            },
        ),
    ];
    r
}

fn step(w: &mut World, ticks: usize) {
    for _ in 0..ticks {
        w.step(&[]);
    }
}

#[test]
fn launch_fish_return_and_replay() {
    let r = replay();
    let mut w = r.world();
    w.step(&[r.commands[0].1.clone()]);
    w.step(&[r.commands[1].1.clone(), r.commands[2].1.clone()]);
    let point = naval::port_resource_point(&w.map, w.building(PORT).unwrap().pos()).unwrap();
    assert_eq!(w.stat(0).res_on_units[WOOD], 600);
    step(&mut w, 798);
    assert!(w.units.is_empty());
    w.step(&[]);
    let u = w.unit(BOAT).unwrap();
    assert_eq!(u.pos, point);
    assert_eq!(u.order, Order::Idle);
    assert!(u.queue.is_empty());
    step(&mut w, 2);
    assert!(
        matches!(w.unit(BOAT).unwrap().order, Order::Fishing { goal: Some(p), .. } if p == point)
    );
    let mut moving = false;
    let mut returning = false;
    let mut restored = None;
    while w.tick < r.ticks {
        w.step(&[]);
        if let Some(copy) = &mut restored {
            step(copy, 1);
        }
        let u = w.unit(BOAT).unwrap();
        if u.walking && u.fish_catch > 0 && u.fish_catch < 1000 {
            moving = true;
            if restored.is_none() {
                let saved = saveload::load(&saveload::save(&w).unwrap()).unwrap();
                let snap = snapshot::load(&snapshot::save(&w).unwrap()).unwrap();
                assert_eq!(snapshot::state_hash(&saved), snapshot::state_hash(&w));
                assert_eq!(snapshot::state_hash(&snap), snapshot::state_hash(&w));
                let mut changed = snap.clone();
                changed.units[0].fish_catch += 1;
                assert_ne!(snapshot::state_hash(&changed), snapshot::state_hash(&w));
                restored = Some(snap);
            }
        }
        if matches!(
            u.order,
            Order::Fishing {
                port: Some(PORT),
                ..
            }
        ) {
            assert_eq!(u.fish_catch, 1000);
            returning = true;
        }
    }
    assert!(moving && returning);
    assert!(w.stat(0).res_total[FOOD] >= 1000);
    assert_eq!(
        w.pending_resources(0)[FOOD],
        10_000 + w.stat(0).res_total[FOOD]
    );
    assert_eq!(
        snapshot::state_hash(&restored.unwrap()),
        snapshot::state_hash(&w)
    );
    let decoded = sim::replay::Replay::decode(&r.encode().unwrap()).unwrap();
    assert_eq!(decoded.final_hash(), snapshot::state_hash(&w));
}

#[test]
fn catch_uses_object_clock_and_survives_stop_and_manual_move() {
    let mut w = replay().world();
    let origin = Map::tile_center(32, 52);
    let boat = w.spawn(0, CLASS_BOAT, origin);
    step(&mut w, 4);
    let u = w.unit(boat).unwrap();
    let Order::Fishing { goal: Some(p), .. } = u.order else {
        panic!("нет цели")
    };
    let distance = (p - origin).len();
    assert!(distance >= Fx::from_num(15) / 2 && distance <= Fx::from_num(45) / 2);
    assert!(u.walking);
    // 25 тактов по 60 мс дают ровно 18, без накопления ошибки округления.
    step(&mut w, 30);
    assert_eq!(w.unit(boat).unwrap().fish_catch, 18);
    w.step(&[Command::Stop { units: vec![boat] }]);
    step(&mut w, 2);
    assert!(matches!(w.unit(boat).unwrap().order, Order::Fishing { .. }));
    assert_eq!(w.unit(boat).unwrap().fish_catch, 18);
    w.step(&[Command::Move {
        units: vec![boat],
        goal: Map::tile_center(35, 52),
        attack: false,
        dir: V2::ZERO,
    }]);
    assert!(matches!(w.unit(boat).unwrap().order, Order::Move { .. }));
    while matches!(w.unit(boat).unwrap().order, Order::Move { .. }) && w.tick < 500 {
        w.step(&[]);
        assert_eq!(w.unit(boat).unwrap().fish_catch, 18);
    }
    step(&mut w, 10);
    assert!(matches!(w.unit(boat).unwrap().order, Order::Fishing { .. }));
    assert!(w.unit(boat).unwrap().fish_catch > 18);
}

#[test]
fn no_water_retries_and_peace_blocks_foreign_cells() {
    let mut w = replay().world();
    let origin = Map::tile_center(32, 52);
    let boat = w.spawn(0, CLASS_BOAT, origin);
    w.set_peacetime_option(11);
    w.start_match(&[0, 1]);
    w.fill_territory(&[(origin, 1)]);
    step(&mut w, 2);
    let mut expected = w.rng.clone();
    for _ in 0..21 {
        expected.next_u64();
    }
    step(&mut w, 1);
    assert_eq!(w.rng.next_u64(), expected.next_u64());
    assert!(matches!(
        w.unit(boat).unwrap().order,
        Order::Fishing { goal: None, .. }
    ));
    step(&mut w, 4);
    assert_eq!(w.unit(boat).unwrap().fish_catch, 0);
    w.fill_territory(&[(origin, 0)]);
    step(&mut w, 5);
    assert!(w.unit(boat).unwrap().walking);
}

#[test]
fn stationary_boat_retargets_only_after_two_seconds() {
    let mut w = replay().world();
    w.classes[CLASS_BOAT as usize].speed = Fx::ZERO;
    let boat = w.spawn(0, CLASS_BOAT, Map::tile_center(32, 52));
    step(&mut w, 4);
    let initial = w.unit(boat).unwrap().order;
    assert!(matches!(initial, Order::Fishing { goal: Some(_), .. }));
    step(&mut w, 36);
    assert_eq!(w.unit(boat).unwrap().stand_ticks, 40);
    assert_eq!(w.unit(boat).unwrap().order, initial);
    w.step(&[]);
    assert_eq!(w.unit(boat).unwrap().order, initial);
    step(&mut w, 2);
    assert_ne!(w.unit(boat).unwrap().order, initial);
    assert_eq!(w.unit(boat).unwrap().fish_catch, 0);
}

#[test]
fn returning_boat_keeps_a_live_port_then_reselects_after_demolition() {
    let mut w = replay().world();
    let west = w.place_building(0, 0, Map::tile_center(14, 32)).unwrap();
    let east = w.place_building(0, 0, Map::tile_center(50, 32)).unwrap();
    let boat = w.spawn(0, CLASS_BOAT, Map::tile_center(20, 52));
    w.units[0].fish_catch = 1000;
    step(&mut w, 3);
    let selected = |w: &World| match w.unit(boat).unwrap().order {
        Order::Fishing { port, .. } => port,
        _ => None,
    };
    assert_eq!(selected(&w), Some(west));
    w.units[0].pos = Map::tile_center(49, 52);
    step(&mut w, 2);
    assert_eq!(selected(&w), Some(west));
    w.demolish_building(west);
    step(&mut w, 2);
    assert_eq!(selected(&w), Some(east));
    assert_eq!(w.units[0].fish_catch, 1000);
    assert_eq!(w.stat(0).res_total[FOOD], 0);
}

#[test]
fn price_rounds_at_pow_and_floor_and_refunds_the_order_count() {
    let mut w = replay().world();
    let port = w.place_building(0, 0, Map::tile_center(32, 32)).unwrap();
    // unit.script:5654–5684, cossacks.exe:0x60e42c, 0x60e1ec.
    // 45 отличает округление основания от точного 105/100, 202 — округление
    // произведения перед Floor от простого целочисленного усечения.
    for (count, wood) in [
        (0, 600),
        (1, 630),
        (45, 5390),
        (115, 164028),
        (202, 11438937),
        (203, 12000000),
        (32000, 12000000),
    ] {
        assert_eq!(
            production::unit_cost_for_count(&w, 0, CLASS_BOAT, count)[WOOD],
            wood
        );
    }
    let mut last = BOAT;
    for i in 0..115 {
        last = w.spawn(0, CLASS_BOAT, Map::tile_center(2 + i % 20, 43 + i / 20));
    }
    w.set_resources(0, [200_000; NUM_RESOURCES]);
    w.step(&[Command::Produce {
        buildings: vec![port],
        class: CLASS_BOAT,
        amount: 1,
    }]);
    assert_eq!(w.building(port).unwrap().orders[0].restype, 115);
    assert_eq!(w.pending_resources(0)[WOOD], 200_000 - 164028);
    w.kill(last);
    assert_eq!(production::unit_cost(&w, 0, CLASS_BOAT)[WOOD], 156217);
    w.step(&[Command::CancelProduce {
        buildings: vec![port],
        class: CLASS_BOAT,
        amount: 1,
    }]);
    assert_eq!(w.pending_resources(0)[WOOD], 200_000);
    assert_eq!(w.stat(0).res_on_units[WOOD], 2 * 164028);
}

fn check_tied_ports(mut w: World, expected: BuildingId) {
    let west = w.buildings[0].pos();
    let east = w.buildings[1].pos();
    let pos = V2::new((west.x + east.x) / 2, Fx::from_num(52));
    assert_eq!((west - pos).len_sq(), (east - pos).len_sq());
    let boat = w.spawn(0, CLASS_BOAT, pos);
    w.units[boat.index as usize].fish_catch = 1000;
    let mut restored = snapshot::load(&snapshot::save(&w).unwrap()).unwrap();
    step(&mut w, 3);
    step(&mut restored, 3);
    assert_eq!(snapshot::state_hash(&w), snapshot::state_hash(&restored));
    assert!(matches!(
        w.unit(boat).unwrap().order,
        Order::Fishing { port: Some(id), .. } if id == expected
    ));
}

#[test]
fn tied_ports_follow_registration_after_slot_reuse_and_completion() {
    let mut w = replay().world();
    let west = Map::tile_center(14, 32);
    let east = Map::tile_center(50, 32);
    let old = w.place_building(0, 0, west).unwrap();
    let second = w.place_building(0, 0, east).unwrap();
    check_tied_ports(w.clone(), second);
    w.demolish_building(old);
    // Принудительная постановка поверх руин изолирует повторное использование слота.
    let replacement = w.place_building_forced(0, 0, west).unwrap();
    assert_eq!(replacement.index, old.index);
    assert_ne!(replacement.generation, old.generation);
    check_tied_ports(w, replacement);

    let mut w = replay().world();
    let first = w.place_foundation(0, 0, west).unwrap();
    let second = w.place_building(0, 0, east).unwrap();
    check_tied_ports(w.clone(), second);
    w.buildings[first.index as usize].hp = w.building_classes[0].maxhp;
    w.step(&[]);
    assert!(w.building(first).unwrap().built);
    check_tied_ports(w, first);
}

#[test]
fn tied_ports_follow_registration_after_capture() {
    let mut w = replay().world();
    w.building_classes[0].bcapture = true;
    let west = w.place_building(1, 0, Map::tile_center(14, 32)).unwrap();
    let east = w.place_building(0, 0, Map::tile_center(50, 32)).unwrap();
    check_tied_ports(w.clone(), east);
    w.spawn(0, scenario::CLASS_PIKEMAN, Map::tile_center(17, 32));
    w.buildings[west.index as usize].capture_timer = 1;
    w.step(&[]);
    assert_eq!(w.building(west).unwrap().owner, 0);
    check_tied_ports(w, west);
}

#[test]
fn full_boat_waits_for_a_built_port_and_unloads_strictly_inside_four() {
    let mut w = replay().world();
    let boat = w.spawn(0, CLASS_BOAT, Map::tile_center(32, 52));
    w.units[0].fish_catch = 1001;
    step(&mut w, 5);
    assert_eq!(w.units[0].fish_catch, 1000);
    assert_eq!(w.stat(0).res_total[FOOD], 0);
    let port = w.place_building(0, 0, Map::tile_center(32, 32)).unwrap();
    let point = naval::port_resource_point(&w.map, w.building(port).unwrap().pos()).unwrap();
    w.units[0].pos = point + V2::new(Fx::ZERO, Fx::from_num(4));
    w.buildings[0].built = false;
    step(&mut w, 2);
    assert_eq!(w.units[0].fish_catch, 1000);
    w.buildings[0].built = true;
    w.units[0].sm_acc = 10;
    w.step(&[]);
    assert_eq!(w.stat(0).res_total[FOOD], 0);
    assert!(matches!(w.units[0].order, Order::Fishing { port: Some(id), .. } if id == port));
    step(&mut w, 2);
    assert_eq!(w.stat(0).res_total[FOOD], 1000);
    assert_eq!(w.unit(boat).unwrap().fish_catch, 0);
    assert!(matches!(
        w.units[0].order,
        Order::Fishing {
            port: None,
            goal: Some(_),
            ..
        }
    ));
}

// Общий eurpor, две страны и настоящие .7 из каталога, без extracted/*.ron.
fn boat_prices() -> (World, BuildingId, BuildingId, u16, u16) {
    let mut r = replay();
    r.building_classes[0].bcapture = true;
    for sid in ["ausaca", "fraaca"] {
        r.building_classes
            .push(BuildingClass::simple(sid, 1000, Footprint::rect(2, 2)));
    }
    r.building_classes.sort_by(|a, b| a.sid.cmp(&b.sid));
    let mut w = r.world();
    w.upgrade_defs = classgen::build_upgrades(&w.building_classes, &w.classes);
    w.upgrade_effects = classgen::build_upgrade_effects();
    w.set_nation(0, 0);
    w.set_nation(1, 1);
    w.set_resources(0, [100_000; NUM_RESOURCES]);
    let local = w.place_building(0, 1, Map::tile_center(50, 32)).unwrap();
    let aus = upgrade::def_index(&w.upgrade_defs, 0, "ausaca.7").unwrap();
    let fra = upgrade::def_index(&w.upgrade_defs, 1, "fraaca.7").unwrap();
    assert_eq!(
        upgrade::access(&w, 0, fra),
        sim::access::Access::NoPrerequisite
    );
    let foreign = w.place_building(1, 1, Map::tile_center(14, 32)).unwrap();
    w.spawn(0, scenario::CLASS_PIKEMAN, Map::tile_center(17, 32));
    w.buildings[foreign.index as usize].capture_timer = 1;
    w.step(&[]);
    let b = w.building(foreign).unwrap();
    assert_eq!((b.owner, b.cid), (0, 1));
    assert_eq!(upgrade::access(&w, 0, fra), sim::access::Access::Ok);
    (w, local, foreign, aus, fra)
}

fn research_local_discount(w: &mut World, aus: u16) {
    let academy = w.place_building(0, 0, Map::tile_center(50, 15)).unwrap();
    w.step(&[Command::Upgrade {
        buildings: vec![academy],
        upgrade: aus,
    }]);
    step(w, 312);
    assert!(w.has_upgrade(0, "ausaca.7"));
}

fn boat_price(w: &World, port: BuildingId) -> i64 {
    production::unit_cost_at(w, w.building(port).unwrap(), CLASS_BOAT)[WOOD]
}

fn order_boats(port: BuildingId, amount: i32) -> Command {
    Command::Produce {
        buildings: vec![port],
        class: CLASS_BOAT,
        amount,
    }
}

fn cancel_boat(port: BuildingId) -> Command {
    Command::CancelProduce {
        buildings: vec![port],
        class: CLASS_BOAT,
        amount: 1,
    }
}

#[test]
fn captured_port_uses_its_country_for_price_and_affordability() {
    let (mut w, local, foreign, aus, _) = boat_prices();
    research_local_discount(&mut w, aus);
    assert_eq!((boat_price(&w, local), boat_price(&w, foreign)), (90, 600));
    w.set_resources(0, [90; NUM_RESOURCES]);
    for (port, allowed) in [(local, true), (foreign, false)] {
        let b = w.building(port).unwrap();
        assert_eq!(production::can_afford_at(&w, b, CLASS_BOAT), allowed);
    }
    w.step(&[order_boats(foreign, 1), order_boats(local, 1)]);
    assert!(w.building(foreign).unwrap().orders.is_empty());
    assert_eq!(w.building(local).unwrap().orders[0].amount, 1);
    assert_eq!(w.pending_resources(0)[WOOD], 0);
    w.step(&[cancel_boat(local)]);
    assert_eq!(w.pending_resources(0)[WOOD], 90);
}

#[test]
fn boat_orders_keep_the_count_at_purchase_and_use_the_current_price_on_cancel() {
    let (mut w, local, foreign, aus, _) = boat_prices();
    research_local_discount(&mut w, aus);
    for (port, price, after_birth) in [(local, 90, (94, 600)), (foreign, 600, (90, 630))] {
        let mut w = w.clone();
        w.set_resources(0, [2000; NUM_RESOURCES]);
        w.step(&[order_boats(port, 1), order_boats(port, 1)]);
        assert_eq!(w.pending_resources(0)[WOOD], 2000 - 2 * price);
        assert_eq!(w.building(port).unwrap().orders[0].amount, 2);
        step(&mut w, 799);
        assert_eq!(
            (boat_price(&w, local), boat_price(&w, foreign)),
            after_birth
        );
        assert_eq!(w.building(port).unwrap().orders[0].restype, 0);
        w.step(&[cancel_boat(port)]);
        assert_eq!(w.pending_resources(0)[WOOD], 2000 - price);
    }
}

#[test]
fn captured_academy_discounts_only_its_country_and_reprices_refunds() {
    let (mut w, local, foreign, aus, fra) = boat_prices();
    let academy = w.place_building(1, 2, Map::tile_center(14, 15)).unwrap();
    w.building_classes[2].bcapture = true;
    w.spawn(0, scenario::CLASS_PIKEMAN, Map::tile_center(16, 15));
    w.buildings[academy.index as usize].capture_timer = 1;
    w.step(&[]);
    assert_eq!(w.building(academy).unwrap().owner, 0);
    w.step(&[
        order_boats(foreign, 1),
        Command::Upgrade {
            buildings: vec![academy],
            upgrade: fra,
        },
    ]);
    assert_eq!(w.building(academy).unwrap().upgrade.unwrap().def, fra);
    assert_eq!(boat_price(&w, foreign), 600);
    step(&mut w, 312);
    assert_eq!(upgrade::access(&w, 0, aus), sim::access::Access::Ok);
    assert_eq!(upgrade::access(&w, 0, fra), sim::access::Access::NotEnabled);
    assert_eq!((boat_price(&w, local), boat_price(&w, foreign)), (600, 90));
    let mut restored = snapshot::load(&snapshot::save(&w).unwrap()).unwrap();
    assert_eq!(snapshot::state_hash(&w), snapshot::state_hash(&restored));
    let before = restored.pending_resources(0)[WOOD];
    restored.step(&[cancel_boat(foreign)]);
    assert_eq!(restored.pending_resources(0)[WOOD], before + 90);
    restored.step(&[order_boats(local, 1)]);
    assert_eq!(restored.pending_resources(0)[WOOD], before + 90 - 600);
    research_local_discount(&mut restored, aus);
    assert_eq!(
        (boat_price(&restored, local), boat_price(&restored, foreign)),
        (90, 90)
    );
    let before = restored.pending_resources(0)[WOOD];
    restored.step(&[cancel_boat(local)]);
    assert_eq!(restored.pending_resources(0)[WOOD], before + 90);
}

#[test]
fn infinite_boat_orders_charge_each_start_at_the_port_price() {
    let (mut w, local, foreign, aus, _) = boat_prices();
    research_local_discount(&mut w, aus);
    w.set_resources(0, [2000; NUM_RESOURCES]);
    w.step(&[order_boats(local, -1), order_boats(foreign, -1)]);
    assert_eq!(w.pending_resources(0)[WOOD], 2000 - 90 - 600);
    step(&mut w, 800);
    assert_eq!(w.pending_resources(0)[WOOD], 2000 - 90 - 600 - 94 - 630);
}

#[test]
fn academy_upgrades_and_prices_use_real_catalogue() {
    let Ok(units) = classgen::SpecDb::load(std::path::Path::new("../../extracted/units.ron"))
    else {
        return;
    };
    let buildings =
        classgen::BuildingDb::load(std::path::Path::new("../../extracted/buildings.ron")).unwrap();
    let mut classes = classgen::build(&units);
    let mut bclasses = classgen::build_buildings(&buildings);
    classgen::attach_production(&mut bclasses, &mut classes);
    let defs = classgen::build_upgrades(&bclasses, &classes);
    let mut w = World::new(7, coast(), classes)
        .with_building_classes(bclasses)
        .with_upgrades(defs)
        .with_upgrade_effects(classgen::build_upgrade_effects());
    w.set_nation(0, 0);
    w.set_resources(0, [100_000; NUM_RESOURCES]);
    let fish = classgen::class_index(&w.classes, "fishboat").unwrap();
    let port = classgen::building_index_for(&w.building_classes, 0, "eurpor").unwrap();
    let academy = classgen::building_index_for(&w.building_classes, 0, "ausaca").unwrap();
    let centre = classgen::building_index_for(&w.building_classes, 0, "auscen").unwrap();
    let get = |sid| upgrade::def_index(&w.upgrade_defs, 0, sid).unwrap();
    let (nets, cheap, fast) = (get("ausaca.5"), get("ausaca.7"), get("ausaca.30"));
    let c = &w.classes[fish as usize];
    assert_eq!(
        c.fishing,
        FishingStats {
            rate: 12,
            capacity: 1000
        }
    );
    assert_eq!(c.usage, USAGE_FISHER);
    assert_eq!(c.sm_interval_ms, 60);
    assert_eq!(c.maxhp, 300);
    assert_eq!(production::hire_ticks_for(&w, 0, fish), 800);
    // unit.script:5652–5690. При десяти живых floor(600 × 1.05^10) = 977.
    for (count, wood) in [(0, 600), (1, 630), (2, 661), (5, 765), (10, 977)] {
        assert_eq!(
            production::unit_cost_for_count(&w, 0, fish, count)[WOOD],
            wood
        );
    }
    let a = w
        .place_building(0, academy, Map::tile_center(15, 15))
        .unwrap();
    w.place_building(0, centre, Map::tile_center(45, 16))
        .unwrap();
    assert_eq!(
        upgrade::access(&w, 0, nets),
        sim::access::Access::NoPrerequisite
    );
    let p = w.place_building(0, port, Map::tile_center(32, 32)).unwrap();
    assert_eq!(upgrade::access(&w, 0, nets), sim::access::Access::Ok);
    w.step(&[Command::Produce {
        buildings: vec![p],
        class: fish,
        amount: 1,
    }]);
    step(&mut w, 799);
    assert_eq!(w.units[0].order, Order::Idle);
    assert_eq!(production::unit_cost(&w, 0, fish)[WOOD], 630);
    let other = w.spawn(0, fish, Map::tile_center(42, 48));
    assert_eq!(production::unit_cost(&w, 0, fish)[WOOD], 661);
    w.kill(other);
    assert_eq!(production::unit_cost(&w, 0, fish)[WOOD], 630);
    w.step(&[Command::Upgrade {
        buildings: vec![a],
        upgrade: nets,
    }]);
    step(&mut w, 312);
    assert_eq!(
        upgrade::obj_base(&w, 0, (false, fish)).unwrap().fishing,
        FishingStats {
            rate: 24,
            capacity: 2000
        }
    );
    assert!(upgrade::obj_base(&w, 1, (false, fish)).is_none());
    // Уже выпущенная лодка собирает 36 еды за 25 тактов по 60 мс.
    let u = &mut w.units[0];
    u.pos = Map::tile_center(32, 52);
    u.order = Order::Fishing {
        goal: Some(Map::tile_center(50, 52)),
        port: None,
        remainder: 0,
        angle: Fx::ZERO,
    };
    u.walking = true;
    u.fish_catch = 0;
    step(&mut w, 30);
    assert_eq!(w.units[0].fish_catch, 36);
    let point = naval::port_resource_point(&w.map, w.building(p).unwrap().pos()).unwrap();
    w.units[0].pos = point;
    w.units[0].fish_catch = 1000;
    step(&mut w, 3);
    assert_eq!(w.stat(0).res_total[FOOD], 0);
    w.units[0].fish_catch = 2000;
    step(&mut w, 2);
    assert_eq!(w.stat(0).res_total[FOOD], 2000);
    for upgrade in [cheap, fast] {
        w.step(&[Command::Upgrade {
            buildings: vec![a],
            upgrade,
        }]);
        step(&mut w, 312);
    }
    assert_eq!(production::unit_cost_for_count(&w, 0, fish, 0)[WOOD], 90);
    assert_eq!(
        production::unit_cost_for_count(&w, 0, fish, 115)[WOOD],
        24604
    );
    assert_eq!(
        production::unit_cost_for_count(&w, 0, fish, 203)[WOOD],
        1800000
    );
    assert_eq!(production::hire_ticks_for(&w, 0, fish), 400);
}
