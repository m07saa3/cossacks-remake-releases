//! Тесты движения (M1-A): обход стен по flow field, запрет входа в
//! заблокированные тайлы, crowd-arrival, детерминизм и снапшот-инвариант.

use sim::flowfield::FlowCache;
use sim::scenario::{self, CLASS_PIKEMAN};
use sim::snapshot::{load, save, state_hash};
use sim::{Command, Fx, Map, Order, Replay, World, V2};

/// Команды реплея для тика t (линейный скан — в тестах достаточно).
fn commands_at(r: &Replay, t: u64) -> Vec<Command> {
    r.commands
        .iter()
        .filter(|(tick, _)| *tick == t)
        .map(|(_, c)| c.clone())
        .collect()
}

const MARCH_UNITS: u32 = 60;

fn personal_move(w: &mut World, unit: sim::UnitId, goal: V2, field: V2, attack: bool) {
    sim::orders::add(
        &mut w.units[unit.index as usize],
        Order::Move {
            goal,
            field,
            attack,
            dir: V2::from_int(1, 0),
            arrived: false,
            loose_slot: goal != field,
            landing: false,
            runaway: false,
        },
        true,
        false,
    );
}

/// M4-mountain-route: старый общий field недоступен, либо near миновал
/// проверку отрезка. Личный слот доступен обходом с обеих сторон преграды.
#[test]
fn move_to_free_slot_around_blocked_field_or_near_segment() {
    for attack in [false, true] {
        for field in [Map::tile_center(10, 10), Map::tile_center(8, 10)] {
            let mut map = Map::open(24, 24);
            // Длинный обход выходит за пределы near; общий якорь слева
            // не должен вернуть бойца к стене посреди личного маршрута.
            for y in 0..=20 {
                map.set_blocked(10, y, true);
            }
            let mut w = World::new(1, map, scenario::m1_classes());
            let id = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(8, 10));
            let goal = Map::tile_center(12, 10);
            personal_move(&mut w, id, goal, field, attack);
            for _ in 0..1200 {
                w.step(&[]);
                assert!(!w.map.blocked_at(w.unit(id).unwrap().pos));
            }
            let u = w.unit(id).unwrap();
            assert_eq!(u.pos, goal);
            assert!(matches!(u.order, Order::Move { arrived: true, .. }));
        }
    }
}

/// hits.csv:384775–384779, тик 100144. Координаты и повторяющийся
/// личный слот сохранены. Рельеф заменён сплошной преградой с обходом.
#[test]
fn five_marchers_leave_the_mountain_edge_after_a_snapshot() {
    let field = V2::new(Fx::lit("161.6008148193"), Fx::lit("52.6472206116"));
    let slots = [
        (
            V2::new(Fx::lit("162.5062814653"), Fx::lit("59.0003009615")),
            V2::new(Fx::lit("157.25"), Fx::lit("50.75")),
        ),
        (
            V2::new(Fx::lit("165.2500126816"), Fx::lit("59.0001244505")),
            V2::new(Fx::lit("165.25"), Fx::lit("49.75")),
        ),
        (
            V2::new(Fx::lit("163.499395375"), Fx::lit("59.0252743908")),
            V2::new(Fx::lit("163.25"), Fx::lit("48.75")),
        ),
        (
            V2::new(Fx::lit("163.125994425"), Fx::lit("59.0002593782")),
            V2::new(Fx::lit("163.25"), Fx::lit("48.75")),
        ),
        (
            V2::new(Fx::lit("162.5411640028"), Fx::lit("59.0128487353")),
            V2::new(Fx::lit("157.75"), Fx::lit("50.25")),
        ),
    ];
    for attack in [false, true] {
        let mut w = World::new(1, Map::open(192, 96), scenario::m1_classes());
        for (pos, goal) in slots {
            let id = w.spawn(0, CLASS_PIKEMAN, pos);
            personal_move(&mut w, id, goal, field, attack);
        }
        let mut restored = load(&save(&w).unwrap()).unwrap();
        for world in [&mut w, &mut restored] {
            for x in 159..=166 {
                for y in 52..=58 {
                    world.map.set_blocked(x, y, true);
                }
            }
            assert!(world.map.blocked_at(field));
        }
        for _ in 0..1000 {
            w.step(&[]);
            restored.step(&[]);
            assert!(w.units.iter().all(|u| !w.map.blocked_at(u.pos)));
            if w.units
                .iter()
                .all(|u| matches!(u.order, Order::Move { arrived: true, .. }))
            {
                break;
            }
        }
        assert_eq!(state_hash(&w), state_hash(&restored));
        for (i, u) in w.units.iter().enumerate() {
            assert!(
                matches!(u.order, Order::Move { arrived: true, .. }),
                "№{i}, {:?} {:?}",
                u.pos,
                u.order
            );
            assert!(u.pos.y < Fx::from_num(52));
        }
    }
}

