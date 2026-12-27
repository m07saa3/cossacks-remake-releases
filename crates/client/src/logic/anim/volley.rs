use super::*;
use sim::{Command, Fx, Map, Replay, Target, V2};
use std::collections::BTreeSet;
use std::time::Instant;

const CLASS: u16 = sim::scenario::CLASS_MUSKETEER;
const COUNT: usize = 1200;

// Стенд perfprobe/bench/series/volley.rs, укороченный до второго залпа.
fn replay(shooter: u16) -> Replay {
    let mut replay = sim::scenario::battle(1, 520, 12345);
    replay.map = Map::open(72, 56);
    replay.commands.clear();
    let mut shooters = Vec::new();
    let mut targets = Vec::new();
    for k in 0..COUNT as u32 {
        let n = k % 600;
        let pos = V2::new(
            Fx::from_num(8 + (k / 600) * 24) + Fx::from_num(n % 12) / 2,
            Fx::from_num(8) + Fx::from_num(n / 12) * 3 / 4,
        );
        for (owner, class, pos) in [
            (0, shooter, pos),
            (1, sim::scenario::CLASS_PIKEMAN, pos + V2::from_int(12, 0)),
        ] {
            replay
                .commands
                .push((0, Command::Spawn { owner, class, pos }));
        }
        shooters.push(UnitId {
            index: 2 * k,
            generation: 0,
        });
        targets.push(UnitId {
            index: 2 * k + 1,
            generation: 0,
        });
    }
    for units in [&shooters, &targets] {
        replay.commands.push((
            0,
            Command::SearchEnemy {
                units: units.clone(),
                on: false,
            },
        ));
    }
    replay.commands.push((
        0,
        Command::StandGround {
            units: targets.clone(),
            on: true,
        },
    ));
    for (id, target) in shooters.into_iter().zip(targets) {
        replay.commands.push((
            400,
            Command::Attack {
                units: vec![id],
                target: Target::Unit(target),
            },
        ));
    }
    replay
}

#[test]
#[ignore = "требует установленные модели"]
fn installed_volley() {
    let dir = importer::find_game_dir(None).unwrap();
    let actor = importer::acl::AnimBinder::load(&dir)
        .object("musketeer")
        .unwrap();
    let model = &importer::load_unit_parts(&dir, "musketeer").unwrap()[0].model;
    let (mut cycles, _) = resolve_cycles(
        "musketeer",
        &model.cycles,
        model.frame_count() as u32,
        model.fps,
    );
    crate::vat::attach_musket(model, &mut cycles);
    let track = cycles.muzzle_track.clone().unwrap();
    let distance = |a: usize, b: usize| {
        let mut feet: f32 = 0.;
        let mut maximum: f32 = 0.;
        for (p, q) in model.frames[a].iter().zip(&model.frames[b]) {
            let d = ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
                * 0.5;
            maximum = maximum.max(d);
            if p[2] < 0.15 {
                feet = feet.max(d);
            }
        }
        println!("{a} → {b}: feet {feet:.7} max {maximum:.7}");
        maximum
    };
    for row in 118..=124 {
        assert!(distance(117, row) < 0.0001);
    }
    distance(379, 99);
    distance(124, 256);
    distance(153, 99);
    distance(256, 257);
    let (states, _) = aclplay::ClassStates::compile(&actor);
    let mut animator = Animator::new();
    animator.install_class(CLASS, cycles);
    animator.install_states(CLASS, states);
    let mut prev = Vec::new();
    let mut last = vec![None; COUNT];
    let mut times = Vec::new();
    let mut hits = Vec::new();
    let mut moved = 0;
    let mut samples = 0;
    let mut windows = [0; 4];
    let mut distinct = [0; 4];
    let mut ticks = [0; 4];
    let mut peak = [0; 4];
    let mut moving = [0; 4];
    let mut active_frames = [0; 4];
    let mut max_step = [0_f32; 4];
    let mut last_tip = vec![None; COUNT];
    let mut last_native_tip = None;
    let mut native_moving = 0;
    let mut native_active = 0;
    replay(CLASS).run_with(|tick, world| {
        if tick < 390 {
            return;
        }
        let curr = crate::logic::view_units(world);
        if prev.is_empty() {
            animator.resync(&curr);
        }
        let now = Instant::now();
        animator.on_tick_with_world(&prev, &curr, Some(world));
        let elapsed = now.elapsed();
        let events = animator.take_hits();
        if !events.is_empty() {
            hits.push((tick, events.len()));
        }
        for event in events {
            assert_eq!(event.muzzle_local, Some(track[99]));
            assert_eq!(animator.sample(event.slot, CLASS).unwrap().phase, 0.);
            assert_eq!(event.strike_seq, curr[event.slot].strike_seq);
            assert_eq!(event.facing, curr[event.slot].facing);
            assert_eq!((event.x, event.y), (curr[event.slot].x, curr[event.slot].y));
            assert_eq!(event.at, animator.clock);
        }
        for _ in 0..3 {
            let now = Instant::now();
            let poses = (0..COUNT)
                .map(|k| animator.pose(k * 2, CLASS).unwrap())
                .collect::<Vec<_>>();
            times.push((now.elapsed() + elapsed / 3).as_nanos() as u64);
            if (400..516).contains(&tick) {
                let mut phases = BTreeSet::new();
                let group = match poses[0].current.start {
                    353 => 0,
                    99 => 1,
                    256 => 2,
                    _ => 3,
                };
                if group == 1 {
                    // Базовая фаза до визуальной поправки на том же такте.
                    let slot = animator.slots[0].unwrap();
                    let cur = slot.cursor.unwrap();
                    let phase =
                        aclplay::frame_phase(animator.clock - cur.since, slot.acl_frame_secs);
                    let native = once_at_phase(CycleRange { start: 99, len: 26 }, phase);
                    let tip = sample_muzzle(&track, native).unwrap();
                    if last_native_tip.is_none_or(|previous| moved_tip(previous, tip) > 0.0001) {
                        native_moving += COUNT;
                        native_active += 1;
                    }
                    last_native_tip = Some(tip);
                } else {
                    last_native_tip = None;
                }
                let mut any_motion = false;
                for (k, pose) in poses.iter().enumerate() {
                    assert_eq!(pose.current.start, poses[0].current.start);
                    phases.insert((pose.current.phase * 16.).round() as u32);
                    if last[k] != Some(*pose) {
                        moved += 1;
                    }
                    last[k] = Some(*pose);
                    samples += 1;
                    let tip = sample_muzzle(&track, pose.current).unwrap();
                    if let Some(old) = last_tip[k] {
                        let step = moved_tip(old, tip);
                        max_step[group] = max_step[group].max(step);
                        if step > 0.0001 {
                            moving[group] += 1;
                            any_motion = true;
                        }
                    }
                    last_tip[k] = Some(tip);
                }
                active_frames[group] += usize::from(any_motion);
                windows[group] += 1;
                distinct[group] += phases.len();
                peak[group] = peak[group].max(phases.len());
                ticks[group] += usize::from(phases.len() > 1);
            }
            animator.advance(TICK_SECS / 3.);
        }
        prev = curr;
    });
    times.sort_unstable();
    println!("hits {hits:?}, moved {moved}/{samples}, windows {windows:?}, >1 {ticks:?}, sum {distinct:?}, peak {peak:?}, ns p50/95 {} / {}", times[times.len()/2], times[times.len()*95/100]);
    println!("moving tips {moving:?}, active frames {active_frames:?}, max step {max_step:?}");
    println!("native attack: moving tips {native_moving}, active frames {native_active}");
    assert!(native_active < active_frames[1] && native_moving < moving[1]);
    assert_eq!(hits, [(408, COUNT), (502, COUNT)]);
    assert!(ticks[0] > 0 && ticks[1] > 0 && ticks[2] == windows[2]);
    assert!(max_step[1] < 0.05);
    check_preparation(&mut animator);
}

