//! Личный счётчик фрагов юнита (кирпич N-K20, спека
//! `docs/spec/revision-lib-vs-sim.md` §7; разбор — `docs/design/statistics.md`
//! §12).
//!
//! `TObj.kill` (`dmscript.global:1720`) растёт на единицу у БЬЮЩЕГО в момент,
//! когда его удар увёл hp цели в ноль (`_misc_DoDamage`,
//! `miscext2.script:463`). Гейты инкремента пиннятся юнит-тестами прямо у
//! процедуры урона (`sim::combat`, модуль `tests`); здесь проверяется, что
//! механика доезжает до игрока через НАСТОЯЩИЙ тик, а поле — часть состояния:
//! оно попадает в снапшот, в state-hash и в сейв.

use sim::saveload;
use sim::scenario::{self, CLASS_PIKEMAN};
use sim::snapshot::state_hash;
use sim::{Command, Fx, Map, World, V2};

fn ratio(n: i32, d: i32) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

fn tenths(x: i32, y: i32) -> V2 {
    V2::new(ratio(x, 10), ratio(y, 10))
}

/// Дуэль в упор, в которой бьёт ТОЛЬКО одна сторона: жертве снят
/// `TObj.bsearchenemy` (`unit|disableattack`, hotkeys.cfg:113-118), поэтому
/// размен односторонний и убийца ровно один.
///
/// Пикинёр: hp 90, урон пики 8, `prot[pike] = 3` → 5 за удар, `pause_ticks =
/// 10` (`unit.script:700-716`). Значит 18 ударов, последний — на тике 170.
fn duel() -> (World, sim::UnitId, sim::UnitId) {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    let killer = w.spawn(0, CLASS_PIKEMAN, tenths(50, 50));
    let victim = w.spawn(1, CLASS_PIKEMAN, tenths(57, 50));
    w.step(&[Command::SearchEnemy {
        units: vec![victim],
        on: false,
    }]);
    (w, killer, victim)
}

/// Счётчик доезжает через настоящий тик: убил — стало 1, и больше не растёт,
/// пока не убил снова.
#[test]
fn a_kill_in_a_real_tick_lands_on_the_striker() {
    let (mut w, killer, victim) = duel();
    assert_eq!(w.unit(killer).unwrap().kills, 0);
    let mut ticks = 1;
    while w.unit(victim).is_some() {
        w.step(&[]);
        ticks += 1;
        assert!(ticks < 400, "жертва обязана погибнуть");
    }
    assert_eq!(
        w.unit(killer).unwrap().kills,
        1,
        "один убитый — один фраг (miscext2.script:463)"
    );
    // Бой кончился: счётчик стои́т на месте.
    for _ in 0..50 {
        w.step(&[]);
    }
    assert_eq!(w.unit(killer).unwrap().kills, 1);
}

/// Поле — часть состояния: оно входит в state-hash (миры с разными счётчиками
/// обязаны расходиться) и переживает сохранение/загрузку
/// (`game.save-load`).
#[test]
fn the_counter_is_state_and_survives_save_load() {
    let (mut w, killer, victim) = duel();
    while w.unit(victim).is_some() {
        w.step(&[]);
    }
    assert_eq!(w.unit(killer).unwrap().kills, 1);

    let bytes = saveload::save(&w).expect("сейв");
    let back = saveload::load(&bytes).expect("загрузка");
    assert_eq!(
        back.unit(killer).unwrap().kills,
        1,
        "счётчик пережил сохранение"
    );
    assert_eq!(
        state_hash(&back),
        state_hash(&w),
        "мир восстановлен целиком"
    );

    // Счётчик — часть отпечатка: подмена одного поля меняет state-hash.
    let mut other = w.clone();
    let hash_before = state_hash(&other);
    other.units[killer.index as usize].kills = 42;
    assert_ne!(
        state_hash(&other),
        hash_before,
        "kills обязан быть в state-hash"
    );
}
