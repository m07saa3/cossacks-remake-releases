//! Каданс стейт-машины объекта и фаза его часов (кирпичи N-K63/N-K64).
//!
//! Спека — `docs/spec/object-state-cadence.md` §10-§14, реализация —
//! `crates/sim/src/cadence.rs`. Планка сверки — **data**: интервалы взяты из
//! `.prop` оригинала, модули гейтов — из `nothing.inc`, допуск ноль.

use sim::building::{BuildingClass, Footprint};
use sim::production::ProduceEntry;
use sim::scenario::{water_classes, CLASS_BOAT, CLASS_PIKEMAN};
use sim::{Command, Map, Order, World, NUM_RESOURCES, V2};

/// Обычное здание (не шахта): такт 33 мс (`refbuilding.prop:171`).
fn barracks() -> BuildingClass {
    let mut c = BuildingClass::simple("ausbar", 2000, Footprint::rect(4, 4));
    c.clearance = 0;
    c.produces = vec![ProduceEntry::new(CLASS_PIKEMAN, 0, 0)];
    c
}

/// Шахта: `usage = gc_obj_usage_mine` (`unit.script:2311-2312`), такт 25 мс
/// (`eurcoa.prop:46`).
fn mine() -> BuildingClass {
    let mut c = BuildingClass::simple("eurcoa", 2000, Footprint::rect(4, 4));
    c.clearance = 0;
    c.usage = sim::building::USAGE_MINE;
    c
}

fn world(seed: u64) -> World {
    let mut w = World::new(seed, Map::open(64, 64), water_classes())
        .with_building_classes(vec![barracks(), mine()]);
    w.set_resources(0, [1_000_000; NUM_RESOURCES]);
    w
}

/// Интервал такта ЗДАНИЯ читается из `usage`, а не из тика мира: 33 мс всем,
/// 25 мс трём шахтам (`refbuilding.prop:171`, `eurcoa.prop:46`).
///
/// Меряем прямо счётчиком: за 100 тиков мира (5 000 мс игрового времени)
/// казарма обязана сделать `floor(5000/33) = 151` такт, шахта —
/// `5000/25 = 200`. Тик мира дал бы обоим ровно 100.
#[test]
fn building_tick_is_thirty_three_and_mine_twenty_five() {
    let mut w = world(1);
    let bar = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let min = w.place_building(0, 1, Map::tile_center(30, 30)).unwrap();
    let (b0, m0) = (
        w.building(bar).unwrap().progress_tick,
        w.building(min).unwrap().progress_tick,
    );
    for _ in 0..100 {
        w.step(&[]);
    }
    assert_eq!(
        w.building(bar).unwrap().progress_tick - b0,
        151,
        "казарма: 5000 мс / 33 мс"
    );
    assert_eq!(
        w.building(min).unwrap().progress_tick - m0,
        200,
        "шахта: 5000 мс / 25 мс"
    );
}

/// Интервал такта ЮНИТА — из класса: пикинёр 100 мс (`refunit.prop:169`),
/// рыбацкая лодка 60 мс (`fishboat.prop:43`, признак `media = water`).
///
/// Ровно тот случай, ради которого признак «60 мс» переехал с материала
/// оружия на `media`: у `fishboat` и `ferry` первый материал — дерево
/// (`unit.script:1863`, `:2041`), и по старому признаку им доставалось 100.
#[test]
fn unit_tick_comes_from_the_class_and_a_boat_is_sixty() {
    let mut w = world(2);
    let pike = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(10, 10));
    let boat = w.spawn(0, CLASS_BOAT, Map::tile_center(20, 20));
    let (p0, b0) = (
        w.unit(pike).unwrap().progress_tick,
        w.unit(boat).unwrap().progress_tick,
    );
    for _ in 0..60 {
        w.step(&[]);
    }
    assert_eq!(
        w.unit(pike).unwrap().progress_tick - p0,
        30,
        "пикинёр: 3000 мс / 100 мс"
    );
    assert_eq!(
        w.unit(boat).unwrap().progress_tick - b0,
        50,
        "лодка: 3000 мс / 60 мс"
    );
}

/// Фаза часов при рождении — `floor(RandomExt*32)` (`unit.script:2707`):
/// значения лежат в [0,31], расходятся по диапазону и ВОСПРОИЗВОДИМЫ от сева.
#[test]
fn birth_phase_is_spread_over_the_range_and_reproducible() {
    let phases = |seed: u64| -> Vec<u32> {
        let mut w = world(seed);
        (0..200)
            .map(|k| {
                let id = w.spawn(
                    0,
                    CLASS_PIKEMAN,
                    Map::tile_center(1 + (k % 60), 1 + (k / 60)),
                );
                w.unit(id).unwrap().progress_tick
            })
            .collect()
    };
    let a = phases(7);
    assert!(a.iter().all(|&p| p < 32), "фаза обязана лежать в [0,31]");
    let mut uniq = a.clone();
    uniq.sort_unstable();
    uniq.dedup();
    assert_eq!(
        uniq.len(),
        32,
        "две сотни бросков обязаны покрыть все 32 фазы"
    );
    assert_eq!(a, phases(7), "тот же сев — тот же ряд фаз");
    assert_ne!(a, phases(8), "другой сев — другой ряд");
}

