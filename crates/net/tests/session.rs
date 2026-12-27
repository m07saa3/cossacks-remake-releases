//! Интеграционные тесты сетевого слоя M2 (docs/design/m2-net.md, раздел
//! «Тесты»): HostSession + ClientSession поверх детерминированного MemNet.
//! Время ручное: один шаг стенда = 50 мс = 1 тик хоста.

use net::mem::{MemEndpoint, MemNet, HOST_PEER};
use net::{
    ClientEvent, ClientMsg, ClientSession, ClientState, HostConfig, HostMsg, HostSession, PeerId,
    Transport, TransportEvent, CHECKPOINT_PERIOD, HASH_PERIOD, PROTO_VERSION, SIDE_OBSERVER,
};
use sim::replay::REPLAY_VERSION;
use sim::scenario::{self, CLASS_PIKEMAN};
use sim::snapshot::state_hash;
use sim::{Command, Map, UnitId, World};
use std::collections::BTreeMap;

const STEP_MS: u64 = 50;
const SEED: u64 = 7;
const PER_SIDE: u32 = 8;

fn ids(from: u32, n: u32) -> Vec<UnitId> {
    (from..from + n)
        .map(|index| UnitId {
            index,
            generation: 0,
        })
        .collect()
}

/// Два отряда пикинёров друг напротив друга. Дистанция фронтов ~19 тайлов —
/// больше detect (13.125): без приказов бой не начнётся сам.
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

struct Client {
    peer: PeerId,
    ep: MemEndpoint,
    sess: ClientSession,
    /// Все события за жизнь клиента (poll дренирует — копим здесь).
    events: Vec<ClientEvent>,
    /// Наблюдённые (tick, hash) на границах HASH_PERIOD.
    hashes: BTreeMap<u64, u64>,
}

/// Стенд: хост + клиенты на MemNet, ручное время.
struct Harness {
    net: MemNet,
    host_ep: MemEndpoint,
    host: HostSession,
    clients: Vec<Client>,
    now: u64,
    /// Хостовые hash'и на границах (наблюдение снаружи, по одному тику за шаг).
    host_hashes: BTreeMap<u64, u64>,
    /// Первая увиденная версия батча каждого тика (из outbox хоста).
    batches: BTreeMap<u64, Vec<Command>>,
}

impl Harness {
    fn new(world: World, scripted: Vec<(u64, Command)>, delay: u64) -> Self {
        Harness::colored(world, scripted, delay, Vec::new())
    }

    /// Стенд с таблицей цветов комнаты у хоста: её он обязан раздать каждому
    /// вошедшему в `Welcome` (`miscext2.script:2346` у оригинала).
    fn colored(world: World, scripted: Vec<(u64, Command)>, delay: u64, colors: Vec<u8>) -> Self {
        let net = MemNet::new(delay);
        let host_ep = net.host_endpoint();
        let host = HostSession::new(
            world,
            scripted,
            HostConfig {
                seed: SEED,
                allow_spawn: false,
                colors,
                ..HostConfig::default()
            },
        );
        Harness {
            net,
            host_ep,
            host,
            clients: Vec::new(),
            now: 0,
            host_hashes: BTreeMap::new(),
            batches: BTreeMap::new(),
        }
    }

    fn add_client(&mut self, name: &str, side_hint: Option<u8>) -> usize {
        let peer = self.clients.len() as PeerId + 1;
        self.net.connect(peer);
        self.clients.push(Client {
            peer,
            ep: self.net.endpoint(peer),
            sess: ClientSession::new(name, side_hint),
            events: Vec::new(),
            hashes: BTreeMap::new(),
        });
        self.clients.len() - 1
    }

    /// Один шаг стенда: сеть → хост (события, тик, рассылка) → клиенты
    /// (события, poll, отправка). `advance_host = false` — хост молчит
    /// (дренаж хвоста для сравнения миров на одном тике).
    fn step_ex(&mut self, advance_host: bool) {
        self.now += STEP_MS;
        self.net.step();

        for ev in self.host_ep.poll() {
            match ev {
                TransportEvent::Connected(p) => self.host.on_connect(p),
                TransportEvent::Disconnected(p) => self.host.on_disconnect(p),
                TransportEvent::Message(p, bytes) => self
                    .host
                    .on_msg(p, ClientMsg::decode(&bytes).expect("байты клиента валидны")),
            }
        }
        if advance_host {
            self.host.advance(self.now);
        }
        let t = self.host.world().tick;
        if t.is_multiple_of(HASH_PERIOD) {
            self.host_hashes
                .entry(t)
                .or_insert_with(|| state_hash(self.host.world()));
        }
        for (peer, msg) in self.host.drain_outbox() {
            if let HostMsg::Batch { tick, cmds } = &msg {
                self.batches.entry(*tick).or_insert_with(|| cmds.clone());
            }
            self.host_ep.send(peer, msg.encode().expect("кодек хоста"));
        }

        for c in &mut self.clients {
            for ev in c.ep.poll() {
                match ev {
                    TransportEvent::Connected(_) => c.sess.on_connected(),
                    TransportEvent::Disconnected(_) => c.sess.on_disconnected(),
                    TransportEvent::Message(_, bytes) => c
                        .sess
                        .on_msg(HostMsg::decode(&bytes).expect("байты хоста валидны")),
                }
            }
            c.events.extend(c.sess.poll(self.now));
            if let Some(w) = c.sess.world() {
                if w.tick.is_multiple_of(HASH_PERIOD) {
                    c.hashes.entry(w.tick).or_insert_with(|| state_hash(w));
                }
            }
            for msg in c.sess.drain_outbox() {
                c.ep.send(HOST_PEER, msg.encode().expect("кодек клиента"));
            }
        }
    }