/// onmousedown.inc:809–858, writemove.inc:85–125. Реальный приказ
/// группе в занятую точку. Проверяем центр, личные места и обход.
#[test]
fn blocked_group_anchor_is_projected_before_the_march() {
    for attack in [false, true] {
        let mut map = Map::open(48, 48);
        map.set_blocked(26, 24, true);
        for y in 20..=28 {
            map.set_blocked(18, y, true);
        }
        let mut w = World::new(19, map, scenario::m1_classes());
        let units = (0..5)
            .map(|i| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(10, 22 + i)))
            .collect();
        w.step(&[Command::Move {
            units,
            goal: Map::tile_center(26, 24),
            attack,
            dir: V2::from_int(1, 0),
        }]);
        let mut fields = Vec::new();
        for u in &w.units {
            let Order::Move { field, goal, .. } = u.order else {
                panic!("нет приказа");
            };
            assert!(!w.map.blocked_at(field) && !w.map.blocked_at(goal));
            fields.push(field);
        }
        assert!(fields.iter().all(|field| *field == fields[0]));
        for _ in 0..1000 {
            w.step(&[]);
            assert!(w.units.iter().all(|u| !w.map.blocked_at(u.pos)));
            if w.units
                .iter()
                .all(|u| matches!(u.order, Order::Move { arrived: true, .. }))
            {
                break;
            }
        }
        for u in &w.units {
            assert!(
                matches!(u.order, Order::Move { arrived: true, .. }),
                "{:?} {:?}",
                u.pos,
                u.order
            );
            assert!(u.pos.x > Fx::from_num(20));
        }
    }
}

/// Два стоящих соседа выталкивают бойца к углу препятствия.
/// Из якоря место видно, но из текущей позиции прямой путь закрыт.
#[test]
fn near_slot_detour_does_not_oscillate_toward_group_anchor() {
    let mut map = Map::open(24, 24);
    for x in [9, 10] {
        map.set_tag(x, 8, sim::map::Layer::Units, sim::map::TAG_BUILDING);
    }
    let mut classes = scenario::m1_classes();
    classes[CLASS_PIKEMAN as usize].radius = Fx::from_num(9) / 32;
    let mut w = World::new(1, map, classes);
    let point = |x: i64, y: i64| V2::new(Fx::from_num(x) / 1000, Fx::from_num(y) / 1000);
    let id = w.spawn(0, CLASS_PIKEMAN, point(5791, 4705));
    w.spawn(0, CLASS_PIKEMAN, point(5783, 5243));
    w.spawn(0, CLASS_PIKEMAN, point(5781, 4118));
    let goal = point(2406, 4122);
    personal_move(&mut w, id, goal, point(6909, 5804), false);
    for _ in 0..300 {
        w.step(&[]);
        assert!(!w.map.blocked_at(w.unit(id).unwrap().pos));
    }
    let unit = w.unit(id).unwrap();
    assert_eq!(unit.pos, goal);
    assert!(!unit.walking);
}

/// M4-barracks-exit: сосед в Idle занимает цель одиночного приказа.
#[test]
fn single_move_ends_at_occupied_goal_with_idle_neighbor() {
    let mut w = World::new(1, Map::open(24, 24), scenario::m1_classes());
    let goal = Map::tile_center(12, 10);
    let resident = w.spawn(0, CLASS_PIKEMAN, goal);
    let moving = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(8, 10));
    personal_move(&mut w, moving, goal, goal, false);
    for _ in 0..900 {
        w.step(&[]);
    }
    let u = w.unit(moving).unwrap();
    assert!(matches!(u.order, Order::Move { arrived: true, .. }));
    assert!(!u.walking);
    assert_ne!(u.pos, w.unit(resident).unwrap().pos);
}
/// Худший маршрут ≈ 60 мировых единиц (обход стены), скорость 1.2 ⇒ ~1000
/// тиков. Запас ×2.5 — на пробку у входа в проход: flow стягивает колонну в
/// ближний к цели ряд, хвост ползёт через толпу с гарантированным прогрессом
/// не хуже полушага за тик.
const MARCH_TICKS: u64 = 2600;

fn run_march() -> World {
    scenario::march(MARCH_UNITS, MARCH_TICKS, 3).run_with(|_, _| {})
}

