use super::*;
use client::logic::{anim::resolve_cycles, pick::Ray, select};
use net::{ClientSession, HostMsg, HostSession};
use sim::{snapshot::state_hash, Command, Map};
use std::time::{Duration, Instant};

mod udp;

struct Match {
    app: App,
    session: ClientSession,
    host: HostSession,
    peer: net::PeerId,
    pending: Vec<HostMsg>,
    scout: sim::UnitId,
}

impl Match {
    fn new(side: u8, rate: u32) -> Self {
        let mut classes = sim::scenario::m1_classes();
        classes[0].usage = sim::class::USAGE_PEASANT;
        classes[0].weapon = None;
        classes[0].speed = sim::Fx::from_num(8);
        let mut world = sim::World::new(17, Map::open(256, 32), classes);
        let scout = world.spawn(side, 0, Map::tile_center(4, 12));
        world.spawn(1 - side, 0, Map::tile_center(230, 28));
        world.start_match(&[0, 1]);
        let mut m = Self::with_world(world, scout, side, rate);
        m.net().send_commands(vec![Command::Move {
            units: vec![scout],
            goal: Map::tile_center(220, 12),
            attack: false,
            dir: sim::V2::new(sim::Fx::ONE, sim::Fx::ZERO),
        }]);
        m.transfer();
        assert_eq!(m.host.replay().commands.len(), 0);
        m
    }

    fn connect(host: &mut HostSession, side: u8) -> ClientSession {
        let mut session = ClientSession::new("test", Some(side));
        host.on_connect(1);
        session.on_connected();
        for msg in session.drain_outbox() {
            host.on_msg(1, msg);
        }
        session
    }

    fn with_world(world: sim::World, scout: sim::UnitId, side: u8, rate: u32) -> Self {
        let mut host = HostSession::new(world, vec![], default());
        host.enable_lan_migration(rate, 0);
        Self::with_host(host, scout, side, rate)
    }

    fn with_host(mut host: HostSession, scout: sim::UnitId, side: u8, rate: u32) -> Self {
        let mut session = Self::connect(&mut host, side);
        host.advance(0);
        for (_, msg) in host.drain_outbox() {
            session.on_msg(msg);
        }
        session.poll(0);
        assert_eq!(session.state(), ClientState::Live);
        assert_eq!(session.tick_rate(), rate);
        let sim = simthread::Shared::new();
        sim.test_publish(&mut session, true);
        let mut game = Game::new();
        let cycles =
            [("idle", 0, 9), ("walk", 10, 109), ("attack0", 110, 124)].map(|(name, start, end)| {
                importer::AnimCycle {
                    name: name.into(),
                    start,
                    end,
                    kind: "morph".into(),
                }
            });
        for class in 0..host.world().classes.len() {
            game.anim
                .install_class(class as u16, resolve_cycles("test", &cycles, 125, 30).0);
        }
        let mut app = App::new();
        app.insert_resource(Time::<()>::default())
            .init_resource::<crate::perfprobe::FrameProbe>()
            .insert_resource(crate::GameDirRes(None))
            .insert_resource(game)
            .insert_resource(NetRes {
                name: "test".into(),
                sim,
                join: None,
                world: None,
                mirror: default(),
            })
            .add_systems(Update, pump);
        app.update();
        Self {
            app,
            session,
            host,
            peer: 1,
            pending: vec![],
            scout,
        }
    }

    fn net(&self) -> &NetRes {
        self.app.world().resource()
    }

    fn game(&self) -> &Game {
        self.app.world().resource()
    }

    fn transfer(&mut self) {
        let commands = self.net().sim.take_test_commands();
        self.session.send_commands(commands);
        for msg in self.session.drain_outbox() {
            self.host.on_msg(self.peer, msg);
        }
    }

    fn frame(&mut self, dt: Duration, head: u64, deliver: bool) -> u128 {
        self.publish(head, deliver);
        self.draw(dt)
    }

    fn advance_host(&mut self, head: u64, deliver: bool) {
        self.host.advance(head * 50);
        self.pending
            .extend(self.host.drain_outbox().into_iter().map(|(_, msg)| msg));
        if deliver {
            for msg in self.pending.drain(..) {
                self.session.on_msg(msg);
            }
        }
    }

    fn publish(&mut self, head: u64, deliver: bool) {
        self.advance_host(head, deliver);
        let sim = self.net().sim.clone();
        let before = self.session.world().unwrap().tick;
        sim.test_publish(&mut self.session, false);
        assert!(self.session.world().unwrap().tick - before <= 4);
        self.transfer();
    }

    fn draw(&mut self, dt: Duration) -> u128 {
        self.app.world_mut().resource_mut::<Time>().advance_by(dt);
        let start = Instant::now();
        self.app.update();
        start.elapsed().as_micros()
    }
}

#[test]
fn pacing_solo_group_motion() {
    use crate::hostctl::HostMode;

    let mut smooth = true;
    for variable in [false, true] {
        for delay in [1, 2] {
            let mut classes = sim::scenario::m1_classes();
            classes[0].usage = sim::class::USAGE_PEASANT;
            classes[0].weapon = None;
            classes[0].speed = sim::Fx::from_num(8);
            let mut world = sim::World::new(17, Map::open(256, 64), classes);
            let group: Vec<_> = (0..8)
                .map(|i| world.spawn(0, 0, Map::tile_center(4, 4 + 6 * i)))
                .collect();
            world.spawn(1, 0, Map::tile_center(230, 60));
            world.start_match(&[0, 1]);
            let mut m = Match::with_world(world, group[0], 0, 28);
            crate::hostctl::tests::install(&mut m.app, HostMode::Solo);
            m.net().sim.clone().test_publish(&mut m.session, true);
            m.draw(Duration::ZERO);
            m.net().send_commands(
                group
                    .iter()
                    .enumerate()
                    .map(|(i, &id)| Command::Move {
                        units: vec![id],
                        goal: Map::tile_center(220, 4 + 6 * i as i32),
                        attack: false,
                        dir: sim::V2::new(sim::Fx::ONE, sim::Fx::ZERO),
                    })
                    .collect(),
            );
            m.transfer();

            let mut elapsed = Duration::ZERO;
            let mut previous_head = 0;
            let mut defer = false;
            let mut last = 0.0;
            let mut distance = 0.0;
            let mut expected = 0.0;
            let mut min_step = f64::INFINITY;
            let mut max_step = 0.0_f64;
            let mut max_lag = 0.0_f64;
            let mut costs = Vec::new();
            for frame in 1..=720 {
                let dt = if variable {
                    let ms = if frame == 1 {
                        1
                    } else {
                        [12, 15, 17, 14, 16, 17][(frame - 2) % 6]
                    };
                    Duration::from_millis(ms)
                } else {
                    Duration::from_secs_f64(frame as f64 / 60.0) - elapsed
                };
                elapsed += dt;
                let ticks = elapsed.as_secs_f64() * 28.0;
                let head = ticks as u64;
                if defer {
                    // Бюджет уже выдан, поток отдаст снимок ещё через кадр.
                    m.advance_host(head, true);
                } else {
                    m.publish(head, true);
                }
                defer = delay == 2 && head > previous_head;
                previous_head = head;
                let cost = m.draw(dt);
                let game = m.game();
                assert!(!game.pacer.network_active());
                assert_eq!(game.state, ClientState::Live);
                let shown = game.craters.display_tick();
                assert_eq!(
                    shown + game.tickbuf.len() as u64,
                    m.session.world().unwrap().tick
                );
                for (index, tick) in game.tickbuf.iter().enumerate() {
                    assert_eq!(tick.tick, shown + index as u64 + 1);
                }
                let center = group
                    .iter()
                    .map(|id| f64::from(game.interp.pos(id.index as usize, game.alpha).unwrap().0))
                    .sum::<f64>()
                    / group.len() as f64;
                if frame > 60 {
                    let step = center - last;
                    let target = dt.as_secs_f64() * 28.0 * 0.4;
                    min_step = min_step.min(step / target);
                    max_step = max_step.max(step / target);
                    distance += step;
                    expected += target;
                    max_lag = max_lag.max(ticks + 2.0 - shown as f64 - f64::from(game.alpha));
                    costs.push(cost);
                }
                last = center;
            }
            costs.sort_unstable();
            let speed = distance / expected;
            println!(
                "Solo variable={variable} delay={delay} step={min_step:.4}..{max_step:.4} \
                 speed={speed:.5} lag={max_lag:.4} ticks pump median/p95 us={}/{}",
                costs[costs.len() / 2],
                costs[costs.len() * 95 / 100]
            );
            smooth &= min_step > 0.99 && max_step < 1.01;
            assert!((speed - 1.0).abs() < 0.001);
            assert!(max_lag <= 2.001);
            for _ in 0..12 {
                m.frame(Duration::from_millis(17), previous_head, true);
            }
            assert_eq!(m.game().craters.display_tick(), m.host.world().tick);
            assert_eq!(m.game().alpha, 1.0);
            assert_eq!(
                state_hash(m.host.world()),
                state_hash(m.session.world().unwrap())
            );
        }
    }
    assert!(smooth, "рывки центра группы в Solo");
}

