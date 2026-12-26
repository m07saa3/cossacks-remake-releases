use super::*;
use net::{
    mem::{MemNet, HOST_PEER},
    ClientMsg, ClientSession, ClientState, HostConfig, HostMsg, HostSession, Info, PeerId,
    Transport, TransportEvent, UdpClientTransport, UdpServerTransport, HASH_PERIOD, MS_PER_TICK,
};
use std::{collections::BTreeMap, time::Instant};

struct Player {
    scene: Scene,
    session: ClientSession,
    link: Box<dyn Transport>,
}

struct Harness {
    host: HostSession,
    link: Box<dyn Transport>,
    players: Vec<Player>,
    memory: Option<MemNet>,
    now: u64,
    active: usize,
    peers: BTreeMap<String, PeerId>,
    reports: BTreeMap<PeerId, (u64, u64)>,
    received: Vec<(PeerId, u64, Command)>,
}

impl Harness {
    fn new(memory: bool, host: HostSession) -> Self {
        let (network, link, links): (_, Box<dyn Transport>, Vec<Box<dyn Transport>>) = if memory {
            let mut network = MemNet::new(2);
            let links = (1..=3)
                .map(|peer| {
                    network.connect(peer);
                    Box::new(network.endpoint(peer)) as Box<dyn Transport>
                })
                .collect();
            let link = Box::new(network.host_endpoint());
            (Some(network), link, links)
        } else {
            let link = UdpServerTransport::bind(0, false).unwrap();
            let links = (0..3)
                .map(|_| {
                    Box::new(UdpClientTransport::connect(link.local_addr()).unwrap())
                        as Box<dyn Transport>
                })
                .collect();
            (None, Box::new(link), links)
        };
        let players = links
            .into_iter()
            .enumerate()
            .map(|(i, link)| Player {
                scene: delete_scene(),
                session: ClientSession::new(format!("ownership-{i}"), (i < 2).then_some(i as u8)),
                link,
            })
            .collect();
        Self {
            host,
            link,
            players,
            memory: network,
            now: 0,
            active: 2,
            peers: BTreeMap::new(),
            reports: BTreeMap::new(),
            received: Vec::new(),
        }
    }

    fn flush_player(player: &mut Player) {
        for msg in player.session.drain_outbox() {
            player.link.send(HOST_PEER, msg.encode().unwrap());
        }
        player.link.flush();
    }

    fn send_move(&mut self, player: usize, units: &[UnitId], x: f32) -> Command {
        let player = &mut self.players[player];
        player.scene.cursor(x, 30.5);
        player.scene.mouse(MouseButton::Right, Pressed);
        player.scene.mouse(MouseButton::Right, Released);
        let commands = player.scene.commands();
        assert!(
            matches!(commands.as_slice(),
                [Command::Move { units: actual, goal, attack: false, .. }]
                if actual == units && (goal.x.to_num::<f32>() - x).abs() < 0.001
                    && (goal.y.to_num::<f32>() - 30.5).abs() < 0.001
            ),
            "unexpected input commands: {commands:?}"
        );
        player.session.send_commands(commands.clone());
        Self::flush_player(player);
        commands[0].clone()
    }

    fn receive(&mut self) {
        for event in self.link.poll() {
            match event {
                TransportEvent::Connected(peer) => self.host.on_connect(peer),
                TransportEvent::Disconnected(peer) => panic!("host disconnected {peer}"),
                TransportEvent::Message(peer, bytes) => {
                    let msg = ClientMsg::decode(&bytes).unwrap();
                    match &msg {
                        ClientMsg::Hello { name, .. } => {
                            self.peers.insert(name.clone(), peer);
                        }
                        ClientMsg::Commands { cmds } => {
                            self.received.extend(
                                cmds.iter()
                                    .cloned()
                                    .map(|cmd| (peer, self.host.world().tick, cmd)),
                            );
                        }
                        ClientMsg::HashReport { tick, hash } => {
                            self.reports.insert(peer, (*tick, *hash));
                        }
                        _ => {}
                    }
                    self.host.on_msg(peer, msg);
                }
            }
        }
    }

