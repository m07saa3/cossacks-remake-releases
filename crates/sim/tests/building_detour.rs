//! Регрессии обхода заблокированных полуклеток, M4-building-detour §5.

use sim::map::{half_cell_center, Layer, TAG_BUILDING};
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

fn queued_slot(world: &mut World, y: i32, field: V2) -> (UnitId, Order, Order) {
    let pos = half_cell_center(20, y);
    let id = world.spawn(0, CLASS_PIKEMAN, pos);
    personal_move(world, id, half_cell_center(22, y), field, false);
    let unit = &mut world.units[id.index as usize];
    let deferred = Order::AttackPoint { point: pos };
    assert!(sim::orders::add(unit, deferred, false, false));
    (id, unit.order, deferred)
}

#[test]
fn isolated_group_slots_move_to_replacements_without_losing_the_queue() {
    let mut map = Map::open(24, 24);
    for y in [18, 28] {
        for dx in -1..=1 {
            for dy in -1..=1 {
                if (dx, dy) != (0, 0) {
                    map.set_tag(22 + dx, y + dy, Layer::Units, TAG_BUILDING);
                }
            }
        }
        assert!(!map.blocked_at(half_cell_center(22, y)));
    }
    let mut world = World::new(1, map, m1_classes());
    let units = [18, 28].map(|y| queued_slot(&mut world, y, half_cell_center(22, y)));
    let step =
        world.classes[CLASS_PIKEMAN as usize].speed * (Fx::ONE / Fx::from_num(sim::TICK_RATE));
    world.step(&[]);
    for (y, (id, mut order, deferred)) in [18, 28].into_iter().zip(units) {
        let Order::Move { goal, .. } = &mut order else {
            unreachable!()
        };
        // M4-shared-goal: при равном расстоянии выбирается меньшая строка.
        // К ней ведёт обход слева от здания, поэтому первый шаг строго вверх.
        *goal = half_cell_center(22, y - 2);
        let unit = world.unit(id).unwrap();
        assert_eq!(unit.order, order);
        assert_eq!(unit.queue, [deferred]);
        assert_eq!(unit.pos, half_cell_center(20, y) - V2::new(Fx::ZERO, step));
        assert!(unit.walking);
    }
}

#[test]
fn unreachable_slot_stops_while_a_budget_wait_preserves_the_order_and_queue() {
    // У целей есть свободные соседи. Стена отделяет их от бойцов,
    // поэтому нужны два разных полных поля для проверки достижимости.
    let map = building((21, 0, 21, 47));
    let mut world = World::new(1, map, m1_classes());
    let (first, _, _) = queued_slot(&mut world, 18, half_cell_center(22, 18));
    let (id, move_order, deferred) = queued_slot(&mut world, 28, half_cell_center(22, 28));
    let pos = half_cell_center(20, 28);

    world.step(&[]);
    let stopped = world.unit(first).unwrap();
    assert_eq!(stopped.pos, half_cell_center(20, 18));
    assert_eq!(stopped.order, Order::Idle);
    assert!(stopped.queue.is_empty());
    assert!(!stopped.walking);

    let waiting = world.unit(id).unwrap();
    assert_eq!(waiting.pos, pos);
    assert_eq!(waiting.order, move_order);
    assert_eq!(waiting.queue, [deferred]);
    assert!(waiting.walking);

    let mut restored = load(&save(&world).unwrap()).unwrap();
    world.step(&[]);
    restored.step(&[]);
    assert_eq!(state_hash(&world), state_hash(&restored));
    let stopped = world.unit(id).unwrap();
    assert_eq!(stopped.pos, pos);
    assert_eq!(stopped.order, Order::Idle);
    assert!(stopped.queue.is_empty());
    assert!(!stopped.walking);
}

#[test]
fn two_personal_slots_share_the_long_detour_around_a_building() {
    let mut map = Map::open(32, 32);
    // Проход за пределами обоих локальных окон. Якорь связан с обеими целями.
    for y in 0..=52 {
        map.set_tag(21, y, Layer::Units, TAG_BUILDING);
    }
    let mut world = World::new(1, map, m1_classes());
    let field = half_cell_center(24, 24);
    let units = [18, 28].map(|y| queued_slot(&mut world, y, field));
    world.step(&[]);
    for (y, (id, order, deferred)) in [18, 28].into_iter().zip(units) {
        let unit = world.unit(id).unwrap();
        assert_eq!(unit.order, order);
        assert_eq!(unit.queue, [deferred]);
        assert!(unit.pos.y > half_cell_center(20, y).y);
        assert!(unit.walking);
    }
    let mut arrived = [false; 2];
    for _ in 0..600 {
        world.step(&[]);
        for (i, (id, order, deferred)) in units.into_iter().enumerate() {
            assert_outside_building(&world, id);
            if arrived[i] {
                continue;
            }
            let Order::Move { goal, .. } = order else {
                unreachable!()
            };
            let unit = world.unit(id).unwrap();
            assert_eq!(unit.queue, [deferred]);
            if unit.pos == goal {
                assert_arrived(&world, id, goal);
                arrived[i] = true;
            }
        }
        if arrived == [true; 2] {
            return;
        }
    }
    panic!("не все бойцы дошли до личных мест");
}