#[test]
fn pacing_command_response() {
    for side in [0, 1] {
        for rate in [14, 20, 28] {
            let mut m = Match::new(side, rate);
            let mut first_move = None;
            let mut first_stop = None;
            let mut last = m.game().units[0].x;
            for frame in 1..=180 {
                if frame == 121 {
                    m.net().send_commands(vec![Command::Stop {
                        units: vec![m.scout],
                    }]);
                    m.transfer();
                }
                let now = Duration::from_secs_f64(frame as f64 / 60.0);
                let dt = now - Duration::from_secs_f64((frame - 1) as f64 / 60.0);
                m.frame(dt, frame * u64::from(rate) / 60, true);
                let x = m.game().interp.pos(0, m.game().alpha).unwrap().0;
                if x > last {
                    first_move.get_or_insert(frame);
                } else if frame > 120 {
                    first_stop.get_or_insert(frame - 120);
                }
                last = x;
            }
            let first_move = first_move.unwrap();
            let first_stop = first_stop.unwrap();
            println!("{rate}/60 side={side} move={first_move} stop={first_stop} frames");
            assert!(first_move <= 6 && first_stop <= 9);
            if rate == 28 {
                assert!(first_move <= 4 && first_stop <= 6);
            }
            assert_eq!(m.host.replay().commands.len(), 2);
            for _ in 0..8 {
                m.frame(Duration::from_millis(17), 3 * u64::from(rate), true);
            }
            assert_eq!(
                state_hash(m.host.world()),
                state_hash(m.session.world().unwrap())
            );
        }
    }
}

#[test]
fn pacing_stop_during_first_gap() {
    for side in [0, 1] {
        for rate in [14, 20, 28] {
            let mut m = Match::new(side, rate);
            let stop = Command::Stop {
                units: vec![m.scout],
            };
            let mut assigned = 0;
            let mut applied = None;
            let mut visible = None;
            let mut stopped = None;
            for frame in 1..=240 {
                let now = Duration::from_secs_f64(frame as f64 / 60.0);
                let dt = now - Duration::from_secs_f64((frame - 1) as f64 / 60.0);
                if frame == 124 {
                    assert!(!m.pending.is_empty());
                    assigned = m.host.world().tick;
                    m.net().send_commands(vec![stop.clone()]);
                    m.transfer();
                }
                m.frame(
                    dt,
                    frame * u64::from(rate) / 60,
                    !(120..129).contains(&frame),
                );
                if frame < 124 {
                    continue;
                }
                if m.host.world().tick > assigned && stopped.is_none() {
                    assert!(frame < 129);
                    assert_eq!(m.host.replay().commands[1], (assigned, stop.clone()));
                    let unit = m.host.world().unit(m.scout).unwrap();
                    assert!(matches!(unit.order, sim::Order::Idle));
                    stopped = Some(unit.pos);
                }
                let world = m.session.world().unwrap();
                if world.tick > assigned {
                    applied.get_or_insert(frame - 124 + 1);
                    let unit = world.unit(m.scout).unwrap();
                    assert!(matches!(unit.order, sim::Order::Idle));
                    assert_eq!(unit.pos, stopped.unwrap());
                }
                let game = m.game();
                if game.craters.display_tick() > assigned {
                    let x = game.interp.pos(0, game.alpha).unwrap().0;
                    if (x - stopped.unwrap().x.to_num::<f32>()).abs() < 0.0001 {
                        visible.get_or_insert(frame - 124 + 1);
                    }
                }
            }
            for _ in 0..60 {
                m.frame(Duration::from_millis(17), 4 * u64::from(rate), true);
            }
            let replay = m.host.replay();
            assert_eq!(replay.commands.len(), 2);
            assert!(matches!(replay.commands[0].1, Command::Move { .. }));
            assert_eq!(replay.commands[1], (assigned, stop));
            let hash = state_hash(m.host.world());
            assert_eq!(state_hash(m.session.world().unwrap()), hash);
            assert_eq!(m.game().craters.display_tick(), m.host.world().tick);
            assert!(m.game().tickbuf.is_empty());
            let (applied, visible) = (applied.unwrap(), visible.unwrap());
            assert!(applied >= 6 && visible >= applied);
            println!("gap stop {rate}/60 side={side} tick={assigned} applied={applied} visible={visible} frames hash={hash:016x}");
        }
    }
}

#[test]
fn pacing_reset_disconnect_pause_and_first_resync() {
    let mut m = Match::new(0, 28);
    for frame in 1..=60 {
        m.frame(Duration::from_millis(17), frame * 28 / 60, true);
    }
    let before = (
        m.game().world_time,
        m.game().alpha,
        m.game().craters.display_tick(),
    );
    for _ in 0..5 {
        m.draw(Duration::ZERO);
    }
    assert_eq!(
        before,
        (
            m.game().world_time,
            m.game().alpha,
            m.game().craters.display_tick()
        )
    );
    let sim = m.net().sim.clone();
    m.session.on_disconnected();
    sim.test_frame(&mut m.session);
    m.draw(Duration::from_secs(1));
    assert!(!m.game().pacer.network_active());
    assert!(m.game().tickbuf.is_empty());
    assert_eq!(before.0, m.game().world_time);
    assert_eq!(before.1, m.game().alpha);
    let mut restarted = Match::new(0, 14);
    sim.test_publish(&mut restarted.session, true);
    m.draw(Duration::from_millis(17));
    assert_eq!(m.net().mirror.tick_rate, 14);
    assert!(m.game().pacer.network_active());
    assert_eq!(m.game().interp.prev, m.game().interp.curr);
    assert_eq!(m.game().alpha, 1.0);
    assert_eq!(m.game().craters.display_tick(), restarted.host.world().tick);
}