    fn step(&mut self) {
        self.step_ex(true);
    }

    fn run(&mut self, steps: u32) {
        for _ in 0..steps {
            self.step();
        }
    }

    /// Достучать доставку без тиков хоста, пока клиент не встанет на голову.
    fn drain_to_head(&mut self, idx: usize) {
        for _ in 0..200 {
            if self.clients[idx].sess.world().map(|w| w.tick) == Some(self.host.world().tick) {
                return;
            }
            self.step_ex(false);
        }
        panic!("клиент {idx} не догнал голову хоста");
    }

    /// Мир клиента бит-в-бит равен миру хоста (клиент предварительно догнан).
    fn assert_world_matches_host(&self, idx: usize) {
        let w = self.clients[idx].sess.world().expect("мир клиента есть");
        assert_eq!(w.tick, self.host.world().tick, "клиент {idx} не на голове");
        assert_eq!(
            state_hash(w),
            state_hash(self.host.world()),
            "мир клиента {idx} разошёлся с хостом"
        );
    }

    /// Все наблюдённые границы клиента совпали с хостовыми (и была хоть одна).
    fn assert_hashes_match(&self, idx: usize) {
        let mut checked = 0;
        for (t, h) in &self.clients[idx].hashes {
            if let Some(hh) = self.host_hashes.get(t) {
                assert_eq!(h, hh, "клиент {idx}: hash разошёлся на тике {t}");
                checked += 1;
            }
        }
        assert!(checked > 0, "клиент {idx}: ни одной сверяемой границы");
    }

    fn desyncs(&self, idx: usize) -> usize {
        self.clients[idx]
            .events
            .iter()
            .filter(|e| matches!(e, ClientEvent::Desync { .. }))
            .count()
    }
}

// ---- 1 -------------------------------------------------------------------

#[test]
fn happy_path_two_clients_march_in_sync() {
    let mut h = Harness::new(duel_world(), Vec::new(), 0);
    let c0 = h.add_client("red", Some(0));
    let c1 = h.add_client("blue", Some(1));
    h.run(5);
    assert_eq!(h.clients[c0].sess.state(), ClientState::Live);
    assert_eq!(h.clients[c1].sess.state(), ClientState::Live);

    // Встречный attack-move — команды идут от клиентов, тик назначает хост.
    h.clients[c0].sess.send_commands(vec![Command::Move {
        units: ids(0, PER_SIDE),
        goal: Map::tile_center(27, 9),
        attack: true,
        dir: sim::V2::ZERO,
    }]);
    h.clients[c1].sess.send_commands(vec![Command::Move {
        units: ids(PER_SIDE, PER_SIDE),
        goal: Map::tile_center(4, 9),
        attack: true,
        dir: sim::V2::ZERO,
    }]);
    h.run(600);

    assert_eq!(h.desyncs(c0), 0, "красный поймал десинк");
    assert_eq!(h.desyncs(c1), 0, "синий поймал десинк");
    assert!(
        h.host.world().alive_count() < 2 * PER_SIDE as usize,
        "команды не исполнились: армии так и не сошлись"
    );
    for idx in [c0, c1] {
        h.drain_to_head(idx);
        h.assert_world_matches_host(idx);
        h.assert_hashes_match(idx);
    }
}

// ---- 2 -------------------------------------------------------------------

#[test]
fn late_command_lands_next_tick() {
    let mut h = Harness::new(duel_world(), Vec::new(), 0);
    let c0 = h.add_client("red", Some(0));
    h.run(10);
    assert_eq!(h.clients[c0].sess.state(), ClientState::Live);

    let cmd = Command::Move {
        units: ids(0, 1),
        goal: Map::tile_center(20, 8),
        attack: false,
        dir: sim::V2::ZERO,
    };
    // Команда подана между тиками. Шаг 1: она уходит в сеть, хост тикает ещё
    // без неё. Шаг 2: хост получил её и кладёт ровно в ближайший будущий тик.
    h.clients[c0].sess.send_commands(vec![cmd.clone()]);
    h.step();
    let in_flight_tick = h.host.world().tick - 1;
    assert!(
        !h.batches[&in_flight_tick].contains(&cmd),
        "команда не могла попасть в тик, исполненный до её получения"
    );
    h.step();
    let landed_tick = h.host.world().tick - 1;
    assert_eq!(landed_tick, in_flight_tick + 1);
    assert!(
        h.batches[&landed_tick].contains(&cmd),
        "команда обязана попасть ровно в следующий батч"
    );
}

// ---- 3 -------------------------------------------------------------------

