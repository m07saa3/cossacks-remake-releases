//! M4-route-audit. Сухопутные подходы за торцом стены и потеря пути.

use sim::economy::{GatherPhase, RES_WOOD};
use sim::scenario::{m1_classes, m1_store_class};
use sim::snapshot::{load, save, state_hash};
use sim::{
    BuildingClass, Command, Footprint, Fx, Map, Order, Target, UnitId, World, NUM_RESOURCES, V2,
};

fn pos(x: i32, y: i32) -> V2 {
    Map::tile_center(x, y)
}

fn scene(last: i32) -> World {
    let mut map = Map::open(64, 64);
    for y in 0..=last {
        map.set_blocked(12, y, true);
    }
    let mut classes = m1_classes();
    classes[0].usage = sim::class::USAGE_PEASANT;
    classes[0].weapon = None;
    let mut store = m1_store_class();
    store.clearance = 0;
    let mut w = World::new(1, map, classes).with_building_classes(vec![store]);
    w.set_resources(0, [10000; NUM_RESOURCES]);
    w
}

fn walk_until(w: &mut World, id: UnitId, done: impl Fn(&World) -> bool) -> Fx {
    let mut max_y = w.unit(id).unwrap().pos.y;
    for _ in 0..2000 {
        w.step(&[]);
        let u = w.unit(id).unwrap();
        assert!(!w.map.blocked_at(u.pos));
        max_y = max_y.max(u.pos.y);
        if done(w) {
            return max_y;
        }
    }
    panic!("подход не завершён: {:?}", w.unit(id).unwrap().order);
}

#[test]
fn both_guard_targets_keep_the_order_around_the_wall() {
    for building in [false, true] {
        let mut w = scene(21);
        let id = w.spawn(0, 0, pos(4, 10));
        let target = if building {
            Target::Building(w.place_building(0, 0, pos(20, 10)).unwrap())
        } else {
            Target::Unit(w.spawn(0, 0, pos(20, 10)))
        };
        w.step(&[Command::Guard {
            units: vec![id],
            target,
        }]);
        let max_y = walk_until(
            &mut w,
            id,
            |w| matches!(w.unit(id).unwrap().order, Order::Guard { moving: false, target: t, .. } if t == target),
        );
        assert!(max_y >= Fx::from_num(22));
        let u = w.unit(id).unwrap();
        assert!(u.pos.x > Fx::from_num(12));
        assert!(!u.walking);
        if !building {
            let d = (u.pos - pos(20, 10)).len();
            assert!((d - Fx::ONE / 2).abs() < Fx::ONE / 64);
        }
    }
}

#[test]
fn worker_reaches_the_building_and_both_legs_of_a_wood_trip() {
    for last in [-1, 20, 30] {
        let mut w = scene(last);
        let worker = w.spawn(0, 0, pos(4, 10));
        w.step(&[Command::Construct {
            owner: 0,
            class: 0,
            pos: pos(15, 10),
            builders: vec![worker],
        }]);
        let max_y = walk_until(&mut w, worker, |w| {
            w.buildings[0].hp > sim::construction::FOUNDATION_HP
        });
        assert!(max_y >= Fx::from_num(last + 1));
        assert!(matches!(
            w.unit(worker).unwrap().order,
            Order::Build { working: true, .. }
        ));
        for delivery in [false, true] {
            let mut w = scene(last);
            let worker = w.spawn(0, 0, pos(4, 10));
            let (store, tree) = if delivery {
                (pos(15, 10), pos(5, 10))
            } else {
                (pos(7, 14), pos(15, 10))
            };
            let store = w.place_building(0, 0, store).unwrap();
            let node = w.spawn_resource_node(RES_WOOD, tree, 1000);
            w.step(&[Command::Gather {
                units: vec![worker],
                node,
            }]);
            let max_y = walk_until(&mut w, worker, |w| {
                matches!(w.unit(worker).unwrap().order, Order::Gather {
                    phase: GatherPhase::ToStore { store: Some(s) }, ..
                } if s == store)
            });
            let max_y = max_y.max(walk_until(&mut w, worker, |w| {
                w.resources(0)[RES_WOOD as usize] > 10000
            }));
            assert!(max_y >= Fx::from_num(last + 1));
            assert_eq!(w.unit(worker).unwrap().carry.amount, 0);
        }
    }
}