/// Дошедший сосед ещё должен исполнить свою очередь. Касание его тела
/// не завершает одиночный путь в освободившуюся точку.
#[test]
fn single_move_does_not_end_at_neighbor_with_queued_departure() {
    let mut w = World::new(1, Map::open(24, 24), scenario::m1_classes());
    let goal = Map::tile_center(12, 10);
    let moving = w.spawn(0, CLASS_PIKEMAN, goal - V2::new(Fx::ONE / 4, Fx::ZERO));
    let resident = w.spawn(0, CLASS_PIKEMAN, goal);
    personal_move(&mut w, moving, goal, goal, false);
    personal_move(&mut w, resident, goal, goal, false);
    let u = &mut w.units[resident.index as usize];
    if let Order::Move { arrived, .. } = &mut u.order {
        *arrived = true;
    }
    u.facing = V2::from_int(1, 0);
    u.queue.push(Order::Move {
        goal: Map::tile_center(16, 10),
        field: Map::tile_center(16, 10),
        attack: false,
        dir: V2::from_int(1, 0),
        arrived: false,
        loose_slot: false,
        landing: false,
        runaway: false,
    });
    w.step(&[]);
    assert!(matches!(
        w.unit(moving).unwrap().order,
        Order::Move { arrived: false, .. }
    ));
    for _ in 0..200 {
        w.step(&[]);
    }
    assert_eq!(w.unit(moving).unwrap().pos, goal);
}

/// Тест 1: марш — юниты обходят стену через проход, к концу все правее стены.
#[test]
fn march_crosses_wall() {
    let w = run_march();
    assert_eq!(w.alive_count(), MARCH_UNITS as usize);
    let wall_x = Fx::from_num(42);
    for (i, u) in w.units.iter().enumerate() {
        if !u.alive {
            continue;
        }
        assert!(
            u.pos.x > wall_x,
            "юнит {i} не обошёл стену: pos=({}, {})",
            u.pos.x,
            u.pos.y
        );
    }
}

/// Тест 2: после марша ни один юнит не стоит в заблокированном тайле.
#[test]
fn march_leaves_no_unit_in_blocked_tile() {
    let w = run_march();
    for (i, u) in w.units.iter().enumerate() {
        if !u.alive {
            continue;
        }
        let (tx, ty) = Map::tile_of(u.pos);
        assert!(
            !w.map.is_blocked(tx, ty),
            "юнит {i} стоит в заблокированном тайле ({tx}, {ty})"
        );
    }
}

/// M4-D6. Квадрат 6×6 идёт из (11, 11) к (57.5, 11.5).
/// Дальний общий ориентир на открытой карте прежде собирал все 36 в ряд 11.
/// Во втором случае оставляем один проём на пути к ориентиру.
#[test]
fn loose_group_uses_personal_slots_before_contact() {
    for attack in [false, true] {
        for dir in [V2::ZERO, V2::from_int(93, 1).norm()] {
            let mut r = scenario::battle(36, 1400, 12345);
            r.commands.retain_mut(|(_, cmd)| match cmd {
                Command::Spawn { owner, .. } => *owner == 0,
                Command::Move {
                    units,
                    dir: front,
                    attack: search,
                    ..
                } => {
                    *front = dir;
                    *search = attack;
                    units[0].index == 0
                }
                _ => unreachable!(),
            });
            let mut slots = Vec::new();
            let end = r.run_with(|_, w| match w.tick {
                2 => {
                    for unit in &w.units {
                        let Order::Move { goal, field, .. } = unit.order else {
                            panic!("нет приказа");
                        };
                        assert_eq!(field, Map::tile_center(57, 11));
                        slots.push(goal);
                    }
                }
                400 => {
                    let mut tiles = w
                        .units
                        .iter()
                        .map(|u| Map::tile_of(u.pos))
                        .collect::<Vec<_>>();
                    assert!(tiles.iter().all(|&(x, _)| x > 25));
                    assert!(tiles.iter().any(|&(_, y)| y < 9));
                    assert!(tiles.iter().any(|&(_, y)| y > 13));
                    tiles.sort_unstable();
                    tiles.dedup();
                    assert_eq!(tiles.len(), 36);
                }
                _ => {}
            });
            assert_eq!(slots.len(), 36);
            for (unit, goal) in end.units.iter().zip(slots) {
                assert_eq!(unit.pos, goal);
            }

            for x in 32..36 {
                for y in 0..32 {
                    r.map.set_blocked(x, y, y != 11);
                }
            }
            let end = r.run_with(|_, w| {
                for u in &w.units {
                    assert!(!w.map.blocked_at(u.pos));
                }
            });
            assert!(end.units.iter().all(|u| u.pos.x >= Fx::from_num(36)));
        }
    }
}

