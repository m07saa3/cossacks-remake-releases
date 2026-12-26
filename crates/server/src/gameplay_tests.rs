use super::*;
mod combat;
use sim::{
    economy::{RES_FOOD, RES_WOOD},
    scenario::MatchSlot,
    BuildingId, Command, NodeId, UnitId, Victory, World, V2,
};

#[test]
#[ignore = "requires extracted and asset-cache in the current directory"]
fn gameplay() {
    for nations in nation_pairs() {
        play(nations);
    }
}

fn nation_pairs() -> [[u8; 2]; 3] {
    // Синтетические штампы допустимы для запуска сервера, но не для проверки M4.
    let db = data::patterns::PatternDb::load(&data::patterns::cache_path()).unwrap();
    assert!(!db.stamps.is_empty());
    // Австрия, Франция и Турция — country.script:11–12,21.
    [[0, 1], [1, 10], [10, 0]]
}

fn play(nations: [u8; 2]) {
    let (mut w, mut replay) = develop(nations, MatchLobby::default());
    issue(&mut w, &mut replay, Command::Surrender { owner: 1 });
    assert_eq!(w.victory(0), Victory::Win);
    assert_eq!(w.victory(1), Victory::Lose);
    verify_replay(&w, &mut replay, |_, _| {});
    let [a, b] = nations.map(|cid| sim::nation::sid_by_cid(cid).unwrap());
    println!(
        "M4_GAMEPLAY_OK pair={a},{b} ticks={} hash={:016x} commands={}",
        w.tick,
        replay.expected_hash,
        replay.commands.len()
    );
}

fn develop(nations: [u8; 2], lobby: MatchLobby) -> (World, sim::Replay) {
    let mut replay = match_replay(&HostArgs {
        scenario: Scenario::Match,
        seed: 42,
        set: 0,
        lobby: MatchLobby {
            slots: nations
                .iter()
                .enumerate()
                .map(|(i, &cid)| MatchSlot {
                    owner: i as u8,
                    cid,
                    team: i as u8 + 1,
                    bot: None,
                    color: i as u8,
                })
                .collect(),

            terrain_type: sim::start::TERRAIN_TYPE_RANDOM,
            ..lobby
        },
        ..Default::default()
    });
    assert_eq!(replay.start.as_ref().unwrap().bots, [None, None]);
    let mut w = replay.world();
    assert!(w.map.water_field_count() > 0);
    for (owner, cid) in nations.into_iter().enumerate() {
        let player = w.player(owner as u8);
        assert_eq!(player.nation, cid);
        assert_eq!(player.efficiency(RES_FOOD), 100); // player.script:109
    }
    let workers = [0, 1].map(|owner| units(&w, owner));
    let [centres, mills] = [
        nations.map(|cid| format!("{}cen", sim::nation::sid_by_cid(cid).unwrap())),
        nations.map(sim::nation::mill_sid),
    ]
    .map(|sids| construct(&mut w, &mut replay, sids, &workers));
    let upgrades = nations.map(|cid| format!("{}.1", sim::nation::mill_sid(cid)));
    for i in 0..2 {
        let cid = nations[i];
        let class = w.unit(workers[i][0]).unwrap().class;
        assert_eq!(
            sim::access::produce_access(&w, centres[i], class),
            sim::Access::Ok
        );
        issue(
            &mut w,
            &mut replay,
            Command::Produce {
                buildings: vec![centres[i]],
                class,
                amount: 1,
            },
        );
        let upgrade = sim::upgrade::def_index(&w.upgrade_defs, cid, &upgrades[i]).unwrap();
        issue(
            &mut w,
            &mut replay,
            Command::Upgrade {
                buildings: vec![mills[i]],
                upgrade,
            },
        );
        let from = w.unit(workers[i][0]).unwrap().pos;
        let (index, n) = w
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.alive && n.kind == RES_WOOD)
            .min_by_key(|(_, n)| (n.pos - from).len_sq())
            .unwrap();
        let node = NodeId {
            index: index as u32,
            generation: n.generation,
        };
        issue(
            &mut w,
            &mut replay,
            Command::Gather {
                units: workers[i].clone(),
                node,
            },
        );
    }
    let wood = RES_WOOD as usize;
    let stock = [0, 1].map(|owner| w.resources(owner)[wood]);
    until(&mut w, |w| {
        (0..2).all(|i| {
            w.resources(i as u8)[wood] > stock[i]
                && w.has_upgrade(i as u8, &upgrades[i])
                && w.stat(i as u8).produced_units.values().sum::<u32>() > workers[i].len() as u32
        })
    });
    for (i, initial) in workers.iter().enumerate() {
        let owner = i as u8;
        // mil.1 прибавляет 140 к базе (country.script:3454, player.script:1813).
        assert_eq!(w.player(owner).efficiency(RES_FOOD), 240);
        let recruits = units(&w, owner)
            .into_iter()
            .filter(|id| !initial.contains(id))
            .collect::<Vec<_>>();
        let [id] = recruits[..] else {
            panic!("expected one new peasant for {owner}")
        };
        let u = w.unit(id).unwrap();
        assert_eq!(u.class, w.unit(initial[0]).unwrap().class);
        let stat = w.stat(owner);
        assert_eq!(
            stat.produced_units.get(&u.class),
            Some(&(initial.len() as u32 + 1))
        );
        assert_eq!(stat.produced_buildings.values().sum::<u32>(), 2);
        assert!(stat.res_total[wood] > 0);
        assert!(stat.res_on_upgrade.iter().any(|&v| v > 0));
        let start = u.pos;
        let goal = start + V2::from_int(6, 0);
        issue(
            &mut w,
            &mut replay,
            Command::Move {
                units: vec![id],
                goal,
                attack: false,
                dir: V2::ZERO,
            },
        );
        until(&mut w, |w| {
            (w.unit(id).unwrap().pos - goal).len() < sim::Fx::from_num(1)
        });
    }
    assert_eq!(w.victory(0), Victory::None);
    assert_eq!(w.victory(1), Victory::None);
    (w, replay)
}

