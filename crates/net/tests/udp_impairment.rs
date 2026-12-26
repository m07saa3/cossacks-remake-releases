//! Реальные UDP-датаграммы, loopback и только назначенные ОС порты.
//! Прокси прокачивается тем же потоком, что хост и клиенты. Потери и
//! задержки заданы номером входящей датаграммы отдельно для каждого линка
//! и направления, поэтому профиль воспроизводим без случайных чисел.

mod common;

use net::udp::SERVER_PEER;
use net::{
    ClientEvent, ClientMsg, ClientSession, ClientState, HostMsg, Info, PeerId, Transport,
    TransportEvent, UdpClientTransport, UdpServerTransport, HASH_PERIOD, MS_PER_TICK,
};
use sim::{snapshot::state_hash, Command, Map, UnitId, V2};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

const DROP_EVERY: usize = 7;
const DELAYS_MS: [u64; 4] = [4, 19, 35, 9];
const POLL_INTERVAL: Duration = Duration::from_millis(2);

fn bind_loopback() -> UdpSocket {
    let socket = UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    socket.set_nonblocking(true).unwrap();
    assert_ne!(socket.local_addr().unwrap().port(), 7777);
    socket
}

#[derive(Debug, Default)]
struct WireStats {
    received: usize,
    dropped: usize,
    forwarded: usize,
    delay_counts: [usize; DELAYS_MS.len()],
    min_hold: Option<Duration>,
    max_hold: Duration,
}

struct Datagram {
    bytes: Vec<u8>,
    target: SocketAddr,
    direction: usize,
    received_at: Instant,
    delay: usize,
}

impl Datagram {
    fn deadline(&self) -> Instant {
        self.received_at + Duration::from_millis(DELAYS_MS[self.delay])
    }
}

/// У каждого клиента отдельный UDP endpoint, поэтому сервер видит разные
/// адреса. Обратные пакеты уходят с того же порта, к которому подключён
/// клиент, без декодирования netcode и без доступа к production transport.
struct ImpairmentProxy {
    socket: UdpSocket,
    server: SocketAddr,
    client: Option<SocketAddr>,
    pending: Vec<Datagram>,
    stats: [WireStats; 2], // 0: клиент -> хост, 1: хост -> клиент
}

impl ImpairmentProxy {
    fn new(server: SocketAddr) -> Self {
        assert!(server.ip().is_loopback());
        assert_ne!(server.port(), 7777);
        Self {
            socket: bind_loopback(),
            server,
            client: None,
            pending: Vec::new(),
            stats: Default::default(),
        }
    }

    fn addr(&self) -> SocketAddr {
        self.socket.local_addr().unwrap()
    }

    fn poll(&mut self) {
        let mut buffer = [0; 65_536];
        loop {
            let (len, from) = match self.socket.recv_from(&mut buffer) {
                Ok(packet) => packet,
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => panic!("приём UDP-прокси: {e}"),
            };
            let (direction, target) = if from == self.server {
                (1, self.client.expect("ответ раньше первого запроса"))
            } else {
                assert!(from.ip().is_loopback());
                assert_eq!(*self.client.get_or_insert(from), from);
                (0, self.server)
            };
            let stats = &mut self.stats[direction];
            stats.received += 1;
            if stats.received.is_multiple_of(DROP_EVERY) {
                stats.dropped += 1;
                continue;
            }
            self.pending.push(Datagram {
                bytes: buffer[..len].to_vec(),
                target,
                direction,
                received_at: Instant::now(),
                delay: (stats.received - 1) % DELAYS_MS.len(),
            });
        }

        // Дедлайны разных пакетов намеренно могут пересекаться. Готовые
        // пакеты отправляются в порядке дедлайнов, сохраняя равные сроки.
        self.pending.sort_by_key(Datagram::deadline);
        let now = Instant::now();
        let ready = self.pending.partition_point(|p| p.deadline() <= now);
        for packet in self.pending.drain(..ready) {
            let held = packet.received_at.elapsed();
            assert!(held >= Duration::from_millis(DELAYS_MS[packet.delay]));
            assert_eq!(
                self.socket.send_to(&packet.bytes, packet.target).unwrap(),
                packet.bytes.len()
            );
            let stats = &mut self.stats[packet.direction];
            stats.forwarded += 1;
            stats.delay_counts[packet.delay] += 1;
            stats.min_hold = Some(stats.min_hold.map_or(held, |min| min.min(held)));
            stats.max_hold = stats.max_hold.max(held);
        }
    }

