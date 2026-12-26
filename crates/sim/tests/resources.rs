//! Ресурсы игроков: списание ценой Command::Spawn, снапшот и state-hash.

use sim::scenario::{self, CLASS_MUSKETEER, CLASS_PIKEMAN};
use sim::snapshot::{load, save, state_hash};
use sim::{Command, Map, World, V2};

fn world() -> World {
    World::new(1, Map::open(32, 32), scenario::m1_classes())
}

const START: [i64; 6] = [100, 10, 10, 10, 40, 10];

/// Успешный спавн списывает ровно цену класса (pikeman: 25 food, 3 gold,
/// 20 iron — units.ron), остальное не трогает.
#[test]
fn spawn_deducts_exact_price() {
    let mut w = world();
    w.set_resources(0, START);
    w.set_resources(1, START);
    w.step(&[Command::Spawn {
        owner: 0,
        class: CLASS_PIKEMAN,
        pos: V2::from_int(5, 5),
    }]);
    assert_eq!(w.alive_by_owner(0), 1);
    assert_eq!(w.resources(0), [75, 10, 10, 7, 20, 10]);
    assert_eq!(w.resources(1), START, "чужие ресурсы не тронуты");
}

/// Нехватка хотя бы одного ресурса: юнит не создан, ничего не списано.
#[test]
fn insufficient_resources_ignores_command_entirely() {
    let mut w = world();
    // food хватает, iron нет (мушкетёр: 45 food, 6 gold, 5 iron).
    w.set_resources(0, [1000, 0, 0, 1000, 4, 0]);
    w.step(&[Command::Spawn {
        owner: 0,
        class: CLASS_MUSKETEER,
        pos: V2::from_int(5, 5),
    }]);
    assert_eq!(w.alive_by_owner(0), 0, "юнит не должен появиться");
    assert_eq!(
        w.resources(0),
        [1000, 0, 0, 1000, 4, 0],
        "частичного списания быть не должно"
    );
}

/// Игрок вне диапазона слотов — команда игнорируется детерминированно.
#[test]
fn spawn_for_out_of_range_owner_is_ignored() {
    let mut w = world();
    w.step(&[Command::Spawn {
        owner: 200,
        class: CLASS_PIKEMAN,
        pos: V2::from_int(5, 5),
    }]);
    assert_eq!(w.alive_count(), 0);
}

/// Прямой World::spawn (сценарии/тесты) бесплатен — ресурсы не трогает.
#[test]
fn direct_spawn_is_free() {
    let mut w = world();
    w.set_resources(0, START);
    w.spawn(0, CLASS_PIKEMAN, V2::from_int(5, 5));
    assert_eq!(w.resources(0), START);
}

/// Ресурсы — часть снапшота и state-hash.
#[test]
fn resources_in_snapshot_and_hash() {
    let mut a = world();
    let mut b = world();
    assert_eq!(state_hash(&a), state_hash(&b));
    a.set_resources(0, START);
    assert_ne!(
        state_hash(&a),
        state_hash(&b),
        "разные ресурсы обязаны давать разный hash"
    );
    b.set_resources(0, START);
    assert_eq!(state_hash(&a), state_hash(&b));

    // Инвариант снапшота: load(save(w)) — то же состояние и тот же hash.
    let restored = load(&save(&a).unwrap()).unwrap();
    assert_eq!(restored.resources(0), START);
    assert_eq!(state_hash(&restored), state_hash(&a));
}

/// Стартовые ресурсы реплея доезжают до мира: армии сценария battle
/// спавнятся командами и не упираются в нехватку.
#[test]
fn scenario_start_resources_cover_spawns() {
    let r = scenario::battle(9, 5, 7);
    let w = r.run_with(|_, _| {});
    assert_eq!(w.alive_count(), 18, "все Spawn обязаны пройти");
    // Списание видно: у обеих сторон ресурсы уменьшились.
    for owner in 0..2u8 {
        let res = w.resources(owner);
        assert!(res[0] < 1_000_000, "food стороны {owner} должен списаться");
    }
}
