//! Регрессии обхода заблокированных полуклеток, M4-building-detour §5.

use sim::map::{Layer, TAG_BUILDING};
use sim::scenario::{m1_classes, CLASS_PIKEMAN};
use sim::snapshot::{load, save, state_hash};
use sim::{Command, Fx, Map, Order, UnitId, World, V2};

fn point(x: i32, y: i32) -> V2 {
    V2::new(Fx::from_num(x) / 1000, Fx::from_num(y) / 1000)
}

fn building(bounds: (i32, i32, i32, i32)) -> Map {
    let (left, top, right, bottom) = bounds;
    let mut map = Map::open(24, 24);
    for x in left..=right {
        for y in top..=bottom {
            map.set_tag(x, y, Layer::Units, TAG_BUILDING);
        }
    }
    map
}

fn personal_move(world: &mut World, id: UnitId, goal: V2, field: V2, attack: bool) {
    sim::orders::add(
        &mut world.units[id.index as usize],
        Order::Move {
            goal,
            field,
            attack,
            dir: V2::from_int(1, 0),
            arrived: false,
            loose_slot: true,
            landing: false,
            runaway: false,
        },
        true,
        false,
    );
}

fn assert_outside_building(world: &World, id: UnitId) {
    let unit = world.unit(id).unwrap();
    assert_ne!(world.map.tag_at(unit.pos, Layer::Units), TAG_BUILDING);
    assert!(unit.chase.is_none());
}

fn assert_arrived(world: &World, id: UnitId, goal: V2) {
    let unit = world.unit(id).unwrap();
    assert_eq!(unit.pos, goal);
    assert!(matches!(unit.order, Order::Move { arrived: true, .. }));
    assert!(!unit.walking);
}

#[test]
fn move_command_reaches_its_assigned_slot_around_a_building() {
    for attack in [false, true] {
        let mut world = World::new(1, building((22, 20, 23, 21)), m1_classes());
        let start = point(10750, 10250);
        let id = world.spawn(0, CLASS_PIKEMAN, start);
        world.step(&[Command::Move {
            units: vec![id],
            goal: point(12750, 10250),
            attack,
            dir: V2::ZERO,
        }]);
        let Order::Move { goal, dir, .. } = world.unit(id).unwrap().order else {
            panic!("приказ должен назначить личное место");
        };
        assert_outside_building(&world, id);
        let mut left_initial_line = false;
        for _ in 1..200 {
            world.step(&[]);
            assert_outside_building(&world, id);
            left_initial_line |= world.unit(id).unwrap().pos.y != start.y;
        }
        assert!(left_initial_line);
        assert_arrived(&world, id, goal);
        let facing = world.unit(id).unwrap().facing.norm();
        // Допуск завершения доворота, data/objects/ref/refunit.prop:192.
        assert!(facing.x * dir.x + facing.y * dir.y >= sim::rotate::cos_deg(Fx::from_num(10)));
    }
}

#[test]
fn move_reaches_the_slot_when_the_group_anchor_is_on_the_near_side() {
    let mut world = World::new(1, building((22, 20, 23, 21)), m1_classes());
    let start = point(10750, 10250);
    let goal = point(12750, 10250);
    let id = world.spawn(0, CLASS_PIKEMAN, start);
    personal_move(&mut world, id, goal, point(10250, 10750), false);
    let mut left_initial_line = false;
    for _ in 0..200 {
        world.step(&[]);
        assert_outside_building(&world, id);
        left_initial_line |= world.unit(id).unwrap().pos.y != start.y;
    }
    assert!(left_initial_line);
    assert_arrived(&world, id, goal);
}

#[test]
fn personal_detour_continues_across_the_formation_boundary() {
    for attack in [false, true] {
        let (bounds, start, goal, field) = if attack {
            (
                (18, 16, 23, 25),
                point(7976, 11926),
                point(14378, 11233),
                point(14641, 7612),
            )
        } else {
            (
                (18, 16, 25, 21),
                point(7412, 10898),
                point(15217, 9167),
                point(13246, 6567),
            )
        };
        let mut classes = m1_classes();
        classes[CLASS_PIKEMAN as usize].radius = Fx::from_num(9) / 32;
        let mut world = World::new(1, building(bounds), classes);
        let id = world.spawn(0, CLASS_PIKEMAN, start);
        if attack {
            for (x, y) in [(8965, 9128), (12061, 10424), (12297, 13499), (8084, 9214)] {
                world.spawn(0, CLASS_PIKEMAN, point(x, y));
            }
        }
        personal_move(&mut world, id, goal, field, attack);
        for _ in 0..30 {
            world.step(&[]);
            assert_outside_building(&world, id);
        }
        let mut restored = load(&save(&world).unwrap()).unwrap();
        for _ in 30..600 {
            world.step(&[]);
            restored.step(&[]);
            assert_outside_building(&world, id);
            assert_outside_building(&restored, id);
        }
        assert_arrived(&world, id, goal);
        assert_arrived(&restored, id, goal);
        assert_eq!(state_hash(&world), state_hash(&restored));
    }
}

#[test]
fn unreachable_slot_stops_while_a_budget_wait_preserves_the_order_and_queue() {
    use sim::map::half_cell_center;

    let mut map = Map::open(24, 24);
    let mut slots = Vec::new();
    for (x, y) in [(22, 18), (22, 28)] {
        for dx in -1..=1 {
            for dy in -1..=1 {
                if (dx, dy) != (0, 0) {
                    map.set_tag(x + dx, y + dy, Layer::Units, TAG_BUILDING);
                }
            }
        }
        let pos = half_cell_center(x - 2, y);
        let goal = half_cell_center(x, y);
        assert!(!map.blocked_at(goal));
        slots.push((pos, goal));
    }
    let mut world = World::new(1, map, m1_classes());
    let units: Vec<_> = slots
        .into_iter()
        .map(|(pos, goal)| {
            let id = world.spawn(0, CLASS_PIKEMAN, pos);
            personal_move(&mut world, id, goal, goal, false);
            let unit = &mut world.units[id.index as usize];
            let move_order = unit.order;
            let deferred = Order::AttackPoint { point: pos };
            assert!(sim::orders::add(unit, deferred, false, false));
            (id, pos, move_order, deferred)
        })
        .collect();

    world.step(&[]);
    let stopped = world.unit(units[0].0).unwrap();
    assert_eq!(stopped.pos, units[0].1);
    assert_eq!(stopped.order, Order::Idle);
    assert!(stopped.queue.is_empty());
    assert!(!stopped.walking);

    let (id, pos, move_order, deferred) = units[1];
    let waiting = world.unit(id).unwrap();
    assert_eq!(waiting.pos, pos);
    assert_eq!(waiting.order, move_order);
    assert_eq!(waiting.queue, vec![deferred]);

    world.step(&[]);
    let stopped = world.unit(id).unwrap();
    assert_eq!(stopped.pos, pos);
    assert_eq!(stopped.order, Order::Idle);
    assert!(stopped.queue.is_empty());
    assert!(!stopped.walking);
}
