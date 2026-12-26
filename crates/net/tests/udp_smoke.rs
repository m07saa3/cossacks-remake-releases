//! UDP-smoke (ignored): живой матч на localhost поверх renet — заготовка
//! UDP-гейта ci.ps1 (агент C). Потоки и wall-clock здесь допустимы: это
//! интеграционный smoke транспорта, а не детерминизм-гейт.
//!
//! Сценарий: хост в фоновом потоке (UdpServerTransport + HostSession,
//! мини-дуэль 8×8) → клиент доходит до Live и проживает ≥100 тиков с
//! командой Move → hash-границы сверены с хостом → drop клиента (Drop шлёт
//! disconnect) — хост тикает дальше → второй заход тем же именем: реджойн
//! в тот же слот, CatchingUp → Live, hash снова сходится.
//!
//! Гейт гоняет его и в GitHub Actions (Windows + Linux, loopback), отсюда
//! запас прочности: порт bind'ится ДО старта хоста (занят → мгновенное
//! внятное падение, не таймаут), рукопожатие ретраится свежим транспортом
//! (netcode-сессия одноразовая), дедлайны — щедрые потолки под медленные
//! раннеры; зелёный прогон их не чувствует.
//!
//! Запуск: cargo test -p net --test udp_smoke --release -- --ignored --nocapture

use net::udp::SERVER_PEER;
use net::{
    ClientEvent, ClientMsg, ClientSession, ClientState, HostConfig, HostMsg, HostSession,
    Transport, TransportEvent, UdpClientTransport, UdpServerTransport, CHECKPOINT_PERIOD,
    HASH_PERIOD, MS_PER_TICK,
};
use sim::scenario::{self, CLASS_PIKEMAN};
use sim::snapshot::state_hash;
use sim::{Command, Map, UnitId, World};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Нетипичный порт: не столкнуться с живым net-host (7777) и соседями.
const PORT: u16 = 58317;
const SEED: u64 = 7;
const PER_SIDE: u32 = 8;

// Потолки ожиданий — с запасом на медленные раннеры Actions (2 vCPU).
// Это не сон: зелёный прогон завершает каждую фазу за доли потолка.
/// Служебные фазы хоста: затикал на старте / пережил обрыв клиента.
const HOST_PHASE: Duration = Duration::from_secs(15);
/// Одна попытка рукопожатия до Live.
const ATTEMPT: Duration = Duration::from_secs(10);
/// Все попытки подключения суммарно.
const CONNECT_DEADLINE: Duration = Duration::from_secs(45);
/// Набор тиков живого потока (100 тиков = 5 с чистого времени при 20 Гц).
const SIM_PHASE: Duration = Duration::from_secs(60);

fn ids(from: u32, n: u32) -> Vec<UnitId> {
    (from..from + n)
        .map(|index| UnitId {
            index,
            generation: 0,
        })
        .collect()
}

/// Два отряда пикинёров вне радиуса обнаружения (как в session.rs):
/// без приказов бой не начнётся сам.
fn duel_world() -> World {
    let mut w = World::new(SEED, Map::open(32, 24), scenario::m1_classes());
    for i in 0..PER_SIDE {
        let (col, row) = ((i % 4) as i32, (i / 4) as i32);
        w.spawn(0, CLASS_PIKEMAN, Map::tile_center(4 + col, 8 + row));
    }
    for i in 0..PER_SIDE {
        let (col, row) = ((i % 4) as i32, (i / 4) as i32);
        w.spawn(1, CLASS_PIKEMAN, Map::tile_center(27 - col, 8 + row));
    }
    w
}

/// Наблюдение за хостовым потоком из теста.
struct HostProbe {
    stop: AtomicBool,
    head: AtomicU64,
    /// (tick, hash) хоста на границах HASH_PERIOD (что успели снять:
    /// advance может перешагнуть границу — пропуски не страшны).
    hashes: Mutex<BTreeMap<u64, u64>>,
}

/// Цикл net-host в миниатюре: poll → advance → рассылка → flush → сон.
/// Транспорт создаёт тест (fail-fast занятого порта в главном потоке).
fn run_host(mut transport: UdpServerTransport, probe: Arc<HostProbe>) {
    let mut host = HostSession::new(
        duel_world(),
        Vec::new(),
        HostConfig {
            seed: SEED,
            allow_spawn: false,
            ..HostConfig::default()
        },
    );
    let start = Instant::now();
    let mut next = Instant::now();
    while !probe.stop.load(Ordering::Relaxed) {
        for ev in transport.poll() {
            match ev {
                TransportEvent::Connected(p) => host.on_connect(p),
                TransportEvent::Disconnected(p) => host.on_disconnect(p),
                TransportEvent::Message(p, bytes) => {
                    host.on_msg(p, ClientMsg::decode(&bytes).expect("байты клиента валидны"));
                }
            }
        }
        host.advance(start.elapsed().as_millis() as u64);
        let t = host.world().tick;
        probe.head.store(t, Ordering::Relaxed);
        if t.is_multiple_of(HASH_PERIOD) {
            probe
                .hashes
                .lock()
                .expect("mutex hash'ей")
                .entry(t)
                .or_insert_with(|| state_hash(host.world()));
        }
        for (peer, msg) in host.drain_outbox() {
            transport.send(peer, msg.encode().expect("кодек хоста"));
        }
        transport.flush();
        next += Duration::from_millis(MS_PER_TICK);
        let now = Instant::now();
        if next > now {
            thread::sleep(next - now);
        } else {
            next = now;
        }
    }
}

