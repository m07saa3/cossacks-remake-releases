use super::*;
use net::{ClientEvent, ClientSession, ClientState, CHECKPOINT_PERIOD, HASH_PERIOD, MS_PER_TICK};
use sim::snapshot::state_hash;

#[test]
#[ignore = "requires extracted and asset-cache in the current directory"]
fn installed_battle_network() {
    let pairs = nation_pairs();
    for (nations, attackers, capture) in [
        (pairs[0], 30, 1),
        (pairs[1], 24, 1),
        (pairs[2], 24, 1),
        (pairs[0], 30, 0),
    ] {
        let replay = battle(
            nations,
            attackers,
            MatchLobby {
                capture,
                ..Default::default()
            },
        );
        run_network(nations, replay);
    }
}

fn sender(w: &World, cmd: &Command) -> usize {
    (match cmd {
        Command::Construct { owner, .. } => *owner,
        Command::Produce { buildings, .. } | Command::Upgrade { buildings, .. } => {
            w.building(buildings[0]).unwrap().owner
        }
        Command::Gather { units, .. } | Command::Move { units, .. } => {
            w.unit(units[0]).unwrap().owner
        }
        _ => panic!("unexpected D5 command {cmd:?}"),
    }) as usize
}

struct Player {
    peer: PeerId,
    session: ClientSession,
}

impl Player {
    fn connect(host: &mut HostSession, peer: PeerId, side: u8) -> Self {
        host.on_connect(peer);
        let mut session = ClientSession::new(format!("player{side}"), Some(side));
        session.on_connected();
        let mut player = Self { peer, session };
        player.flush(host);
        player
    }

    fn flush(&mut self, host: &mut HostSession) {
        for msg in self.session.drain_outbox() {
            host.on_msg(
                self.peer,
                ClientMsg::decode(&msg.encode().unwrap()).unwrap(),
            );
        }
    }
}

fn receive(host: &mut HostSession, players: &mut [Player; 2], now: u64) {
    for (peer, msg) in host.drain_outbox() {
        let p = players.iter_mut().find(|p| p.peer == peer).unwrap();
        p.session
            .on_msg(HostMsg::decode(&msg.encode().unwrap()).unwrap());
    }
    for (side, p) in players.iter_mut().enumerate() {
        for event in p.session.poll(now) {
            assert!(
                matches!(
                    event,
                    ClientEvent::Welcome { .. }
                        | ClientEvent::Joined { .. }
                        | ClientEvent::Left { .. }
                        | ClientEvent::BecameLive { .. }
                ),
                "{event:?}"
            );
        }
        assert_eq!(p.session.side(), Some(side as u8));
        assert_eq!(p.session.state(), ClientState::Live);
        assert_eq!(p.session.world().unwrap().tick, host.world().tick);
        p.flush(host);
    }
}

fn compare(w: &World, players: &[Player; 2]) {
    let hash = state_hash(w);
    for p in players {
        assert_eq!(
            state_hash(p.session.world().unwrap()),
            hash,
            "peer {} tick {}",
            p.peer,
            w.tick
        );
    }
}

fn run_network(nations: [u8; 2], replay: sim::Replay) {
    let mut host = HostSession::new_with_start_map(
        replay.world(),
        vec![],
        HostConfig {
            seed: replay.seed,
            start: replay.start.clone(),
            ..Default::default()
        },
        replay.map.clone(),
    );
    let mut players = [
        Player::connect(&mut host, 1, 0),
        Player::connect(&mut host, 2, 1),
    ];
    receive(&mut host, &mut players, 0);
    compare(host.world(), &players);
    let mut commands = replay.commands.iter().peekable();
    let mut sent = [0usize; 2];
    let mut checks = 0;
    // Между снимками новый peer должен получить и снимок, и хвост журнала.
    let rejoin = CHECKPOINT_PERIOD + 1;
    assert!(rejoin < replay.ticks);
    for tick in 0..replay.ticks {
        let now = tick * MS_PER_TICK;
        if tick == rejoin {
            host.on_disconnect(players[1].peer);
            players[1].session.on_disconnected();
            players[1] = Player::connect(&mut host, 3, 1);
            receive(&mut host, &mut players, now);
            compare(host.world(), &players);
        }
        while let Some((_, cmd)) = commands.next_if(|(t, _)| *t == tick) {
            let side = sender(host.world(), cmd);
            players[side].session.send_commands(vec![cmd.clone()]);
            players[side].flush(&mut host);
            sent[side] += 1;
        }
        host.advance(now);
        assert_eq!(host.world().tick, tick + 1);
        receive(&mut host, &mut players, now);
        if (tick + 1).is_multiple_of(HASH_PERIOD) {
            compare(host.world(), &players);
            checks += 1;
        }
    }
    assert!(commands.next().is_none() && sent.iter().all(|&n| n > 0));
    compare(host.world(), &players);
    for world in
        std::iter::once(host.world()).chain(players.iter().map(|p| p.session.world().unwrap()))
    {
        assert!(world.match_over());
        assert_eq!(
            [world.victory(0), world.victory(1)],
            [Victory::Win, Victory::Lose]
        );
    }
    let recorded = host.replay();
    assert_eq!(recorded.commands, replay.commands);
    assert_eq!(recorded.expected_hash, replay.expected_hash);
    let decoded = sim::Replay::decode(&recorded.encode().unwrap()).unwrap();
    let restored = decoded.run_with(|_, _| {});
    let hash = state_hash(&restored);
    assert_eq!(hash, replay.expected_hash);
    assert_same_outcome(host.world(), &restored);
    for player in &players {
        assert_same_outcome(host.world(), player.session.world().unwrap());
    }
    let [a, b] = nations.map(|cid| sim::nation::sid_by_cid(cid).unwrap());
    let [side0, side1] = sent;
    println!("M4_D6_NET_OK pair={a},{b} capture={} ticks={} hash={:016x} commands={} side0={side0} side1={side1} rejoin={rejoin} checks={checks} winner=0 surrendered=0 replay={hash:016x}", recorded.capture, recorded.ticks, recorded.expected_hash, recorded.commands.len());
}