#[test]
fn center_exit_shares_the_distant_route_but_keeps_the_resource_goal() {
    use sim::economy::RES_STONE;
    use sim::map::half_cell_center;

    let mut w = scene(-1);
    w.map = Map::open(256, 64);
    w.classes[0].speed = Fx::from_num(3) / 2;
    w.classes[0].build_ticks = 1;
    let center = &mut w.building_classes[0];
    // algcen.prop:46–57, objcustom.cfg:7731–7742.
    center.footprint = Footprint::from_mask(
        &[
            "000000011000",
            "000000111100",
            "000001111110",
            "000011111111",
            "000111111111",
            "001111111110",
            "011111111100",
            "011111111000",
            "011111110000",
            "001111100000",
            "000000000000",
        ]
        .map(String::from),
    );
    center.exit_points = vec![
        V2::new(Fx::lit("1.25"), Fx::lit("-0.73")),
        V2::new(Fx::lit("2.53"), Fx::lit("0.55")),
    ];
    center.exit_point = center.exit_points[1];
    center.exit_point_prev = Some(center.exit_points[0]);
    center.produces = vec![sim::production::ProduceEntry::new(0, 0, 0)];
    center.farm = 100;
    let id = w.place_building(0, 0, half_cell_center(476, 29)).unwrap();
    w.place_building(0, 0, half_cell_center(475, 54)).unwrap();
    let rally = V2::new(Fx::lit("236.6036987305"), Fx::lit("35.2878837585"));
    let goal = V2::new(Fx::lit("237.736"), Fx::lit("36.521"));
    let node = w.spawn_resource_node(RES_STONE, goal, 1000);
    w.step(&[
        Command::SetRally {
            buildings: vec![id],
            pos: rally,
        },
        Command::Produce {
            buildings: vec![id],
            class: 0,
            amount: 1,
        },
    ]);
    for _ in 0..40 {
        if !w.units.is_empty() {
            break;
        }
        w.step(&[]);
    }
    assert!(matches!(w.units[0].order, Order::LeaveBuilding { .. }));
    assert!(matches!(w.units[0].queue.as_slice(), [Order::Gather { point, .. }] if *point == goal));
    for _ in 0..26 {
        w.step(&[]);
    }
    let exit = w.units[0].pos;
    assert_eq!(exit, sim::production::exit_point(&w, id.index as usize));
    assert!(
        matches!(w.units[0].order, Order::Gather { node: n, goal: g, .. } if n == node && g == goal)
    );
    assert!(w.units[0].walking);

    // Как в повторе на 7843, другие рабочие запрашивают соседние цели
    // за препятствием. Одного нового поля хватает всем в одном тике.
    let mut starts = vec![exit];
    for x in 232..=237 {
        let start = pos(238, x - 225);
        let worker = w.spawn(0, 0, start);
        let target = pos(x, 34);
        let node = w.spawn_resource_node(RES_STONE, target, 1000);
        w.units[worker.index as usize].order = Order::Gather {
            node,
            point: target,
            kind: RES_STONE,
            phase: GatherPhase::ToNode,
            cooldown: 0,
            goal: target,
            stop: false,
            hitting: false,
            stand: 0,
        };
        starts.push(start);
    }
    w.step(&[]);
    for (u, start) in w.units.iter().zip(starts) {
        assert_ne!(u.pos, start);
        assert!(!w.map.blocked_at(u.pos));
    }
    let mut copy = load(&save(&w).unwrap()).unwrap();
    for _ in 0..600 {
        w.step(&[]);
        copy.step(&[]);
        let worker = &w.units[0];
        assert!(!w.map.blocked_at(worker.pos));
        if worker.carry.amount > 0 {
            assert_eq!(state_hash(&w), state_hash(&copy));
            return;
        }
    }
    panic!("крестьянин не начал добычу");
}

#[test]
fn distant_worker_falls_back_to_the_personal_field_across_a_cut_anchor() {
    let mut w = scene(30);
    // Якорь ячейки 32..40 расположен по другую сторону сплошной стены.
    for y in 0..64 {
        w.map.set_blocked(35, y, true);
    }
    let worker = w.spawn(0, 0, pos(4, 10));
    let goal = pos(34, 10);
    let node = w.spawn_resource_node(RES_WOOD, goal, 1000);
    w.step(&[Command::Gather {
        units: vec![worker],
        node,
    }]);
    let max_y = walk_until(&mut w, worker, |w| w.unit(worker).unwrap().carry.amount > 0);
    assert!(max_y >= Fx::from_num(31));
    assert!(w.unit(worker).unwrap().pos.x < Fx::from_num(35));
}