/// Клиент с ручной прокачкой (~100 Гц), как battle-viewer в кадре.
struct Driven {
    transport: UdpClientTransport,
    session: ClientSession,
    events: Vec<ClientEvent>,
    /// (tick, hash) клиента на границах HASH_PERIOD (что успели снять).
    hashes: BTreeMap<u64, u64>,
    started: Instant,
}

impl Driven {
    fn connect(name: &str) -> Driven {
        Driven {
            transport: UdpClientTransport::connect(([127, 0, 0, 1], PORT).into())
                .expect("bind клиента"),
            session: ClientSession::new(name, Some(0)),
            events: Vec::new(),
            hashes: BTreeMap::new(),
            started: Instant::now(),
        }
    }

    fn pump(&mut self) {
        for ev in self.transport.poll() {
            match ev {
                TransportEvent::Connected(_) => self.session.on_connected(),
                TransportEvent::Disconnected(_) => self.session.on_disconnected(),
                TransportEvent::Message(_, bytes) => self
                    .session
                    .on_msg(HostMsg::decode(&bytes).expect("байты хоста валидны")),
            }
        }
        let now_ms = self.started.elapsed().as_millis() as u64;
        self.events.extend(self.session.poll(now_ms));
        if let Some(w) = self.session.world() {
            if w.tick.is_multiple_of(HASH_PERIOD) {
                self.hashes.entry(w.tick).or_insert_with(|| state_hash(w));
            }
        }
        for msg in self.session.drain_outbox() {
            self.transport
                .send(SERVER_PEER, msg.encode().expect("кодек клиента"));
        }
        self.transport.flush();
    }