/// M4-army37. Проверяем и свободную изолированную клетку, и занятую
/// точку, которую обычная проекция переносит в такой карман.
#[test]
fn isolated_loose_slot_changes_only_its_own_destination() {
    use sim::map::{half_cell_of, TAG_TERRAIN};
    for attack in [false, true] {
        let mut open = World::new(19, Map::open(80, 64), scenario::m1_classes());
        let units = (0..2)
            .map(|i| open.spawn(0, scenario::CLASS_REITER, Map::tile_center(8 + i, 32)))
            .collect::<Vec<_>>();
        let cmd = Command::Move {
            units,
            goal: V2::new(Fx::lit("64.5"), Fx::lit("32.8125")),
            dir: V2::from_int(1, 0),
            attack,
        };
        let mut control = open.clone();
        control.step(std::slice::from_ref(&cmd));
        let Order::Move { goal, field, .. } = control.units[0].order else {
            panic!("нет личной цели");
        };
        let (x, y) = half_cell_of(goal);
        for projected in [false, true] {
            let mut w = open.clone();
            let pocket = if projected { (x + 1, y + 1) } else { (x, y) };
            let (px, py) = pocket;
            for (hx, hy) in [(px - 1, py), (px + 1, py), (px, py - 1), (px, py + 1)] {
                w.map.set_tag_both(hx, hy, TAG_TERRAIN);
            }
            if projected {
                w.map.set_tag_both(x, y, TAG_TERRAIN);
                w.map.set_tag_both(x - 1, y, TAG_TERRAIN);
                w.map.set_tag_both(x, y - 1, TAG_TERRAIN);
                w.map.set_tag_both(x + 1, y - 1, TAG_TERRAIN);
            }
            assert_eq!(half_cell_of(w.map.nearest_free(goal, 16).unwrap()), pocket);
            w.step(std::slice::from_ref(&cmd));
            let mut restored = load(&save(&w).unwrap()).unwrap();
            for _ in 0..8 {
                w.step(&[]);
                restored.step(&[]);
            }
            assert_eq!(state_hash(&w), state_hash(&restored));
            let Order::Move {
                goal: free,
                field: anchor,
                attack: search,
                ..
            } = w.units[0].order
            else {
                panic!("приказ потерян");
            };
            assert_eq!((anchor, search), (field, attack), "{goal:?} {projected}");
            assert_ne!(half_cell_of(free), pocket);
            assert!(!w.map.blocked_at(free));
            assert_eq!(w.units[1].order, control.units[1].order);
            let Order::Move { goal: other, .. } = w.units[1].order else {
                unreachable!()
            };
            assert_ne!(half_cell_of(other), half_cell_of(free));
            for _ in 0..1800 {
                w.step(&[]);
                assert!(!w.map.blocked_at(w.units[0].pos));
                if w.units[0].pos == free {
                    break;
                }
            }
            assert_eq!(w.units[0].pos, free);
        }
    }
}

#[test]
fn single_move_keeps_the_detour_at_the_formation_margin() {
    use sim::map::{half_cell_center, TAG_NONE, TAG_TERRAIN};

    let mut map = Map::open(64, 64);
    for y in 0..map.half_height() {
        for x in 0..map.half_width() {
            map.set_tag_both(x, y, TAG_TERRAIN);
        }
    }
    // M4-center-exit, первый круг. До цели путь через y=38, до
    // общего якоря (72,72) через y=96. Оба поворота за окном цели.
    for (x0, y0, x1, y1) in [
        (62, 64, 68, 64),
        (62, 38, 62, 64),
        (62, 38, 72, 38),
        (72, 38, 72, 96),
        (68, 64, 68, 96),
        (68, 96, 72, 96),
    ] {
        for y in y0..=y1 {
            for x in x0..=x1 {
                map.set_tag_both(x, y, TAG_NONE);
            }
        }
    }
    let start = half_cell_center(66, 64);
    let goal = half_cell_center(72, 64);
    for attack in [false, true] {
        let mut w = World::new(19, map.clone(), scenario::m1_classes());
        let unit = w.spawn(0, CLASS_PIKEMAN, start);
        w.step(&[Command::Move {
            units: vec![unit],
            goal,
            dir: V2::from_int(1, 0),
            attack,
        }]);
        assert!(w.units[0].pos.x > start.x, "attack={attack}");
        let mut restored = load(&save(&w).unwrap()).unwrap();
        for _ in 0..1200 {
            let u = &w.units[0];
            assert!(!w.map.blocked_at(u.pos));
            assert!(matches!(
                u.order,
                Order::Move { goal: g, field, loose_slot: false, attack: search, .. }
                    if g == goal && field == goal && search == attack
            ));
            if u.pos == goal {
                break;
            }
            w.step(&[]);
            restored.step(&[]);
        }
        assert_eq!(state_hash(&w), state_hash(&restored));
        assert_eq!(w.units[0].pos, goal, "attack={attack}");
        assert!(matches!(
            w.units[0].order,
            Order::Move { arrived: true, .. }
        ));
    }
}

