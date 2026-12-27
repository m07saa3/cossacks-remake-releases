//! M4-S3. Два реальных UDP-клиента на одном IP. Гость входит первым,
//! встроенный игрок возвращается из чекпойнта. Сервер не ждёт ни одного.
mod common;

use net::udp::{LocalHostLink, SERVER_PEER};
use net::{
    ClientEvent, ClientMsg, ClientSession, ClientState, HostMsg, Transport, TransportEvent,
    UdpClientTransport, UdpServerTransport, CHECKPOINT_PERIOD, MS_PER_TICK,
};
use sim::{snapshot::state_hash, Command, Map, UnitId, V2};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

struct Player {
    session: ClientSession,
    socket: UdpClientTransport,
}

impl Player {
    fn new(addr: SocketAddr, link: Option<&LocalHostLink>) -> Self {
        Self {
            session: ClientSession::new("player", link.map(|_| 0)),
            socket: UdpClientTransport::connect_with_host(addr, link).unwrap(),
        }
    }

    fn poll(&mut self, now: u64) {
        for event in self.socket.poll() {
            match event {
                TransportEvent::Connected(_) => self.session.on_connected(),
                TransportEvent::Disconnected(_) => panic!("обрыв"),
                TransportEvent::Message(_, bytes) => {
                    self.session.on_msg(HostMsg::decode(&bytes).unwrap());
                }
            }
        }
        for event in self.session.poll(now) {
            assert!(
                !matches!(
                    event,
                    ClientEvent::Refused { .. } | ClientEvent::Desync { .. } | ClientEvent::Healing
                ),
                "{event:?}"
            );
        }
        for msg in self.session.drain_outbox() {
            self.socket.send(SERVER_PEER, msg.encode().unwrap());
        }
        self.socket.flush();
    }

    fn order(&mut self, owner: u8) {
        assert_eq!(self.session.side(), Some(owner));
        let (index, unit) = self
            .session
            .world()
            .unwrap()
            .units
            .iter()
            .enumerate()
            .find(|(_, u)| u.alive && u.owner == owner)
            .unwrap();
        let id = UnitId {
            index: index as u32,
            generation: unit.generation,
        };
        let goal = Map::tile_center(32 + i32::from(owner) * 32, 48);
        self.session.send_commands(vec![Command::Move {
            units: vec![id],
            goal,
            attack: false,
            dir: V2::ZERO,
        }]);
    }
}

