use super::*;
use crate::{record_path, run_resumed_host, HostStatus};
use net::{
    udp::SERVER_PEER, ClientSession, ClientState, HostConfig, HostMsg, Transport, TransportEvent,
    UdpClientTransport, MS_PER_TICK,
};
use sim::{scenario, snapshot::state_hash, victory::Victory, Command, UnitId, V2};
use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    mpsc, Arc,
};
use std::time::{Duration, Instant};

fn fixture(tag: &str, ticks: u64) -> (SaveDir, HostArgs, HostSession) {
    let dir = SaveDir::new(std::env::temp_dir().join(format!("solo-{tag}-{}", std::process::id())));
    let mut lobby = MatchLobby {
        map_size: 96,
        slots: scenario::MatchSetup::default().slots,
        colors: vec![6, 1],
        ..Default::default()
    };
    lobby.slots[0].color = 6;
    lobby.slots[1].cid = 0;
    lobby.slots[1].bot = Some(1);
    let args = HostArgs {
        scenario: Scenario::Match,
        lobby,
        lan: true, // обычное «Своя игра» с ботами
        ..Default::default()
    };
    let mut peasant = scenario::m1_classes().remove(0);
    peasant.sid = "peaaus".into();
    peasant.usage = sim::start::USAGE_PEASANT;
    peasant.weapon = None;
    let r = scenario::match_replay(
        &args.lobby.to_setup(args.seed, 0, 0),
        vec![peasant],
        vec![],
        vec![],
        None,
        vec![V2::from_int(24, 24), V2::from_int(72, 72)],
    );
    let world = r.world();
    let movement = Command::Move {
        units: vec![UnitId {
            index: 0,
            generation: 0,
        }],
        goal: V2::from_int(44, 44),
        attack: false,
        dir: V2::ZERO,
    };
    let mut host = HostSession::new_with_start_map(
        world,
        vec![(2, movement)],
        HostConfig {
            seed: r.seed,
            start: r.start,
            colors: args.lobby.colors.clone(),
            ..Default::default()
        },
        r.map,
    );
    for tick in 0..ticks {
        host.advance(tick * MS_PER_TICK);
    }
    dir.save_solo("test", &args, &host).unwrap();
    (dir, args, host)
}

#[test]
fn rejects_broken_legacy_multiplayer_and_divergent_history() {
    let (dir, mut args, host) = fixture("bad", 67);
    let mut bytes = dir.read_bytes("test").unwrap();
    dir.write_bytes("test", &bytes[..bytes.len() - 1]).unwrap();
    assert!(dir.load_solo("test", 0, false).is_err());
    bytes[4] ^= 1;
    dir.write_bytes("test", &bytes).unwrap();
    assert!(dir.load_solo("test", 0, false).is_err());
    bytes[4] ^= 1;
    bytes[18] ^= 1;
    dir.write_bytes("test", &bytes).unwrap();
    assert!(dir.load_solo("test", 0, false).is_err());
    dir.save_world("test", host.world(), &[]).unwrap();
    assert!(dir.load_solo("test", 0, false).is_err());
    assert_eq!(
        state_hash(&dir.load_world("test").unwrap()),
        state_hash(host.world())
    );
    args.lobby.slots[1].bot = None;
    assert!(dir.save_solo("test", &args, &host).is_err());
    dir.delete("test").unwrap();
    std::fs::remove_dir(dir.root()).unwrap();
}