#[test]
fn client_kill_does_not_stall_host() {
    let mut h = Harness::new(duel_world(), Vec::new(), 0);
    let c0 = h.add_client("red", Some(0));
    let c1 = h.add_client("blue", Some(1));
    h.run(100);
    assert_eq!(h.host.world().tick, 100, "1 шаг стенда = 1 тик хоста");

    let peer1 = h.clients[c1].peer;
    h.net.kill(peer1);
    h.run(100);

    // Хост тикал без единого зазора, второй клиент — на потоке без пауз.
    assert_eq!(h.host.world().tick, 200, "обрыв клиента застопорил хост");
    assert_eq!(h.desyncs(c0), 0);
    assert!(h.clients[c0]
        .events
        .iter()
        .any(|e| matches!(e, ClientEvent::Left { name, .. } if name == "blue")));
    h.drain_to_head(c0);
    h.assert_world_matches_host(c0);
    h.assert_hashes_match(c0);
}

/// Цвета комнаты доезжают до ВОШЕДШЕГО по адресу: у гостя своего лобби нет,
/// и таблица `gMap.players[i].color` — единственная дорога цвета. Оригинал
/// раздаёт её строкой слота `lanid,cid,team,color,ready`
/// (`miscext2.script:2346`, читается `:2589`).
#[test]
fn welcome_carries_room_colors() {
    let colors = vec![1, 8, 2, 3, 4, 5, 6, 7, 0, 9, 10, 12];
    let mut h = Harness::colored(duel_world(), Vec::new(), 0, colors.clone());
    let c1 = h.add_client("blue", Some(1));
    h.run(4);
    let got = h.clients[c1].events.iter().find_map(|e| match e {
        ClientEvent::Welcome { colors, .. } => Some(colors.clone()),
        _ => None,
    });
    assert_eq!(
        got.as_deref(),
        Some(&colors[..]),
        "хост обязан раздать таблицу цветов комнаты вошедшему"
    );
}

/// Партия мимо лобби (сценарии `battle`/`formation`/песочница) цветов не
/// знает: таблица пустая, и клиент остаётся на умолчании `color := ind`
/// (`map.script:123`) — подменять его выдумкой нельзя.
#[test]
fn welcome_without_lobby_carries_no_colors() {
    let mut h = Harness::new(duel_world(), Vec::new(), 0);
    let c0 = h.add_client("red", Some(0));
    h.run(4);
    let got = h.clients[c0].events.iter().find_map(|e| match e {
        ClientEvent::Welcome { colors, .. } => Some(colors.clone()),
        _ => None,
    });
    assert_eq!(got, Some(Vec::new()));
}

// ---- 4 -------------------------------------------------------------------

#[test]
fn welcome_lists_player_names_after_disconnect_and_rejoin() {
    let mut h = Harness::new(duel_world(), Vec::new(), 0);
    let red = h.add_client("red", Some(0));
    h.run(4);
    let blue = h.add_client("blue", Some(1));
    h.run(4);
    let peer = h.clients[blue].peer;
    h.net.kill(peer);
    h.run(4);
    let observer = h.add_client("watch", None);
    h.run(4);
    let rejoined = h.add_client("blue", None);
    h.run(4);
    for (index, expected) in [(blue, 1), (observer, SIDE_OBSERVER), (rejoined, 1)] {
        let events = &h.clients[index].events;
        assert!(events.iter().any(|event| matches!(event,
            ClientEvent::Welcome { side, roster, .. } if *side == expected
                && roster == &[(0, "red".into()), (1, "blue".into())]
        )));
        assert!(!events.iter().any(|event| matches!(event,
            ClientEvent::Joined { name, .. } if name == "red"
        )));
    }
    assert!(h.clients[red].events.iter().any(|event| matches!(event,
        ClientEvent::Joined { name, side: 1 } if name == "blue"
    )));
}

#[test]
fn rejoin_after_kill_catches_up() {
    let mut h = Harness::new(duel_world(), Vec::new(), 0);
    let c0 = h.add_client("red", Some(0));
    let c1 = h.add_client("blue", Some(1));
    h.run(60);
    let peer1 = h.clients[c1].peer;
    h.net.kill(peer1);
    // Пережить чекпойнт (256): реджойн пойдёт от него, а не от тика 0.
    h.run(CHECKPOINT_PERIOD as u32 + 40);

    h.clients[c1].events.clear();
    h.net.revive(peer1);
    h.run(20);

    let ev = &h.clients[c1].events;
    assert!(
        ev.iter()
            .any(|e| matches!(e, ClientEvent::Welcome { side: 1, .. })),
        "реджойн по имени обязан вернуть тот же слот, события: {ev:?}"
    );
    let became = ev.iter().find_map(|e| match e {
        ClientEvent::BecameLive { tick } => Some(*tick),
        _ => None,
    });
    let became = became.expect("клиент обязан дойти до Live через CatchingUp");
    assert!(
        became >= CHECKPOINT_PERIOD,
        "догон обязан идти от чекпойнта {CHECKPOINT_PERIOD}, а не с нуля (Live на тике {became})"
    );
    assert_eq!(h.clients[c1].sess.state(), ClientState::Live);

    // После реджойна hash сходится (и вживую, и бит-в-бит на голове).
    h.clients[c1].hashes.clear();
    h.run(80);
    assert_eq!(h.desyncs(c1), 0, "после реджойна десинков быть не должно");
    h.assert_hashes_match(c1);
    for idx in [c0, c1] {
        h.drain_to_head(idx);
        h.assert_world_matches_host(idx);
    }
}

// ---- 5 -------------------------------------------------------------------