    /// Качать до условия; false — таймаут.
    fn pump_until(&mut self, timeout: Duration, mut done: impl FnMut(&Driven) -> bool) -> bool {
        let t0 = Instant::now();
        loop {
            self.pump();
            if done(self) {
                return true;
            }
            if t0.elapsed() > timeout {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn tick(&self) -> u64 {
        self.session.world().map(|w| w.tick).unwrap_or(0)
    }

    fn desyncs(&self) -> usize {
        self.events
            .iter()
            .filter(|e| matches!(e, ClientEvent::Desync { .. }))
            .count()
    }
}

/// Подключение до Live с ретраями: netcode-транспорт одноразовый, и на
/// загруженном раннере первое рукопожатие может протухнуть — тогда новая
/// попытка свежим транспортом (как авто-реконнект battle-viewer). На
/// здоровой машине первая попытка и есть последняя.
fn connect_live(name: &str, phase: &str) -> Driven {
    let t0 = Instant::now();
    let mut tries = 0u32;
    loop {
        tries += 1;
        let mut c = Driven::connect(name);
        c.pump_until(ATTEMPT, |c| {
            c.session.state() == ClientState::Live || c.transport.is_disconnected()
        });
        if c.session.state() == ClientState::Live {
            return c;
        }
        assert!(
            t0.elapsed() < CONNECT_DEADLINE,
            "{phase}: не дошли до Live за {CONNECT_DEADLINE:?} ({tries} попыток), \
             события последней: {:?}",
            c.events
        );
        thread::sleep(Duration::from_millis(200)); // Drop дошлёт disconnect
    }
}

/// Все общие hash-границы клиента и хоста совпали; вернуть их число (≥ 1).
fn assert_hashes_match(client: &Driven, probe: &HostProbe, phase: &str) -> usize {
    let host_hashes = probe.hashes.lock().expect("mutex hash'ей").clone();
    let mut matched = 0;
    for (t, h) in &client.hashes {
        if let Some(hh) = host_hashes.get(t) {
            assert_eq!(h, hh, "{phase}: hash разошёлся на тике {t}");
            matched += 1;
        }
    }
    assert!(
        matched >= 1,
        "{phase}: ни одной общей границы сверки (клиент {:?}, хост {:?})",
        client.hashes.keys().collect::<Vec<_>>(),
        host_hashes.keys().collect::<Vec<_>>()
    );
    matched
}

#[test]
#[ignore = "живой UDP-smoke на localhost; гоняется release-гейтом: cargo test -p net --test udp_smoke --release -- --ignored --nocapture"]
fn udp_live_ticks_and_rejoin() {
    let probe = Arc::new(HostProbe {
        stop: AtomicBool::new(false),
        head: AtomicU64::new(0),
        hashes: Mutex::new(BTreeMap::new()),
    });
    // Порт фиксированный: если занят (висящий net-host, второй smoke, чужой
    // процесс) — валимся сразу и внятно, а не таймаутом «хост не начал тикать».
    let transport = match UdpServerTransport::bind(PORT, false) {
        Ok(t) => t,
        Err(e) => panic!(
            "UDP-порт {PORT} недоступен ({e}) — smoke требует его свободным; \
             добей старые net-host/udp_smoke и повтори"
        ),
    };
    let host = {
        let p = Arc::clone(&probe);
        thread::spawn(move || run_host(transport, p))
    };

    // Хост затикал.
    let t0 = Instant::now();
    while probe.head.load(Ordering::Relaxed) == 0 {
        assert!(t0.elapsed() < HOST_PHASE, "хост не начал тикать");
        thread::sleep(Duration::from_millis(10));
    }

    // Заход 1: Connecting → Live (рукопожатие с ретраями).
    let mut c = connect_live("smoke", "заход 1");
    assert!(
        c.events
            .iter()
            .any(|e| matches!(e, ClientEvent::Welcome { side: 0, .. })),
        "ожидалась сторона 0, события: {:?}",
        c.events
    );
    let live_at = c.tick();

    // Живая команда: подвинуть свой отряд (батчи с командами, не пустые).
    c.session.send_commands(vec![Command::Move {
        units: ids(0, PER_SIDE),
        goal: Map::tile_center(10, 9),
        attack: false,
        dir: sim::V2::ZERO,
    }]);

    // ≥100 тиков на живом потоке без десинков.
    let reached = c.pump_until(SIM_PHASE, |c| {
        c.tick() >= live_at + 100 || c.transport.is_disconnected()
    });
    assert!(
        !c.transport.is_disconnected(),
        "обрыв на живом потоке (тик {}), события: {:?}",
        c.tick(),
        c.events
    );
    assert!(
        reached,
        "не набралось 100 тиков за {SIM_PHASE:?} (дошли до {})",
        c.tick()
    );
    assert_eq!(c.desyncs(), 0, "десинки на живом потоке: {:?}", c.events);
    let matched = assert_hashes_match(&c, &probe, "живой поток");
    let seen = c.tick() - live_at;

    // Обрыв: drop транспорта (Drop шлёт disconnect-пакеты) — хост живёт.
    drop(c);
    let before = probe.head.load(Ordering::Relaxed);
    let t1 = Instant::now();
    while probe.head.load(Ordering::Relaxed) < before + 20 {
        assert!(t1.elapsed() < HOST_PHASE, "хост встал после обрыва клиента");
        thread::sleep(Duration::from_millis(10));
    }

    // Заход 2 тем же именем: реджойн в тот же слот, CatchingUp → Live.
    let mut c2 = connect_live("smoke", "реджойн");
    assert!(
        c2.events
            .iter()
            .any(|e| matches!(e, ClientEvent::Welcome { side: 0, .. })),
        "реджойн обязан вернуть сторону 0, события: {:?}",
        c2.events
    );
    let rejoin_live = c2
        .events
        .iter()
        .find_map(|e| match e {
            ClientEvent::BecameLive { tick } => Some(*tick),
            _ => None,
        })
        .expect("BecameLive после реджойна");

    // Ещё ≥64 тика после реджойна: hash сходится, десинков нет.
    let reached2 = c2.pump_until(SIM_PHASE, |c| {
        c.tick() >= rejoin_live + 64 || c.transport.is_disconnected()
    });
    assert!(
        !c2.transport.is_disconnected(),
        "обрыв после реджойна (тик {}), события: {:?}",
        c2.tick(),
        c2.events
    );
    assert!(
        reached2,
        "после реджойна поток не пошёл за {SIM_PHASE:?} (дошли до {})",
        c2.tick()
    );
    assert_eq!(c2.desyncs(), 0, "десинк после реджойна: {:?}", c2.events);
    let matched2 = assert_hashes_match(&c2, &probe, "после реджойна");

    probe.stop.store(true, Ordering::Relaxed);
    host.join().expect("поток хоста завершился чисто");

    println!(
        "smoke: Live с тика {live_at}, прожито {seen} тиков, сверено границ {matched}; \
         реджойн: Live на тике {rejoin_live} (снапшот тика ~{}, догон ~{} тиков), \
         сверено границ {matched2}",
        rejoin_live - rejoin_live % CHECKPOINT_PERIOD,
        rejoin_live % CHECKPOINT_PERIOD,
    );
}