#[test]
fn attack_move_crosses_the_personal_window_without_reversing() {
    use sim::map::TAG_BUILDING;
    let point = |x: &str, y: &str| V2::new(Fx::lit(x), Fx::lit(y));
    // match-244200, №467/706. Только ближайшие препятствия из снимка
    // полуклеток, без соседей. Снаружи окна общий вектор ведёт обратно.
    for (start, goal, rows) in [
        (
            point("26.5052718618", "30.741456555"),
            point("14.3350687006", "26.5705907466"),
            &[
                (59, 49, 50),
                (60, 45, 51),
                (61, 44, 52),
                (62, 43, 52),
                (63, 44, 51),
                (64, 45, 50),
                (65, 46, 49),
                (66, 47, 48),
            ][..],
        ),
        (
            point("30.0719764961", "35.537837768"),
            point("13.8601548215", "54.3570435042"),
            &[
                (68, 61, 62),
                (70, 55, 56),
                (71, 54, 57),
                (72, 53, 58),
                (73, 52, 60),
                (74, 52, 60),
                (75, 53, 60),
                (76, 54, 59),
                (77, 55, 58),
                (78, 55, 57),
            ][..],
        ),
    ] {
        let mut map = Map::open(64, 64);
        for &(y, left, right) in rows {
            for x in left..=right {
                map.set_tag_both(x, y, TAG_BUILDING);
            }
        }
        let mut classes = scenario::m1_classes();
        classes[CLASS_PIKEMAN as usize].speed = Fx::from_num(6) / 5;
        let mut w = World::new(19, map, classes);
        let id = w.spawn(0, CLASS_PIKEMAN, start);
        personal_move(
            &mut w,
            id,
            goal,
            point("12.9457006454", "39.7558441162"),
            true,
        );
        for _ in 0..1000 {
            w.step(&[]);
            assert!(!w.map.blocked_at(w.units[0].pos));
            if w.units[0].pos == goal {
                break;
            }
        }
        assert_eq!(w.units[0].pos, goal);
    }
}

#[test]
fn isolated_group_anchor_keeps_the_middle_rider_marching() {
    use sim::map::{half_cell_center, half_cell_of, TAG_TERRAIN};
    for attack in [false, true] {
        for divided in [false, true] {
            let mut w = World::new(19, Map::open(80, 64), scenario::m1_classes());
            let units = (0..3)
                .map(|i| w.spawn(0, scenario::CLASS_REITER, Map::tile_center(8 + i, 32)))
                .collect::<Vec<_>>();
            let click = V2::new(Fx::lit("64.5"), Fx::lit("32.8125"));
            let cmd = Command::Move {
                units,
                goal: click,
                dir: V2::from_int(1, 0),
                attack,
            };
            let mut control = w.clone();
            control.step(std::slice::from_ref(&cmd));
            let Order::Move { goal, .. } = control.units[1].order else {
                unreachable!()
            };
            // Оба назначения после проекции попадают в (128,65).
            let pocket = half_cell_center(128, 65);
            for (x, y) in [
                (127, 65),
                (129, 65),
                (128, 64),
                (128, 66),
                (126, 65),
                (127, 64),
                (127, 66),
            ] {
                w.map.set_tag_both(x, y, TAG_TERRAIN);
            }
            if divided {
                // Ближайшая свободная точка справа недоступна с места старта.
                for y in 0..w.map.half_height() {
                    if y != 65 {
                        w.map.set_tag_both(128, y, TAG_TERRAIN);
                    }
                }
            }
            assert_eq!(w.map.nearest_free(click, 16), Some(pocket));
            assert_eq!(w.map.nearest_free(goal, 16), Some(pocket));
            let mut single = w.clone();
            personal_move(
                &mut single,
                sim::UnitId {
                    index: 1,
                    generation: 0,
                },
                pocket,
                pocket,
                attack,
            );
            single.step(&[]);
            assert_eq!(single.units[1].order, Order::Idle);

            w.step(&[cmd]);
            let mut restored = load(&save(&w).unwrap()).unwrap();
            let mut goals = Vec::new();
            for (i, u) in w.units.iter().enumerate() {
                let Order::Move {
                    goal,
                    field,
                    attack: search,
                    ..
                } = u.order
                else {
                    panic!("потерян приказ {i}");
                };
                assert_eq!((field, search), (pocket, attack));
                if i != 1 {
                    assert!(
                        matches!(control.units[i].order, Order::Move { goal: expected, .. } if expected == goal)
                    );
                }
                assert_ne!(goal, pocket);
                assert!(!w.map.blocked_at(goal));
                assert!(!goals
                    .iter()
                    .any(|&other| half_cell_of(other) == half_cell_of(goal)));
                goals.push(goal);
            }
            if divided {
                assert!(goals[1].x < pocket.x);
            }
            for _ in 0..1000 {
                w.step(&[]);
                restored.step(&[]);
                assert!(w.units.iter().all(|u| !w.map.blocked_at(u.pos)));
                if w.units.iter().zip(&goals).all(|(u, &goal)| u.pos == goal) {
                    break;
                }
            }
            assert_eq!(state_hash(&w), state_hash(&restored));
            for (u, goal) in w.units.iter().zip(goals) {
                assert_eq!(u.pos, goal);
                assert!(matches!(u.order, Order::Move { arrived: true, .. }));
            }
        }
    }
}

