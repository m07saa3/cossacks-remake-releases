//! Конвенция derived-кэшей (`docs/design/perf-plan.md` §6.4, кирпич N-P5):
//! производные величины живут в `Scratch`, в state-hash не
//! входят и обязаны совпадать с честным пересчётом ПОСЛЕ КАЖДОГО ТИКА.
//!
//! Красный тест здесь = пропущен хук дельты (рождение, смерть, захват, бунт,
//! появление или снос объекта ресурса), то есть кэш врёт, а с ним врут гейт
//! населения (`doprogressorders.inc:142`) и лимит артиллерии (:154-169).

use sim::replay::Replay;
use sim::snapshot::{load, save, state_hash};
use sim::{scenario, Command};

fn commands_at(r: &Replay, t: u64) -> Vec<Command> {
    r.commands
        .iter()
        .filter(|(tick, _)| *tick == t)
        .map(|(_, c)| c.clone())
        .collect()
}

/// Прогон сценария с проверкой «кэш == пересчёт» на каждом тике.
fn walk(name: &str, r: &Replay) {
    let mut w = r.world();
    for t in 0..r.ticks {
        w.step(&commands_at(r, t));
        if let Err(e) = w.check_derived_caches() {
            panic!("{name}, тик {t}: {e}");
        }
    }
}

#[test]
fn battle_keeps_counters_and_node_grid_in_sync() {
    walk("бой", &scenario::battle(60, 300, 11));
}

#[test]
fn gathering_keeps_counters_and_node_grid_in_sync() {
    // Добыча валит деревья: список нод меняется, и решётка окружения обязана
    // пересобираться по флагу, а не «сама собой каждый тик».
    walk("добыча", &scenario::gathering(12, 900, 15));
}

#[test]
fn production_stand_keeps_counters_in_sync() {
    walk("поздняя партия", &scenario::late(40, 120, 42));
}

/// Буферы кирпича N-P7 (`Scratch::gatherers` — добытчики, `Scratch::stores` —
/// склады) внутритиковые: их набивает НАЧАЛО фазы экономики, а между тиками
/// они переиспользуются только как память. Пинним это тем, что мир, у которого
/// буферы выбрасывают КАЖДЫЙ тик (снапшот туда-обратно), идёт тик в тик тем
/// же state-hash, что и мир с живым кэшем. Круг `save` → `load` выбрасывает
/// кэш. В `Scratch` сохраняется только порядок ключей полных полей (M4-S1).
#[test]
fn gathering_is_the_same_with_the_scratch_thrown_away_every_tick() {
    let r = scenario::gathering(12, 400, 15);
    let mut kept = r.world();
    let mut fresh = r.world();
    for t in 0..400 {
        let cmds = commands_at(&r, t);
        kept.step(&cmds);
        fresh.step(&cmds);
        fresh = load(&save(&fresh).unwrap()).unwrap();
        assert_eq!(
            state_hash(&kept),
            state_hash(&fresh),
            "тик {t}: мир без кэша разошёлся с миром с кэшем"
        );
    }
}

/// Мир из снапшота приходит без счётчиков. Они обязаны пересобраться
/// сами и дальше совпадать с пересчётом.
#[test]
fn snapshot_restores_the_caches() {
    let r = scenario::gathering(12, 600, 15);
    let mut w = r.world();
    for t in 0..300 {
        w.step(&commands_at(&r, t));
    }
    let mut restored = load(&save(&w).unwrap()).unwrap();
    // До первого тика кэша нет — запросы обязаны отвечать честным проходом.
    assert_eq!(restored.alive_count(), w.alive_count());
    assert_eq!(restored.alive_by_owner(0), w.alive_by_owner(0));
    for t in 300..600 {
        let cmds = commands_at(&r, t);
        w.step(&cmds);
        restored.step(&cmds);
        restored
            .check_derived_caches()
            .expect("кэш после снапшота разошёлся");
        assert_eq!(restored.alive_count(), w.alive_count());
    }
}

/// Копия мира для наблюдателя (`view_clone`) идёт без тяжёлых буферов.
/// Ответы обязаны остаться теми же — иначе клиент увидел бы нулевое
/// население.
#[test]
fn view_clone_answers_the_same_without_the_cache() {
    let r = scenario::battle(60, 120, 11);
    let mut w = r.world();
    for t in 0..120 {
        w.step(&commands_at(&r, t));
    }
    let view = w.view_clone();
    // Счётчики уезжают в копию (двести байт против прохода по юнитам на
    // каждом кадре наблюдателя) и обязаны совпадать с её же пересчётом.
    view.check_derived_caches()
        .expect("счётчики копии-наблюдателя разошлись с пересчётом");
    assert_eq!(view.alive_count(), w.alive_count());
    for owner in 0..2u8 {
        assert_eq!(view.alive_by_owner(owner), w.alive_by_owner(owner));
        assert_eq!(
            sim::population::used(&view, owner),
            sim::population::used(&w, owner)
        );
        for ind in 0..sim::access::NUM_ARTILLERY_TYPES {
            assert_eq!(
                sim::access::art_count(&view, owner, ind),
                sim::access::art_count(&w, owner, ind)
            );
        }
    }
}