#[test]
fn jip_fresh_client_joins_mid_battle() {
    let mut h = Harness::new(duel_world(), Vec::new(), 0);
    let c0 = h.add_client("red", Some(0));
    let c1 = h.add_client("blue", Some(1));
    h.run(5);
    h.clients[c0].sess.send_commands(vec![Command::Move {
        units: ids(0, PER_SIDE),
        goal: Map::tile_center(27, 9),
        attack: true,
        dir: sim::V2::ZERO,
    }]);
    h.clients[c1].sess.send_commands(vec![Command::Move {
        units: ids(PER_SIDE, PER_SIDE),
        goal: Map::tile_center(4, 9),
        attack: true,
        dir: sim::V2::ZERO,
    }]);
    h.run(300); // разгар боя

    let c2 = h.add_client("late", None);
    h.run(20);
    assert_eq!(
        h.clients[c2].sess.side(),
        Some(SIDE_OBSERVER),
        "обе стороны заняты — свежий клиент входит наблюдателем"
    );
    assert_eq!(h.clients[c2].sess.state(), ClientState::Live);
    assert!(h.clients[c0]
        .events
        .iter()
        .any(|e| matches!(e, ClientEvent::Joined { name, .. } if name == "late")));

    h.run(60);
    for idx in [c0, c1, c2] {
        assert_eq!(h.desyncs(idx), 0);
        h.drain_to_head(idx);
        h.assert_world_matches_host(idx);
    }
    h.assert_hashes_match(c2);
}

// ---- 6 -------------------------------------------------------------------

#[test]
fn desync_heals_automatically() {
    let mut h = Harness::new(duel_world(), Vec::new(), 0);
    let c0 = h.add_client("red", Some(0));
    h.run(40); // без приказов бой не идёт — порча мира стабильна

    // Порча: hp юнита напрямую (units публичен) — hash уедет, поведение нет.
    let w = h.clients[c0].sess.world_mut().expect("клиент живой");
    w.units[0].hp -= 1;

    // Ближайшая граница сверки — тик 64: хост увидит чужой hash и вылечит.
    h.run(40);
    assert!(
        h.desyncs(c0) > 0,
        "хост обязан был заметить расхождение hash"
    );
    assert!(h.clients[c0]
        .events
        .iter()
        .any(|e| matches!(e, ClientEvent::Healing)));
    let lives: Vec<u64> = h.clients[c0]
        .events
        .iter()
        .filter_map(|e| match e {
            ClientEvent::BecameLive { tick } => Some(*tick),
            _ => None,
        })
        .collect();
    assert!(
        lives.len() >= 2,
        "после лечения клиент обязан снова стать Live"
    );

    // После лечения hash снова сходится.
    h.clients[c0].hashes.clear();
    h.clients[c0].events.clear();
    h.run(80);
    assert_eq!(h.desyncs(c0), 0, "лечение не помогло: десинк повторился");
    h.assert_hashes_match(c0);
    h.drain_to_head(c0);
    h.assert_world_matches_host(c0);
}

// ---- 7 -------------------------------------------------------------------

#[test]
fn foreign_units_commands_dropped() {
    let mut h = Harness::new(duel_world(), Vec::new(), 0);
    let c0 = h.add_client("red", Some(0));
    let _c1 = h.add_client("blue", Some(1));
    h.run(10);

    // Чисто чужие юниты и смесь «свои + чужой» — обе команды дропаются целиком.
    h.clients[c0].sess.send_commands(vec![
        Command::Move {
            units: ids(PER_SIDE, PER_SIDE),
            goal: Map::tile_center(4, 9),
            attack: false,
            dir: sim::V2::ZERO,
        },
        Command::Move {
            units: vec![ids(0, 1)[0], ids(PER_SIDE, 1)[0]],
            goal: Map::tile_center(16, 9),
            attack: false,
            dir: sim::V2::ZERO,
        },
        Command::Spawn {
            owner: 0,
            class: CLASS_PIKEMAN,
            pos: Map::tile_center(16, 12),
        },
        Command::Rotate {
            units: ids(PER_SIDE, PER_SIDE),
            dir: sim::V2::from_int(1, 0),
        },
        Command::UpgradeUnit {
            units: ids(PER_SIDE, 1),
            upgrade: 0,
        },
        Command::CancelUnitUpgrade {
            units: vec![ids(0, 1)[0], ids(PER_SIDE, 1)[0]],
            upgrade: 0,
        },
    ]);
    h.run(10);

    for (t, cmds) in h.batches.range(10u64..) {
        assert!(
            cmds.is_empty(),
            "тик {t}: чужая команда просочилась: {cmds:?}"
        );
    }
    let foreign = ids(PER_SIDE, 1)[0];
    assert!(
        matches!(
            h.host.world().unit(foreign).unwrap().order,
            sim::Order::Idle
        ),
        "чужой юнит не должен был получить приказ"
    );
    assert_eq!(
        h.host.world().alive_count(),
        2 * PER_SIDE as usize,
        "Spawn от клиента обязан быть отброшен"
    );
}

