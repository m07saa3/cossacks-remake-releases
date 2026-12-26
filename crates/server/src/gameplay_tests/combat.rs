use super::*;
mod autosave;
mod defeat;
mod network;
use defeat::kills;

enum Case {
    Normal,
    Autosave,
    LastTick,
}

#[test]
#[ignore = "requires extracted and asset-cache in the current directory"]
fn battle_victory() {
    battle_pairs(Case::Normal);
}

#[test]
#[ignore = "requires extracted and asset-cache in the current directory"]
fn installed_battle_autosave() {
    battle_pairs(Case::Autosave);
}

fn battle_pairs(case: Case) {
    // Два размера отряда для трёх маршрутов через поселения на озёрах (seed 42).
    for (nations, attackers) in nation_pairs().into_iter().zip([30, 24, 24]) {
        // «Без захвата крестьян» (dmscript.global:1073).
        run_battle(
            nations,
            attackers,
            MatchLobby {
                capture: 1,
                ..Default::default()
            },
            &case,
        );
    }
}

#[test]
#[ignore = "requires extracted and asset-cache in the current directory"]
fn capture_victory() {
    let lobby = MatchLobby::default();
    assert_eq!(lobby.capture, 0); // dmscript.global:1072
    battle(nation_pairs()[0], 30, lobby);
}

fn battle(nations: [u8; 2], attackers: u32, lobby: MatchLobby) -> sim::Replay {
    run_battle(nations, attackers, lobby, &Case::Normal)
}