fn verify_replay(w: &World, replay: &mut sim::Replay, after_tick: impl FnMut(u64, &World)) {
    replay.ticks = w.tick;
    replay.expected_hash = sim::snapshot::state_hash(w);
    let decoded = sim::Replay::decode(&replay.encode().unwrap()).unwrap();
    assert_eq!(decoded.commands, replay.commands);
    let restored = decoded.run_with(after_tick);
    assert_eq!(sim::snapshot::state_hash(&restored), replay.expected_hash);
    assert_same_outcome(w, &restored);
}

fn assert_same_outcome(w: &World, restored: &World) {
    assert_eq!(restored.tick, w.tick);
    for owner in [0, 1] {
        assert_eq!(restored.stat(owner), w.stat(owner));
        assert_eq!(restored.victory(owner), w.victory(owner));
        assert_eq!(
            restored.player(owner).victory_tick(),
            w.player(owner).victory_tick()
        );
    }
}

fn units(w: &World, owner: u8) -> Vec<UnitId> {
    w.units
        .iter()
        .enumerate()
        .filter(|(_, u)| u.owner == owner && u.alive)
        .map(|(i, u)| UnitId {
            index: i as u32,
            generation: u.generation,
        })
        .collect::<Vec<_>>()
}

fn construct(
    w: &mut World,
    replay: &mut sim::Replay,
    sids: [String; 2],
    workers: &[Vec<UnitId>; 2],
) -> [BuildingId; 2] {
    let ids = [0, 1].map(|i| {
        let owner = i as u8;
        let class = w
            .building_classes
            .iter()
            .position(|b| b.sid == sids[i])
            .unwrap() as u16;
        assert_eq!(
            sim::access::construct_access(w, owner, class),
            sim::Access::Ok
        );
        let from = w.unit(workers[i][0]).unwrap().pos;
        let pos = (-16..=16)
            .flat_map(|x| (-16..=16).map(move |y| from + V2::from_int(x, y)))
            .filter(|&p| w.can_place_building(owner, class, p).is_ok())
            .min_by_key(|&p| (p - from).len_sq())
            .unwrap();
        issue(
            w,
            replay,
            Command::Construct {
                owner,
                class,
                pos,
                builders: workers[i].clone(),
            },
        );
        let (index, b) = w
            .buildings
            .iter()
            .enumerate()
            .find(|(_, b)| b.owner == owner && b.class == class)
            .unwrap();
        assert!(!b.built);

        BuildingId {
            index: index as u32,
            generation: b.generation,
        }
    });
    until(w, |w| ids.iter().all(|&id| w.building(id).unwrap().built));
    ids
}

fn issue(w: &mut World, replay: &mut sim::Replay, cmd: Command) {
    replay.commands.push((w.tick, cmd.clone()));
    w.step(&[cmd]);
}

#[track_caller]
fn until(w: &mut World, done: impl Fn(&World) -> bool) {
    for _ in 0..4000 {
        if done(w) {
            return;
        }
        w.step(&[]);
    }

    panic!(
        "timeout at tick {}, building hp {:?}",
        w.tick,
        w.buildings.iter().map(|b| b.hp).collect::<Vec<_>>()
    )
}
