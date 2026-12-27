//! Реальный loopback, поток симуляции и насос App без окна.
//! Пауза задерживает только выдачу батчей гостю, входящие приказы идут сразу.
use super::*;
use net::{ClientMsg, Transport, TransportEvent, UdpServerTransport};
use std::sync::{atomic::Ordering, mpsc};

struct Lan {
    host: HostSession,
    socket: UdpServerTransport,
    local: Option<net::udp::LocalHostLink>,
    held: Vec<(net::PeerId, HostMsg)>,
    sent: Vec<(u64, Instant)>,
    steps: Vec<u128>,
    delivery: Vec<u128>,
    pump: Vec<u128>,
    last: Instant,
    epoch: Instant,
    first_tick: u64,
}

impl Lan {
    fn new(mut host: HostSession, local: Option<net::udp::LocalHostLink>) -> Self {
        let socket = UdpServerTransport::bind(0, false).unwrap();
        socket.identify_match(&mut host);
        if let Some(link) = &local {
            socket.authorize_local(link);
        }
        let epoch = Instant::now();
        let first_tick = host.world().tick;
        Self {
            host,
            socket,
            local,
            held: vec![],
            sent: vec![],
            steps: vec![],
            delivery: vec![],
            pump: vec![],
            last: epoch,
            epoch,
            first_tick,
        }
    }

    fn frame(&mut self, app: &mut App, advance: bool, hold: bool) {
        let deadline = self.last + Duration::from_micros(16_667);
        loop {
            for event in self.socket.poll() {
                match event {
                    TransportEvent::Connected(peer) => {
                        if let Some(link) = &self.local {
                            link.on_connect(&mut self.host, &self.socket, peer);
                        } else {
                            self.host.on_connect(peer);
                        }
                    }
                    TransportEvent::Disconnected(peer) => self.host.on_disconnect(peer),
                    TransportEvent::Message(peer, bytes) => {
                        self.host.on_msg(peer, ClientMsg::decode(&bytes).unwrap());
                    }
                }
            }
            let now = self.epoch.elapsed().as_millis() as u64;
            let before = self.host.world().tick;
            let start = Instant::now();
            if advance {
                self.host.advance_with_network_time(now * 28 / 20, now);
            }
            if before != self.host.world().tick {
                self.steps.push(start.elapsed().as_micros());
            }
            self.held.extend(self.host.drain_udp(&self.socket));
            if !hold {
                for (peer, msg) in self.held.drain(..) {
                    if let HostMsg::Batch { tick, .. } = &msg {
                        self.sent.push((*tick + 1, Instant::now()));
                    }
                    self.socket.send(peer, msg.encode().unwrap());
                }
            }
            self.socket.flush();
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let now = Instant::now();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(now - self.last);
        self.last = now;
        app.update();
        self.pump.push(now.elapsed().as_micros());
        let net = app.world().resource::<NetRes>();
        let tick = net.world().map_or(0, |w| w.tick);
        let count = self.sent.partition_point(|(t, _)| *t <= tick);
        for (_, at) in self.sent.drain(..count) {
            self.delivery
                .push(now.saturating_duration_since(at).as_micros());
        }
    }

    fn until(&mut self, app: &mut App, mut done: impl FnMut(&NetRes, &Game) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            self.frame(app, false, false);
            let net = app.world().resource::<NetRes>();
            let game = app.world().resource::<Game>();
            if done(net, game) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "UDP: {:?} {:?} {:?} -> {}",
                net.state(),
                net.migration(),
                game.tick,
                self.host.world().tick
            );
        }
    }

    fn settle(&mut self, app: &mut App) {
        let head = self.host.world().tick;
        self.until(app, |net, game| {
            net.state() == ClientState::Live
                && net.world().is_some_and(|w| w.tick == head)
                && game.craters.display_tick() == head
                && game.alpha == 1.0
        });
        assert_eq!(
            state_hash(app.world().resource::<NetRes>().world().unwrap()),
            state_hash(self.host.world())
        );
    }

    fn disconnect(&mut self, app: &mut App) {
        self.socket.disconnect_all();
        for peer in self.host.guests().filter(|p| *p != 1).collect::<Vec<_>>() {
            self.host.on_disconnect(peer);
        }
        // Не обслуживаем старый сокет, пока гость не заметил обрыв.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            std::thread::sleep(Duration::from_millis(5));
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(5));
            app.update();
            let net = app.world().resource::<NetRes>();
            if net.migration().can_confirm()
                && !app.world().resource::<Game>().pacer.network_active()
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "UDP: {:?} {:?}",
                net.state(),
                net.migration()
            );
        }
    }
}