#[test]
fn solo_speed_roundtrip_and_legacy_footer() {
    const CHILD_DIR: &str = "CR_SOLO_SPEED_TEST_DIR";
    if let Some(root) = std::env::var_os(CHILD_DIR) {
        let loaded = SaveDir::new(PathBuf::from(root))
            .load_solo("test", 0, false)
            .unwrap();
        assert_eq!(loaded.args.game_speed, 1);
        return;
    }
    let (dir, mut args, host) = fixture("speed", 67);
    let hash = state_hash(host.world());
    let mut previous = dir.read_bytes("test").unwrap();
    for speed in [0, 1, 2] {
        args.game_speed = speed;
        dir.save_solo("test", &args, &host).unwrap();
        let loaded = SaveDir::new(dir.root())
            .load_solo("test", 0, false)
            .unwrap();
        assert_eq!(loaded.args.game_speed, speed);
        assert_eq!(loaded.history.expected_hash, hash);
        assert_eq!(state_hash(&dir.load_world("test").unwrap()), hash);
        if speed == 1 {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "resume::tests::solo_speed_roundtrip_and_legacy_footer",
                ])
                .env(CHILD_DIR, dir.root())
                .output()
                .unwrap();
            assert!(output.status.success());
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        }
        let bytes = dir.read_bytes("test").unwrap();
        let footer = bytes.len() - FOOTER;
        // Подмена футера из другого темпа не проходит контрольную сумму.
        if previous != bytes {
            let mut mismatched = bytes.clone();
            mismatched[footer..].copy_from_slice(&previous[previous.len() - FOOTER..]);
            dir.write_bytes("test", &mismatched).unwrap();
            assert!(dir.load_solo("test", 0, false).is_err());
            dir.write_bytes("test", &bytes).unwrap();
        }
        previous = bytes;
    }
    let mut bytes = dir.read_bytes("test").unwrap();
    let footer = bytes.len() - FOOTER;
    bytes[footer - 1] = 3;
    let checksum = xxh3_64(&bytes[..bytes.len() - 8]).to_le_bytes();
    bytes[footer + 16..].copy_from_slice(&checksum);
    dir.write_bytes("test", &bytes).unwrap();
    assert!(dir.load_solo("test", 0, false).is_err());

    // CRSOLO01 имел тот же payload без последнего байта темпа.
    bytes.remove(footer - 1);
    let footer = bytes.len() - FOOTER;
    bytes[footer + 8..footer + 16].copy_from_slice(LEGACY_MAGIC);
    let checksum = xxh3_64(&bytes[..bytes.len() - 8]).to_le_bytes();
    bytes[footer + 16..].copy_from_slice(&checksum);
    dir.write_bytes("test", &bytes).unwrap();
    let loaded = dir.load_solo("test", 0, false).unwrap();
    assert_eq!(loaded.args.game_speed, super::super::DEFAULT_MATCH_SPEED);
    assert_eq!(loaded.history.expected_hash, hash);
    dir.delete("test").unwrap();
    std::fs::remove_dir(dir.root()).unwrap();
}

#[test]
fn mismatched_history_refused_before_listening_or_touching_record() {
    let (dir, args, _) = fixture("prefix", 67);
    let mut resume = dir.load_solo("test", 0, false).unwrap();
    assert!(resume.args().saves.is_none());
    resume.set_record_dir(dir.root().to_owned());
    let path = record_path(resume.args());
    assert_eq!(path.parent(), Some(dir.root()));
    std::fs::write(&path, b"previous").unwrap();
    resume.history.commands.clear();
    let flag = Arc::new(AtomicBool::new(false));
    assert!(run_resumed_host(resume, flag.clone(), flag, |_| panic!("unexpected start")).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"previous");
    assert!(!path
        .with_file_name(format!("match-{}-1.replay", args.seed))
        .exists());
    dir.delete("test").unwrap();
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir.root()).unwrap();
}

#[test]
fn first_hash_report_on_restored_boundary_is_checked() {
    use net::{ClientMsg, Info, HASH_PERIOD, PROTO_VERSION};

    let tick = 2 * HASH_PERIOD;
    let (dir, _, _) = fixture("hash", tick);
    let resume = dir.load_solo("test", 0, false).unwrap();
    let hash = resume.history.expected_hash;
    let mut host =
        HostSession::resume_solo(resume.history, resume.args.lobby.colors, || false).unwrap();
    host.on_connect(1);
    host.on_msg(
        1,
        ClientMsg::Hello {
            session: None,
            proto: PROTO_VERSION,
            replay_version: sim::replay::REPLAY_VERSION,
            name: "solo".into(),
            side_hint: Some(0),
        },
    );
    assert!(host
        .drain_outbox()
        .iter()
        .any(|(_, msg)| matches!(msg, HostMsg::Welcome { side: 0, .. })));
    host.on_msg(1, ClientMsg::HashReport { tick, hash });
    assert!(host.drain_outbox().is_empty());
    host.on_msg(
        1,
        ClientMsg::HashReport {
            tick,
            hash: hash ^ 1,
        },
    );
    let replies = host.drain_outbox();
    assert!(replies.contains(&(1, HostMsg::Info(Info::Desync { tick }))));
    assert!(replies.contains(&(1, HostMsg::Info(Info::Healing))));
    dir.delete("test").unwrap();
    std::fs::remove_dir(dir.root()).unwrap();
}