fn moved_tip(from: [f32; 3], to: [f32; 3]) -> f32 {
    from.iter()
        .zip(to)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f32>()
        .sqrt()
}

// При цели прямо по курсу ядро действительно назначает 22 тика подготовки.
// Соседи входят вместе, один получает отмену, другой завершает действие.
fn check_preparation(animator: &mut Animator) {
    let world = sim::World::new(1, Map::open(32, 32), sim::scenario::m1_classes());
    let total = world.classes[CLASS as usize].slot(0).unwrap().windup_ticks;
    let mut idle = crate::logic::tests_support::unit_of_class(CLASS);
    idle.ranged = true;
    let mut units = [idle, idle];
    units[1].id.index = 1;
    animator.resync(&units);
    let mut prior = units;
    let mut previous = [0.; 2];
    let mut varied = 0;
    for remaining in (1..=total).rev() {
        for unit in &mut units {
            unit.attack_state = Some(0);
            unit.weapon_ready = true;
            unit.clip_ticks = remaining;
        }
        animator.on_tick_with_world(&prior, &units, Some(&world));
        assert!(animator.take_hits().is_empty());
        for _ in 0..3 {
            for (i, phase) in previous.iter_mut().enumerate() {
                let pose = animator.sample(i, CLASS).unwrap();
                assert_eq!(pose.start, 353);
                assert!(pose.phase >= *phase && pose.phase <= 26.);
                *phase = pose.phase;
            }
            varied += usize::from(previous[0] != previous[1]);
            animator.advance(TICK_SECS / 3.);
        }
        prior = units;
    }
    assert!(varied > 0);
    assert_eq!(animator.sample(0, CLASS).unwrap().phase, 26.);
    assert_eq!(animator.sample(1, CLASS).unwrap().phase, 26.);
    units[0].strike_seq = 1;
    units[0].clip_ticks = 0;
    units[1].attack_state = None;
    units[1].clip_ticks = 0;
    units[1].weapon_ready = false;
    animator.on_tick_with_world(&prior, &units, Some(&world));
    let hits = animator.take_hits();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].slot, 0);
    assert_eq!(animator.sample(0, CLASS).unwrap().phase, 0.);
    assert!(!matches!(
        animator.slots[1].unwrap().mode,
        Mode::Attack { .. }
    ));
    println!(
        "preparation: {total} ticks, varied {varied}/{} frames",
        total * 3
    );
}

#[test]
fn volley_direction() {
    for class in [CLASS, sim::scenario::CLASS_ARCHER] {
        let mut peak = Vec::new();
        replay(class).run_with(|tick, world| {
            if tick == 399 {
                let unit = &world.units[0];
                let target = &world.units[1];
                let delta = target.pos - unit.pos;
                let step = world.classes[class as usize].turn_step;
                assert_eq!(unit.facing, V2::from_int(0, -1));
                assert_eq!(delta, V2::from_int(12, 0));
                assert_eq!(
                    sim::rotate::ticks_to_aim(unit.facing, delta, step, Fx::from_num(10)),
                    8
                );
            }
            if tick >= 400 {
                let count = world
                    .units
                    .iter()
                    .filter(|u| u.owner == 0 && u.strike_seq != 0)
                    .count();
                if peak.is_empty() && count != 0 {
                    peak.push((tick, count));
                }
            }
        });
        println!("{class}: {peak:?}");
        assert_eq!(peak, [(408, COUNT)]);
    }
}