/// Гейт читает `progress_tick` ДО инкремента (`nothing.inc:537` против
/// `:588`), а инкремент — последнее действие тела такта.
///
/// Наблюдаемо на сверке регионов `mod 3`: юниту с фазой 0 гейт открыт на
/// ПЕРВОМ же его такте, и приказ за стену снимается в том же тике мира.
/// Считай мы гейт после инкремента, первый такт дал бы 1 — и приказ прожил бы
/// ещё два такта.
#[test]
fn the_gate_reads_the_counter_before_the_increment() {
    let mut map = Map::open(16, 8);
    for ty in 0..8 {
        map.set_blocked(8, ty, true);
    }
    let mut w = World::new(3, map, water_classes());
    let id = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(4, 4));
    // Фазу ставим руками: бросок ГПСЧ на спавне даёт любую из 32.
    w.units[id.index as usize].progress_tick = 0;
    w.units[id.index as usize].sm_acc = 0;
    // 100 мс такта против 50 мс тика: первый такт приходит на ВТОРОМ тике.
    w.step(&[Command::Move {
        units: vec![id],
        goal: Map::tile_center(12, 4),
        attack: false,
        dir: V2::ZERO,
    }]);
    assert!(
        matches!(w.unit(id).unwrap().order, Order::Move { .. }),
        "тик без такта объекта гейта не открывает"
    );
    w.step(&[]);
    assert_eq!(w.unit(id).unwrap().progress_tick, 1, "такт ровно один");
    assert!(
        matches!(w.unit(id).unwrap().order, Order::Idle),
        "фаза 0 открывает гейт на первом же такте — приказ снят в том же тике"
    );
}

/// Такт мёртвого объекта не считается вовсе (`bdead`, `nothing.inc:115`,
/// `:293`): счётчик стои́т.
#[test]
fn a_dead_unit_does_not_tick() {
    let mut w = world(4);
    let id = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(10, 10));
    for _ in 0..10 {
        w.step(&[]);
    }
    let alive_ticks = w.unit(id).unwrap().progress_tick;
    w.kill(id);
    for _ in 0..10 {
        w.step(&[]);
    }
    assert_eq!(
        w.units[id.index as usize].progress_tick, alive_ticks,
        "мёртвый объект счётчик не двигает"
    );
}

/// Сколько зданий делают ДОРОГУЮ работу гейта `mod 31` на одном такте.
///
/// Это и есть смысл фазы (N-K64): при нулевой фазе весь парк сваливает
/// пересчёт `rallytmp` в один и тот же тик мира, при разыгранной — размазывает
/// его по 31 такту. Меряем обе раскладки на одном и том же парке и одном
/// прогоне: гейт открылся в тике мира `k`, если между `progress_tick` до и
/// после шага лежит кратное 31.
#[test]
fn the_phase_spreads_the_gate_load() {
    const N: usize = 64;
    const TICKS: usize = 200;

    let peak = |zero_phase: bool| -> usize {
        let mut w = world(11);
        for k in 0..N {
            w.place_building(
                0,
                0,
                Map::tile_center(2 + 6 * (k as i32 % 10), 2 + 6 * (k as i32 / 10)),
            )
            .expect("здание");
        }
        if zero_phase {
            for b in &mut w.buildings {
                b.progress_tick = 0;
                b.sm_acc = 0;
            }
        }
        let mut worst = 0usize;
        for _ in 0..TICKS {
            let before: Vec<u32> = w.buildings.iter().map(|b| b.progress_tick).collect();
            w.step(&[]);
            let hits = w
                .buildings
                .iter()
                .zip(&before)
                .filter(|(b, &was)| (was..b.progress_tick).any(|t| t.is_multiple_of(31)))
                .count();
            worst = worst.max(hits);
        }
        worst
    };

    let flat = peak(true);
    let rolled = peak(false);
    assert_eq!(
        flat, N,
        "нулевая фаза обязана свалить весь парк на один такт"
    );
    assert!(
        rolled * 4 <= N,
        "разыгранная фаза обязана размазать нагрузку: пик {rolled} из {N}"
    );
    println!("пик гейта mod 31 на такт: фаза 0 — {flat}, фаза из ГПСЧ — {rolled} (из {N})");
}