#[test]
fn invalid_record_dir_fails_before_listening() {
    let (dir, _, _) = fixture("bad-dir", 67);
    let mut resume = dir.load_solo("test", 0, false).unwrap();
    let file = dir.root().join("not-a-directory");
    std::fs::write(&file, b"keep").unwrap();
    resume.set_record_dir(file.clone());
    assert_eq!(record_path(resume.args()).parent(), Some(file.as_path()));
    let flag = Arc::new(AtomicBool::new(false));
    let err =
        run_resumed_host(resume, flag.clone(), flag, |_| panic!("unexpected start")).unwrap_err();
    assert!(err.to_string().contains("not-a-directory"));
    assert_eq!(std::fs::read(&file).unwrap(), b"keep");
    std::fs::remove_file(file).unwrap();
    dir.delete("test").unwrap();
    std::fs::remove_dir(dir.root()).unwrap();
}

#[test]
fn failed_archive_refuses_solo_before_welcome_even_on_reconnect() {
    let (dir, _, _) = fixture("bad-archive", 67);
    let mut resume = dir.load_solo("test", 0, false).unwrap();
    resume.set_record_dir(dir.root().to_owned());
    let path = record_path(resume.args());
    assert_eq!(path.parent(), Some(dir.root()));
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let handle = std::thread::spawn({
        let stop = stop.clone();
        move || {
            run_resumed_host(resume, stop, Arc::new(AtomicBool::new(false)), |status| {
                if let HostStatus::Listening { addr } = status {
                    tx.send(addr).unwrap();
                }
            })
        }
    });
    let timeout = Duration::from_secs(5);
    let addr = rx.recv_timeout(timeout).unwrap();
    // Ошибка появилась уже после перехода из меню в игру.
    std::fs::create_dir(&path).unwrap();
    let mut refused = 0;
    for _ in 0..2 {
        let mut socket = UdpClientTransport::connect(addr).unwrap();
        let mut client = ClientSession::new("solo", Some(0));
        let start = Instant::now();
        while start.elapsed() < timeout && !handle.is_finished() {
            for ev in socket.poll() {
                match ev {
                    TransportEvent::Connected(_) => client.on_connected(),
                    TransportEvent::Disconnected(_) => client.on_disconnected(),
                    TransportEvent::Message(_, bytes) => {
                        let msg = HostMsg::decode(&bytes).unwrap();
                        assert!(matches!(msg, HostMsg::Refuse { .. }));
                        client.on_msg(msg);
                    }
                }
            }
            if let ClientState::Refused(reason) = client.state() {
                assert!(reason.contains("архив"));
                assert!(client.world().is_none());
                refused += 1;
                break;
            }
            for msg in client.drain_outbox() {
                socket.send(SERVER_PEER, msg.encode().unwrap());
            }
            socket.flush();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    stop.store(true, Ordering::Relaxed);
    let err = handle.join().unwrap().unwrap_err();
    assert!(err.to_string().contains("архив"));
    assert_eq!(refused, 2);
    std::fs::remove_dir(path).unwrap();
    dir.delete("test").unwrap();
    std::fs::remove_dir(dir.root()).unwrap();
}

#[test]
fn cancelling_solo_before_or_at_listening_preserves_record() {
    let (dir, args, _) = fixture("cancel", 67);
    for early in [true, false] {
        let mut resume = dir.load_solo("test", 0, false).unwrap();
        resume.set_record_dir(dir.root().to_owned());
        let path = record_path(resume.args());
        assert_eq!(path.parent(), Some(dir.root()));
        std::fs::write(&path, b"previous").unwrap();
        let stop = Arc::new(AtomicBool::new(early));
        let result = run_resumed_host(
            resume,
            stop.clone(),
            Arc::new(AtomicBool::new(false)),
            |event| {
                if matches!(event, HostStatus::Listening { .. }) {
                    assert!(!early);
                    stop.store(true, Ordering::Relaxed);
                }
            },
        );
        assert_eq!(result.is_err(), early);
        assert!(stop.load(Ordering::Relaxed));
        assert_eq!(std::fs::read(&path).unwrap(), b"previous");
        assert!(!path
            .with_file_name(format!("match-{}-1.replay", args.seed))
            .exists());
        std::fs::remove_file(path).unwrap();
    }
    dir.delete("test").unwrap();
    std::fs::remove_dir(dir.root()).unwrap();
}

enum FinishAfter {
    Welcome,
    Autosave,
    NextCheckpoint,
}

#[test]
fn udp_solo_continues_commands_and_reproduces_result() {
    check_udp_solo("udp", net::CHECKPOINT_PERIOD, FinishAfter::Welcome);
}

#[test]
fn timed_autosave_matches_uninterrupted_world_and_final_replay() {
    // До окна доходим без ожидания 450 секунд. Границу пересекает уже
    // настоящий UDP-хост после подключения игрока и снятия паузы.
    check_udp_solo(
        "timed",
        sim::saveload::autosave::PERIOD_TICKS - 2,
        FinishAfter::Autosave,
    );
}

#[test]
fn temporary_checkpoint_error_keeps_match_and_recovers_full_history() {
    check_udp_solo(
        "retry",
        2 * net::CHECKPOINT_PERIOD - 8,
        FinishAfter::NextCheckpoint,
    );
}

fn check_udp_solo(tag: &str, ticks: u64, finish: FinishAfter) {
    use crate::saves::AUTOSAVE_NAME;
    let wait_for_autosave = matches!(finish, FinishAfter::Autosave);
    let (dir, mut args, host) = fixture(tag, ticks);
    args.game_speed = 0;
    dir.save_solo("test", &args, &host).unwrap();
    assert!(!dir.exists(AUTOSAVE_NAME));
    let mut resume = dir.load_solo("test", 0, true).unwrap();
    assert_eq!(resume.args().saves.as_deref(), Some(dir.root()));
    assert_eq!(resume.args().lobby.slots, args.lobby.slots);
    assert_eq!(resume.args().lobby.colors, args.lobby.colors);
    let mut reference = host.world().clone();
    let saved_tick = reference.tick;
    assert_eq!(saved_tick, ticks);
    assert_eq!(
        state_hash(&reference),
        state_hash(&dir.load_world("test").unwrap())
    );
    resume.set_record_dir(dir.root().to_owned());
    let path = record_path(resume.args());
    assert_eq!(path.parent(), Some(dir.root()));
    let archived = path.with_file_name(format!("match-{}-1.replay", args.seed));
    std::fs::write(&path, b"old").unwrap();
    let obstacle = path.with_extension("replay.tmp");
    let mut blocked = matches!(finish, FinishAfter::NextCheckpoint);
    if blocked {
        std::fs::create_dir(&obstacle).unwrap();
    }
    let stop = Arc::new(AtomicBool::new(false));
    let pause = Arc::new(AtomicBool::new(false));
    let speed = Arc::new(AtomicU8::new(args.game_speed));
    let (tx, rx) = mpsc::channel();
    let handle = std::thread::spawn({
        let stop = stop.clone();
        let pause = pause.clone();
        let speed = speed.clone();
        move || {
            crate::run_solo_host(
                resume.args().clone(),
                Some(resume),
                stop,
                pause,
                speed,
                None,
                |status| {
                    if let HostStatus::Listening { addr } = status {
                        tx.send(addr).unwrap();
                    }
                },
            )
        }
    });
    let timeout = Duration::from_secs(15);
    let addr = rx.recv_timeout(timeout).unwrap();
    assert!(addr.ip().is_loopback());
    let mut socket = UdpClientTransport::connect(addr).unwrap();
    // Сначала запросим недоступную сторону, чтобы дождаться прохода
    // сетевого цикла без успешного Welcome.
    let mut client = ClientSession::new("solo", Some(1));
    let mut refused = false;
    let start = Instant::now();
    let mut started = false;
    let mut sent = false;
    while start.elapsed() < timeout {
        for ev in socket.poll() {
            match ev {
                TransportEvent::Connected(_) => client.on_connected(),
                TransportEvent::Disconnected(_) => client.on_disconnected(),
                TransportEvent::Message(_, bytes) => {
                    client.on_msg(HostMsg::decode(&bytes).unwrap())
                }
            }
        }
        if matches!(client.state(), ClientState::Refused(_)) {
            assert!(!refused);
            assert_eq!(std::fs::read(&path).unwrap(), b"old");
            assert!(!archived.exists());
            refused = true;
            pause.store(true, Ordering::Relaxed);
            client = ClientSession::new("solo", Some(0));
            client.on_connected();
        }
        client.poll(start.elapsed().as_millis() as u64);
        if !started && client.state() == ClientState::Live {
            assert_eq!(client.side(), Some(0));
            assert_eq!(client.tick_rate(), 14);
            assert_eq!(client.world().unwrap().tick, saved_tick);
            assert_eq!(state_hash(client.world().unwrap()), state_hash(&reference));
            started = true;
            if !matches!(finish, FinishAfter::Welcome) {
                speed.store(1, Ordering::Relaxed);
                pause.store(false, Ordering::Relaxed);
            }
        }
        if blocked && client.world().is_some_and(|w| w.tick > saved_tick) {
            // Первый чекпойнт уже пытался записаться после Welcome.
            assert_eq!(std::fs::read(&path).unwrap(), b"old");
            std::fs::remove_dir(&obstacle).unwrap();
            blocked = false;
        }
        let ready = match finish {
            FinishAfter::Welcome => true,
            FinishAfter::Autosave => dir.exists(AUTOSAVE_NAME),
            FinishAfter::NextCheckpoint => {
                !blocked && !sent && std::fs::metadata(&path).unwrap().len() > b"old".len() as u64
            }
        };
        if started && !sent && ready {
            if matches!(finish, FinishAfter::NextCheckpoint) {
                let checkpoint = Replay::decode(&std::fs::read(&path).unwrap()).unwrap();
                assert_eq!(checkpoint.ticks / net::CHECKPOINT_PERIOD, 2);
                assert_eq!(checkpoint.final_hash(), checkpoint.expected_hash);
                assert!(matches!(
                    checkpoint.commands.as_slice(),
                    [(2, Command::Move { .. })]
                ));
            }
            client.send_commands(vec![Command::Surrender { owner: 0 }]);
            sent = true;
            pause.store(false, Ordering::Relaxed);
        }
        for msg in client.drain_outbox() {
            socket.send(SERVER_PEER, msg.encode().unwrap());
        }
        socket.flush();
        if handle.is_finished() || client.world().is_some_and(|w| w.match_over()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    stop.store(true, Ordering::Relaxed);
    drop(socket);
    handle.join().unwrap().unwrap();
    assert!(refused);
    let live = client.world().unwrap();
    assert_eq!(live.victory(0), Victory::Lose);
    assert_eq!(live.victory(1), Victory::Win);
    assert_eq!(std::fs::read(&archived).unwrap(), b"old");
    let replay = Replay::decode(&std::fs::read(&path).unwrap()).unwrap();
    assert!(
        matches!(replay.commands.as_slice(), [(2, Command::Move { .. }), (t, Command::Surrender { owner: 0 })] if *t >= saved_tick)
    );
    let mut restored = wait_for_autosave.then(|| {
        let resume = dir.load_solo(AUTOSAVE_NAME, 0, true).unwrap();
        assert_eq!(resume.args.game_speed, 1);
        let restored =
            HostSession::resume_solo(resume.history, resume.args.lobby.colors, || false).unwrap();
        let world = restored.world();
        assert!(world.tick >= sim::saveload::autosave::PERIOD_TICKS);
        assert!(world.tick <= replay.commands[1].0);
        assert_eq!(
            state_hash(world),
            state_hash(&dir.load_world(AUTOSAVE_NAME).unwrap())
        );
        world.clone()
    });
    let end = replay.run_with(|tick, world| {
        if world.tick == live.tick {
            assert_eq!(state_hash(world), state_hash(live));
        }
        if tick >= saved_tick {
            let commands: &[Command] = if tick == replay.commands[1].0 {
                &[Command::Surrender { owner: 0 }]
            } else {
                &[]
            };
            if let Some(saved) = &mut restored {
                if tick >= saved.tick {
                    assert_eq!(saved.tick, tick);
                    assert_eq!(state_hash(saved), state_hash(&reference));
                    saved.step(commands);
                }
            }
            reference.step(commands);
        }
    });
    assert!(end.tick >= live.tick);
    assert_eq!(state_hash(&end), replay.expected_hash);
    assert_eq!(state_hash(&end), state_hash(&reference));
    if let Some(saved) = restored {
        assert_eq!(state_hash(&saved), replay.expected_hash);
        dir.delete(AUTOSAVE_NAME).unwrap();
    }
    for owner in [0, 1] {
        assert_eq!(end.stat(owner), reference.stat(owner));
        assert_eq!(end.victory(owner), live.victory(owner));
    }
    dir.delete("test").unwrap();
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(archived).unwrap();
    std::fs::remove_dir(dir.root()).unwrap();
}