#[test]
fn pacing_resync_and_host_replacement_drop_buffered_snapshots() {
    for side in [0, 1] {
        for replace_host in [false, true] {
            let mut m = Match::new(side, 28);
            let dt = Duration::from_secs_f64(1.0 / 14.0);
            for frame in 1..=14 {
                m.frame(dt, frame * 2 - 1, true);
            }
            let head = m.host.world().tick;
            let hash = state_hash(m.host.world());
            let before = m.game().world_time;
            let buffered = m.game().tickbuf.len();
            let alpha = m.game().alpha;
            assert!(buffered > 0 && alpha > 0.0 && alpha < 1.0);
            if replace_host {
                // Другая сессия с тем же журналом. Проверяем смену источника
                // снимков в pump, без сокетов и выбора преемника.
                let mut next = Match::new(side, 28);
                for tick in 1..head {
                    next.host.advance(tick * 50);
                }
                assert_eq!(state_hash(next.host.world()), hash);
                next.host.on_disconnect(1);
                next.host.drain_outbox();
                m.host = next.host;
                m.host.set_session_id(2);
                m.session.on_disconnected();
                m.session = Match::connect(&mut m.host, side);
            } else {
                m.host.on_msg(1, net::ClientMsg::Resync);
            }
            let mut welcome = None;
            for (_, msg) in m.host.drain_outbox() {
                if let HostMsg::Welcome { session, .. } = &msg {
                    welcome = Some(*session);
                }
                m.session.on_msg(msg);
            }
            assert_eq!(welcome, replace_host.then_some(2));
            m.session.poll(0);
            assert_eq!(m.session.state(), ClientState::Live);
            assert_eq!(m.session.side(), Some(side));
            assert_eq!(state_hash(m.session.world().unwrap()), hash);
            m.net().sim.clone().test_publish(&mut m.session, true);
            m.draw(dt);
            let game = m.game();
            assert_eq!(game.world_time, before);
            assert_eq!(game.craters.display_tick(), head);
            assert_eq!(game.alpha, 1.0);
            assert_eq!(game.interp.prev, game.interp.curr);
            assert!(game.tickbuf.is_empty() && game.cues.is_empty());
            assert_eq!(m.net().mirror.tick_rate, 28);
            m.net().send_commands(vec![Command::Demolish {
                owner: side,
                units: vec![m.scout],
                buildings: vec![],
            }]);
            m.transfer();
            let mut deaths = 0;
            for frame in 1..=14 {
                m.frame(dt, head + frame * 2 - 1, true);
                deaths += m
                    .game()
                    .cues
                    .iter()
                    .filter(|c| c.cue == logic::soundgrid::Cue::DeathInf)
                    .count();
            }
            assert_eq!(deaths, 1);
            assert_eq!(m.host.world().tick, head + 28);
            assert_eq!(m.host.replay().commands.len(), 2);
            for _ in 0..6 {
                m.frame(dt, head + 27, true);
                assert!(m.game().cues.is_empty());
            }
            assert_eq!(m.game().craters.display_tick(), head + 28);
            assert_eq!(
                state_hash(m.session.world().unwrap()),
                state_hash(m.host.world())
            );
            println!("side={side} replace_host={replace_host} buffered={buffered} alpha={alpha:.3} snapshot={head} deaths={deaths}");
        }
    }
}