    fn tick(&mut self) {
        self.now += MS_PER_TICK;
        self.host.advance(self.now);
    }

    fn exchange(&mut self, advance: bool) {
        if let Some(network) = &mut self.memory {
            network.step();
        }
        self.receive();
        if advance {
            self.tick();
        } else {
            self.host.advance(self.now);
        }
        for (peer, msg) in self.host.drain_outbox() {
            assert!(!matches!(
                &msg,
                HostMsg::Info(Info::Desync { .. } | Info::Healing)
            ));
            self.link.send(peer, msg.encode().unwrap());
        }
        self.link.flush();
        for player in &mut self.players[..self.active] {
            for event in player.link.poll() {
                match event {
                    TransportEvent::Connected(_) => player.session.on_connected(),
                    TransportEvent::Message(_, bytes) => {
                        player.session.on_msg(HostMsg::decode(&bytes).unwrap());
                    }
                    TransportEvent::Disconnected(_) => panic!("client disconnected"),
                }
            }
            player.session.poll(self.now);
            assert!(
                !player.session.state().is_terminal(),
                "client state: {:?}",
                player.session.state()
            );
            let side = player.session.side();
            if let Some(world) = player.session.world_mut() {
                let w = player.scene.app.world_mut();
                w.resource_mut::<NetRes>().world = Some(world.view_clone().into());
                let mut game = w.resource_mut::<Game>();
                game.side = side;
                game.tick = Some(world.tick);
                game.stage = world.stage();
                game.units = client::logic::view_units(world);
                game.buildings = client::logic::view_buildings(world);
            }
            player.scene.frame();
            assert!(player.scene.commands().is_empty());
            Self::flush_player(player);
        }
        if self.memory.is_none() {
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    fn until(&mut self, advance: bool, done: impl std::ops::Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !done(self) {
            self.exchange(advance);
            assert!(
                Instant::now() < deadline,
                "timeout at tick {}",
                self.host.world().tick
            );
        }
    }

    fn caught_up(&self) -> bool {
        self.players[..self.active].iter().all(|p| {
            p.session.state() == ClientState::Live
                && p.session
                    .world()
                    .is_some_and(|w| w.tick == self.host.world().tick)
        })
    }
}

fn stale_group_order(memory: bool) {
    let mut classes = sim::scenario::m1_classes();
    for class in &mut classes[..2] {
        class.price = [0; sim::NUM_RESOURCES];
        class.weapon = None;
        class.speed = sim::Fx::from_num(8);
    }
    classes[1].bcapture = true;
    let world = sim::World::new(17, Map::open(128, 128), classes);
    let spawns = [(0, 0, 23, 30), (1, 1, 33, 30), (1, 1, 40, 30)].map(|(owner, class, x, y)| {
        (
            0,
            Command::Spawn {
                owner,
                class,
                pos: Map::tile_center(x, y),
            },
        )
    });
    let [scout, target, survivor] = [0, 1, 2].map(|index| UnitId {
        index,
        generation: 0,
    });
    let mut h = Harness::new(
        memory,
        HostSession::new(
            world,
            spawns.to_vec(),
            HostConfig {
                seed: 17,
                ..default()
            },
        ),
    );
    h.until(false, Harness::caught_up);
    h.active = 3;
    h.until(false, Harness::caught_up);
    for (p, side) in h.players.iter().zip([0, 1, net::SIDE_OBSERVER]) {
        assert_eq!(p.session.side(), Some(side));
    }
    h.players[0].scene.click(23.5, 30.5);
    assert_eq!(h.players[0].scene.sel().current, [scout]);
    let approach = h.send_move(0, &[scout], 31.5);
    h.until(false, |h| h.received.len() == 1);
    h.exchange(true);
    h.until(false, Harness::caught_up);

    let scene = &mut h.players[1].scene;
    scene.click(33.5, 30.5);
    assert_eq!(scene.sel().current, [target]);
    scene.key(&[ShiftLeft], Pressed);
    scene.click(40.5, 30.5);
    scene.key(&[ShiftLeft], Released);
    assert_eq!(scene.sel().current, [target, survivor]);
    assert_eq!(h.host.world().unit(target).unwrap().owner, 1);
    assert_eq!(h.host.world().unit(survivor).unwrap().owner, 1);
    let before = h.host.world().unit(survivor).unwrap().pos;
    let send_tick = h.host.world().tick;
    let stale = h.send_move(1, &[target, survivor], 45.5);

    // The real transport already contains the encoded command. Hold its
    // delivery while the host simulates the previously accepted approach.
    // MemNet's two-step queue stays frozen; UDP's receive socket is unpolled.
    if h.memory.is_some() {
        h.receive();
        assert_eq!(h.received.len(), 1);
    }
    for _ in 0..128 {
        if h.host.world().unit(target).unwrap().owner == 0 {
            break;
        }
        h.tick();
    }
    let capture_tick = h.host.world().tick;
    assert!(send_tick < capture_tick);
    assert_eq!(h.host.world().unit(target).unwrap().owner, 0);
    assert_eq!(h.host.world().unit(survivor).unwrap().owner, 1);
    assert_eq!(h.received.len(), 1);
    h.until(false, |h| h.received.len() == 2 && h.caught_up());
    assert_eq!(h.received[1], (h.peers["ownership-1"], capture_tick, stale));
    assert_eq!(h.players[1].scene.sel().current, [survivor]);

    // A mixed-owner command is rejected in full; the surviving own member
    // must not move either. Observe several actual host ticks before retry.
    for _ in 0..8 {
        h.exchange(true);
    }
    h.until(false, Harness::caught_up);
    assert_eq!(h.host.world().unit(survivor).unwrap().pos, before);
    assert_eq!(h.host.replay().commands.len(), 4);
    let [x, y] = {
        let target =
            &h.players[0].scene.app.world().resource::<Game>().units[target.index as usize];
        [target.x, target.y]
    };
    h.players[0].scene.click(x, y);
    assert_eq!(h.players[0].scene.sel().current, [target]);
    let new_order = h.send_move(0, &[target], 38.5);
    let retry = h.send_move(1, &[survivor], 45.5);
    h.until(false, |h| h.received.len() == 4);
    h.until(true, |h| {
        let target = h.host.world().unit(target).unwrap();
        let survivor = h.host.world().unit(survivor).unwrap();
        (target.pos.x.to_num::<f32>() - 38.5).abs() < 0.5
            && (survivor.pos.x.to_num::<f32>() - 45.5).abs() < 0.5
            && h.host.world().tick.is_multiple_of(HASH_PERIOD)
    });
    let tick = h.host.world().tick;
    let hash = sim::snapshot::state_hash(h.host.world());
    h.until(false, |h| {
        h.caught_up()
            && h.reports.len() == 3
            && h.reports.values().all(|report| *report == (tick, hash))
    });
    for p in &h.players {
        let world = p.session.world().unwrap();
        assert_eq!(sim::snapshot::state_hash(world), hash);
        assert_eq!(world.unit(target).unwrap().owner, 0);
        assert_eq!(world.unit(survivor).unwrap().owner, 1);
    }
    let replay = h.host.replay();
    assert_eq!(&replay.commands[..3], &spawns);
    assert_eq!(replay.commands[3].1, approach);
    assert_eq!(replay.commands.len(), 6);
    assert!(replay.commands[4..].iter().any(|(_, c)| *c == retry));
    assert!(replay.commands[4..].iter().any(|(_, c)| *c == new_order));
    assert_eq!(replay.expected_hash, hash);
    assert_eq!(
        sim::Replay::decode(&replay.encode().unwrap())
            .unwrap()
            .final_hash(),
        hash
    );
    println!(
        "memory={memory} send={send_tick} capture={capture_tick} final={tick} hash={hash:016x}"
    );
}

#[test]
fn stale_group_order_memnet() {
    stale_group_order(true);
}

#[test]
fn stale_group_order_udp_loopback() {
    stale_group_order(false);
}
