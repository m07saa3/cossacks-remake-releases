use sim::{Command, Fx, Map, Replay, Target, UnitId, V2};

pub(super) fn replay(archer: bool) -> Replay {
    let mut replay = sim::scenario::battle(1, 700, 12345);
    replay.map = Map::open(72, 56);
    replay.commands.clear();
    let class = if archer {
        sim::scenario::CLASS_ARCHER
    } else {
        sim::scenario::CLASS_MUSKETEER
    };
    let mut shooters = Vec::new();
    let mut targets = Vec::new();
    for k in 0..1200 {
        let n = k % 600;
        let pos = V2::new(
            Fx::from_num(8 + (k / 600) * 24) + Fx::from_num(n % 12) / 2,
            Fx::from_num(8) + Fx::from_num(n / 12) * 3 / 4,
        );
        replay.commands.push((
            0,
            Command::Spawn {
                owner: 0,
                class,
                pos,
            },
        ));
        replay.commands.push((
            0,
            Command::Spawn {
                owner: 1,
                class: sim::scenario::CLASS_PIKEMAN,
                pos: pos + V2::from_int(12, 0),
            },
        ));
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
fn volley_fixture() {
    for archer in [false, true] {
        let mut prev = vec![0; 2400];
        let mut peak = (0, 0);
        let world = replay(archer).run_with(|tick, world| {
            let mut count = 0;
            for (i, unit) in world.units.iter().enumerate() {
                if unit.owner == 0 && unit.strike_seq != prev[i] {
                    count += 1;
                }
                prev[i] = unit.strike_seq;
            }
            if count > peak.1 {
                peak = (tick, count);
            }
        });
        println!(
            "archer={archer} peak={peak:?} hash={:016x}",
            sim::snapshot::state_hash(&world)
        );
        assert_eq!(peak.1, 1200);
        // С 447d5e9 доворот обязателен и для пехоты (combat/fire.rs,
        // aim_at). Старт −Y, цель +X. Восемь шагов по 11,125° на
        // тиках 400–407 оставляют 1° при допуске 10°. За это время
        // latch_state_tags уже запомнил оружие: enter_attack не добавляет
        // ни 2 тика лука, ни 22 тика мушкета. Классы заданы в scenario::battle.
        assert_eq!(peak.0, 408);
    }
}

/// Same client and replay, with the ordinary Winit runner and enabled audio.
pub(super) fn windowed(mut app: bevy::prelude::App, dir: &std::path::Path) {
    use super::*;
    use bevy::audio::AudioPlayer;
    use std::fmt::Write;
    let dir = dir.to_path_buf();
    let mut samples = Vec::new();
    let mut previous = None;
    let mut rows = String::from("tick,alpha,emitters,cues,sfx_players,audio_sinks,interval_ns\n");
    let mut peak = 0;
    let mut players_peak = 0;
    let mut cues_peak = 0;
    let mut sinks_peak = 0;
    let capture_start = env::var("CR_SERIES_CAPTURE_TICK")
        .ok()
        .map(|v| v.parse::<u64>().unwrap());
    let mut last_capture = None;
    app.add_systems(Last, (move |game: Res<Game>, loading: Res<LoadingRes>, settings: Res<crate::sound::SoundSettings>, players: Query<&AudioPlayer, With<crate::sound::SfxVoice>>, sinks: Query<&bevy::audio::AudioSink, With<crate::sound::SfxVoice>>, mut exit: MessageWriter<AppExit>, mut commands: Commands| {
        let tick = game.craters.display_tick();
        if tick < 390 || loading.shown { return; }
        assert!(!settings.mute && settings.master > 0.0 && settings.fx > 0.0);
        if capture_start.is_some_and(|start| (start..=start+4).contains(&tick)) && last_capture != Some(tick) {
            last_capture = Some(tick);
            commands.spawn(Screenshot::primary_window()).observe(save_to_disk(dir.join(format!("window-{tick}.png"))));
        }
        let now = Instant::now();
        let emitters = game.particles.bench_count();
        let cues = game.cues.len();
        let voices = players.iter().count();
        let sinks = sinks.iter().count();
        peak = peak.max(emitters);
        players_peak = players_peak.max(voices);
        cues_peak = cues_peak.max(cues);
        sinks_peak = sinks_peak.max(sinks);
        if let Some(last) = previous.replace(now) {
            let ns = now.duration_since(last).as_nanos();
            samples.push(ns);
            writeln!(rows, "{tick},{},{emitters},{cues},{voices},{sinks},{ns}", game.alpha).unwrap();
        }
        if tick >= 520 {
            let ms = samples.iter().map(|&ns| ns as f32 / 1e6).collect::<Vec<_>>();
            let (pct, above) = super::super::super::interval_stats(&ms);
            let fps = samples.len() as f64 / (samples.iter().sum::<u128>() as f64 * 1e-9);
            let summary = format!("windowed real replay 390..{tick} fps={fps:.2} p50/95/99={pct:?} over25/33/50={above:?} particle_peak={peak} cues_peak={cues_peak} voices_peak={players_peak} audio_sinks_peak={sinks_peak} master={} fx={} mute={}", settings.master, settings.fx, settings.mute);
            fs::write(dir.join("summary.txt"), &summary).unwrap();
            fs::write(dir.join("volley.csv"), &rows).unwrap();
            fs::write(dir.join("intervals.ns"), samples.iter().map(|n| format!("{n}\n")).collect::<String>()).unwrap();
            println!("{summary}");
            exit.write(AppExit::Success);
        }
    }).run_if(in_state(AppState::Game)));
    assert_eq!(app.run(), AppExit::Success);
}
