//! Реальный переход с общей комнаты на UDP-матч с пропуском в списке.
use net::udp::LocalHostLink;
use net::{ClientMsg, HostMsg, Transport, TransportEvent, UdpClientTransport};
use server::room::{GuestStatus, RoomGuest, RoomHost, RoomSlot, SPECTATOR};
use server::{run_room_host, HostArgs, HostStatus, Scenario};
use sim::scenario::MatchSlot;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

fn until(mut step: impl FnMut() -> bool) {
    let t = Instant::now();
    while !step() {
        assert!(t.elapsed() < Duration::from_secs(30), "таймаут LAN");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn welcome(t: &mut UdpClientTransport, hint: u8, expected_side: u8) {
    until(|| {
        let mut welcomed = false;
        for ev in t.poll() {
            match ev {
                TransportEvent::Connected(_) => {
                    t.send(
                        0,
                        ClientMsg::Hello {
                            session: None,
                            proto: net::PROTO_VERSION,
                            replay_version: sim::replay::REPLAY_VERSION,
                            name: format!("peer{expected_side}"),
                            side_hint: Some(hint),
                        }
                        .encode()
                        .unwrap(),
                    );
                }
                TransportEvent::Disconnected(_) => panic!("нет соединения"),
                TransportEvent::Message(_, data) => match HostMsg::decode(&data).unwrap() {
                    HostMsg::Welcome { side, colors, .. } => {
                        assert_eq!(side, expected_side);
                        assert_eq!(colors[2], 5);
                        welcomed = true;
                    }
                    HostMsg::Refuse { reason } => panic!("{reason}"),
                    _ => {}
                },
            }
        }
        t.flush();
        welcomed
    });
}

#[test]
#[ignore = "поднимает настоящий матч, строит карту и пишет временный реплей"]
fn room_handoff_preserves_socket_hole_and_local_role() {
    run_handoff(true, true, false);
}

#[test]
#[ignore = "поднимает настоящий матч, строит карту и пишет временный реплей"]
fn room_handoff_with_one_player_and_one_observer() {
    run_handoff(false, true, false);
    run_handoff(true, false, false);
}

#[test]
#[ignore = "16 секунд подготовки перед генерацией настоящего UDP-матча"]
fn cold_room_handoff() {
    run_handoff(true, true, true);
}

#[test]
fn frozen_room_refuses_late_join_and_aborts_on_disconnect() {
    let mut h = RoomHost::bind_loopback(0, "owner".into(), vec![]).unwrap();
    let addr = h.local_addr();
    let mut g = RoomGuest::connect(addr, "peer".into()).unwrap();
    until(|| {
        h.poll();
        g.poll() == GuestStatus::Lobby
    });
    assert!(g.ready());
    until(|| {
        h.poll();
        g.poll();
        h.state().can_start()
    });
    let start = h.start().ok().unwrap();
    let mut late = RoomGuest::connect(addr, "peer".into()).unwrap();
    until(|| {
        assert_eq!(g.poll(), GuestStatus::Lobby);
        match late.poll() {
            GuestStatus::Connecting => false,
            GuestStatus::Refused(_) => true,
            other => panic!("поздний вход: {other:?}"),
        }
    });
    drop(g);
    let mut session = net::HostSession::new(
        sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes()),
        vec![],
        net::HostConfig::default(),
    )
    .with_local_host();
    assert_eq!(
        start.attach(&mut session).err().unwrap().kind(),
        std::io::ErrorKind::ConnectionAborted
    );
}

fn run_handoff(local_plays: bool, guest_plays: bool, cold: bool) {
    let mut h = RoomHost::bind_loopback(0, "owner".into(), vec![]).unwrap();
    let addr = h.local_addr();
    if !local_plays {
        assert!(h.edit(
            0,
            RoomSlot {
                cid: SPECTATOR,
                ..h.state().slots[0].clone()
            }
        ));
        assert!(!h.state().can_start());
    }
    assert!(h.edit(
        1,
        RoomSlot {
            closed: true,
            ..RoomSlot::empty(1)
        }
    ));
    let mut g = RoomGuest::connect(addr, "peer2".into()).unwrap();
    until(|| {
        h.poll();
        g.poll() == GuestStatus::Lobby
    });
    assert_eq!(g.index(), 2);
    assert_eq!(g.state().slots[2].color, 2);
    assert!(g.edit(RoomSlot {
        cid: if guest_plays { 1 } else { SPECTATOR },
        color: 5,
        team: 2,
        ..RoomSlot::empty(2)
    }));
    until(|| {
        h.poll();
        g.poll();
        g.state().slots[2].color == 5
    });
    assert!(g.ready());
    until(|| {
        h.poll();
        g.poll();
        h.state().can_start()
    });
    let start = h.start().ok().unwrap();
    if cold {
        assert!(g.edit(RoomSlot {
            cid: SPECTATOR,
            ..RoomSlot::empty(2)
        }));
        assert!(g.ready());
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_secs(16) {
            assert_eq!(g.poll(), GuestStatus::Lobby);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let path =
        std::env::temp_dir().join(format!("lan-room-{}-{}", std::process::id(), addr.port()));
    std::fs::create_dir(&path).unwrap();
    let mut args = HostArgs {
        lan: true,
        port: addr.port(),
        scenario: Scenario::Match,
        record: path.clone(),
        ticks: 600,
        ..HostArgs::default()
    };
    args.lobby.slots = vec![
        MatchSlot {
            owner: 0,
            cid: 0,
            team: 0,
            bot: None,
            color: 0,
        },
        MatchSlot {
            owner: 2,
            cid: 1,
            team: 2,
            bot: None,
            color: 5,
        },
    ];
    args.lobby
        .slots
        .retain(|s| start.state().slots[s.owner as usize].playing());
    args.lobby.colors = vec![0, 1, 5];
    args.lobby.map_size = 256;
    let record = path.join(format!("match-{}.replay", args.seed));
    let local = LocalHostLink::default();
    let link = local.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let server = std::thread::spawn(move || {
        run_room_host(
            args,
            flag,
            Arc::new(AtomicBool::new(false)),
            link,
            start,
            |status| {
                if let HostStatus::Listening { addr: a } = status {
                    assert_eq!(a, addr);
                }
            },
        )
    });
    until(|| match g.poll() {
        GuestStatus::Match => true,
        GuestStatus::Lobby => false,
        s => panic!("комната закрылась: {s:?}"),
    });
    // Обе подсказки противоречат согласованным полномочиям.
    let mut guest = g.into_transport();
    welcome(
        &mut guest,
        0,
        if guest_plays { 2 } else { net::SIDE_OBSERVER },
    );
    let mut owner = UdpClientTransport::connect_with_host(addr, Some(&local)).unwrap();
    welcome(
        &mut owner,
        2,
        if local_plays { 0 } else { net::SIDE_OBSERVER },
    );
    stop.store(true, Ordering::Relaxed);
    server.join().unwrap().unwrap();
    std::fs::remove_file(record).unwrap();
    std::fs::remove_dir(path).unwrap();
}

#[test]
#[ignore = "полноразмерный Match с кэшем и намеренной ошибкой записи"]
fn close_after_surrender_even_if_host_cannot_write() {
    use net::{ClientSession, ClientState};
    let dir = std::env::temp_dir().join(format!("close-match-{}", std::process::id()));
    let mut args = HostArgs {
        port: 0,
        scenario: Scenario::Match,
        seed: 77,
        record: dir.clone(),
        ..HostArgs::default()
    };
    args.lobby.map_size = 640;
    args.lobby.slots[1].bot = None;
    assert_eq!(server::record_path(&args), dir.join("match-77.replay"));
    std::fs::create_dir(&dir).unwrap();
    let obstacle = dir.join("match-77.replay.tmp");
    std::fs::create_dir(&obstacle).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        server::run_host(args, flag, Arc::new(AtomicBool::new(false)), |status| {
            if let HostStatus::Listening { addr } = status {
                tx.send(addr).unwrap();
            }
        })
    });
    let addr = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    let mut guest = ClientSession::new("guest", Some(1));
    let mut socket = UdpClientTransport::connect(addr).unwrap();
    let mut sent = false;
    let mut closing = None;
    let start = Instant::now();
    until(|| {
        for event in socket.poll() {
            match event {
                TransportEvent::Connected(_) => guest.on_connected(),
                TransportEvent::Disconnected(_) => guest.on_disconnected(),
                TransportEvent::Message(_, bytes) => guest.on_msg(HostMsg::decode(&bytes).unwrap()),
            }
        }
        guest.poll(start.elapsed().as_millis() as u64);
        if !sent && guest.state() == ClientState::Live {
            guest.send_commands(vec![sim::Command::Surrender { owner: 1 }]);
            sent = true;
        }
        if closing.is_none() && guest.world().is_some_and(|w| w.match_over()) {
            closing = Some(Instant::now());
            stop.store(true, Ordering::Relaxed);
        }
        for msg in guest.drain_outbox() {
            socket.send(0, msg.encode().unwrap());
        }
        socket.flush();
        guest.closed()
    });
    let elapsed = closing.unwrap().elapsed();
    let err = worker.join().unwrap().unwrap_err();
    assert!(err.to_string().contains("replay.tmp"));
    std::fs::remove_dir(obstacle).unwrap();
    std::fs::remove_dir(dir).unwrap();
    let bytes = guest.final_replay().unwrap();
    let replay = sim::Replay::decode(bytes).unwrap();
    println!(
        "closed in {elapsed:?}, {} bytes, tick {}",
        bytes.len(),
        replay.ticks
    );
    let world = guest.world().unwrap();
    assert_eq!(replay.ticks, world.tick);
    assert_eq!(replay.expected_hash, sim::snapshot::state_hash(world));
    assert_eq!(replay.final_hash(), replay.expected_hash);
}
