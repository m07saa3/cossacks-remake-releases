//! Живой матч M4-D2. Запускать release-бинарник теста из корня проекта
//! с CR_LOOPBACK_ONLY=1, --ignored --nocapture. 72 000 тиков ≈ час.
use net::udp::{LocalHostLink, SERVER_PEER};
use net::{
    ClientEvent, ClientMsg, ClientSession, ClientState, HostMsg, Transport, TransportEvent,
    UdpClientTransport, CHECKPOINT_PERIOD, HASH_PERIOD, MS_PER_TICK,
};
use server::{HostArgs, HostStatus, Scenario};
use sim::{snapshot, Command, Replay, UnitId, V2};
use std::{
    collections::BTreeMap,
    env, fs,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

struct Player {
    socket: UdpClientTransport,
    session: ClientSession,
    hashes: BTreeMap<u64, u64>,
    left: Option<u64>,
}

impl Player {
    fn connect(addr: SocketAddr, link: Option<&LocalHostLink>) -> Self {
        Self {
            socket: UdpClientTransport::connect_with_host(addr, link).unwrap(),
            session: ClientSession::new(
                if link.is_some() { "local" } else { "guest" },
                link.map(|_| 0),
            ),
            hashes: BTreeMap::new(),
            left: None,
        }
    }

    fn tick(&self) -> u64 {
        self.session.world().map_or(0, |w| w.tick)
    }

    fn poll(&mut self, now: u64) {
        for event in self.socket.poll() {
            match event {
                TransportEvent::Connected(_) => self.session.on_connected(),
                TransportEvent::Disconnected(_) => panic!("unexpected disconnect at {now} ms"),
                TransportEvent::Message(_, bytes) => {
                    self.session.on_msg(HostMsg::decode(&bytes).unwrap())
                }
            }
        }
        for event in self.session.poll(now) {
            match event {
                ClientEvent::Welcome { .. }
                | ClientEvent::Joined { .. }
                | ClientEvent::BecameLive { .. } => (),
                ClientEvent::Left { name, side: 1 } if name == "guest" && self.left.is_none() => {
                    self.left = Some(self.tick())
                }
                _ => panic!("unexpected event at {now} ms: {event:?}"),
            }
        }
        for msg in self.session.drain_outbox() {
            if let ClientMsg::HashReport { tick, hash } = msg {
                self.hashes.insert(tick, hash);
            }
            self.socket.send(SERVER_PEER, msg.encode().unwrap());
        }
        self.socket.flush();
    }

    fn order(&mut self, owner: u8, offset: i32) -> Command {
        assert_eq!(self.session.side(), Some(owner));
        let (index, u) = self
            .session
            .world()
            .unwrap()
            .units
            .iter()
            .enumerate()
            .find(|(_, u)| u.alive && u.owner == owner)
            .unwrap();
        let cmd = Command::Move {
            units: vec![UnitId {
                index: index as u32,
                generation: u.generation,
            }],
            goal: u.pos + V2::from_int(offset, 1),
            attack: false,
            dir: V2::ZERO,
        };
        self.session.send_commands(vec![cmd.clone()]);
        cmd
    }

    fn compare(&self, guest: &Self, after: u64) -> usize {
        let mut count = 0;
        for (&tick, &hash) in guest.hashes.range(after..) {
            if let Some(&local) = self.hashes.get(&tick) {
                assert_eq!(local, hash, "tick={tick}");
                count += 1;
            }
        }
        assert!(count > 0, "no common hash after {after}");
        count
    }
}

fn sync_players(
    local: &mut Player,
    guest: &mut Player,
    start: Instant,
    target: u64,
    deadline: Duration,
) {
    loop {
        let now = start.elapsed();
        assert!(
            now < deadline,
            "target={target} local={} guest={}",
            local.tick(),
            guest.tick()
        );
        local.poll(now.as_millis() as u64);
        guest.poll(now.as_millis() as u64);
        if [local as &Player, guest]
            .iter()
            .all(|p| p.session.state() == ClientState::Live && p.tick() >= target)
        {
            return;
        }
        thread::sleep(Duration::from_millis(3));
    }
}

struct Stop(Arc<AtomicBool>);
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn record_dir() -> PathBuf {
    let dir = env::var_os("M4_SOAK_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let id = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            env::temp_dir().join(format!("m4-{}-{id}", std::process::id()))
        });
    if let Some(path) = env::var_os("CR_RECORD_DIR") {
        assert_eq!(PathBuf::from(path), dir);
    }
    fs::create_dir_all(&dir).unwrap();
    for file in ["match-42.replay", "match-42.replay.tmp"] {
        assert_eq!(
            fs::symlink_metadata(dir.join(file)).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
    }
    dir
}

#[test]
#[ignore = "real-time UDP soak"]
fn long_match() {
    assert_eq!(env::var("CR_LOOPBACK_ONLY").as_deref(), Ok("1"));
    assert!(std::path::Path::new("extracted/units.ron").is_file());
    let ticks = env::var("M4_SOAK_TICKS").map_or(1200, |v| v.parse::<u64>().unwrap());
    assert!(ticks >= 900);
    let record = record_dir();
    let path = record.join("match-42.replay");
    println!("M4_SOAK_START ticks={ticks} replay={}", path.display());
    let args = HostArgs {
        scenario: Scenario::Match,
        lan: true,
        port: 0,
        seed: 42,
        record,
        ..Default::default()
    };
    let stop = Stop(Arc::default());
    let pause = Arc::<AtomicBool>::default();
    let link = LocalHostLink::default();
    let (tx, rx) = mpsc::channel();
    let host = {
        let (flag, paused, local) = (stop.0.clone(), pause.clone(), link.clone());
        thread::spawn(move || {
            server::run_host_with_local(args, flag, paused, Some(local), |s| {
                if let HostStatus::Listening { addr } = s {
                    tx.send(addr).unwrap();
                }
            })
        })
    };
    let addr = rx.recv_timeout(Duration::from_secs(90)).unwrap();
    assert_eq!(addr.ip(), std::net::Ipv4Addr::LOCALHOST);
    let start = Instant::now();
    let mut local = Player::connect(addr, Some(&link));
    let mut guest = Player::connect(addr, None);
    sync_players(&mut local, &mut guest, start, 1, Duration::from_secs(45));
    let before = local.tick().max(guest.tick());
    let first = [local.order(0, 3), guest.order(1, 3)];
    sync_players(
        &mut local,
        &mut guest,
        start,
        before + 2 * HASH_PERIOD,
        Duration::from_secs(60),
    );
    let mut checks = local.compare(&guest, before + 1);

    // Не закрываем сокет, его Drop послал бы Disconnect.
    let loss = local.tick();
    let lost_at = start.elapsed();
    while local.left.is_none() {
        assert!(
            start.elapsed() - lost_at < Duration::from_secs(60),
            "no Left"
        );
        local.poll(start.elapsed().as_millis() as u64);
        thread::sleep(Duration::from_millis(3));
    }
    let left = local.left.unwrap();
    assert!(left > loss + HASH_PERIOD);
    println!(
        "M4_SOAK_LEFT loss={loss} left={left} timeout_ms={}",
        (start.elapsed() - lost_at).as_millis()
    );
    drop(guest);
    let mut guest = Player::connect(addr, None);
    sync_players(
        &mut local,
        &mut guest,
        start,
        left + 1,
        start.elapsed() + Duration::from_secs(45),
    );
    let rejoin = local.tick().max(guest.tick());
    let second = [local.order(0, -3), guest.order(1, -3)];
    println!(
        "M4_SOAK_REJOIN side=1 tick={rejoin} elapsed_ms={}",
        start.elapsed().as_millis()
    );
    let target = ticks.max(rejoin + 2 * HASH_PERIOD);
    sync_players(
        &mut local,
        &mut guest,
        start,
        target,
        Duration::from_millis(target * MS_PER_TICK * 2 + 120000),
    );
    pause.store(true, Ordering::Relaxed);
    let seal = Instant::now();
    while seal.elapsed() < Duration::from_millis(750) {
        local.poll(start.elapsed().as_millis() as u64);
        guest.poll(start.elapsed().as_millis() as u64);
        thread::sleep(Duration::from_millis(3));
    }
    drop(stop);
    host.join().unwrap().unwrap();
    let elapsed_ms = start.elapsed().as_millis();
    checks += local.compare(&guest, rejoin + 1);
    let replay = Replay::decode(&fs::read(path).unwrap()).unwrap();
    for p in [&local, &guest] {
        assert_eq!(p.session.state(), ClientState::Live);
        assert_eq!(p.tick(), replay.ticks);
        let world = p.session.world().unwrap();
        let bytes = snapshot::save(world).unwrap();
        assert_eq!(snapshot::state_hash(world), replay.expected_hash);
        assert_eq!(
            snapshot::state_hash(&snapshot::load(&bytes).unwrap()),
            replay.expected_hash
        );
    }
    for (orders, range) in [(first, before..loss), (second, rejoin..replay.ticks)] {
        for cmd in orders {
            assert!(
                replay
                    .commands
                    .iter()
                    .any(|(tick, c)| range.contains(tick) && *c == cmd),
                "missing {cmd:?} in {range:?}"
            );
        }
    }
    let hash = replay.final_hash();
    assert_eq!(hash, replay.expected_hash);
    println!(
        "M4_SOAK_OK ticks={} hash={hash:016x} elapsed_ms={elapsed_ms} accepted=4 \
         loss={loss} left={left} rejoin={rejoin} checks={checks} checkpoint_period={CHECKPOINT_PERIOD}",
        replay.ticks
    );
}