fn run_battle(nations: [u8; 2], attackers: u32, lobby: MatchLobby, case: &Case) -> sim::Replay {
    let capture = lobby.capture;
    let (mut w, mut replay) = develop(nations, lobby);
    assert_eq!(w.capture_option(), capture);
    let workers = [0, 1].map(|owner| units(&w, owner));
    let countries = nations.map(|cid| sim::nation::sid_by_cid(cid).unwrap());
    let [_, barracks] = ["bla", "bar"].map(|suffix| {
        construct(
            &mut w,
            &mut replay,
            countries.map(|sid| format!("{sid}{suffix}")),
            &workers,
        )
    });
    let amounts = [attackers, 3];
    let classes = [0, 1].map(|i| {
        let bc = &w.building_classes[w.building(barracks[i]).unwrap().class as usize];
        // country.script:940–947
        let sid = if nations[i] == 10 {
            "pikemantur"
        } else {
            "pikeman"
        };
        let class = bc
            .produces
            .iter()
            .find(|e| w.classes[e.class as usize].sid == sid)
            .unwrap()
            .class;
        assert_eq!(
            sim::access::produce_access(&w, barracks[i], class),
            sim::Access::Ok
        );
        let before = w.stat(i as u8).res_on_units;
        issue(
            &mut w,
            &mut replay,
            Command::Produce {
                buildings: vec![barracks[i]],
                class,
                amount: amounts[i] as i32,
            },
        );
        assert!(w
            .stat(i as u8)
            .res_on_units
            .iter()
            .zip(before)
            .any(|(&v, old)| v > old));
        class
    });
    until(&mut w, |w| {
        (0..2).all(|i| w.stat(i as u8).produced_unit(classes[i]) == amounts[i])
    });
    let [army, guards] = [0, 1].map(|i| {
        let owner = i as u8;
        assert!(w.player(owner).in_game() && sim::victory::compute_in_game(&w, owner));
        assert!(w.player(owner).next_check() > sim::victory::CHECK_PERIOD_ALIVE);
        let troops: Vec<_> = units(&w, owner)
            .into_iter()
            .filter(|&id| w.unit(id).unwrap().class == classes[i])
            .collect();
        assert_eq!(troops.len(), amounts[i] as usize);
        troops
    });
    assert_ne!(w.player(0).team(), w.player(1).team());
    let restored = matches!(case, Case::Autosave).then(|| autosave::wait_and_load(&mut w));
    let defenders = (guards.len() + workers[1].len()) as u32;
    let origin = w.unit(army[0]).unwrap().pos;
    // Атака по местности в сторону второй стартовой точки, без выбора скрытых целей.
    let points = &replay.start.as_ref().unwrap().points;
    let goal = points
        .iter()
        .copied()
        .max_by_key(|&pos| (pos - origin).len_sq())
        .unwrap();
    let march = w.tick;
    // Встречаем противника перед поселением, чтобы ратуша не попала под захват.
    // На 1/8 пути в v139 (fra,tur) последний фраг совпадал с проверкой
    // победы. На 1/9 во всех парах можно проверить пустое поле до неё.
    let divisor = if matches!(case, Case::LastTick) { 8 } else { 9 };
    let home = points
        .iter()
        .copied()
        .min_by_key(|&pos| (pos - origin).len_sq())
        .unwrap();
    let militia = units(&w, 1);
    issue(
        &mut w,
        &mut replay,
        Command::Move {
            units: militia,
            goal: goal + (home - goal).scale(sim::Fx::ONE / divisor),
            attack: true,
            dir: V2::ZERO,
        },
    );
    issue(
        &mut w,
        &mut replay,
        Command::Move {
            units: army.clone(),
            goal,
            attack: true,
            dir: V2::ZERO,
        },
    );
    let mut losses = 0;
    let mut converted = Vec::new();
    let mut aided = false;
    let army_hp = |world: &World| {
        army.iter()
            .filter_map(|&id| world.unit(id))
            .map(|u| u.hp)
            .sum::<i32>()
    };
    let start_hp = army_hp(&w);
    while !w.match_over() {
        assert!(
            w.tick - march < 7000,
            "battle stalled at {}, losses {losses}",
            w.tick
        );
        let before = kills(&w, &army);
        let allies_before = kills(&w, &converted);
        w.step(&[]);
        let lost = w.stat(1).killed_units.values().sum::<u32>();
        // Фраг должен появиться на том же тике у пикинёров либо у захваченных
        // ими крестьян. Два удара по одной цели могут дать несколько фрагов
        // (miscext2.script:443–464).
        if lost > losses {
            let army_kills = kills(&w, &army) - before;
            let ally_kills = kills(&w, &converted) - allies_before;
            assert!(
                army_kills + ally_kills >= lost - losses,
                "unattributed losses at {}",
                w.tick
            );
            aided |= ally_kills > 0 && army_kills == 0;
            losses = lost;
        }
        for &id in &workers[1] {
            if w.unit(id).is_some_and(|u| u.owner == 0) && !converted.contains(&id) {
                assert_eq!(capture, 0);
                converted.push(id);
            }
        }
        assert_eq!(
            w.alive_by_owner(1) as u32 + losses + converted.len() as u32,
            defenders
        );
    }
    let captured = converted.len() as u32;
    assert!(army_hp(&w) < start_hp, "attackers took no damage");
    assert_eq!(aided, capture == 0);
    assert_eq!(losses + captured, defenders);
    assert_eq!(w.stat(1).killed_unit(classes[1]), guards.len() as u32);
    assert!(army
        .iter()
        .filter_map(|&id| w.unit(id))
        .any(|u| u.kills > 0 && (u.pos - goal).len_sq() < (origin - goal).len_sq()));
    assert_eq!(sim::population::used(&w, 1), 0);
    assert!(sim::victory::compute_in_game(&w, 0));
    assert!(!sim::victory::compute_in_game(&w, 1));
    assert_eq!(w.victory(0), Victory::Win);
    assert_eq!(w.victory(1), Victory::Lose);
    let victory_tick = w.tick - 1;
    for owner in [0, 1] {
        assert_eq!(w.player(owner).victory_tick(), Some(victory_tick));
        let produced = w.stat(owner).produced_units.values().sum::<u32>();
        let accounted =
            w.alive_by_owner(owner) as u32 + w.stat(owner).killed_units.values().sum::<u32>();
        if owner == 0 {
            assert_eq!(produced + captured, accounted);
        } else {
            assert_eq!(produced, accounted + captured);
        }
    }
    assert!(!replay
        .commands
        .iter()
        .any(|(_, cmd)| matches!(cmd, Command::Surrender { .. })));
    // Достроенная ратуша (progress.inc:107–120) остаётся у защитника
    // вплоть до объявления поражения, включая последний шаг симуляции.
    let has_defender_center = |world: &World| {
        world.buildings.iter().any(|b| {
            b.alive
                && b.built
                && b.owner == 1
                && world.building_classes[b.class as usize].usage == sim::building::USAGE_CENTER
        })
    };
    assert!(has_defender_center(&w));
    let mut checked_defeat = false;
    verify_replay(&w, &mut replay, |tick, world| {
        for owner in [0, 1] {
            let p = world.player(owner);
            assert!(p.present() && !p.left());
            if tick < march {
                assert!(p.in_game() && sim::victory::compute_in_game(world, owner));
                assert_eq!(world.stat(owner).killed_total(), 0);
            }
            if tick < victory_tick {
                assert!(p.in_game());
                assert_eq!(p.victory(), Victory::None);
                assert_eq!(p.victory_tick(), None);
            }
        }
        // run_with передаёт завершённый тик. Перед проверкой поражения
        // (progress.inc:89–128) ратуша остаётся на месте.
        if world.tick == victory_tick {
            assert!(!world.match_over());
            assert_eq!(world.player(1).next_check() + 1, victory_tick);
            assert!(has_defender_center(world));
            defeat::check(case, world, &w, &army);
            checked_defeat = true;
        }
    });
    assert!(checked_defeat);
    let [a, b] = countries;
    let ticks = w.tick;
    let hash = replay.expected_hash;
    let recruited = army.len();
    let commands = replay.commands.len();
    if let Some(restored) = restored {
        let saved = restored.tick;
        let tail = autosave::finish(restored, &w, &replay);
        println!("M4_AUTOSAVE_OK pair={a},{b} ticks={ticks} hash={hash:016x} saved={saved} tail={tail} victory_tick={victory_tick} winner=0");
    } else if matches!(case, Case::LastTick) {
        println!("M4_LAST_TICK_OK pair={a},{b} ticks={ticks} hash={hash:016x} victory_tick={victory_tick}");
    } else if capture == 0 {
        println!("M4_CAPTURE_OK pair={a},{b} ticks={ticks} hash={hash:016x} recruited={recruited} losses={losses} captured={captured} victory_tick={victory_tick} commands={commands} defenders={defenders} winner=0 surrendered=0");
    } else {
        println!("M4_BATTLE_OK pair={a},{b} ticks={ticks} hash={hash:016x} recruited={recruited} losses={losses} victory_tick={victory_tick} commands={commands}");
    }
    replay
}