#[test]
fn network_ferry_research_cancels_last_matching_order() {
    let mut classes = scenario::m1_classes();
    let ferry = &mut classes[CLASS_PIKEMAN as usize];
    ferry.sid = "ferry".into();
    ferry.media = sim::class::MEDIA_WATER;
    ferry.transport = 120; // unit.script:2043
    ferry.nohungry = true;
    let defs = sim::classgen::build_upgrades(&[], &classes);
    let mut w = World::new(SEED, Map::open(32, 24), classes).with_upgrades(defs);
    w.set_resources(0, [10_000; sim::NUM_RESOURCES]);
    let a = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(4, 8));
    let b = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(8, 8));
    let century = sim::upgrade::def_index(&w.upgrade_defs, 0, "auscen.1").unwrap();
    sim::upgrade::apply(&mut w, None, 0, century);
    let upgrade = sim::upgrade::def_index(&w.upgrade_defs, 0, "ferry.1").unwrap();
    let mut h = Harness::new(w, Vec::new(), 0);
    let c = h.add_client("red", Some(0));
    h.run(10);
    let start = Command::UpgradeUnit {
        units: vec![a, b],
        upgrade,
    };
    h.clients[c].sess.send_commands(vec![
        start.clone(),
        start,
        Command::CancelUnitUpgrade {
            units: vec![a, b],
            upgrade,
        },
    ]);
    h.run(10);
    let world = h.host.world();
    assert!(world.unit(a).unwrap().upgrade().is_some());
    assert!(world.unit(b).unwrap().upgrade().is_none());
    assert_eq!(world.stat(0).res_on_upgrade, [1000, 0, 0, 1250, 0, 0]); // country.script:3936
    h.run(313);
    h.drain_to_head(c);
    h.assert_world_matches_host(c);
    assert_eq!(sim::transport::capacity(h.host.world(), a), 320);
    assert_eq!(sim::transport::capacity(h.host.world(), b), 120);
}

#[test]
fn in_flight_move_from_previous_owner_is_dropped_after_capture() {
    const DELAY: u32 = 8;
    const SPAWN_TICK: u64 = 64;
    let mut classes = scenario::m1_classes();
    for class in &mut classes[..2] {
        class.price = [0; sim::NUM_RESOURCES];
        class.weapon = None;
        class.speed = sim::Fx::from_num(8);
    }
    classes[1].bcapture = true;
    let world = World::new(SEED, Map::open(128, 128), classes);
    // Захватчик и дальний юнит прежнего владельца существуют при входе.
    // Цель появляется рядом с захватчиком после рукопожатия клиентов.
    let spawns = [
        (0, 0, 0, 23, 30),
        (0, 1, 0, 65, 65),
        (SPAWN_TICK, 1, 1, 25, 30),
    ]
    .map(|(tick, owner, class, x, y)| {
        (
            tick,
            Command::Spawn {
                owner,
                class,
                pos: Map::tile_center(x, y),
            },
        )
    })
    .to_vec();
    let mut h = Harness::new(world, spawns.clone(), u64::from(DELAY));
    let new = h.add_client("red", Some(0));
    let old = h.add_client("blue", Some(1));
    h.run(SPAWN_TICK as u32);
    for (idx, side) in [(new, 0), (old, 1)] {
        assert_eq!(h.clients[idx].sess.state(), ClientState::Live);
        assert_eq!(h.clients[idx].sess.side(), Some(side));
    }

    let keeper = ids(1, 1)[0];
    let target = ids(2, 1)[0];
    h.step();
    // Читаем штатный таймер только для выбора момента отправки. Захват
    // произойдёт раньше доставки пакета, без изменения мира из теста.
    for _ in 0..100 {
        let unit = h.host.world().unit(target).unwrap();
        assert_eq!(unit.owner, 1);
        if unit.capture_timer == 4 {
            break;
        }
        h.step();
    }
    assert_eq!(h.host.world().unit(target).unwrap().capture_timer, 4);
    assert_eq!(
        h.clients[old]
            .sess
            .world()
            .unwrap()
            .unit(target)
            .unwrap()
            .owner,
        1
    );
    let move_to = |unit, x, y| Command::Move {
        units: vec![unit],
        goal: Map::tile_center(x, y),
        attack: false,
        dir: sim::V2::ZERO,
    };
    let stale = move_to(target, 10, 30);
    let retained = move_to(keeper, 75, 65);
    h.clients[old]
        .sess
        .send_commands(vec![stale.clone(), retained.clone()]);
    h.step(); // Клиент записал обе команды в транспорт в конце шага.
    let send_boundary = h.host.world().tick;
    let delivery_tick = send_boundary + u64::from(DELAY) - 1;
    assert_eq!(h.host.world().unit(target).unwrap().owner, 1);
    assert!(h.batches[&(send_boundary - 1)].is_empty());

    let mut capture_boundary = None;
    for _ in 0..DELAY - 1 {
        h.step();
        if h.host.world().unit(target).unwrap().owner == 0 {
            capture_boundary.get_or_insert(h.host.world().tick);
        }
    }
    let capture_boundary = capture_boundary.expect("штатный захват до доставки");
    assert!(send_boundary < capture_boundary && capture_boundary < delivery_tick);
    assert_eq!(h.host.world().tick, delivery_tick);
    let captured = h.host.world().unit(target).unwrap();
    assert_eq!(captured.owner, 0);
    let captured_pos = captured.pos;
    assert!(matches!(captured.order, sim::Order::Idle));
    h.step();
    // Валидная команда из того же пакета доказывает его доставку именно
    // в этом тике. Команда захваченному юниту не проходит в батч.
    assert_eq!(h.batches[&delivery_tick], vec![retained.clone()]);
    let captured = h.host.world().unit(target).unwrap();
    assert_eq!(captured.owner, 0);
    assert_eq!(captured.pos, captured_pos);
    assert!(matches!(captured.order, sim::Order::Idle));

    h.run(DELAY);
    assert_eq!(
        h.clients[new]
            .sess
            .world()
            .unwrap()
            .unit(target)
            .unwrap()
            .owner,
        0
    );
    let fresh = move_to(target, 36, 30);
    h.clients[new].sess.send_commands(vec![fresh.clone()]);
    h.step();
    let fresh_tick = h.host.world().tick + u64::from(DELAY) - 1;
    h.run(DELAY);
    assert_eq!(h.batches[&fresh_tick], vec![fresh.clone()]);
    h.run(40);
    let boundary_wait = (HASH_PERIOD - h.host.world().tick % HASH_PERIOD) % HASH_PERIOD;
    h.run(boundary_wait as u32);
    let captured = h.host.world().unit(target).unwrap();
    assert_eq!(captured.owner, 0);
    assert!(captured.pos.x > captured_pos.x);

    for idx in [new, old] {
        h.drain_to_head(idx);
    }
    // Доставить и заключительные HashReport, и возможные ответы хоста.
    for _ in 0..2 * DELAY {
        h.step_ex(false);
    }
    let boundary = h.host.world().tick;
    for idx in [new, old] {
        h.assert_world_matches_host(idx);
        h.assert_hashes_match(idx);
        assert_eq!(
            h.clients[idx].hashes.get(&boundary),
            h.host_hashes.get(&boundary)
        );
        assert_eq!(h.host_hashes[&boundary], state_hash(h.host.world()));
        assert_eq!(h.desyncs(idx), 0);
        assert!(!h.clients[idx]
            .events
            .iter()
            .any(|e| matches!(e, ClientEvent::Healing)));
    }
    let mut expected = spawns;
    expected.push((delivery_tick, retained));
    expected.push((fresh_tick, fresh));
    let replay = sim::Replay::decode(&h.host.replay().encode().unwrap()).unwrap();
    assert_eq!(replay.commands, expected);
    assert!(!replay.commands.iter().any(|(_, cmd)| *cmd == stale));
    assert_eq!(replay.ticks, h.host.world().tick);
    assert_eq!(replay.expected_hash, state_hash(h.host.world()));
    assert_eq!(replay.final_hash(), replay.expected_hash);
    println!(
        "in-flight capture: send_boundary={send_boundary} capture_boundary={capture_boundary} delivery_tick={delivery_tick} fresh_tick={fresh_tick} ticks={} hash={:016x}",
        replay.ticks, replay.expected_hash
    );
}