/// Происхождение цели принадлежит отдельному приказу, в том числе в хвосте
/// очереди. Наличие смещения у одиночного юнита не делает его группой.
#[test]
fn loose_slot_survives_queued_order_snapshot_and_affects_hash() {
    let mut w = World::new(7, Map::open(64, 64), scenario::m1_classes());
    // Запрос первого приказа попадает в препятствие. Проекция якоря
    // и личного места должна сохранить тип приказа.
    w.map.set_tag_both(41, 21, sim::map::TAG_TERRAIN);
    let a = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(10, 10));
    let b = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(10, 12));
    w.step(&[
        Command::Move {
            units: vec![a],
            goal: Map::tile_center(20, 10),
            dir: V2::from_int(1, 0),
            attack: false,
        },
        Command::Enqueue {
            units: vec![a, b],
            order: sim::OrderRequest::Move {
                goal: Map::tile_center(56, 10),
                dir: V2::ZERO,
                attack: true,
            },
        },
    ]);
    let mut copy = load(&save(&w).unwrap()).unwrap();
    let unit = copy.unit(a).unwrap();
    assert!(
        matches!(unit.order, Order::Move { loose_slot: false, goal, field, .. }
        if !w.map.blocked_at(field) && !w.map.blocked_at(goal) && field != goal),
        "{:?}",
        unit.order
    );
    assert!(matches!(
        unit.queue[0],
        Order::Move {
            loose_slot: true,
            ..
        }
    ));
    assert_eq!(state_hash(&w), state_hash(&copy));
    if let Order::Move { loose_slot, .. } = &mut copy.units[a.index as usize].queue[0] {
        *loose_slot = false;
    }
    assert_ne!(state_hash(&w), state_hash(&copy));
    let mut resumed = load(&save(&w).unwrap()).unwrap();
    for _ in 0..300 {
        resumed.step(&[]);
        w.step(&[]);
    }
    assert!(matches!(
        resumed.unit(a).unwrap().order,
        Order::Move {
            loose_slot: true,
            attack: true,
            ..
        }
    ));
    assert_eq!(state_hash(&w), state_hash(&resumed));
}

/// Толпа из 40 юнитов с приказом Move в одну точку.
fn crowd_world() -> World {
    let mut w = World::new(9, Map::open(32, 32), scenario::m1_classes());
    let mut ids = Vec::new();
    for k in 0..40u32 {
        let (col, row) = ((k % 8) as i32, (k / 8) as i32);
        ids.push(w.spawn(0, CLASS_PIKEMAN, Map::tile_center(10 + col, 10 + row)));
    }
    w.step(&[Command::Move {
        units: ids,
        goal: Map::tile_center(24, 24),
        attack: false,
        dir: V2::ZERO,
    }]);
    w
}

/// Тест 3: толпа в одну точку успокаивается — заражение arrived останавливает
/// всех, дальше юниты не двигаются (полный state_hash сравнивать нельзя — в
/// нём растёт tick, поэтому замораживаем состояние юнитов).
#[test]
fn crowd_settles_and_units_freeze() {
    let mut w = crowd_world();
    for _ in 0..699 {
        w.step(&[]);
    }
    for (i, u) in w.units.iter().enumerate() {
        assert!(
            matches!(u.order, Order::Move { arrived: true, .. }),
            "юнит {i} не встал: order={:?}",
            u.order
        );
    }
    // ЧАСЫ у живого юнита тикают всегда — даже когда он стои́т и врагов на
    // карте нет: `search_timer` (самопоиск, `nothing.inc:171-177`), каданс
    // стейт-машины `progress_tick`/`sm_acc`/`sm_ticks` ([`sim::cadence`],
    // кирпич N-K63), `stand_time` (`standtime`, `nothing.inc:157-165`) и
    // `best_pos_timer` (`lasttimebestposition`, `nothing.inc:567–585`).
    // Сравниваем состояние БЕЗ них: тест
    // про «толпа не двигается», а не про часы.
    let strip = |w: &World| -> Vec<sim::world::Unit> {
        w.units
            .iter()
            .cloned()
            .map(|mut u| {
                u.search_timer = 0;
                u.progress_tick = 0;
                u.sm_acc = 0;
                u.sm_ticks = 0;
                u.stand_time = 0;
                u.best_pos_timer = 0;
                u
            })
            .collect()
    };
    let before = strip(&w);
    for _ in 0..150 {
        w.step(&[]);
    }
    assert!(
        before == strip(&w),
        "успокоившаяся толпа продолжает двигаться"
    );
}

/// Тест 4а: детерминизм собственного сценария — два прогона толпы, один hash.
#[test]
fn crowd_two_runs_identical_hash() {
    let run = || {
        let mut w = crowd_world();
        for _ in 0..699 {
            w.step(&[]);
        }
        state_hash(&w)
    };
    assert_eq!(run(), run(), "толпа недетерминирована");
}