fn percentiles(data: &mut [u128]) -> [u128; 2] {
    data.sort_unstable();
    [data[data.len() / 2], data[data.len() * 95 / 100]]
}

fn walk(lan: &mut Lan, app: &mut App, phase: &str, gap: u64) {
    let elapsed = lan.host.world().tick - lan.first_tick;
    lan.epoch = Instant::now() - Duration::from_millis(elapsed * 50 * 20 / 28);
    lan.steps.clear();
    lan.delivery.clear();
    lan.pump.clear();
    let mut last = app.world().resource::<Game>().units[1].x;
    let mut prev = 1.0_f32;
    let mut max_change = 0.0_f32;
    let mut min_speed = f32::INFINITY;
    let mut max_speed = 0.0_f32;
    let mut stops = 0;
    let mut queue = 0;
    let mut gaps = Vec::new();
    let mut lag = Vec::new();
    let mut intervals = Vec::new();
    let mut steady = None;
    let start = Instant::now();
    let mut held = None;
    while start.elapsed() < Duration::from_millis(2000) {
        let at = start.elapsed().as_millis() as u64;
        let hold = (1000..1000 + gap).contains(&at);
        if hold {
            held.get_or_insert(at);
        }
        if at >= 1000 && steady.is_none() {
            steady = Some((
                percentiles(&mut lan.steps),
                percentiles(&mut lan.delivery),
                percentiles(&mut lan.pump),
            ));
        }
        let before = lan.last;
        lan.frame(app, true, hold);
        let game = app.world().resource::<Game>();
        let x = game.interp.pos(1, game.alpha).unwrap().0;
        assert_eq!(game.units[1].x, x);
        let speed = (x - last) / (0.4 * 28.0 * (lan.last - before).as_secs_f32());
        intervals.push((lan.last - before).as_micros());
        last = x;
        if at < 500 {
            continue;
        }
        if at < 1000 {
            gaps.push((lan.host.world().tick - game.craters.display_tick()) as u128);
            let head = lan.host.world().units[1].pos.x.to_num::<f32>();
            lag.push((head - x) / 0.4);
        }
        min_speed = min_speed.min(speed);
        max_speed = max_speed.max(speed);
        max_change = max_change.max((speed - prev).abs());
        prev = speed;
        stops += usize::from(speed == 0.0);
        queue = queue.max(game.tickbuf.len());
    }
    lag.sort_by(f32::total_cmp);
    let frames = percentiles(&mut intervals);
    let longest = *intervals.last().unwrap();
    println!("UDP {phase} gap={gap} from={held:?} speed={min_speed:.3}..{max_speed:.3} change={max_change:.3} stops={stops} q={queue} head lag={:?} ticks motion lag={:.2}/{:.2} ticks us median/p95 frame={frames:?} max={longest} stable(host, send→view, pump)={:?} whole(host, send→view, pump)={:?}",
        percentiles(&mut gaps), lag[lag.len()/2], lag.last().unwrap(), steady.unwrap(), (percentiles(&mut lan.steps), percentiles(&mut lan.delivery), percentiles(&mut lan.pump)));
    assert!(held.is_some());
    assert!(queue <= logic::pacing::NETWORK_BUFFER);
    lan.settle(app);
    // После 500 мс разгона движение равномерно. При 28 TPS и кадре
    // до 25 мс (0,7 тика) отклик 0,7 / 2,5 меняет скорость максимум
    // на 0,56 * 0,7 / 2,5. Пределы берём из матрицы с запасом на UDP.
    assert_eq!(stops, 0, "{phase}: остановка движения");
    assert!(
        (0.5..=1.2).contains(&min_speed) && max_speed <= 1.2,
        "{phase}: скорость"
    );
    assert!(max_change <= 0.25, "{phase}: скачок скорости");
}