#[test]
fn repeated_gather_with_full_load_goes_to_store_without_a_node() {
    let mut w = scene(30);
    let worker = w.spawn(0, 0, pos(4, 10));
    let store = w.place_building(0, 0, pos(15, 10)).unwrap();
    let node = w.spawn_resource_node(RES_WOOD, pos(5, 10), 1000);
    let gather = Command::Gather {
        units: vec![worker],
        node,
    };
    w.step(std::slice::from_ref(&gather));
    walk_until(&mut w, worker, |w| w.unit(worker).unwrap().carry.full());
    w.step(&[gather]);
    let u = w.unit(worker).unwrap();
    assert!(u.carry.full());
    assert!(matches!(u.order, Order::Gather {
        node: sim::world::NodeId::NONE,
        phase: GatherPhase::ToStore { store: Some(s) }, ..
    } if s == store));
    let max_y = walk_until(&mut w, worker, |w| {
        w.resources(0)[RES_WOOD as usize] > 10000
    });
    assert!(max_y >= Fx::from_num(31));
    assert_eq!(w.unit(worker).unwrap().carry.amount, 0);
}

#[test]
fn queued_order_survives_a_lost_track_but_not_an_initial_empty_path() {
    for during_walk in [false, true] {
        let mut w = scene(30);
        // Здание перекрывает оставшийся проход для поля, но не делит
        // топологию по порогу 90. Сверка регионов здесь не срабатывает.
        let mut blocker = BuildingClass::simple("blocker", 1000, Footprint::rect(2, 66));
        blocker.clearance = 0;
        w.building_classes.push(blocker);
        let start = pos(4, 10);
        let id = w.spawn(0, 0, start);
        let target = Target::Unit(w.spawn(0, 0, pos(20, 10)));
        let next = Order::AttackPoint { point: start };
        if !during_walk {
            w.place_building_forced(0, 1, pos(12, 47)).unwrap();
        }
        let u = &mut w.units[id.index as usize];
        assert!(sim::orders::add(
            u,
            Order::Guard {
                target,
                moving: false,
                goal: start
            },
            true,
            false
        ));
        assert!(sim::orders::add(u, next, false, false));
        if during_walk {
            w.step(&[]);
            assert!(w.unit(id).unwrap().walking);
            w = load(&save(&w).unwrap()).unwrap();
            w.place_building_forced(0, 1, pos(12, 47)).unwrap();
        }
        assert_eq!(w.region_at(start), w.region_at(pos(20, 10)));
        w.step(&[]);
        if !during_walk {
            assert_eq!(w.unit(id).unwrap().order, Order::Idle);
            assert!(w.unit(id).unwrap().queue.is_empty());
            continue;
        }
        assert_eq!(w.unit(id).unwrap().order, next);
    }
}

#[test]
fn covered_store_keeps_the_load_and_only_accepts_a_reachable_drop() {
    for radius in [0, 1] {
        let mut w = scene(-1);
        w.building_classes[0].resource_point = Some(V2::from_int(-5, 0));
        let id = w.spawn(0, 0, pos(4, 10));
        let store = w.place_building(0, 0, pos(15, 10)).unwrap();
        let drop = w.building(store).unwrap().pos() + V2::from_int(-5, 0);
        let (x, y) = Map::tile_of(drop);
        for i in x - radius..=x + radius {
            for j in y - radius..=y + radius {
                w.map.set_blocked(i, j, true);
            }
        }
        let node = w.spawn_resource_node(RES_WOOD, pos(5, 10), 1000);
        w.step(&[Command::Gather {
            units: vec![id],
            node,
        }]);
        walk_until(&mut w, id, |w| {
            w.pending_resources(0)[RES_WOOD as usize] > 10000
                || w.unit(id).unwrap().order == Order::Idle
        });
        let u = w.unit(id).unwrap();
        if radius == 0 {
            assert_eq!(u.carry.amount, 0);
            assert!((u.pos - drop).len_sq() < sim::economy::drop_radius_sq());
        } else {
            assert_eq!(u.order, Order::Idle);
            assert_eq!(u.carry.amount, sim::economy::HITS_NEEDED[RES_WOOD as usize]);
            assert_eq!(w.resources(0)[RES_WOOD as usize], 10000);
        }
    }
}