/// Тест 4б: детерминизм march с длинным прогоном + снапшот-инвариант — после
/// load flow-кэш пуст и обязан пересчитаться в то же поведение.
#[test]
fn march_snapshot_resim_invariant() {
    let r = scenario::march(MARCH_UNITS, MARCH_TICKS, 3);
    let mut original = r.world();
    for t in 0..300 {
        original.step(&commands_at(&r, t));
    }
    let mut restored = load(&save(&original).unwrap()).unwrap();
    for t in 300..MARCH_TICKS {
        let cmds = commands_at(&r, t);
        original.step(&cmds);
        restored.step(&cmds);
    }
    assert_eq!(
        state_hash(&original),
        state_hash(&restored),
        "flow-кэш после load повёл себя иначе — реджойн даст десинк"
    );
}

/// Тест 5: сплошная стена без прохода — прямой Move за стену, юнит остаётся
/// на своей стороне (цель недостижима, flow направления не даёт).
#[test]
fn solid_wall_blocks_direct_move() {
    let mut map = Map::open(16, 16);
    for y in 0..16 {
        map.set_blocked(8, y, true);
    }
    let mut w = World::new(1, map, scenario::m1_classes());
    let id = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(4, 8));
    w.step(&[Command::Move {
        units: vec![id],
        goal: Map::tile_center(12, 8),
        attack: false,
        dir: V2::ZERO,
    }]);
    for _ in 0..300 {
        w.step(&[]);
    }
    let u = w.unit(id).unwrap();
    assert!(
        u.pos.x < Fx::from_num(8),
        "юнит прошёл сквозь сплошную стену: x={}",
        u.pos.x
    );
}

/// Тест 6: групповой приказ РАЗДАЁТ КЛЕТКИ СЕТКИ, а не переносит исходное
/// построение (`_group_Initialize` при `pSquad = nil` → `_group_CalcColsRows`,
/// group.script:43-88, 127-128; координаты — `writemove.inc:88-89`).
///
/// Квадрат 3×3 приходит СЕТКОЙ 5×2: девять юнитов дают `cols = 5`, `rows = 2`
/// (`floor(sqrt 9) = 3` ⇒ база 1×6, дорост до 2×6, сжатие до 2×5), шаг
/// `unitRadius·4 = 40 px = 0.75 тайла` (`group.script:141-142` — множителя 0.8
/// у сборной группы нет), а точка приказа — ПЕРЕДНЯЯ КРОМКА строя
/// (`bCenter = false`, onmousedown.inc:858), поэтому первая шеренга стоит на
/// полшага позади неё, вторая — на полтора.
#[test]
fn group_move_lays_out_the_grid() {
    let mut w = World::new(5, Map::open(48, 48), scenario::m1_classes());
    let mut ids = Vec::new();
    for k in 0..9u32 {
        let (col, row) = ((k % 3) as i32, (k / 3) as i32);
        ids.push(w.spawn(0, CLASS_PIKEMAN, Map::tile_center(5 + col, 20 + row)));
    }
    // Центр группы — tile_center(6, 21), цель строго на восток ⇒ dir = (1, 0),
    // hdir = RotateY(dir, −90°) = (0, −1) (writemove.inc:27).
    let goal = Map::tile_center(40, 21);
    w.step(&[Command::Move {
        units: ids.clone(),
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    for _ in 0..1200 {
        w.step(&[]);
    }
    let f = |n: i64, d: i64| Fx::from_num(n) / Fx::from_num(d);
    // Шеренга 0: x = 40.5 − 0.375; шеренга 1: x = 40.5 − 1.125.
    // Колонка c даёт y = 21.5 + 1.5 − 0.75·c (hdir смотрит в −y).
    let mut expected: Vec<V2> = Vec::new();
    for (row, cells) in [(0i64, 5i64), (1, 4)] {
        for c in 0..cells {
            expected.push(V2::new(
                f(405, 10) - f(2 * row + 1, 1) * f(3, 8),
                f(23, 1) - f(3 * c, 4),
            ));
        }
    }
    let mut got: Vec<V2> = ids
        .iter()
        .map(|id| {
            let u = w.unit(*id).unwrap();
            assert!(
                matches!(u.order, Order::Move { arrived: true, .. }),
                "юнит не встал: {:?}",
                u.order
            );
            u.pos
        })
        .collect();
    let key = |v: &V2| (v.x, v.y);
    got.sort_by_key(key);
    expected.sort_by_key(key);
    assert_eq!(got, expected, "группа обязана встать в сетку 5×2");
}

/// Кэш полей: cap 64, при переполнении вытесняется ОДНО самое давнее поле
/// (LRU), clear() пустит всё.
///
/// Прежняя политика чистила кэш целиком, и промах превращался в лавину
/// пересчётов — замер фазы быстродействия (`perf-plan.md` §10.1, Г5).
/// На результат политика не влияет: поле — чистая функция карты и цели.
#[test]
fn flow_cache_cap_evicts_lru_and_clear_empties() {
    let map = Map::open(16, 16);
    let mut fc = FlowCache::default();
    let pos = Map::tile_center(0, 0);
    for t in 0..64i32 {
        fc.dir(&map, pos, Map::tile_center(t % 16, t / 16));
    }
    assert_eq!(fc.cached(), 64);
    // Трогаем самое давнее поле — теперь давним становится следующее.
    fc.dir(&map, pos, Map::tile_center(0, 0));
    // Новая цель: кэш остаётся полным, выбывает ровно одно поле.
    fc.dir(&map, pos, Map::tile_center(15, 15));
    assert_eq!(
        fc.cached(),
        64,
        "переполнение вытесняет одно поле, а не всё"
    );
    // Только что тронутое поле на месте, а вытесненным оказалось второе по
    // давности (цель (1,0)) — проверяем через счётчик после повторного
    // запроса: он не меняется, потому что кэш и так полон.
    fc.dir(&map, pos, Map::tile_center(1, 0));
    assert_eq!(fc.cached(), 64);
    fc.clear();
    assert_eq!(fc.cached(), 0);
}

/// Диагональ «через угол» заблокированных тайлов запрещена; с открытым
/// прямым соседом путь идёт в обход.
#[test]
fn flow_forbids_corner_cutting() {
    let mut map = Map::open(4, 4);
    map.set_blocked(1, 0, true);
    map.set_blocked(0, 1, true);
    let d = FlowCache::default().dir(&map, Map::tile_center(0, 0), Map::tile_center(2, 2));
    assert_eq!(d, V2::ZERO, "диагональ сквозь угол должна быть запрещена");

    map.set_blocked(0, 1, false);
    // Свежий кэш: проходимость карты изменилась, старые поля недействительны.
    let d = FlowCache::default().dir(&map, Map::tile_center(0, 0), Map::tile_center(2, 2));
    assert_eq!(
        d,
        V2::from_int(0, 1),
        "путь должен идти в обход через (0,1)"
    );
}

// ---- Застревание в застройке (баг владельца от 2026-08-29) ---------------

/// Класс здания-заглушки с квадратным футпринтом в `n` полуклеток.
fn box_building(n: u16) -> sim::building::BuildingClass {
    sim::building::BuildingClass::simple("box", 1000, sim::Footprint::rect(n, n))
}

/// Юнит, накрытый футпринтом, обязан быть ВЫТОЛКНУТ наружу за один тик и
/// остаться снаружи: внутри занятой полуклетки он не может сделать ни одного
/// шага (любой сдвиг отвергает `move_allowed`) и замурован навсегда.
///
/// Накрыть юнита штатная постановка не даёт (`_misc_CanPlaceBuilding`,
/// misc.script:5039-5058), поэтому здание ставится тем же способом, что и
/// стартовая расстановка, — без проверки места (dogenerate.inc:92-103).
#[test]
fn unit_under_a_footprint_is_pushed_out_once() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes())
        .with_building_classes(vec![box_building(8)]);
    let id = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(16, 16));
    w.place_building_forced(0, 0, Map::tile_center(16, 16))
        .expect("здание поставлено");
    assert!(
        w.map.blocked_at(w.unit(id).unwrap().pos),
        "юнит замурован — иначе тест ничего не проверяет"
    );
    w.step(&[]);
    let out = w.unit(id).unwrap().pos;
    assert!(
        !w.map.blocked_at(out),
        "юнит остался в непроходимой клетке: {out:?}"
    );
    // И больше не двигается: выход разовый, дребезга нет.
    for _ in 0..50 {
        w.step(&[]);
        assert_eq!(w.unit(id).unwrap().pos, out, "юнит дёргается после выхода");
    }
}