    fn assert_impairment(&self, label: &str) {
        for (direction, stats) in self.stats.iter().enumerate() {
            let pending = self
                .pending
                .iter()
                .filter(|p| p.direction == direction)
                .count();
            assert_eq!(stats.received, stats.dropped + stats.forwarded + pending);
            assert_eq!(stats.dropped, stats.received / DROP_EVERY);
            assert!(stats.dropped > 0, "{label}/{direction}: нет потерь");
            assert!(stats.delay_counts.iter().all(|&count| count > 0));
            assert_eq!(stats.delay_counts.iter().sum::<usize>(), stats.forwarded);
            assert!(stats.min_hold.unwrap() < stats.max_hold);
            println!("udp_impairment {label} direction={direction} pending={pending} {stats:?}");
        }
    }
}

/// Проверка прокси независимо от renet: каждая исходная датаграмма содержит
/// собственный номер. Получатель видит точное множество доставленных байтов
/// и проверяет реальное время на сокете, включая переменную задержку.
#[test]
fn wire_proxy_drops_and_delays_datagrams() {
    let server = bind_loopback();
    let client = bind_loopback();
    let mut proxy = ImpairmentProxy::new(server.local_addr().unwrap());
    const COUNT: usize = 2 * DROP_EVERY;

    for (sender, receiver) in [(&client, &server), (&server, &client)] {
        let mut sent_at = [Instant::now(); COUNT];
        for (i, time) in sent_at.iter_mut().enumerate() {
            *time = Instant::now();
            sender.send_to(&[i as u8], proxy.addr()).unwrap();
        }
        let started = Instant::now();
        let mut delivered = [false; COUNT];
        // Ожидаем как минимум окно максимальной задержки после последнего
        // приёма прокси, чтобы любое ошибочное лишнее сообщение обнаружилось.
        loop {
            proxy.poll();
            loop {
                let mut byte = [0];
                match receiver.recv_from(&mut byte) {
                    Ok((1, addr)) => {
                        assert_eq!(addr, proxy.addr());
                        let i = usize::from(byte[0]);
                        assert!(!std::mem::replace(&mut delivered[i], true));
                        assert!(
                            sent_at[i].elapsed()
                                >= Duration::from_millis(DELAYS_MS[i % DELAYS_MS.len()])
                        );
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    other => panic!("приём контрольной датаграммы: {other:?}"),
                }
            }
            if proxy.pending.is_empty() && started.elapsed() >= Duration::from_millis(100) {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(3));
            std::thread::sleep(POLL_INTERVAL);
        }
        for (i, got) in delivered.into_iter().enumerate() {
            assert_eq!(got, !(i + 1).is_multiple_of(DROP_EVERY), "пакет {i}");
        }
    }
    proxy.assert_impairment("wire");
}

struct Player {
    session: ClientSession,
    transport: UdpClientTransport,
    heals: usize,
    desyncs: usize,
}

impl Player {
    fn new(side: u8, proxy: &ImpairmentProxy) -> Self {
        Self {
            session: ClientSession::new(format!("player-{side}"), Some(side)),
            transport: UdpClientTransport::connect(proxy.addr()).unwrap(),
            heals: 0,
            desyncs: 0,
        }
    }

    fn poll(&mut self, now: u64) {
        for event in self.transport.poll() {
            match event {
                TransportEvent::Connected(_) => self.session.on_connected(),
                TransportEvent::Disconnected(_) => panic!("обрыв клиента"),
                TransportEvent::Message(_, data) => {
                    self.session.on_msg(HostMsg::decode(&data).unwrap())
                }
            }
        }
        for event in self.session.poll(now) {
            match event {
                ClientEvent::Healing => self.heals += 1,
                ClientEvent::Desync { .. } => self.desyncs += 1,
                ClientEvent::Refused { .. }
                | ClientEvent::SnapshotFailed(_)
                | ClientEvent::SnapshotRetry(_) => panic!("{event:?}"),
                _ => {}
            }
        }
        for msg in self.session.drain_outbox() {
            self.transport.send(SERVER_PEER, msg.encode().unwrap());
        }
        self.transport.flush();
    }

    fn order(&mut self, side: u8) -> Command {
        assert_eq!(self.session.side(), Some(side));
        let (index, unit) = self
            .session
            .world()
            .unwrap()
            .units
            .iter()
            .enumerate()
            .find(|(_, unit)| unit.alive && unit.owner == side)
            .unwrap();
        let command = Command::Move {
            units: vec![UnitId {
                index: index as u32,
                generation: unit.generation,
            }],
            goal: Map::tile_center(32 + i32::from(side) * 32, 48),
            attack: false,
            dir: V2::ZERO,
        };
        self.session.send_commands(vec![command.clone()]);
        command
    }
}

#[test]
fn two_players_under_udp_impairment() {
    let mut host = common::start(None);
    let mut server = UdpServerTransport::bind(0, false).unwrap();
    server.identify_match(&mut host);
    let mut proxies = std::array::from_fn::<_, 2, _>(|_| ImpairmentProxy::new(server.local_addr()));
    let mut players = [Player::new(0, &proxies[0]), Player::new(1, &proxies[1])];
    let mut host_hashes = BTreeMap::from([(host.world().tick, state_hash(host.world()))]);
    let mut reports = BTreeMap::<PeerId, BTreeMap<u64, u64>>::new();
    let mut orders: Option<[Command; 2]> = None;
    let mut received_at = [None; 2];
    let mut host_heals = 0;
    let start = Instant::now();

    let common_ticks = loop {
        let now = start.elapsed().as_millis() as u64;
        assert!(
            now < 30_000,
            "таймаут: тик {}, приказы {received_at:?}, отчёты {reports:?}",
            host.world().tick
        );
        for proxy in &mut proxies {
            proxy.poll();
        }
        for event in server.poll() {
            match event {
                TransportEvent::Connected(peer) => host.on_connect(peer),
                TransportEvent::Disconnected(_) => panic!("обрыв на хосте"),
                TransportEvent::Message(peer, data) => {
                    let msg = ClientMsg::decode(&data).unwrap();
                    match &msg {
                        ClientMsg::HashReport { tick, hash } => {
                            // Отчёт уже прошёл клиентский UDP-сокет, прокси
                            // с потерями и серверный reliable-ordered канал.
                            assert_eq!(
                                host_hashes.get(tick),
                                Some(hash),
                                "peer {peer}, tick {tick}"
                            );
                            reports.entry(peer).or_default().insert(*tick, *hash);
                        }
                        ClientMsg::Commands { cmds } => {
                            let side = orders
                                .as_ref()
                                .unwrap()
                                .iter()
                                .position(|cmd| cmds.as_slice() == std::slice::from_ref(cmd))
                                .expect("неожиданный приказ");
                            assert!(
                                received_at[side].replace(host.world().tick).is_none(),
                                "дублирован приказ {side}"
                            );
                        }
                        _ => {}
                    }
                    host.on_msg(peer, msg);
                }
            }
        }
        // Не перескакивать hash-границы даже если соседний процесс надолго
        // занял CPU. Сетевые таймауты всё равно идут по реальному времени.
        let sim_now = now.min(host.world().tick * MS_PER_TICK);
        host.advance_with_network_time(sim_now, now);
        let tick = host.world().tick;
        if tick.is_multiple_of(HASH_PERIOD) {
            host_hashes
                .entry(tick)
                .or_insert_with(|| state_hash(host.world()));
        }
        for (peer, msg) in host.drain_outbox() {
            if matches!(msg, HostMsg::Info(Info::Healing)) {
                host_heals += 1;
            }
            server.send(peer, msg.encode().unwrap());
        }
        server.flush();
        for player in &mut players {
            player.poll(now);
        }
        if orders.is_none()
            && players
                .iter()
                .all(|p| p.session.state() == ClientState::Live)
        {
            orders = Some([players[0].order(0), players[1].order(1)]);
        }

        if let [Some(a), Some(b)] = received_at {
            if reports.len() == 2 {
                let mut by_peer = reports.values();
                let first = by_peer.next().unwrap();
                let second = by_peer.next().unwrap();
                let common: Vec<_> = first
                    .keys()
                    .copied()
                    .filter(|t| *t > a.max(b) && second.contains_key(t))
                    .collect();
                if common.len() >= 3 {
                    break common;
                }
            }
        }
        std::thread::sleep(POLL_INTERVAL);
    };

    let replay = host.replay();
    for expected in orders.unwrap() {
        let ticks: Vec<_> = replay
            .commands
            .iter()
            .filter_map(|(tick, cmd)| (cmd == &expected).then_some(*tick))
            .collect();
        assert_eq!(
            ticks.len(),
            1,
            "приказ потерян или исполнен повторно: {expected:?}"
        );
        assert!(ticks[0] < common_ticks[0]);
        println!("udp_impairment command_tick={} {expected:?}", ticks[0]);
    }
    for tick in common_ticks {
        println!(
            "udp_impairment common_tick={tick} hash={}",
            host_hashes[&tick]
        );
    }
    let heals = players.each_ref().map(|p| p.heals);
    let desyncs = players.each_ref().map(|p| p.desyncs);
    println!("udp_impairment host_heals={host_heals} client_heals={heals:?} desyncs={desyncs:?}");
    assert_eq!((host_heals, heals, desyncs), (0, [0, 0], [0, 0]));
    for (side, proxy) in proxies.iter().enumerate() {
        proxy.assert_impairment(&format!("side-{side}"));
    }
}