#[test]
fn pacing_udp_live_return_and_promotion() {
    let mut replay = sim::scenario::battle(1, 900, 83);
    replay.map = Map::open(256, 32);
    replay.classes[0].usage = sim::class::USAGE_PEASANT;
    replay.classes[0].speed = sim::Fx::from_num(8);
    replay.classes[0].weapon = None;
    replay.commands.truncate(2);
    let mut host = HostSession::new_with_start_map(
        replay.world(),
        replay.commands,
        net::HostConfig {
            seed: replay.seed,
            ..default()
        },
        replay.map,
    );
    host.enable_lan_migration(28, 900);
    let mut lan = Lan::new(host, None);
    lan.host.on_connect(1);
    lan.host.on_msg(
        1,
        ClientMsg::Hello {
            session: None,
            proto: net::PROTO_VERSION,
            replay_version: sim::replay::REPLAY_VERSION,
            name: "owner".into(),
            side_hint: Some(0),
        },
    );
    lan.host.advance(0);
    lan.host.drain_outbox();
    let addr = lan.socket.local_addr();
    let net = NetRes::new(addr, addr.to_string(), "guest".into(), Some(1), None, None);
    let (tx, rx) = mpsc::channel();
    net.sim.test_launcher(Box::new(move |_, recovery| {
        let tx = tx.clone();
        crate::hostctl::HostHandle::spawn_migrated_thread(move |stop, _, link, events, _| {
            let successor = Lan::new(recovery.into_host(), Some(link));
            let addr = successor.socket.local_addr();
            tx.send(successor).unwrap();
            events
                .send(crate::hostctl::HostEvent::Listening(addr))
                .unwrap();
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(())
        })
    }));
    let mut app = App::new();
    app.insert_resource(Time::<()>::default())
        .init_resource::<crate::perfprobe::FrameProbe>()
        .insert_resource(crate::GameDirRes(None))
        .insert_resource(Game::new())
        .insert_resource(net)
        .add_systems(Update, pump);
    lan.settle(&mut app);
    let scout = sim::UnitId {
        index: 1,
        generation: 0,
    };
    let order = Command::Move {
        units: vec![scout],
        goal: Map::tile_center(230, 8),
        attack: false,
        dir: sim::V2::new(sim::Fx::ONE, sim::Fx::ZERO),
    };
    app.world()
        .resource::<NetRes>()
        .send_commands(vec![order.clone()]);
    walk(&mut lan, &mut app, "guest", 150);
    let old = lan.host.world().tick;
    lan.disconnect(&mut app);
    lan.host.advance((old + 9) * 50);
    lan.host.drain_outbox();
    lan.settle(&mut app);
    assert!(lan.host.world().tick > old);
    walk(&mut lan, &mut app, "return", 130);
    let expected = lan.host.replay();
    lan.disconnect(&mut app);
    app.world().resource::<NetRes>().confirm_migration();
    lan = rx
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|err| {
            app.update();
            panic!(
                "migration {err}: {:?}",
                app.world().resource::<NetRes>().migration()
            )
        });
    assert_eq!(lan.host.replay().commands, expected.commands);
    assert_eq!(state_hash(lan.host.world()), expected.expected_hash);
    lan.settle(&mut app);
    let handle = app
        .world()
        .resource::<NetRes>()
        .take_migrated_host()
        .unwrap();
    app.insert_resource(crate::hostctl::HostGuard(handle));
    walk(&mut lan, &mut app, "successor", 150);
    let stop = Command::Stop { units: vec![scout] };
    app.world()
        .resource::<NetRes>()
        .send_commands(vec![stop.clone()]);
    for _ in 0..12 {
        lan.frame(&mut app, true, false);
    }
    lan.settle(&mut app);
    let replay = lan.host.replay();
    assert_eq!(replay.commands.len(), 4);
    assert_eq!(replay.commands[2].1, order);
    assert_eq!(replay.commands[3].1, stop);
    assert!(matches!(
        lan.host.world().unit(scout).unwrap().order,
        sim::Order::Idle
    ));
    println!(
        "UDP stop tick={} end={} hash={:016x}",
        replay.commands[3].0, replay.ticks, replay.expected_hash
    );
}