#[test]
fn alternating_guard_requests_do_not_starve_the_last_guard() {
    let mut w = scene(30);
    let mut groups = [Vec::new(), Vec::new()];
    let mut back = [Vec::new(), Vec::new()];
    for (i, y) in (2..=20).step_by(2).enumerate() {
        let id = w.spawn(0, 0, pos(4, y));
        let target = Target::Unit(w.spawn(0, 0, pos(20, y)));
        groups[i % 2].push(Command::Guard {
            units: vec![id],
            target,
        });
        back[i % 2].push(Command::Move {
            units: vec![id],
            goal: pos(4, y),
            attack: false,
            dir: V2::ZERO,
        });
    }
    let id = w.spawn(0, 0, pos(4, 22));
    let target = Target::Unit(w.spawn(0, 0, pos(20, 22)));
    let mut start = groups[0].clone();
    start.push(Command::Guard {
        units: vec![id],
        target,
    });
    w.step(&start);
    let mut restored = load(&save(&w).unwrap()).unwrap();
    for tick in 1..=600 {
        let mut cmds = Vec::new();
        if tick % 20 == 0 {
            let i = (tick / 20) % 2;
            cmds = groups[i].clone();
            cmds.extend(back[1 - i].clone());
        }
        w.step(&cmds);
        restored.step(&cmds);
        assert!(!w.map.blocked_at(w.unit(id).unwrap().pos));
        if tick == 4 {
            assert_eq!(w.unit(id).unwrap().pos, pos(4, 22));
        }
        if tick == 5 {
            assert_ne!(w.unit(id).unwrap().pos, pos(4, 22));
            assert_eq!(state_hash(&w), state_hash(&restored));
        }
    }
    assert_eq!(state_hash(&w), state_hash(&restored));
    assert!(w.unit(id).unwrap().pos.x > Fx::from_num(12));
}

#[test]
fn personal_routes_progress_beyond_the_exact_cache_capacity() {
    let mut w = scene(30);
    let mut ids = Vec::new();
    let mut commands = Vec::new();
    for y in (2..=22).step_by(2) {
        let id = w.spawn(0, 0, pos(4, y));
        let target = Target::Unit(w.spawn(0, 0, pos(20, y)));
        ids.push(id);
        commands.push(Command::Guard {
            units: vec![id],
            target,
        });
    }
    w.step(&commands);
    for _ in 1..=6000 {
        w.step(&[]);
        for &id in &ids {
            let u = w.unit(id).unwrap();
            assert!(!w.map.blocked_at(u.pos));
        }
        if ids.iter().all(|&id| {
            let u = w.unit(id).unwrap();
            u.pos.x > Fx::from_num(12) && matches!(u.order, Order::Guard { moving: false, .. })
        }) {
            return;
        }
    }
    panic!("не все охранники завершили обход");
}

#[test]
fn blocked_field_budget_waits_then_resumes_after_snapshot() {
    let mut w = scene(30);
    let mut guards = Vec::new();
    for y in [10, 12] {
        let id = w.spawn(0, 0, pos(4, y));
        let target = Target::Unit(w.spawn(0, 0, pos(20, y)));
        guards.push((
            id,
            Command::Guard {
                units: vec![id],
                target,
            },
        ));
    }
    w.step(&[guards[0].1.clone(), guards[1].1.clone()]);
    assert_ne!(w.unit(guards[0].0).unwrap().pos, pos(4, 10));
    let waiting = w.unit(guards[1].0).unwrap();
    assert_eq!(waiting.pos, pos(4, 12));
    assert!(matches!(waiting.order, Order::Guard { moving: true, .. }));
    let mut restored = load(&save(&w).unwrap()).unwrap();
    for _ in 0..1200 {
        w.step(&[]);
        restored.step(&[]);
    }
    assert_eq!(state_hash(&w), state_hash(&restored));
    for (id, _) in guards {
        let u = w.unit(id).unwrap();
        assert!(u.pos.x > Fx::from_num(12));
        assert!(matches!(u.order, Order::Guard { moving: false, .. }));
    }
}
