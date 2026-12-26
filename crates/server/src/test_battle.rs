//! Локальная проверка боя. Маска целиком сохраняется в обычном реплее партии.
use super::{HostArgs, Scenario};
use data::nation::ai_role as role;
use sim::start::{Legend, SetGroup, StartSet};

// Вне диапазона наборов из меню и --set.
pub(super) const SET: u8 = 14;

impl HostArgs {
    pub fn test_battle(seed: u64) -> Self {
        let mut args = Self {
            scenario: Scenario::Match,
            set: SET,
            seed,
            port: 0,
            ..Self::default()
        };
        args.lobby.map_size = 256;
        args.lobby.slots[1].bot = Some(1);
        args
    }
}

pub(super) fn layout() -> StartSet {
    let legends = [
        ('H', role::HOUSE),
        ('B', role::BA17),
        ('C', role::CENTER),
        ('S', role::STABLE),
        ('F', role::SMITH),
        ('x', role::PEASANT),
        ('p', role::INFANTRY17),
        ('m', role::MUSK17),
        ('r', role::REITAR),
        ('a', role::CANNON),
    ]
    .into_iter()
    .map(|(key, role)| Legend {
        key,
        role,
        cid: None,
        basename: String::new(),
    })
    .collect();
    // Между рядами зданий оставляем проходы. Войска за пределами двора.
    let mask = [
        "........H......................H........",
        "",
        "",
        "",
        "",
        "",
        ".................F......................",
        "",
        "",
        "",
        "",
        "",
        "....B..............C..............S.....",
        "",
        "",
        "",
        "",
        "",
        "...............xxxxxxxxx",
        "...............xxxxxxxxx",
        "",
        "",
        "........a......................a",
        "",
        ".....r.r.r....mmmmmmmmmmmm....r.r.r",
        "..............mmmmmmmmmmmm",
        ".....r.r.r....................r.r.r",
        "..............pppppppppppp",
        "..............pppppppppppp",
        "..............pppppppppppp",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    StartSet {
        startid: SET,
        add_resources: [20_000; 6],
        groups: vec![SetGroup {
            allowed: vec![0, 1], // Австрия и Франция
            add_resources: [0; 6],
            legends,
            mask,
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_solo_battle() {
        let args = HostArgs::test_battle(42);
        assert!(crate::resume::is_solo(&args));
        assert!(!args.lan);
        assert_eq!(args.lobby.map_size, 256);
        assert_eq!(args.lobby.slots.len(), 2);
        assert_eq!(args.set, layout().startid);
    }

    #[test]
    #[ignore = "requires extracted units and buildings, run from workspace root"]
    fn deployed_test_battle() {
        let mut world = crate::match_replay(&HostArgs::test_battle(42)).world();
        assert!(!world.is_bot(0) && world.is_bot(1));
        assert!(world.is_enemy(0, 1));
        for owner in [0, 1] {
            let mut counts = std::collections::BTreeMap::new();
            for unit in world.units.iter().filter(|u| u.owner == owner) {
                assert!(!world.map.blocked_at(unit.pos), "{owner}: {:?}", unit.pos);
                *counts.entry(unit.class).or_insert(0) += 1;
            }
            let mut sizes: Vec<_> = counts.into_values().collect();
            sizes.sort_unstable();
            assert_eq!(sizes, [2, 12, 18, 24, 36]);
            assert_eq!(
                world.buildings.iter().filter(|b| b.owner == owner).count(),
                6
            );
        }
        for _ in 0..100 {
            world.step(&[]);
        }
    }
}
