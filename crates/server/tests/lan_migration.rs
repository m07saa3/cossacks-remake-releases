//! Real UDP process crash, recovery bind and return through both entry paths.
use net::{
    udp::{LocalHostLink, SERVER_PEER},
    ClientMsg, ClientSession, HostMsg, Transport, TransportEvent, UdpClientTransport,
};
use server::{
    room::{GuestStatus, RoomGuest},
    HostArgs, HostStatus,
};
use sim::{snapshot::state_hash, Command, Replay, UnitId, V2};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader},
    net::{SocketAddr, UdpSocket},
    process::{Child, Command as ProcessCommand, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct StopOnDrop(Arc<AtomicBool>);
impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

struct Player {
    session: ClientSession,
    transport: UdpClientTransport,
    hashes: BTreeMap<u64, u64>,
}

impl Player {
    fn new(addr: SocketAddr, name: &str, side: Option<u8>, link: Option<&LocalHostLink>) -> Self {
        Self {
            session: ClientSession::new(name, side),
            transport: UdpClientTransport::connect_with_host(addr, link).unwrap(),
            hashes: BTreeMap::new(),
        }
    }

    fn tick(&self) -> u64 {
        self.session.world().map_or(0, |w| w.tick)
    }

    fn poll(&mut self, now: u64) {
        for ev in self.transport.poll() {
            match ev {
                TransportEvent::Connected(_) => self.session.on_connected(),
                TransportEvent::Disconnected(_) => self.session.on_disconnected(),
                TransportEvent::Message(_, data) => {
                    self.session.on_msg(HostMsg::decode(&data).unwrap())
                }
            }
        }
        self.session.poll(now);
        for msg in self.session.drain_outbox() {
            if let ClientMsg::HashReport { tick, hash } = msg {
                self.hashes.insert(tick, hash);
            }
            self.transport.send(SERVER_PEER, msg.encode().unwrap());
        }
        self.transport.flush();
    }

    fn order(&mut self, side: u8) -> Command {
        let (index, u) = self
            .session
            .world()
            .unwrap()
            .units
            .iter()
            .enumerate()
            .find(|(_, u)| u.owner == side && u.alive)
            .unwrap();
        let cmd = Command::Move {
            units: vec![UnitId {
                index: index as u32,
                generation: u.generation,
            }],
            goal: u.pos + V2::from_int(2, 2),
            attack: false,
            dir: V2::ZERO,
        };
        self.session.send_commands(vec![cmd.clone()]);
        cmd
    }
}

fn until(limit: Duration, mut step: impl FnMut(u64) -> bool) {
    let start = Instant::now();
    while !step(start.elapsed().as_millis() as u64) {
        assert!(start.elapsed() < limit, "таймаут UDP");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "живой UDP, штатный таймаут 15 секунд"]
fn crash_then_migrate_to_new_transport_and_return() {
    let dir = std::env::temp_dir().join(format!(
        "cr-migration-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let original = dir.join("original");
    let successor = dir.join("successor");
    let mut process = Process(
        ProcessCommand::new(env!("CARGO_BIN_EXE_net-host"))
            .args([
                "--lan",
                "--port",
                "0",
                "--scenario",
                "battle",
                "--per-side",
                "2",
                "--ticks",
                "1200",
                "--seed",
                "401",
                "--record",
            ])
            .arg(&original)
            .env("CR_LOOPBACK_ONLY", "1")
            .env_remove("CR_RECORD_DIR")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = process.0.stdout.take().unwrap();
    let (address_tx, address_rx) = mpsc::channel();
    let stdout_thread = thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(addr) = line
                .split(" на ")
                .nth(1)
                .and_then(|s| s.split(" | ").next())
            {
                if let Ok(addr) = addr.parse::<SocketAddr>() {
                    let _ = address_tx.send(addr);
                }
            }
        }
    });
    let addr = address_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    println!("original pid={} addr={addr}", process.0.id());
    let clock = Instant::now();
    let now = || clock.elapsed().as_millis() as u64;
    let mut former = Player::new(addr, "owner", Some(0), None);
    until(Duration::from_secs(10), |_| {
        former.poll(now());
        former.tick() > 4
    });
    let mut guest = Player::new(addr, "guest", Some(1), None);
    until(Duration::from_secs(15), |_| {
        former.poll(now());
        guest.poll(now());
        guest.tick() > 100
    });
    assert_eq!(guest.session.side(), Some(1));
    assert!(!guest.session.migration_available());
    guest.session.request_replay().unwrap();
    until(Duration::from_secs(10), |_| {
        former.poll(now());
        guest.poll(now());
        guest
            .session
            .take_replay_result()
            .is_some_and(|r| Replay::decode(&r.unwrap()).is_ok())
    });

    println!(
        "crash own pid={} guest_tick={}",
        process.0.id(),
        guest.tick()
    );
    let crashed = Instant::now();
    process.0.kill().unwrap();
    process.0.wait().unwrap();
    stdout_thread.join().unwrap();
    drop(former);
    until(Duration::from_secs(25), |_| {
        guest.poll(now());
        guest.transport.is_disconnected()
    });
    assert!(
        guest.session.migration_available(),
        "{:?}",
        guest.session.migration_error()
    );
    let recovery = guest.session.prepare_migration().unwrap();
    let recovered_tick = recovery.tick();
    println!(
        "recovery tick={recovered_tick} outage_ms={}",
        crashed.elapsed().as_millis()
    );
    let name = recovery.name().to_owned();
    let side = recovery.side();
    let stop = Arc::new(AtomicBool::new(false));
    let _stop_on_drop = StopOnDrop(stop.clone());
    let pause = Arc::new(AtomicBool::new(false));
    let local = LocalHostLink::default();
    let occupied = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = occupied.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    let thread_stop = stop.clone();
    let thread_link = local.clone();
    let record = successor.clone();
    let host_thread = thread::spawn(move || {
        server::run_migrated_host(
            HostArgs {
                port,
                record,
                ..Default::default()
            },
            recovery,
            thread_stop,
            pause,
            thread_link,
            |status| {
                let _ = tx.send(status);
            },
        )
        .unwrap();
    });
    let HostStatus::Listening { addr } = rx.recv_timeout(Duration::from_secs(10)).unwrap() else {
        panic!("нет Listening");
    };
    assert_ne!(addr.port(), port);
    println!("successor addr={addr} occupied_port={port}");
    let addr = SocketAddr::from(([127, 0, 0, 1], addr.port()));
    let mut local_player = Player::new(addr, &name, Some(side), Some(&local));
    let mut returned = Player::new(addr, "owner", None, None);
    until(Duration::from_secs(15), |_| {
        local_player.poll(now());
        returned.poll(now());
        local_player.tick() > recovered_tick + 5 && returned.tick() > recovered_tick + 5
    });
    assert_eq!(local_player.session.side(), Some(1));
    assert_eq!(returned.session.side(), Some(0));
    let first_order = local_player.order(1);
    let second_order = returned.order(0);
    until(Duration::from_secs(10), |_| {
        local_player.poll(now());
        returned.poll(now());
        returned.tick() > recovered_tick + 65 && local_player.tick() > recovered_tick + 65
    });
    let mut count = 0;
    for (&tick, &hash) in &returned.hashes {
        if let Some(&other) = local_player.hashes.get(&tick) {
            assert_eq!(hash, other);
            count += 1;
        }
    }
    assert!(count > 0);
    println!("common hash boundaries={count}");

    // The lobby route probes the same running match and reuses its socket.
    drop(returned);
    let mut room = RoomGuest::connect(addr, "owner".into()).unwrap();
    until(Duration::from_secs(10), |_| {
        local_player.poll(now());
        room.poll() == GuestStatus::Match
    });
    let transport = room.into_transport();
    let mut session = ClientSession::from_transport("owner", None, &transport);
    session.on_connected();
    let mut returned = Player {
        session,
        transport,
        hashes: BTreeMap::new(),
    };
    until(Duration::from_secs(25), |_| {
        local_player.poll(now());
        returned.poll(now());
        returned.session.side() == Some(0)
    });
    stop.store(true, Ordering::Relaxed);
    until(Duration::from_secs(25), |_| {
        local_player.poll(now());
        returned.poll(now());
        returned.session.closed()
    });
    host_thread.join().unwrap();
    assert!(!returned.session.migration_available());
    let replay =
        Replay::decode(&std::fs::read(successor.join("match-401.replay")).unwrap()).unwrap();
    assert_eq!(
        replay.expected_hash,
        state_hash(&replay.run_with(|_, _| {}))
    );
    assert!(replay.commands.iter().any(|(_, c)| *c == first_order));
    assert!(replay.commands.iter().any(|(_, c)| *c == second_order));
}