// ---- 8 -------------------------------------------------------------------

#[test]
fn observer_commands_ignored() {
    let mut h = Harness::new(duel_world(), Vec::new(), 0);
    let _c0 = h.add_client("red", Some(0));
    let _c1 = h.add_client("blue", Some(1));
    let obs = h.add_client("eye", None);
    h.run(10);
    assert_eq!(h.clients[obs].sess.side(), Some(SIDE_OBSERVER));

    h.clients[obs].sess.send_commands(vec![Command::Move {
        units: ids(0, PER_SIDE),
        goal: Map::tile_center(27, 9),
        attack: true,
        dir: sim::V2::ZERO,
    }]);
    h.run(10);

    for (t, cmds) in h.batches.range(10u64..) {
        assert!(cmds.is_empty(), "тик {t}: команда наблюдателя просочилась");
    }
    let u = h.host.world().unit(ids(0, 1)[0]).unwrap();
    assert!(matches!(u.order, sim::Order::Idle));
}

// ---- 9 -------------------------------------------------------------------

#[test]
fn proto_mismatch_refused() {
    let mut host = HostSession::new(
        duel_world(),
        Vec::new(),
        HostConfig {
            seed: SEED,
            allow_spawn: false,
            ..HostConfig::default()
        },
    );

    host.on_connect(1);
    host.on_msg(
        1,
        ClientMsg::Hello {
            session: None,
            proto: PROTO_VERSION + 1,
            replay_version: REPLAY_VERSION,
            name: "old".into(),
            side_hint: None,
        },
    );
    host.on_connect(2);
    host.on_msg(
        2,
        ClientMsg::Hello {
            session: None,
            proto: PROTO_VERSION,
            replay_version: REPLAY_VERSION + 1,
            name: "older".into(),
            side_hint: None,
        },
    );

    let out = host.drain_outbox();
    let refused: Vec<PeerId> = out
        .iter()
        .filter_map(|(p, m)| matches!(m, HostMsg::Refuse { .. }).then_some(*p))
        .collect();
    assert_eq!(
        refused,
        vec![1, 2],
        "оба рукопожатия обязаны быть отвергнуты"
    );
    assert!(
        !out.iter()
            .any(|(_, m)| matches!(m, HostMsg::Welcome { .. })),
        "Welcome несовместимому клиенту недопустим"
    );
}

// ---- 10: poll_paced (M3, аддитивный темп) --------------------------------