/// Подтверждаем локальный слот через тот же loopback, что и в LAN.
/// После регистрации доставляем сообщения в памяти с контролируемым временем.
fn register_local(host: &mut HostSession) -> net::PeerId {
    use net::{udp::LocalHostLink, Transport, TransportEvent};
    let mut server = net::UdpServerTransport::bind(0, false).unwrap();
    let link = LocalHostLink::default();
    let mut local =
        net::UdpClientTransport::connect_with_host(server.local_addr(), Some(&link)).unwrap();
    let start = Instant::now();
    loop {
        local.poll();
        local.flush();
        for event in server.poll() {
            if let TransportEvent::Connected(peer) = event {
                link.on_connect(host, &server, peer);
                return peer;
            }
        }
        server.flush();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn pacing_rejoin_and_transfer_journal() {
    for successor in [false, true] {
        check_rejoin_and_transfer(successor, 60, false);
    }
}

#[test]
fn pacing_motion_after_rejoin_and_transfer() {
    for successor in [false, true] {
        for fps in [20, 60, 120] {
            check_rejoin_and_transfer(successor, fps, true);
        }
    }
}

fn check_rejoin_and_transfer(successor: bool, fps: u64, motion: bool) {
    for rate in [14, 20, 28] {
        let mut replay = sim::scenario::battle(1, 900, 83);
        if motion {
            replay.map = Map::open(256, 32);
            replay.classes[0].usage = sim::class::USAGE_PEASANT;
            replay.classes[0].speed = sim::Fx::from_num(8);
            replay.classes[0].weapon = None;
            replay.commands.truncate(2);
            for index in 0..2 {
                replay.commands.push((
                    1,
                    Command::Move {
                        units: vec![sim::UnitId {
                            index,
                            generation: 0,
                        }],
                        goal: Map::tile_center(230, 8),
                        attack: false,
                        dir: sim::V2::new(sim::Fx::ONE, sim::Fx::ZERO),
                    },
                ));
            }
        }
        let mut host = HostSession::new_with_start_map(
            replay.world(),
            replay.commands,
            net::HostConfig {
                seed: replay.seed,
                ..default()
            },
            replay.map,
        );
        host.enable_lan_migration(rate, 900);
        host.set_session_id(1);
        host.on_connect(2);
        host.on_msg(
            2,
            net::ClientMsg::Hello {
                session: None,
                proto: net::PROTO_VERSION,
                replay_version: sim::replay::REPLAY_VERSION,
                name: "owner".into(),
                side_hint: Some(0),
            },
        );
        host.drain_outbox();
        let mut m = Match::with_host(
            host,
            sim::UnitId {
                index: 1,
                generation: 0,
            },
            1,
            rate,
        );
        let dt = Duration::from_secs_f64(1.0 / 60.0);
        for frame in 1..=120 {
            m.frame(dt, frame * u64::from(rate) / 60, true);
        }
        for promote in [false, true] {
            let before = m.game().world_time;
            let old_head = m.host.world().tick;
            m.host.on_disconnect(1);
            m.session.on_disconnected();
            let sim = m.net().sim.clone();
            sim.test_frame(&mut m.session);
            m.draw(dt);
            assert!(!m.game().pacer.network_active());
            assert!(m.game().tickbuf.is_empty());
            assert_eq!(m.game().world_time, before);
            if promote {
                let recovery = m.session.prepare_migration().unwrap();
                assert_eq!(recovery.tick(), old_head);
                let restored = recovery.into_host();
                assert_eq!(restored.replay().commands, m.host.replay().commands);
                assert_eq!(state_hash(restored.world()), state_hash(m.host.world()));
                m.host = restored;
                m.host.set_session_id(2);
                if successor {
                    m.peer = register_local(&mut m.host);
                    m.session = ClientSession::new("test", None);
                } else {
                    m.session = ClientSession::new("owner", Some(0));
                    m.host.on_connect(1);
                }
                m.session.on_connected();
                m.transfer();
            } else {
                for tick in old_head..old_head + 10 {
                    m.host.advance(tick * 50);
                    m.host.drain_outbox();
                }
                m.host.on_connect(1);
                m.session.on_connected();
                m.transfer();
            }
            for (_, msg) in m.host.drain_outbox() {
                m.session.on_msg(msg);
            }
            m.session.poll(0);
            assert_eq!(m.session.state(), ClientState::Live);
            assert_eq!(m.session.side(), Some(u8::from(!promote || successor)));
            sim.test_publish(&mut m.session, true);
            m.draw(dt);
            let head = m.host.world().tick;
            assert_eq!(m.game().world_time, before);
            assert_eq!(m.game().craters.display_tick(), head);
            assert_eq!(m.game().alpha, 1.0);
            assert_eq!(
                state_hash(m.host.world()),
                state_hash(m.session.world().unwrap())
            );
            let mut first = None;
            let mut longest = 0;
            let mut gap = 0;
            let mut max_step = 0.0_f32;
            let start = if promote { 0 } else { head - 1 };
            let dt = Duration::from_secs_f64(1.0 / fps as f64);
            let slot = m.session.side().unwrap() as usize;
            let mut last = m.game().units[slot].x;
            let mut min_speed = f32::INFINITY;
            let mut max_speed = 0.0_f32;
            let mut max_change = 0.0_f32;
            let mut previous_speed: Option<f32> = None;
            let mut peak_queue = 0;
            for frame in 1..=2 * fps {
                let tick = frame * u64::from(rate) / fps;
                let previous = m.game().world_time;
                let hold = motion && frame >= fps && frame * 1000 < 1150 * fps;
                m.frame(dt, start + tick, !hold);
                if motion {
                    let game = m.game();
                    let x = game.units[slot].x;
                    assert_eq!(game.interp.pos(slot, game.alpha).unwrap().0, x);
                    let speed = (x - last) / (0.4 * rate as f32 / fps as f32);
                    last = x;
                    if frame > fps / 2 {
                        min_speed = min_speed.min(speed);
                        max_speed = max_speed.max(speed);
                        if let Some(prev) = previous_speed {
                            max_change = max_change.max((speed - prev).abs());
                        }
                        previous_speed = Some(speed);
                    }
                    peak_queue = peak_queue.max(game.tickbuf.len());
                }
                let step = (m.game().world_time - previous).as_secs_f32() * 20.0;
                max_step = max_step.max(step);
                if step > 0.0 {
                    first.get_or_insert(frame);
                    gap = 0;
                } else {
                    assert!(first.is_none());
                    gap += 1;
                    longest = longest.max(gap);
                }
            }
            let first = first.unwrap();
            // Первый вызов advance задаёт эпоху восстановленного хоста.
            // Помимо батча нужен полный бюджет. Например, шесть кадров
            // по 8 333 333 нс при 20 TPS ещё не дают 50 мс.
            let first_batch = fps.div_ceil(u64::from(rate)) + u64::from(promote);
            let frame = dt * rate / sim::TICK_RATE;
            let first_budget = Duration::from_millis(50)
                .as_nanos()
                .div_ceil(frame.as_nanos());
            let deadline = first_batch.max(first_budget as u64) + 1;
            assert!(
                first <= deadline,
                "{rate}/{fps} promote={promote} first={first}"
            );
            assert!(longest < first && max_step <= 1.2 * rate as f32 / fps as f32);
            if motion {
                println!("motion {rate}/{fps} promote={promote} successor={successor} speed={min_speed:.3}..{max_speed:.3} change={max_change:.3} q={peak_queue}");
                assert!(min_speed >= 0.5 && max_speed <= 1.2 && max_change <= 0.25);
                assert!(peak_queue <= logic::pacing::NETWORK_BUFFER);
            }
            for _ in 0..fps {
                m.frame(dt, start + 2 * u64::from(rate), true);
            }
            assert!(m.game().tickbuf.is_empty());
            assert_eq!(
                state_hash(m.host.world()),
                state_hash(m.session.world().unwrap())
            );
            println!(
                "rate={rate} promote={promote} successor={successor} {old_head}→{head} first={first} longest={longest} frames step={max_step:.3} hash={:016x}",
                state_hash(m.host.world())
            );
        }
    }
}

#[test]
fn pacing_pick_tracks_class_box_at_shown_position() {
    let mut m = Match::new(0, 28);
    let bounds = logic::pick::HitBox {
        min: (-0.35, 0.1, -0.35),
        max: (0.35, 0.6, 0.35),
    };
    m.app.world_mut().resource_mut::<Game>().pick_boxes[0] = bounds;
    for frame in 1..=60 {
        m.frame(Duration::from_millis(17), frame * 28 / 60, true);
    }
    let game = m.game();
    let pos = game.interp.pos(0, game.alpha).unwrap();
    assert_eq!(game.units[0].pick_box, bounds);
    assert!(
        m.net()
            .world()
            .unwrap()
            .unit(m.scout)
            .unwrap()
            .pos
            .x
            .to_num::<f32>()
            > pos.0 + 0.1
    );
    let edge = Ray::vertical((pos.0 - 0.30, pos.1));
    assert_eq!(select::click_pick_own(&game.units, 0, edge), Some(m.scout));
    let outside = Ray::vertical((pos.0 - 0.36, pos.1));
    assert_eq!(select::click_pick_own(&game.units, 0, outside), None);
}

#[test]
fn pacing_manual_pause_and_menu_follow_host_mode() {
    use crate::hostctl::{HostGuard, HostMode};
    use std::sync::atomic::Ordering;

    for mode in [HostMode::Solo, HostMode::Multiplayer] {
        let mut m = Match::new(0, 20);
        let paused = crate::hostctl::tests::install(&mut m.app, mode);
        m.net().sim.clone().test_publish(&mut m.session, true);
        m.app
            .init_resource::<crate::pause::PauseRes>()
            .init_resource::<crate::hud::BannerRes>()
            .init_resource::<crate::stats_flow::StatsFlow>()
            .add_systems(PreUpdate, crate::pause::sim_pause);
        for frame in 1..=60 {
            m.frame(Duration::from_millis(17), frame / 3, true);
        }
        let solo = mode == HostMode::Solo;
        assert_eq!(m.game().pacer.network_active(), !solo);
        let before = (
            m.game().world_time,
            m.game().alpha,
            m.game().craters.display_tick(),
        );
        m.app
            .world_mut()
            .resource_mut::<HostGuard>()
            .0
            .toggle_manual_pause();
        m.frame(Duration::from_millis(300), 20, true);
        assert_eq!(paused.load(Ordering::Relaxed), solo);
        let settled = (
            m.game().world_time,
            m.game().alpha,
            m.game().craters.display_tick(),
        );
        if solo {
            // Снимок уже заказан. На паузе он остаётся в резерве,
            // положение на шкале показа сохраняется.
            assert_eq!(settled, before);
            assert_eq!(m.game().tickbuf.len(), 1);
            assert_eq!(m.game().tickbuf[0].tick, settled.2 + 1);
        }
        m.app
            .world_mut()
            .resource_mut::<crate::pause::PauseRes>()
            .open = true;
        m.app
            .world_mut()
            .resource_mut::<HostGuard>()
            .0
            .toggle_manual_pause();
        m.frame(Duration::from_millis(300), if solo { 20 } else { 26 }, true);
        assert_eq!(paused.load(Ordering::Relaxed), solo);
        if solo {
            assert_eq!(
                settled,
                (
                    m.game().world_time,
                    m.game().alpha,
                    m.game().craters.display_tick()
                )
            );
        } else {
            assert!(m.game().world_time > before.0);
        }
        m.app
            .world_mut()
            .resource_mut::<crate::pause::PauseRes>()
            .open = false;
        let resume_head = if solo { 20 } else { 26 };
        m.frame(Duration::from_millis(17), resume_head, true);
        assert!(!paused.load(Ordering::Relaxed));
        if solo {
            assert!(
                (m.game().world_time - before.0).abs_diff(Duration::from_millis(17))
                    < Duration::from_micros(1)
            );
        }
        for frame in 1..=60 {
            m.frame(Duration::from_millis(17), resume_head + frame / 3, true);
        }
        for _ in 0..30 {
            m.frame(Duration::from_millis(17), resume_head + 20, true);
        }
        assert_eq!(m.game().craters.display_tick(), m.host.world().tick);
        assert_eq!(
            state_hash(m.session.world().unwrap()),
            state_hash(m.host.world())
        );
    }
}

#[test]
fn pacing_long_frame_has_no_time_debt() {
    let mut m = Match::new(1, 28);
    for frame in 1..=60 {
        m.frame(Duration::from_millis(17), frame * 28 / 60, true);
    }
    let before = m.game().world_time;
    m.frame(Duration::from_millis(300), 34, true);
    assert!(m.game().world_time - before <= Duration::from_millis(118));
    for frame in 1..=120 {
        m.frame(Duration::from_millis(17), 34 + frame * 28 / 60, true);
    }
    for _ in 0..60 {
        m.frame(Duration::from_millis(17), 90, true);
    }
    assert!(m.game().tickbuf.is_empty());
    assert_eq!(m.game().craters.display_tick(), m.host.world().tick);
    assert_eq!(m.game().alpha, 1.0);
    assert_eq!(
        m.app
            .world()
            .resource::<crate::perfprobe::FrameProbe>()
            .ticks as u64,
        m.host.world().tick - 1
    );
    assert_eq!(
        state_hash(m.session.world().unwrap()),
        state_hash(m.host.world())
    );
}

#[test]
fn pacing_long_frame_delivers_strike_and_impact_once() {
    use logic::soundgrid::Cue;
    use sim::scenario::{CLASS_ARCHER, CLASS_DRUMMER, CLASS_PIKEMAN};
    let mut world = sim::World::new(17, Map::open(64, 64), sim::scenario::m1_classes());
    world.set_resources(0, [1000; sim::NUM_RESOURCES]);
    let pike = world.spawn(0, CLASS_PIKEMAN, Map::tile_center(10, 10));
    let archer = world.spawn(0, CLASS_ARCHER, Map::tile_center(10, 30));
    world.spawn(1, CLASS_DRUMMER, Map::tile_center(11, 10));
    world.spawn(1, CLASS_DRUMMER, Map::tile_center(20, 30));
    world.start_match(&[0, 1]);
    let mut m = Match::with_world(world, pike, 0, 28);
    let mut shots = 0;
    let mut strikes = 0;
    let mut bursts = 0;
    let mut impacts = 0;
    let mut long_frames = 0;
    for frame in 1..=30 {
        let before = m.game().craters.display_tick();
        let previous = m.game().world_time;
        let long = matches!(frame, 9 | 22);
        // Перед длинным кадром приходит пачка. Два снимка за один
        // проход pump должны сохранить и события промежуточного тика.
        let head = match frame {
            1..=6 => frame,
            7..=20 => frame + 6,
            _ => frame + 12,
        };
        m.frame(
            Duration::from_millis(if long { 300 } else { 36 }),
            head,
            true,
        );
        let game = m.game();
        let shown = game.craters.display_tick();
        let cues = &game.cues;
        let count = |cue| cues.iter().filter(|c| c.cue == cue).count();
        let hits = count(Cue::Pike);
        let arrows = count(Cue::Arrow);
        let landed = count(Cue::ArrowImpact);
        let effects = game.projs.bursts.iter().filter(|b| b.key >= bursts).count();
        if long {
            assert!(game.world_time - previous <= Duration::from_millis(118));
            long_frames += usize::from(hits + landed > 0);
        }
        if hits + arrows + landed > 0 || long {
            println!("head={head} shown={before}..{shown} long={long} pike={hits} arrows={arrows} impacts={landed} effects={effects}");
        }
        if hits > 0 {
            assert_eq!(
                game.anim
                    .sample(pike.index as usize, CLASS_PIKEMAN)
                    .unwrap()
                    .start,
                110
            );
        }
        if arrows > 0 {
            assert_eq!(
                game.anim
                    .sample(archer.index as usize, CLASS_ARCHER)
                    .unwrap()
                    .start,
                110
            );
        }
        strikes += hits;
        shots += arrows;
        impacts += landed;
        bursts += effects as u64;
    }
    assert_eq!(
        (strikes, shots, impacts, bursts, long_frames),
        (2, 1, 1, 1, 2)
    );
    for _ in 0..30 {
        m.frame(Duration::from_millis(17), 42, true);
        strikes += m.game().cues.iter().filter(|c| c.cue == Cue::Pike).count();
        assert!(m.game().cues.iter().all(|c| c.cue == Cue::Pike));
    }
    assert_eq!(
        strikes,
        usize::from(m.host.world().unit(pike).unwrap().strike_seq)
    );
    assert_eq!(strikes, 3);
    assert_eq!(m.game().craters.display_tick(), m.host.world().tick);
    assert_eq!(
        state_hash(m.session.world().unwrap()),
        state_hash(m.host.world())
    );
}

#[test]
fn pacing_closing_without_new_tick_clears_walk() {
    let mut m = Match::new(0, 28);
    let dt = Duration::from_millis(17);
    for frame in 1..=60 {
        m.frame(dt, frame * 28 / 60, true);
    }
    for _ in 0..8 {
        m.frame(dt, 28, false);
    }
    let tick = m.host.world().tick;
    let hash = state_hash(m.host.world());
    let game = m.game();
    assert!(game.tickbuf.is_empty());
    assert_eq!(game.craters.display_tick(), tick);
    let confirmed = (game.interp.curr[0].x, game.interp.curr[0].y);
    assert!(game.units[0].x > confirmed.0);
    assert!(game.interp.curr[0].walking);
    let sim = m.net().sim.clone();
    sim.test_close(
        &mut m.session,
        HostMsg::Closing {
            tick,
            hash,
            replay: false,
        },
    );
    for dt in [Duration::ZERO, dt] {
        m.draw(dt);
        let game = m.game();
        assert!(m.net().closed());
        assert_eq!(game.alpha, 1.0);
        assert_eq!(game.interp.pos(0, game.alpha), Some(confirmed));
        assert_eq!((game.units[0].x, game.units[0].y), confirmed);
        assert_eq!(game.craters.display_tick(), tick);
        assert_eq!(state_hash(m.net().world().unwrap()), hash);
        assert!(game.cues.is_empty());
    }
}

#[test]
fn pacing_closing_delivers_all_ticks_and_death_once() {
    let mut m = Match::new(0, 20);
    for frame in 1..=60 {
        m.frame(Duration::from_millis(17), frame / 3, true);
    }
    let before = m.game().craters.display_tick();
    let shown = m
        .app
        .world()
        .resource::<crate::perfprobe::FrameProbe>()
        .ticks;
    m.host.on_msg(
        1,
        net::ClientMsg::Commands {
            cmds: vec![Command::Demolish {
                owner: 0,
                units: vec![m.scout],
                buildings: vec![],
            }],
        },
    );
    m.host.advance(23 * 50);
    for (_, msg) in m.host.drain_outbox() {
        m.session.on_msg(msg);
    }
    let sim = m.net().sim.clone();
    sim.test_close(
        &mut m.session,
        HostMsg::Closing {
            tick: m.host.world().tick,
            hash: state_hash(m.host.world()),
            replay: false,
        },
    );
    m.draw(Duration::ZERO);
    assert!(m.net().closed());
    assert_eq!(
        state_hash(m.session.world().unwrap()),
        state_hash(m.host.world())
    );
    assert_eq!(m.game().craters.display_tick(), m.host.world().tick);
    assert_eq!(m.game().alpha, 1.0);
    assert_eq!(
        m.app
            .world()
            .resource::<crate::perfprobe::FrameProbe>()
            .ticks
            - shown,
        (m.host.world().tick - before) as u32
    );
    assert!(m.game().tickbuf.is_empty());
    let cues = m.game().cues.len();
    assert_eq!(cues, 1);
    assert_eq!(m.game().cues[0].cue, logic::soundgrid::Cue::DeathInf);
    m.draw(Duration::from_millis(17));
    assert!(m.game().cues.is_empty());
    assert_eq!(m.game().alpha, 1.0);
    println!(
        "closing from {before} to {} with {cues} cues",
        m.host.world().tick
    );
}

#[test]
fn pacing_cost_of_steps_snapshots_and_hashes() {
    use std::hint::black_box;
    for count in [225, 1000] {
        let replay = sim::scenario::battle(count, 100, 1);
        let mut w = replay.world();
        let mut timings = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        let commands = replay
            .commands
            .iter()
            .take_while(|(t, _)| *t == 0)
            .map(|(_, cmd)| cmd.clone())
            .collect::<Vec<_>>();
        w.step(&commands);
        for _ in 0..32 {
            let start = Instant::now();
            w.step(&[]);
            timings[0].push(start.elapsed().as_micros());
            let start = Instant::now();
            black_box(simthread::snapshot(&w));
            timings[1].push(start.elapsed().as_micros());
            let start = Instant::now();
            black_box(w.view_clone());
            timings[2].push(start.elapsed().as_micros());
            let start = Instant::now();
            black_box(state_hash(&w));
            timings[3].push(start.elapsed().as_micros());
        }
        let median = timings.map(|mut v| {
            v.sort_unstable();
            v[16]
        });
        println!(
            "units={} median us step/snapshot/view_clone/hash {median:?}",
            count * 2
        );
    }
}

#[test]
fn pacing_active_battle_with_command_batches_and_hashes() {
    use logic::soundgrid::Cue;
    use sim::scenario::CLASS_ARCHER;
    for per_side in [225, 1000] {
        let mut world = sim::World::new(17, Map::open(96, 80), sim::scenario::m1_classes());
        let mut archers = Vec::new();
        for side in 0..=1 {
            world.set_resources(side, [100_000; sim::NUM_RESOURCES]);
            for i in 0..per_side {
                let pos = Map::tile_center(8 + i % 20 + i32::from(side) * 30, 8 + i / 20);
                let id = world.spawn(side, CLASS_ARCHER, pos);
                if side == 0 {
                    archers.push(id);
                }
            }
        }
        world.start_match(&[0, 1]);
        let mut m = Match::with_world(world, archers[0], 0, 28);
        let mut publish = Vec::new();
        let mut draw = Vec::new();
        let mut hashes = Vec::new();
        let mut batches = Vec::new();
        let mut shots = 0;
        let mut impacts = 0;
        let mut max_queue = 0;
        for frame in 1..=240 {
            let head = frame * 28 / 60;
            let before = m.session.world().unwrap().tick;
            let next = m.host.world().tick;
            let batch = head >= next && (next + 1).is_multiple_of(8);
            if batch {
                m.net().send_commands(
                    archers
                        .iter()
                        .map(|id| Command::StandGround {
                            units: vec![*id],
                            on: true,
                        })
                        .collect(),
                );
                m.transfer();
            }
            let start = Instant::now();
            m.publish(head, true);
            let cost = start.elapsed().as_micros();
            let after = m.session.world().unwrap().tick;
            if after != before {
                publish.push(cost);
                if after.is_multiple_of(net::HASH_PERIOD) {
                    hashes.push(cost);
                    assert_eq!(
                        state_hash(m.session.world().unwrap()),
                        state_hash(m.host.world())
                    );
                }
            }
            if batch {
                batches.push(cost);
            }
            draw.push(m.draw(Duration::from_secs_f64(1.0 / 60.0)));
            max_queue = max_queue.max(m.game().tickbuf.len());
            for event in &m.game().cues {
                match event.cue {
                    Cue::Arrow => shots += 1,
                    Cue::ArrowImpact => impacts += 1,
                    _ => (),
                }
            }
        }
        for _ in 0..10 {
            m.frame(Duration::from_millis(17), 112, true);
        }
        assert_eq!(m.game().craters.display_tick(), m.host.world().tick);
        assert_eq!(hashes.len(), 3);
        assert_eq!(batches.len(), 14);
        assert!(shots > 0 && impacts > 0);
        assert_eq!(
            state_hash(m.session.world().unwrap()),
            state_hash(m.host.world())
        );
        let stats = |mut samples: Vec<u128>| {
            samples.sort_unstable();
            [
                samples[samples.len() / 2],
                samples[samples.len() * 95 / 100],
            ]
        };
        println!("battle units={} shots={shots} impacts={impacts} max_queue={max_queue} us median/p95 publish={:?} batch={:?} hash={:?} pump={:?}",
            per_side * 2, stats(publish), stats(batches), stats(hashes), stats(draw));
    }
}

#[derive(Default)]
struct Sample {
    stops: usize,
    longest: f32,
    stop: f32,
    max_step: f32,
    max_change: f32,
    min_speed: f32,
    speed: f32,
    delay: Vec<f32>,
    max_queue: usize,
    end_queue: u64,
    peak_lag: f32,
    end_lag: f32,
    missed: usize,
    walk_error: f32,
    cost: Vec<u128>,
}

// При advance(0) уже исполнен тик 0. Исходная матрица отсчитывает
// новые тики от этого снимка, а сценарий низкого FPS задаёт полную голову.
fn run(side: u8, rate: u32, fps: u32, gap: u32, repeat: bool, start_tick: u32) -> Sample {
    let mut m = Match::new(side, rate);
    let mut sample = Sample {
        min_speed: f32::INFINITY,
        ..default()
    };
    let mut last = m.game().units[0].x;
    let mut phase = 0.0;
    let mut time = Duration::ZERO;
    for frame in 1..=fps * 12 {
        let now = Duration::from_secs_f64(f64::from(frame) / f64::from(fps));
        let dt = now - time;
        time = now;
        let ms = now.as_millis() as u32;
        let hold = ms >= 2000 && ms < if repeat { 8000 } else { 3000 } && ms % 1000 < gap;
        let head = u64::from(start_tick + frame * rate / fps);
        let cost = m.frame(dt, head - 1, !hold);
        let game = m.game();
        assert_eq!(m.host.world().tick, head);
        assert_eq!(m.session.state(), ClientState::Live);
        assert_eq!(m.net().mirror.tick_rate, rate);
        assert!(game.tickbuf.len() <= logic::pacing::NETWORK_BUFFER);
        let shown = game.craters.display_tick();
        assert_eq!(
            shown + game.tickbuf.len() as u64,
            m.session.world().unwrap().tick
        );
        for (index, tick) in game.tickbuf.iter().enumerate() {
            assert_eq!(tick.tick, shown + index as u64 + 1);
        }
        sample.end_queue = m.session.lag_ticks();
        sample.end_lag = (head - shown) as f32 + 1.0 - game.alpha;
        sample.peak_lag = sample.peak_lag.max(sample.end_lag);
        let pos = game.interp.pos(0, game.alpha).unwrap();
        let walk = game.anim.sample(0, 0).unwrap();
        let step = (pos.0 - last) / 0.4;
        assert!(step >= -0.0001);
        if ms >= 1000 {
            let speed = step / (dt.as_secs_f32() * rate as f32);
            sample.min_speed = sample.min_speed.min(speed);
            if step < 0.0001 {
                sample.stops += 1;
                sample.stop += dt.as_secs_f32() * 1000.0;
                sample.longest = sample.longest.max(sample.stop);
            } else {
                sample.stop = 0.0;
            }
            sample.max_step = sample.max_step.max(step);
            if !sample.delay.is_empty() {
                sample.max_change = sample.max_change.max((speed - sample.speed).abs());
            }
            sample.speed = speed;
            sample.delay.push(
                (m.net()
                    .world()
                    .unwrap()
                    .unit(m.scout)
                    .unwrap()
                    .pos
                    .x
                    .to_num::<f32>()
                    - pos.0)
                    / 0.4,
            );
            sample.max_queue = sample.max_queue.max(game.tickbuf.len());
            sample.missed += usize::from(
                select::click_target(&game.units, &[], side, Ray::vertical(pos))
                    != Some(select::ClickTarget::Unit(m.scout)),
            );
            assert_eq!(walk.start, 10);
            let frames = (walk.phase - phase).rem_euclid(100.0);
            sample.walk_error = sample.walk_error.max((frames - step * 1.5).abs());
            sample.cost.push(cost);
        }
        last = pos.0;
        phase = walk.phase;
    }
    let final_delay = sample.delay.last().copied().unwrap();
    for _ in 0..fps {
        m.frame(
            Duration::from_secs_f64(1.0 / f64::from(fps)),
            u64::from(start_tick + rate * 12 - 1),
            true,
        );
    }
    assert_eq!(
        state_hash(m.host.world()),
        state_hash(m.session.world().unwrap())
    );
    assert_eq!(m.session.lag_ticks(), 0);
    assert_eq!(m.host.replay().commands.len(), 1);
    assert!(
        final_delay < 2.1,
        "задержка после выравнивания {final_delay}"
    );
    assert!(m.game().tickbuf.is_empty());
    assert_eq!(m.game().craters.display_tick(), m.host.world().tick);
    assert_eq!(m.game().alpha, 1.0);
    sample.delay.sort_by(f32::total_cmp);
    sample.cost.sort_unstable();
    sample
}

#[test]
fn pacing_low_fps_recovers_during_live_delivery() {
    for (rate, fps) in [(20, 10), (28, 14), (28, 8), (28, 10), (28, 20)] {
        for side in [0, 1] {
            for (gap, repeat) in [(0, false), (150, false), (150, true)] {
                let s = run(side, rate, fps, gap, repeat, 0);
                println!(
                    "{rate}/{fps} side={side} gap={gap} repeat={repeat} Q={} L={:.2}/{:.2} buffer={} stops={} longest={:.1} step={:.2} cost={}/{}",
                    s.end_queue, s.peak_lag, s.end_lag, s.max_queue, s.stops, s.longest,
                    s.max_step, s.cost[s.cost.len() / 2], s.cost[s.cost.len() * 95 / 100]
                );
                if rate == 2 * fps {
                    assert!(s.end_queue <= 3 && s.end_lag <= 5.0);
                } else {
                    assert!(s.end_queue <= 4 && s.end_lag <= 6.0);
                }
                assert!(s.missed == 0 && s.walk_error < 0.005);
                assert_eq!(s.stops, 0);
            }
        }
    }
}

#[test]
fn pacing_changes_frame_rate_without_reversing_motion() {
    let mut m = Match::new(1, 28);
    let mut tick = 0;
    let mut last = m.game().units[0].x;
    for fps in [60, 14, 8, 60] {
        for frame in 1..=fps * 2 {
            let dt = Duration::from_secs_f64(1.0 / fps as f64);
            m.frame(dt, tick + frame * 28 / fps, true);
            let game = m.game();
            let x = game.interp.pos(0, game.alpha).unwrap().0;
            assert!(x >= last && (x - last) / 0.4 <= 4.001);
            if tick > 0 {
                assert!(x > last, "{fps} FPS frame {frame}");
            }
            assert!(game.tickbuf.len() <= logic::pacing::NETWORK_BUFFER);
            last = x;
        }
        tick += 56;
    }
    for _ in 0..60 {
        m.frame(Duration::from_millis(17), tick, true);
    }
    assert_eq!(m.game().craters.display_tick(), m.host.world().tick);
    assert_eq!(
        state_hash(m.session.world().unwrap()),
        state_hash(m.host.world())
    );
}

#[test]
fn pacing_matrix() {
    for rate in [14, 20, 28] {
        for fps in [20, 60, 120] {
            for side in [0, 1] {
                for (gap, repeat) in [
                    (0, false),
                    (130, false),
                    (150, false),
                    (130, true),
                    (150, true),
                ] {
                    let s = run(side, rate, fps, gap, repeat, 1);
                    assert_eq!(s.missed, 0);
                    assert!(s.walk_error < 0.005);
                    assert!(s.max_queue <= logic::pacing::NETWORK_BUFFER);
                    println!("{rate}/{fps} {side} {gap} stops={} longest={:.1} min_speed={:.2} step={:.2} change={:.2} lag={:.2}/{:.2} q={} miss={} walk={:.2} cost={}/{}",
                    s.stops, s.longest, s.min_speed, s.max_step, s.max_change, s.delay[s.delay.len()/2], s.delay.last().unwrap(), s.max_queue, s.missed, s.walk_error, s.cost[s.cost.len()/2], s.cost[s.cost.len()*95/100]);
                    assert!(s.max_step <= 1.2 * rate as f32 / fps as f32);
                    if gap == 0 {
                        assert_eq!(s.stops, 0);
                        assert!(s.max_change < 0.05);
                    } else {
                        assert_eq!(s.stops, 0);
                        assert!(s.min_speed >= 0.5 && s.max_change <= 0.25);
                    }
                }
            }
        }
    }
}

#[test]
fn pacing_hud_delivery() {
    let mut m = Match::new(1, 28);
    let mut index = 1;
    let mut last = 0;
    let mut previous = 0;
    let mut pos = m.game().units[0].x;
    let mut max = 0.0_f32;
    let mut stops = 0;
    let mut delay = Vec::new();
    let mut longest = 0;
    let mut stopped = 0;
    let mut speed = 0.0_f32;
    let mut change = 0.0_f32;
    let mut queue = 0;
    for frame in 1..=281 {
        let now = frame * 1_000_000 / 60;
        let dt = now - previous;
        previous = now;
        let mut head = last;
        while index < HUD.len() && HUD[index].0 <= now {
            head = HUD[index].1;
            index += 1;
        }
        m.host.advance(head * 50);
        for (_, msg) in m.host.drain_outbox() {
            m.session.on_msg(msg);
        }
        let sim = m.net().sim.clone();
        sim.test_ready(&mut m.session, (head - last) as u32);
        m.transfer();
        last = head;
        m.app
            .world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_micros(dt));
        m.app.update();
        let game = m.game();
        let new = game.interp.pos(0, game.alpha).unwrap().0;
        let step = (new - pos) / 0.4;
        assert!(step >= 0.0);
        pos = new;
        if now < 200_000 {
            continue;
        }
        let v = step * 1_000_000.0 / (dt as f32 * 28.0);
        if !delay.is_empty() {
            change = change.max((speed - v).abs());
        }
        speed = v;
        max = max.max(step);
        queue = queue.max(game.tickbuf.len());
        if step == 0.0 {
            stops += 1;
            stopped += dt;
            longest = longest.max(stopped);
        } else {
            stopped = 0;
        }
        delay.push(
            (m.net()
                .world()
                .unwrap()
                .unit(m.scout)
                .unwrap()
                .pos
                .x
                .to_num::<f32>()
                - pos)
                / 0.4,
        );
    }
    delay.sort_by(f32::total_cmp);
    println!("HUD stops={stops} longest={longest}us step={max:.2} change={change:.2} lag={:.2}/{:.2} q={queue}",delay[delay.len()/2],delay.last().unwrap());
    assert_eq!(index, HUD.len());
    assert!(max <= 0.56 && stops == 0);
    assert!(change <= 0.25);
    assert_eq!(
        state_hash(m.host.world()),
        state_hash(m.session.world().unwrap())
    );
}

// Время от начала в мкс и смещение тика относительно 9974.
const HUD: &[(u64, u64)] = &[
    (0, 0),
    (39504, 1),
    (72707, 2),
    (106181, 3),
    (139696, 4),
    (181115, 5),
    (214510, 5),
    (247885, 7),
    (297969, 8),
    (339552, 9),
    (373316, 9),
    (422997, 11),
    (456276, 11),
    (489731, 11),
    (522964, 11),
    (556186, 11),
    (589931, 13),
    (622966, 13),
    (664795, 15),
    (698009, 15),
    (731264, 17),
    (764349, 17),
    (806397, 19),
    (840942, 19),
    (889756, 21),
    (931225, 21),
    (964489, 23),
    (997946, 23),
    (1047912, 25),
    (1081260, 25),
    (1114724, 27),
    (1147901, 27),
    (1181175, 29),
    (1214516, 29),
    (1248098, 31),
    (1297982, 31),
    (1339509, 33),
    (1372958, 33),
    (1422900, 35),
    (1456546, 35),
    (1489513, 37),
    (1522647, 37),
    (1556280, 39),
    (1589625, 39),
    (1622954, 41),
    (1672926, 41),
    (1706344, 43),
    (1739554, 43),
    (1772893, 45),
    (1806270, 45),
    (1839692, 47),
    (1872963, 50),
    (1914863, 51),
    (1948128, 52),
    (1981331, 53),
    (2022673, 54),
    (2056388, 55),
    (2091026, 56),
    (2139724, 57),
    (2181158, 58),
    (2214559, 59),
    (2248091, 60),
    (2298159, 62),
    (2331582, 62),
    (2364833, 63),
    (2398234, 64),
    (2431464, 65),
    (2464667, 66),
    (2497896, 67),
    (2548104, 69),
    (2590141, 69),
    (2622835, 70),
    (2673047, 72),
    (2706270, 72),
    (2739633, 73),
    (2773025, 75),
    (2806486, 75),
    (2839836, 77),
    (2872974, 77),
    (2922964, 77),
    (2956281, 80),
    (2989646, 81),
    (3024012, 81),
    (3056252, 82),
    (3089466, 83),
    (3122918, 84),
    (3164658, 86),
    (3197883, 86),
    (3231240, 88),
    (3264700, 88),
    (3306563, 91),
    (3339629, 92),
    (3373014, 93),
    (3423043, 94),
    (3456369, 95),
    (3489742, 96),
    (3523234, 97),
    (3556444, 97),
    (3590758, 99),
    (3622924, 99),
    (3672900, 101),
    (3706512, 101),
    (3739519, 103),
    (3773060, 103),
    (3806403, 105),
    (3839697, 105),
    (3873137, 106),
    (3923012, 108),
    (3956210, 109),
    (3989653, 110),
    (4023006, 111),
    (4056231, 112),
    (4089558, 113),
    (4122975, 115),
    (4173734, 116),
    (4206184, 117),
    (4239641, 118),
    (4273327, 119),
    (4306274, 120),
    (4339719, 121),
    (4373226, 122),
    (4422992, 123),
    (4456259, 124),
    (4489595, 125),
    (4522932, 126),
    (4556411, 126),
    (4589804, 128),
    (4622873, 128),
    (4673185, 129),
];

#[test]
fn pacing_low_fps_keeps_execution_and_display_bounded() {
    for (rate, fps) in [
        (28, 10),
        (28, 8),
        (28, 20),
        (20, 10),
        (20, 60),
        (28, 60),
        (28, 120),
    ] {
        let mut m = Match::new(0, rate);
        let mut peak = 0;
        let mut peak_display = 0;
        let mut peak_steps = 0;
        let mut peak_buffer = 0;
        for frame in 1..=fps * 60 {
            let before = m.session.world().unwrap().tick;
            m.frame(
                Duration::from_secs_f64(1.0 / fps as f64),
                frame * rate as u64 / fps,
                true,
            );
            let current = m.session.world().unwrap().tick;
            peak_steps = peak_steps.max(current - before);
            peak = peak.max(m.session.lag_ticks());
            peak_display = peak_display.max(m.host.world().tick - m.game().craters.display_tick());
            peak_buffer = peak_buffer.max(m.game().tickbuf.len());
            assert_eq!(m.session.state(), ClientState::Live);
        }
        println!("{rate}/{fps} peak={peak} end={} display={peak_display} buffer={peak_buffer} steps={peak_steps}", m.session.lag_ticks());
        assert!(peak <= 8 && peak_display <= 12 && peak_buffer <= 8);
        assert!(peak_steps <= if fps >= 20 { 2 } else { 4 });
        for _ in 0..20 {
            m.frame(Duration::from_millis(50), 60 * rate as u64, true);
        }
        assert_eq!(
            state_hash(m.host.world()),
            state_hash(m.session.world().unwrap())
        );
        assert_eq!(m.game().craters.display_tick(), m.host.world().tick);
    }
}
