//! Гейты детерминизма — самые важные тесты репозитория.
//! Красный тест здесь = сломан lockstep, мержить нельзя.

use sim::replay::Replay;
use sim::scenario::{self, CLASS_PIKEMAN};
use sim::snapshot::{load, save, state_hash};
use sim::{Command, Fx, Map, World, V2};

/// Команды реплея для тика t (линейный скан — в тестах достаточно).
fn commands_at(r: &Replay, t: u64) -> Vec<Command> {
    r.commands
        .iter()
        .filter(|(tick, _)| *tick == t)
        .map(|(_, c)| c.clone())
        .collect()
}

#[test]
fn two_runs_identical_hash() {
    let r = scenario::battle(100, 300, 7);
    let a = r.final_hash();
    let b = r.final_hash();
    assert_eq!(a, b, "детерминизм сломан");
}

#[test]
fn march_two_runs_identical_hash() {
    let r = scenario::march(60, 400, 3);
    assert_eq!(r.final_hash(), r.final_hash(), "детерминизм марша сломан");
}

#[test]
fn different_seed_different_hash() {
    // sanity: hash вообще на что-то реагирует
    let a = scenario::battle(50, 100, 7).final_hash();
    let b = scenario::battle(50, 100, 8).final_hash();
    // rng в состоянии мира различается даже без его использования
    assert_ne!(a, b);
}

#[test]
fn snapshot_resim_invariant() {
    // save → load → досимулировать == досимулировать без сейва.
    // После load кэши scratch пустые — поведение обязано совпасть бит-в-бит.
    let r = scenario::battle(60, 400, 7);
    let mut original = r.world();
    for t in 0..200 {
        original.step(&commands_at(&r, t));
    }
    let bytes = save(&original).unwrap();
    let mut restored = load(&bytes).unwrap();
    assert_eq!(state_hash(&original), state_hash(&restored));

    for t in 200..400 {
        let cmds = commands_at(&r, t);
        original.step(&cmds);
        restored.step(&cmds);
    }
    assert_eq!(
        state_hash(&original),
        state_hash(&restored),
        "снапшот-инвариант сломан: реджойн даст десинк"
    );
}

#[test]
fn movement_arrives_exactly() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    let id = w.spawn(0, CLASS_PIKEMAN, V2::from_int(2, 2));
    let goal = V2::from_int(3, 2);
    w.step(&[Command::Move {
        units: vec![id],
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    // скорость 1.2 ед/с при 20 тиках → 0.06 за тик, дойдёт за ≤17 тиков
    for _ in 0..20 {
        w.step(&[]);
    }
    // Одиночный юнит — это группа 1×1 (`_group_CalcColsRows`,
    // group.script:49-52), и точка приказа у неё, как у всякой группы, ПЕРЕДНЯЯ
    // КРОМКА строя: юнит встаёт на пол-клетки позади (`writemove.inc:88`,
    // `docs/spec/orders.md` §7.5). Клетка сборной группы = `radius·4` = 40 px =
    // 0.75 тайла, значит сдвиг ровно 0.375 тайла против `dir = (1, 0)`.
    let stop = V2::new(goal.x - Fx::from_num(3) / 8, goal.y);
    let u = w.unit(id).unwrap();
    assert_eq!(u.pos, stop, "прибытие должно быть точным (без дрожания)");
    assert_eq!(u.pos.x, Fx::from_num(21) / 8);
    assert!(
        matches!(u.order, sim::Order::Move { arrived: true, .. }),
        "после прибытия юнит стоит (arrived)"
    );
}

#[test]
fn spawn_reuses_slot_with_new_generation() {
    let mut w = World::new(1, Map::open(16, 16), scenario::m1_classes());
    let a = w.spawn(0, CLASS_PIKEMAN, V2::from_int(1, 1));
    w.kill(a);
    assert!(w.unit(a).is_none());
    let b = w.spawn(1, CLASS_PIKEMAN, V2::from_int(2, 2));
    assert_eq!(a.index, b.index, "free-list должен переиспользовать слот");
    assert_ne!(a.generation, b.generation);
    assert!(w.unit(b).is_some());
}