/// Кап тиков в Live соблюдается, CatchingUp догоняет без капа, `max_ticks ==
/// 0` отдаёт события без исполнения, старый `poll` продолжает работать.
#[test]
fn poll_paced_caps_live_and_drains_catchup() {
    let mut host = HostSession::new(
        duel_world(),
        Vec::new(),
        HostConfig {
            seed: SEED,
            allow_spawn: false,
            ..HostConfig::default()
        },
    );
    let mut client = ClientSession::new("red", Some(0));
    let mut now = 0u64;

    host.on_connect(1);
    client.on_connected();
    for msg in client.drain_outbox() {
        host.on_msg(1, msg);
    }
    // Хост уходит на 10 тиков вперёд: клиент получит снапшот тика 0 + батчи.
    for _ in 0..10 {
        now += STEP_MS;
        host.advance(now);
    }
    for (_, msg) in host.drain_outbox() {
        client.on_msg(msg);
    }
    assert_eq!(client.state(), ClientState::CatchingUp);

    // CatchingUp: без темпа — один вызов с капом 1 всё равно догоняет всё.
    let (events, executed) = client.poll_paced(now, 1);
    assert_eq!(executed, 10, "догон обязан идти без капа");
    assert_eq!(client.state(), ClientState::Live);
    assert!(events
        .iter()
        .any(|e| matches!(e, ClientEvent::BecameLive { tick: 10 })));
    assert_eq!(client.world().unwrap().tick, 10);

    // Живой поток: ещё 6 батчей в очередь.
    for _ in 0..6 {
        now += STEP_MS;
        host.advance(now);
    }
    for (_, msg) in host.drain_outbox() {
        client.on_msg(msg);
    }
    assert_eq!(client.lag_ticks(), 6);

    // max_ticks == 0: тики не исполняются, мир на месте.
    assert_eq!(client.poll_paced(now, 0).1, 0);
    assert_eq!(client.world().unwrap().tick, 10);

    // Кап 1 и 2 соблюдается, очередь тает ровно на исполненное.
    assert_eq!(client.poll_paced(now, 1).1, 1);
    assert_eq!(client.world().unwrap().tick, 11);
    assert_eq!(client.poll_paced(now, 2).1, 2);
    assert_eq!(client.world().unwrap().tick, 13);
    assert_eq!(client.lag_ticks(), 3);

    // Кап больше очереди: исполняется сколько есть, состояние остаётся Live.
    assert_eq!(client.poll_paced(now, 100).1, 3);
    assert_eq!(client.world().unwrap().tick, 16);
    assert_eq!(client.state(), ClientState::Live);
    assert_eq!(
        client.poll_paced(now, 4).1,
        0,
        "очередь пуста — исполнять нечего"
    );

    // Смоук совместимости: старый poll жив и исполняет как раньше.
    for _ in 0..2 {
        now += STEP_MS;
        host.advance(now);
    }
    for (_, msg) in host.drain_outbox() {
        client.on_msg(msg);
    }
    client.poll(now);
    assert_eq!(client.world().unwrap().tick, 18);
}

// ---- догон-бенч ----------------------------------------------------------

/// Release-бенч (мягкий гейт — принт): снапшот 2×10k + ~256 тиков журнала.
/// Запуск: cargo test -p net --release -- --ignored catchup_bench_20k
#[test]
#[ignore = "release-бенч догона, гоняется руками/CI отдельным шагом"]
fn catchup_bench_20k() {
    let r = scenario::battle(10_000, 300, SEED);
    let mut host = HostSession::new(
        r.world(),
        r.commands.clone(),
        HostConfig {
            seed: SEED,
            allow_spawn: false,
            ..HostConfig::default()
        },
    );
    // Накрутить голову до 2×CHECKPOINT_PERIOD − 1: чекпойнт на 256 + хвост 255.
    let mut now = 0u64;
    for _ in 0..(2 * CHECKPOINT_PERIOD - 1) {
        now += STEP_MS;
        host.advance(now);
    }
    host.drain_outbox(); // слушателей не было — рассылок нет, журнал на месте
    assert_eq!(host.world().tick, 2 * CHECKPOINT_PERIOD - 1);

    let mut client = ClientSession::new("late", None);
    client.on_connected();
    host.on_connect(1);
    for msg in client.drain_outbox() {
        host.on_msg(1, msg);
    }
    let msgs = host.drain_outbox();

    let t0 = std::time::Instant::now();
    for (_, msg) in msgs {
        client.on_msg(msg);
    }
    client.poll(now);
    let dt = t0.elapsed();

    assert_eq!(client.state(), ClientState::Live);
    assert_eq!(client.world().unwrap().tick, host.world().tick);
    assert_eq!(
        state_hash(client.world().unwrap()),
        state_hash(host.world())
    );
    println!("catchup_us={}", dt.as_micros());
    println!(
        "догон 2×10k: снапшот тика {} + {} тиков журнала за {dt:?} (бюджет ~5 с)",
        CHECKPOINT_PERIOD,
        CHECKPOINT_PERIOD - 1
    );
}

