//! Ручное управление крестьянами (M4-worker-stop, 23.12.2026).
//!
//! У оригинала `_ai_GainResourcesByPeasants` для человека включается
//! советником (progresseconomicai.inc:3876). В ремейке после завершения
//! конечных приказов и Stop игрок сам назначает следующую работу.

use sim::ai::AI_PERIOD;
use sim::economy::{RES_FOOD, RES_STONE, RES_WOOD};
use sim::nation::ai_role;
use sim::{
    BuildingClass, Command, Footprint, Map, NodeId, Order, OrderRequest, UnitClass, UnitId, World,
    V2,
};

fn sid_of(role: u8) -> String {
    sim::nation::build(0)
        .members
        .iter()
        .skip(1)
        .find(|m| m.airole == role)
        .unwrap_or_else(|| panic!("у Австрии нет члена с ролью {role}"))
        .sid
        .clone()
}

fn classes() -> Vec<UnitClass> {
    let mut c = sim::scenario::m1_classes()[0].clone();
    c.sid = sid_of(ai_role::PEASANT);
    c.usage = sim::class::USAGE_PEASANT;
    c.weapon = None;
    vec![c]
}

fn building(role: u8) -> BuildingClass {
    let mut c = BuildingClass::simple(&sid_of(role), 1000, Footprint::rect(2, 2));
    c.usage = match role {
        ai_role::MILL => 1,   // gc_obj_usage_mill
        ai_role::CENTER => 3, // gc_obj_usage_center
        _ => 0,
    };
    if role == ai_role::CENTER {
        c.resource_base[RES_WOOD as usize] = true;
    }
    c
}

fn class_of(w: &World, role: u8) -> u16 {
    let sid = sid_of(role);
    w.building_classes
        .iter()
        .position(|c| c.sid == sid)
        .expect("класс есть") as u16
}

/// Сцена с обеими половинами прежнего гейта советника: ратуша и мельница.
/// Второй игрок удерживает матч активным, в том числе без ботов.
fn human_world() -> (World, UnitId, NodeId) {
    let mut w = World::new(11, Map::open(96, 96), classes());
    w.building_classes = [ai_role::MILL, ai_role::CENTER, ai_role::HOUSE]
        .into_iter()
        .map(building)
        .collect();
    w.building_classes.sort_by(|a, b| a.sid.cmp(&b.sid));
    w.start_match(&[0, 1]);
    w.set_resources(0, [10_000; sim::NUM_RESOURCES]);
    for (role, x) in [(ai_role::CENTER, 20), (ai_role::MILL, 26)] {
        w.place_building_forced(0, class_of(&w, role), V2::from_int(x, 20))
            .expect("здание встало");
    }
    let p = w.spawn(0, 0, V2::from_int(28, 24));
    w.spawn(1, 0, V2::from_int(90, 90));
    // Достаточно ресурсов для прежнего автоназначения: woodcount > 4,
    // stonecount > 4 (progresseconomicai.inc:851-856).
    let wood = w.spawn_resource_node(RES_WOOD, V2::from_int(40, 20), 400);
    for k in 1..6 {
        w.spawn_resource_node(RES_WOOD, V2::from_int(40 + k % 3, 20 + k / 3), 400);
    }
    for k in 0..6 {
        w.spawn_resource_node(RES_STONE, V2::from_int(12 + k % 3, 24 + k / 3), 400);
    }
    w.spawn_resource_node(RES_FOOD, V2::from_int(29, 20), 25_000);
    (w, p, wood)
}

fn step(w: &mut World, ticks: u64) {
    for _ in 0..ticks {
        w.step(&[]);
    }
}

fn gather(w: &mut World, p: UnitId, node: NodeId) {
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    assert!(matches!(w.unit(p).unwrap().order, Order::Gather { .. }));
}

fn assert_idle(w: &World, p: UnitId) {
    let u = w.unit(p).expect("жив");
    assert_eq!(u.order, Order::Idle);
    assert!(u.queue.is_empty());
}

