use super::*;

#[test]
#[ignore = "requires extracted and asset-cache in the current directory"]
fn last_tick_kill() {
    run_battle(
        nation_pairs()[1],
        24,
        MatchLobby {
            capture: 1,
            ..Default::default()
        },
        &Case::LastTick,
    );
}

// Учитываем и павших на этом шаге. После начала боя найма и переиспользования слотов нет.
pub(super) fn kills(w: &World, ids: &[UnitId]) -> u32 {
    ids.iter()
        .map(|id| {
            let u = &w.units[id.index as usize];
            assert_eq!(u.generation, id.generation);
            assert_eq!(u.owner, 0);
            u32::from(u.kills)
        })
        .sum()
}

pub(super) fn check(case: &Case, before: &World, after: &World, army: &[UnitId]) {
    if matches!(case, Case::LastTick) {
        // Последняя цель жива перед тиком победы. Бой идёт до victory::run,
        // автоматическое добивание (victory::kill_unit_section) фраг не даёт.
        assert_eq!(before.tick, 7055);
        assert_eq!(before.alive_by_owner(1), 1);
        assert_eq!(sim::population::used(before, 1), 1);
        assert!(sim::victory::compute_in_game(before, 1));
        let id = units(before, 1)[0];
        let class = before.unit(id).unwrap().class;
        assert!(after.unit(id).is_none());
        assert_eq!(
            after.stat(1).killed_unit(class),
            before.stat(1).killed_unit(class) + 1
        );
        assert!(kills(after, army) > kills(before, army));
    } else {
        assert_eq!(before.alive_by_owner(1), 0);
        assert_eq!(sim::population::used(before, 1), 0);
        assert!(!sim::victory::compute_in_game(before, 1));
        assert_eq!(before.stat(1).killed_units, after.stat(1).killed_units);
    }
}