#[test]
#[ignore = "живой UDP, запускается tools/readiness.py --full"]
fn corrupt_snapshot_retries_on_same_udp_connection() {
    let mut host = common::start(None);
    let mut server = UdpServerTransport::bind(0, false).unwrap();
    let mut guest = Player::new(server.local_addr(), None);
    let start = Instant::now();
    let mut connected = 0;
    let mut welcomes = 0;
    let mut snapshots = 0;
    loop {
        let now = start.elapsed().as_millis() as u64;
        assert!(now < 10_000, "нет восстановления после битого снимка");
        for event in server.poll() {
            match event {
                TransportEvent::Connected(peer) => {
                    connected += 1;
                    host.on_connect(peer);
                }
                TransportEvent::Disconnected(_) => panic!("обрыв"),
                TransportEvent::Message(peer, bytes) => {
                    host.on_msg(peer, ClientMsg::decode(&bytes).unwrap());
                }
            }
        }
        for (peer, mut msg) in host.drain_outbox() {
            match &mut msg {
                HostMsg::Welcome { .. } => welcomes += 1,
                HostMsg::SnapshotEnd { state_hash } => {
                    snapshots += 1;
                    if snapshots == 1 {
                        *state_hash ^= 1;
                    }
                }
                _ => {}
            }
            server.send(peer, msg.encode().unwrap());
        }
        server.flush();
        guest.poll(now);
        if guest.session.state() == ClientState::Live {
            assert_eq!((connected, welcomes, snapshots), (1, 1, 2));
            assert_eq!(
                state_hash(guest.session.world().unwrap()),
                state_hash(host.world())
            );
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
#[ignore = "живой UDP, запускается tools/readiness.py --full"]
fn two_players_and_local_rejoin() {
    let mut host = common::start(None).with_local_host();
    let link = LocalHostLink::default();
    let mut server = UdpServerTransport::bind(0, false).unwrap();
    let addr = server.local_addr();
    let mut guest = Player::new(addr, None);
    let mut local = None;
    let mut sent = false;
    let mut rejoined = false;
    let start = Instant::now();
    loop {
        let now = start.elapsed().as_millis() as u64;
        assert!(now < 60_000, "таймаут UDP на тике {}", host.world().tick);
        for event in server.poll() {
            match event {
                TransportEvent::Connected(peer) => link.on_connect(&mut host, &server, peer),
                TransportEvent::Disconnected(peer) => host.on_disconnect(peer),
                TransportEvent::Message(peer, bytes) => {
                    host.on_msg(peer, ClientMsg::decode(&bytes).unwrap());
                }
            }
        }
        host.advance(now);
        for (peer, msg) in host.drain_outbox() {
            server.send(peer, msg.encode().unwrap());
        }
        server.flush();
        guest.poll(now);
        if guest.session.state() == ClientState::Live && local.is_none() {
            guest.order(1);
            local = Some(Player::new(addr, Some(&link)));
        }
        let tick = host.world().tick;
        if let Some(player) = &mut local {
            player.poll(now);
            if player.session.state() == ClientState::Live {
                assert_eq!(player.session.side(), Some(0));
                if !sent {
                    player.order(0);
                    sent = true;
                } else if tick > CHECKPOINT_PERIOD && !rejoined {
                    // Создаём новый сокет до Drop старого и проверяем,
                    // что старый Drop не стирает регистрацию нового.
                    *player = Player::new(addr, Some(&link));
                    rejoined = true;
                } else if rejoined && tick > CHECKPOINT_PERIOD + 4 {
                    let a = player.session.world().unwrap();
                    let b = guest.session.world().unwrap();
                    if a.tick == tick && b.tick == tick {
                        let host_hash = state_hash(host.world());
                        let local_hash = state_hash(a);
                        let guest_hash = state_hash(b);
                        assert_eq!(host_hash, local_hash);
                        assert_eq!(host_hash, guest_hash);
                        let mut sides = Vec::new();
                        for (_, cmd) in host.replay().commands {
                            if let Command::Move { units, .. } = cmd {
                                sides.push(a.unit(units[0]).unwrap().owner);
                            }
                        }
                        sides.sort_unstable();
                        assert_eq!(sides, vec![0, 1]);
                        println!("udp_lan tick={tick} host_hash={host_hash} local_hash={local_hash} guest_hash={guest_hash}");
                        break;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(MS_PER_TICK / 10));
    }
}

#[test]
fn closing_finishes_a_partial_snapshot() {
    check_closing(CloseDuring::Snapshot);
}

#[test]
fn closing_finishes_a_partial_tail() {
    check_closing(CloseDuring::Tail);
}

#[test]
fn closing_restarts_after_the_513th_batch() {
    check_closing(CloseDuring::Overflow);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CloseDuring {
    Snapshot,
    Tail,
    Overflow,
}

fn check_closing(case: CloseDuring) {
    let mut replay = common::start(None).replay();
    if case == CloseDuring::Snapshot {
        // Несжимаемые высоты дают несколько окон передачи по четыре части.
        replay.map = Map::open(1280, 1280);
        let mut bits = 401u64;
        for z in 0..=1280 {
            for x in 0..=1280 {
                bits ^= bits << 13;
                bits ^= bits >> 7;
                bits ^= bits << 17;
                replay.map.set_height(x, z, sim::Fx::from_bits(bits as i64));
            }
        }
    }
    let ticks = if case == CloseDuring::Overflow {
        513
    } else {
        300
    };
    let mut host = net::HostSession::new_with_start_map(
        replay.world(),
        vec![(ticks - 1, Command::Surrender { owner: 1 })],
        net::HostConfig {
            seed: replay.seed,
            start: replay.start,
            ..Default::default()
        },
        replay.map,
    );
    let mut server = UdpServerTransport::bind(0, false).unwrap();
    let mut guest = Player::new(server.local_addr(), None);
    let start = Instant::now();
    let peer = 'hello: loop {
        assert!(start.elapsed() < Duration::from_secs(5));
        guest.poll(start.elapsed().as_millis() as u64);
        for ev in server.poll() {
            match ev {
                TransportEvent::Connected(p) => host.on_connect(p),
                TransportEvent::Message(p, bytes) => {
                    host.on_msg(p, ClientMsg::decode(&bytes).unwrap());
                    break 'hello p;
                }
                _ => panic!("обрыв"),
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    if case == CloseDuring::Overflow {
        for (p, msg) in host.drain_udp(&server) {
            server.send(p, msg.encode().unwrap());
        }
        server.flush();
        while guest.session.state() != ClientState::Live {
            assert!(start.elapsed() < Duration::from_secs(5));
            guest.poll(start.elapsed().as_millis() as u64);
            server.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    for tick in 0..ticks {
        host.advance(tick * MS_PER_TICK);
    }
    assert!(host.world().match_over());
    let mut chunks = 0;
    let mut batches = 0;
    for (p, msg) in host.drain_udp(&server) {
        assert_eq!(p, peer);
        match &msg {
            HostMsg::SnapshotChunk { .. } => chunks += 1,
            HostMsg::Batch { .. } => batches += 1,
            _ => {}
        }
        server.send(p, msg.encode().unwrap());
    }
    match case {
        CloseDuring::Snapshot => assert_eq!((chunks, batches), (4, 0)),
        CloseDuring::Tail => assert_eq!(batches, CHECKPOINT_PERIOD),
        CloseDuring::Overflow => assert_eq!(batches, 513),
    }
    server.flush();
    let expected = host.replay().encode().unwrap();
    let hash = state_hash(host.world());
    let closing = Instant::now();
    let worker = std::thread::spawn(move || server.close_match(&mut host));
    if case == CloseDuring::Snapshot {
        std::thread::sleep(Duration::from_millis(450));
    }
    let mut notices = 0;
    let mut resyncs = 0;
    let mut warnings = 0;
    while !guest.session.closed() {
        assert!(closing.elapsed() < Duration::from_secs(31));
        for event in guest.socket.poll() {
            match event {
                TransportEvent::Message(_, bytes) => {
                    let msg = HostMsg::decode(&bytes).unwrap();
                    if matches!(msg, HostMsg::Closing { .. }) {
                        notices += 1;
                    }
                    if matches!(msg, HostMsg::PendingClosing) {
                        warnings += 1;
                    }
                    guest.session.on_msg(msg);
                    assert!(guest.session.lag_ticks() <= 512);
                }
                _ => panic!(
                    "обрыв через {:?}, Closing={}, состояние={:?}, размер повтора={}",
                    closing.elapsed(),
                    notices,
                    guest.session.state(),
                    expected.len()
                ),
            }
        }
        // Доставляем Resync после первого Closing, даже если 513-й
        // батч пришёл в другом опросе сокета.
        // Подтверждения приёма нужны до Closing. Откладываем только
        // Resync сценария переполненного хвоста, где нет большого снимка.
        if notices > 0 || case != CloseDuring::Overflow {
            for msg in guest.session.drain_outbox() {
                if matches!(msg, ClientMsg::Resync) {
                    resyncs += 1;
                }
                guest.socket.send(SERVER_PEER, msg.encode().unwrap());
            }
        }
        guest.socket.flush();
        std::thread::sleep(Duration::from_millis(1));
    }
    worker.join().unwrap();
    assert_eq!(resyncs, usize::from(case == CloseDuring::Overflow));
    assert_eq!(notices, 1 + resyncs);
    assert_eq!(warnings, 1);
    let world = guest.session.world().unwrap();
    assert_eq!((world.tick, state_hash(world)), (ticks, hash));
    assert_eq!(guest.session.final_replay().unwrap(), expected);
    assert_eq!(sim::Replay::decode(&expected).unwrap().final_hash(), hash);
    println!(
        "closing: {:?}, replay={} bytes",
        closing.elapsed(),
        expected.len()
    );
}

#[test]
fn closing_with_silent_guest_delivers_replay_to_others() {
    let mut host = common::start(None);
    let mut server = UdpServerTransport::bind(0, false).unwrap();
    server.identify_match(&mut host);
    let mut guests = [0, 1, 2].map(|i| Player {
        session: ClientSession::new(format!("p{i}"), None),
        socket: UdpClientTransport::connect(server.local_addr()).unwrap(),
    });
    let start = Instant::now();
    let mut sent = false;
    while !host.world().match_over() {
        let now = start.elapsed().as_millis() as u64;
        assert!(now < 10000);
        for ev in server.poll() {
            match ev {
                TransportEvent::Connected(p) => host.on_connect(p),
                TransportEvent::Message(p, data) => {
                    host.on_msg(p, ClientMsg::decode(&data).unwrap())
                }
                _ => panic!("обрыв"),
            }
        }
        host.advance(now);
        for (p, m) in host.drain_outbox() {
            server.send(p, m.encode().unwrap());
        }
        server.flush();
        if host.world().match_over() {
            break;
        }
        for g in &mut guests {
            g.poll(now);
        }
        if !sent
            && guests
                .iter()
                .all(|g| g.session.state() == ClientState::Live)
        {
            guests.sort_by_key(|g| g.session.side());
            let owner = 1;
            assert_eq!(guests[1].session.side(), Some(owner));
            guests[1]
                .session
                .send_commands(vec![Command::Surrender { owner }]);
            sent = true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(sent);
    let tick = host.world().tick;
    assert!(!tick.is_multiple_of(CHECKPOINT_PERIOD));
    let hash = state_hash(host.world());
    let closing = Instant::now();
    let worker = std::thread::spawn(move || server.close_match(&mut host));
    while guests[..2].iter().any(|g| !g.session.closed()) {
        assert!(closing.elapsed() < Duration::from_secs(3));
        for g in &mut guests[..2] {
            if !g.session.closed() {
                g.poll(start.elapsed().as_millis() as u64);
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    worker.join().unwrap();
    assert!(closing.elapsed() < Duration::from_secs(4));
    for g in &mut guests[..2] {
        let w = g.session.world().unwrap();
        assert_eq!((w.tick, state_hash(w)), (tick, hash));
        assert!(w.match_over());
        g.session.request_replay().unwrap();
        let bytes = g.session.take_replay_result().unwrap().unwrap();
        let replay = sim::Replay::decode(&bytes).unwrap();
        assert_eq!(
            (replay.ticks, replay.expected_hash, replay.final_hash()),
            (tick, hash, hash)
        );
    }
}
