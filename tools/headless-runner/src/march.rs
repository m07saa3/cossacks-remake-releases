//! N-K146. Длинный марш без атаки. Общий bench выдаёт attack-move.
use super::{ms, percentile};
use sim::formation::FormationKind;
use sim::scenario::{m1_classes, CLASS_DRUMMER, CLASS_OFFICER, CLASS_PIKEMAN};
use sim::{Command, Map, Order, World, V2};
use std::time::{Duration, Instant};

#[test]
#[ignore = "замер release без посторонней нагрузки, см. docs/port/bricks/N-K146.md"]
fn line36_long_march() {
    for (squads, obstacles) in [(23, false), (526, false), (526, true)] {
        measure_march(squads, obstacles);
    }
}

fn measure_march(squads: i32, obstacles: bool) {
    let mut map = Map::open(320, 320);
    if obstacles {
        // По одному препятствию 2×2 на пути каждой колонны.
        for i in 0..23 {
            for x in 11 + 13 * i..13 + 13 * i {
                for y in 114..116 {
                    map.set_blocked(x, y, true);
                }
            }
        }
    }
    let mut world = World::new(3, map, m1_classes());
    let mut forms = Vec::new();
    let mut align = Vec::new();
    let mut march = Vec::new();
    // 23 цели по числу колонн. При уникальной цели на отряд 526 полей
    // постоянно вытесняют друг друга и измеряется пересчёт карт пути.
    for i in 0..squads {
        let (x, y) = (12 + 13 * (i % 23), 210 + 4 * (i / 23));
        let soldiers: Vec<_> = (0..36)
            .map(|k| {
                let pos = V2::from_int(x - 5 + k % 18 * 3 / 5, y + k / 18);
                world.spawn(0, CLASS_PIKEMAN, pos)
            })
            .collect();
        let officer = world.spawn(0, CLASS_OFFICER, V2::from_int(x, y + 2));
        let drummer = world.spawn(0, CLASS_DRUMMER, V2::from_int(x + 1, y + 2));
        let order = |target_y| Command::Move {
            units: soldiers.clone(),
            goal: V2::from_int(x, target_y),
            attack: false,
            dir: V2::from_int(0, -1),
        };
        align.push(order(y));
        march.push(order(if squads == 23 { 10 } else { 54 }));
        forms.push(Command::FormSquad {
            officer,
            drummer,
            soldiers,
            kind: FormationKind::Line,
        });
    }
    world.step(&forms);
    assert_eq!(world.squads.len(), squads as usize);
    assert!(world.squads.iter().all(|s| s.def().sid == "LINE36"));
    world.step(&align);
    // Начинаем в назначенных слотах, исключая из времени сам сбор отрядов.
    for u in &mut world.units {
        let Order::Move { goal, .. } = u.order else {
            panic!("нет личной цели");
        };
        u.pos = goal;
    }
    world.step(&march);
    for _ in 1..20 {
        world.step(&[]);
    }

    let mut tick = [Duration::ZERO; 300];
    let mut movement = [Duration::ZERO; 300];
    for (total, phase) in tick.iter_mut().zip(&mut movement) {
        let start = Instant::now();
        let mut last = start;
        world.step_observed(&[], &mut |name| {
            let now = Instant::now();
            if name == "movement" {
                *phase = now - last;
            }
            last = now;
        });
        *total = start.elapsed();
    }
    assert!(movement.iter().all(|d| !d.is_zero()));
    assert_eq!(world.units.len(), squads as usize * 38);
    assert!(world.units.iter().all(|u| matches!(
        u.order,
        Order::Move {
            attack: false,
            arrived: false,
            ..
        }
    )));
    println!(
        "obstacles={obstacles} hash={:016x}",
        sim::snapshot::state_hash(&world)
    );
    for (label, series) in [("tick", &mut tick), ("movement", &mut movement)] {
        series.sort_unstable();
        println!(
            "LINE36 n={} {label} ms avg={:.3} p50={:.3} p99={:.3}",
            world.units.len(),
            ms(series.iter().sum()) / series.len() as f64,
            ms(percentile(series, 50)),
            ms(percentile(series, 99))
        );
    }
}