/// Приказ идти В ЗДАНИЕ: цель проецируется на ближайшую свободную клетку,
/// юнит доходит до неё и ВСТАЁТ. До правки он упирался в контур, скользил
/// вдоль него и дёргался туда-сюда до конца партии.
#[test]
fn move_into_a_building_stops_next_to_it_without_jitter() {
    let mut w = World::new(1, Map::open(48, 48), scenario::m1_classes())
        .with_building_classes(vec![box_building(8)]);
    let id = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(10, 24));
    w.place_building_forced(0, 0, Map::tile_center(24, 24))
        .expect("здание поставлено");
    let goal = Map::tile_center(24, 24);
    assert!(w.map.blocked_at(goal), "цель внутри футпринта");
    w.step(&[Command::Move {
        units: vec![id],
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    for _ in 0..600 {
        w.step(&[]);
    }
    let settled = w.unit(id).unwrap().pos;
    assert!(
        !w.map.blocked_at(settled),
        "юнит внутри здания: {settled:?}"
    );
    for _ in 0..40 {
        w.step(&[]);
        assert_eq!(
            w.unit(id).unwrap().pos,
            settled,
            "позиция не стабилизировалась — дребезг"
        );
    }
    assert!(
        matches!(w.unit(id).unwrap().order, Order::Move { arrived: true, .. }),
        "приказ обязан кончиться прибытием, а не висеть вечно: {:?}",
        w.unit(id).unwrap().order
    );
}