/// Несколько проходов ИИ в обычном матче, в том числе с активным ботом.
#[test]
fn a_human_idle_peasant_is_never_assigned_to_resources() {
    for bot in [false, true] {
        let (mut w, p, _) = human_world();
        w.set_bot(1, bot);
        step(&mut w, AI_PERIOD * 5);
        assert_idle(&w, p);
        assert!(!w.player(0).ai().center_found);
    }
}

#[test]
fn stop_keeps_the_peasant_idle_until_explicit_gather() {
    let (mut w, p, wood) = human_world();
    gather(&mut w, p, wood);
    w.step(&[Command::Stop { units: vec![p] }]);
    let pos = w.unit(p).unwrap().pos;
    step(&mut w, AI_PERIOD * 5);
    assert_idle(&w, p);
    assert_eq!(w.unit(p).unwrap().pos, pos);
    gather(&mut w, p, wood);
}

#[test]
fn builder_stays_at_the_completed_site_without_an_explicit_gather() {
    for queued in [false, true] {
        let (mut w, p, wood) = human_world();
        gather(&mut w, p, wood);
        let class = class_of(&w, ai_role::HOUSE);
        let pos = V2::from_int(36, 28);
        let cmd = if queued {
            Command::Enqueue {
                units: vec![p],
                order: OrderRequest::Construct {
                    owner: 0,
                    class,
                    pos,
                },
            }
        } else {
            Command::Construct {
                owner: 0,
                class,
                pos,
                builders: vec![p],
            }
        };
        w.step(&[cmd]);
        assert!(matches!(w.unit(p).unwrap().order, Order::Build { .. }));
        for _ in 0..1000 {
            w.step(&[]);
            if matches!(w.unit(p).unwrap().order, Order::Idle) {
                break;
            }
        }
        assert!(w.buildings.iter().any(|b| b.class == class && b.built));
        assert_idle(&w, p);
        let at = w.unit(p).unwrap().pos;
        step(&mut w, AI_PERIOD * 5);
        assert_idle(&w, p);
        assert_eq!(w.unit(p).unwrap().pos, at);
    }
}

#[test]
fn two_shift_builds_end_in_manual_idle_even_with_a_bot() {
    let (mut w, p, wood) = human_world();
    w.set_bot(1, true);
    gather(&mut w, p, wood);
    let class = class_of(&w, ai_role::HOUSE);
    for x in [36, 44] {
        w.step(&[Command::Enqueue {
            units: vec![p],
            order: OrderRequest::Construct {
                owner: 0,
                class,
                pos: V2::from_int(x, 28),
            },
        }]);
    }
    assert_eq!(sim::orders::len(w.unit(p).unwrap()), 2);
    for _ in 0..3000 {
        w.step(&[]);
        if w.unit(p).unwrap().order == Order::Idle {
            break;
        }
    }
    let houses = w.buildings.iter().filter(|b| b.class == class && b.built);
    assert_eq!(houses.count(), 2);
    let at = w.unit(p).unwrap().pos;
    for _ in 0..AI_PERIOD * 5 {
        assert_idle(&w, p);
        assert_eq!(w.unit(p).unwrap().pos, at);
        w.step(&[]);
    }
    assert_idle(&w, p);
    gather(&mut w, p, wood);
}

#[test]
fn explicitly_queued_gather_runs_after_construction() {
    let (mut w, p, wood) = human_world();
    let class = class_of(&w, ai_role::HOUSE);
    w.step(&[Command::Construct {
        owner: 0,
        class,
        pos: V2::from_int(36, 28),
        builders: vec![p],
    }]);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: OrderRequest::Gather { node: wood },
    }]);
    for _ in 0..1000 {
        w.step(&[]);
        if matches!(w.unit(p).unwrap().order, Order::Gather { .. }) {
            break;
        }
    }
    assert!(w.buildings.iter().any(|b| b.class == class && b.built));
    step(&mut w, AI_PERIOD * 5);
    assert!(matches!(
        w.unit(p).unwrap().order,
        Order::Gather { kind: RES_WOOD, .. }
    ));
}