#[test]
fn paused_replay_after_late_join_includes_both_players() {
    let mut world = World::new(SEED, Map::open(128, 128), scenario::m1_classes());
    for owner in [0, 1] {
        world.set_resources(owner, [1_000_000; sim::NUM_RESOURCES]);
    }
    let spawn = |owner, x| {
        (
            0,
            Command::Spawn {
                owner,
                class: CLASS_PIKEMAN,
                pos: Map::tile_center(x, 9),
            },
        )
    };
    let mut h = Harness::new(world, vec![spawn(0, 4), spawn(1, 27)], 0);
    let a = h.add_client("red", Some(0));
    let b = h.add_client("blue", Some(1));
    h.run(6);
    let orders = [a, b].map(|i| Command::Move {
        units: ids(i as u32, 1),
        goal: Map::tile_center(10 + i as i32, 10),
        attack: false,
        dir: sim::V2::ZERO,
    });
    for i in [a, b] {
        h.clients[i].sess.send_commands(vec![orders[i].clone()]);
    }
    h.run(267);
    let late = h.add_client("late", None);
    h.run(8);
    assert_eq!(h.clients[late].sess.state(), ClientState::Live);
    let paused = h.now;
    let tick = h.host.world().tick;
    assert!(!tick.is_multiple_of(CHECKPOINT_PERIOD));
    let hash = state_hash(h.host.world());
    let expected = h.host.replay().encode().unwrap();
    assert!(expected.len() > 64 * 1024);
    h.clients[late].sess.request_replay().unwrap();
    assert!(h.clients[late].sess.request_replay().is_err());
    h.clients[a].sess.request_replay().unwrap();
    for _ in 0..100 {
        h.host.advance_with_network_time(paused, h.now);
        h.step_ex(false);
    }
    let results = [late, a].map(|i| h.clients[i].sess.take_replay_result().unwrap());
    assert_eq!(results.iter().filter(|r| r.is_err()).count(), 1);
    // После завершения первой передачи поздний участник может запросить свою.
    h.clients[late].sess.request_replay().unwrap();
    for _ in 0..100 {
        h.host.advance_with_network_time(paused, h.now);
        h.step_ex(false);
    }
    let bytes = h.clients[late].sess.take_replay_result().unwrap().unwrap();
    assert!(bytes == expected);
    let replay = sim::replay::Replay::decode(&bytes).unwrap();
    for order in orders {
        assert!(replay.commands.iter().any(|(_, cmd)| *cmd == order));
    }
    assert_eq!(replay.ticks, tick);
    assert_eq!(replay.expected_hash, hash);
    assert_eq!(replay.final_hash(), hash);
    assert_eq!(state_hash(h.host.world()), hash);
}

#[test]
fn replay_errors_do_not_publish_partial_data() {
    let mut c = ClientSession::new("test", None);
    assert!(c.request_replay().is_err());
    c.on_msg(HostMsg::Welcome {
        session: 0,
        side: 0,
        tick_rate: 20,
        colors: vec![],
        roster: vec![],
    });
    for (offset, total) in [(1, 2), (0, 2), (0, u32::MAX), (0, 1)] {
        c.request_replay().unwrap();
        let ClientMsg::ReplayRequest { id } = c.drain_outbox()[0] else {
            panic!()
        };
        c.on_msg(HostMsg::ReplayChunk {
            id,
            offset,
            total,
            hash: 0,
            bytes: vec![1],
        });
        assert!(c.take_replay_result().unwrap().is_err());
    }
    c.request_replay().unwrap();
    c.poll_paced(16_000, 0);
    assert!(c.take_replay_result().unwrap().is_err());
    c.request_replay().unwrap();
    c.on_disconnected();
    assert!(c.take_replay_result().unwrap().is_err());
}

#[test]
fn slow_frames_and_a_burst_recover_without_losing_batches() {
    let replay = sim::scenario::battle(1, 3000, 401);
    let mut host = HostSession::new_with_start_map(
        replay.world(),
        replay.commands,
        HostConfig {
            seed: replay.seed,
            ..Default::default()
        },
        replay.map,
    );
    let mut client = ClientSession::new("guest", Some(0));
    host.on_connect(1);
    client.on_connected();
    for msg in client.drain_outbox() {
        host.on_msg(1, msg);
    }
    for (_, msg) in host.drain_outbox() {
        client.on_msg(msg);
    }
    client.poll(0);
    let mut peak = 0;
    for frame in 1..=600 {
        for _ in 0..if frame % 5 == 0 { 2 } else { 3 } {
            host.advance(host.world().tick * STEP_MS);
        }
        for (_, msg) in host.drain_outbox() {
            client.on_msg(msg);
        }
        peak = peak.max(client.lag_ticks());
        client.poll_paced(frame * 100, 2);
    }
    assert_eq!(host.world().tick, 1680);
    assert!(peak <= 130);
    client.poll_paced(60_100, 130);
    assert_eq!(
        state_hash(host.world()),
        state_hash(client.world().unwrap())
    );
    for _ in 0..600 {
        host.advance(host.world().tick * STEP_MS);
        for (_, msg) in host.drain_outbox() {
            client.on_msg(msg);
            assert!(client.lag_ticks() <= 512);
        }
    }
    assert_eq!(client.state(), ClientState::Loading);
    let mut resyncs = 0;
    for msg in client.drain_outbox() {
        if matches!(msg, ClientMsg::Resync) {
            resyncs += 1;
            host.on_msg(1, msg);
        }
    }
    assert_eq!(resyncs, 1);
    for (_, msg) in host.drain_outbox() {
        client.on_msg(msg);
    }
    client.poll(60_200);
    assert_eq!(client.state(), ClientState::Live);
    assert_eq!(
        state_hash(host.world()),
        state_hash(client.world().unwrap())
    );
}
