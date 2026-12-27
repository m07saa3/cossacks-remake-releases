//! Migration full journal, reconnect gaps and strict slot reservations.
use super::*;
use crate::{ClientSession, ClientState, MemNet, Transport, TransportEvent};
use sim::{scenario, V2};

fn scripted_host(rate: u32) -> HostSession {
    let replay = scenario::battle(2, 900, 83);
    let mut scripted: Vec<_> = replay
        .commands
        .iter()
        .filter(|(_, cmd)| !matches!(cmd, Command::Move { .. }))
        .cloned()
        .collect();
    scripted.push((860, Command::Stop { units: vec![] }));
    scripted.push((860, Command::Stop { units: vec![] }));
    let mut host = HostSession::new_with_start_map(
        replay.world(),
        scripted,
        HostConfig {
            seed: replay.seed,
            colors: vec![4, 7],
            ..Default::default()
        },
        replay.map,
    )
    .with_local_host();
    host.set_session_id(1);
    host.enable_lan_migration(rate, 900);
    host
}

fn receive(client: &mut ClientSession, ep: &mut impl Transport) {
    for ev in ep.poll() {
        match ev {
            TransportEvent::Connected(_) => client.on_connected(),
            TransportEvent::Disconnected(_) => client.on_disconnected(),
            TransportEvent::Message(_, bytes) => client.on_msg(HostMsg::decode(&bytes).unwrap()),
        }
    }
}

fn send(
    host: &mut HostSession,
    net: &MemNet,
    clients: &mut [(PeerId, &mut ClientSession)],
    now: u64,
    budget: u32,
) {
    let mut server = net.host_endpoint();
    for (id, client) in clients.iter_mut() {
        let mut ep = net.endpoint(*id);
        receive(client, &mut ep);
        for msg in client.drain_outbox() {
            ep.send(crate::mem::HOST_PEER, msg.encode().unwrap());
        }
    }
    for ev in server.poll() {
        match ev {
            TransportEvent::Connected(p) => host.on_connect(p),
            TransportEvent::Disconnected(p) => host.on_disconnect(p),
            TransportEvent::Message(p, bytes) => host.on_msg(p, ClientMsg::decode(&bytes).unwrap()),
        }
    }
    for (id, msg) in host.drain_outbox() {
        server.send(id, msg.encode().unwrap());
    }
    for (id, client) in clients.iter_mut() {
        receive(client, &mut net.endpoint(*id));
        client.poll_paced(now, budget);
    }
}

#[test]
fn embedded_observer_with_two_remote_players_cannot_offer_migration() {
    for local_observer in [true, false] {
        let mut world = World::new(1, sim::Map::open(24, 24), scenario::m1_classes());
        world.spawn(1, 0, V2::from_int(8, 8));
        world.spawn(2, 0, V2::from_int(16, 16));
        let mut host = HostSession::new(world, vec![], HostConfig::default());
        host.enable_lan_migration(20, 0);
        if local_observer {
            host = host.with_local_host();
            host.bind_room(
                BTreeMap::from([(10, (1, "first".into())), (11, (2, "second".into()))]),
                false,
            )
            .unwrap();
            host.register_peer(9, true);
            host.on_msg(
                9,
                ClientMsg::Hello {
                    session: None,
                    proto: PROTO_VERSION,
                    replay_version: REPLAY_VERSION,
                    name: "viewer".into(),
                    side_hint: None,
                },
            );
            let replies = host.drain_outbox();
            assert!(matches!(
                replies.first(),
                Some((
                    9,
                    HostMsg::Welcome {
                        side: SIDE_OBSERVER,
                        ..
                    }
                ))
            ));
        }
        for (peer, side, name) in [(10, 1, "first"), (11, 2, "second")] {
            host.on_connect(peer);
            host.on_msg(
                peer,
                ClientMsg::Hello {
                    session: None,
                    proto: PROTO_VERSION,
                    replay_version: REPLAY_VERSION,
                    name: name.into(),
                    side_hint: Some(side),
                },
            );
            let replies = host.drain_outbox();
            assert!(matches!(
                replies.first(),
                Some((id, HostMsg::Welcome { side: s, .. })) if *id == peer && *s == side
            ));
            // A headless server with two humans is still a supported fixture.
            assert_eq!(
                replies
                    .iter()
                    .any(|(id, msg)| *id == peer && matches!(msg, HostMsg::MigrationAvailable)),
                !local_observer
            );
        }
        for peer in [10, 11] {
            host.on_msg(
                peer,
                ClientMsg::ReplayRequest {
                    id: MIGRATION_ID | 1,
                },
            );
            let replies = host.drain_outbox();
            if local_observer {
                assert!(
                    replies.is_empty(),
                    "unsolicited migration request must be ignored"
                );
            } else if peer == 10 {
                assert!(matches!(
                    replies.first(),
                    Some((10, HostMsg::ReplayChunk { .. }))
                ));
            }
        }
    }
}

#[test]
fn late_join_rejoin_then_migration_preserves_replay_and_future_ticks() {
    for rate in [14, 20, 28] {
        let mut host = scripted_host(rate);
        let mut first = ClientSession::new("same", None);
        let mut guest = ClientSession::new("same", None);
        let mut net = MemNet::new(0);
        net.connect(10);
        host.register_peer(10, true);

        send(&mut host, &net, &mut [(10, &mut first)], 0, 1);
        assert_eq!(first.side(), Some(0));
        for t in 0..=520 {
            host.advance(t * MS_PER_TICK);
            send(&mut host, &net, &mut [(10, &mut first)], t * MS_PER_TICK, 1);
        }
        net.connect(11);
        host.register_peer(11, false);

        let old_time = 520 * MS_PER_TICK;
        for i in 0..30 {
            send(
                &mut host,
                &net,
                &mut [(10, &mut first), (11, &mut guest)],
                old_time + i,
                4,
            );
        }
        assert_eq!(guest.side(), Some(1));
        assert_eq!(guest.tick_rate(), rate);
        assert_eq!(guest.world().unwrap().tick, host.world().tick);
        assert!(!guest.migration_available());
        // Disconnect transport and return to same authoritative session.
        net.kill(11);
        receive(&mut guest, &mut net.endpoint(11));
        host.on_disconnect(11);
        assert!(guest.migration_available(), "{:?}", guest.migration_error());

        for t in 521..=840 {
            host.advance(t * MS_PER_TICK);
            send(&mut host, &net, &mut [(10, &mut first)], t * MS_PER_TICK, 1);
        }
        net.revive(11);
        for i in 0..30 {
            send(
                &mut host,
                &net,
                &mut [(10, &mut first), (11, &mut guest)],
                840 * MS_PER_TICK + i,
                4,
            );
        }
        assert!(!guest.migration_available());
        assert!(guest.prepare_migration().is_err());

        // Receive head, but do not advance the render-paced world.
        host.advance(841 * MS_PER_TICK);
        send(
            &mut host,
            &net,
            &mut [(10, &mut first), (11, &mut guest)],
            841 * MS_PER_TICK,
            0,
        );
        let t = host.world().tick;
        assert!(guest.world().unwrap().tick < t);
        let hash = state_hash(host.world());
        let previous = host.replay();
        net.kill(11);
        receive(&mut guest, &mut net.endpoint(11));

        drop(host); // catastrophe, no Closing
        let mut net = MemNet::new(0);
        assert!(guest.migration_available(), "{:?}", guest.migration_error());
        let recovery = guest.prepare_migration().unwrap();
        assert_eq!(recovery.tick(), t);
        assert_eq!(recovery.side(), 1);
        assert_eq!(recovery.name(), "same");
        assert_eq!(recovery.tick_rate(), rate);
        assert_eq!(recovery.ticks(), 900);
        let mut host = recovery.into_host();
        host.set_session_id(2);
        assert_eq!(state_hash(host.world()), hash);
        assert_eq!(host.journal.len() as u64, t);
        assert_eq!(host.replay().commands, previous.commands);
        assert_eq!(host.replay().expected_hash, previous.expected_hash);
        assert_eq!(state_hash(&host.replay().run_with(|_, _| {})), hash);

        // Explicit claims of the local or a differently named side are refused.
        for (id, side) in [(90, 1), (91, 0), (92, 2)] {
            host.on_connect(id);
            host.on_msg(
                id,
                ClientMsg::Hello {
                    session: None,
                    proto: PROTO_VERSION,
                    replay_version: REPLAY_VERSION,
                    name: "stranger".into(),
                    side_hint: Some(side),
                },
            );
            assert!(matches!(&host.drain_outbox()[0].1, HostMsg::Refuse { .. }));
        }
        let mut local = ClientSession::new("same", None);
        let mut former = ClientSession::new("same", None);
        net.connect(20);
        net.connect(21);
        host.register_peer(20, true);
        host.register_peer(21, false);

        send(
            &mut host,
            &net,
            &mut [(20, &mut local), (21, &mut former)],
            0,
            4,
        );
        assert_eq!(local.side(), Some(1));
        assert_eq!(former.side(), Some(0));
        assert_eq!(former.tick_rate(), rate);
        assert_eq!(host.world().tick, t);
        assert_eq!(host.cfg.colors, vec![4, 7]);
        assert_eq!(local.state(), ClientState::Live);
        assert_eq!(former.state(), ClientState::Live);

        for (side, session) in [(1, &mut local), (0, &mut former)] {
            let units = host
                .world()
                .units
                .iter()
                .enumerate()
                .filter(|(_, unit)| unit.owner == side)
                .map(|(i, u)| sim::UnitId {
                    index: i as u32,
                    generation: u.generation,
                })
                .collect();
            session.send_commands(vec![Command::Move {
                units,
                goal: V2::from_int(32, 16),
                attack: false,
                dir: V2::ZERO,
            }]);
        }
        send(
            &mut host,
            &net,
            &mut [(20, &mut local), (21, &mut former)],
            0,
            4,
        );
        host.advance(0);
        assert_eq!(host.world().tick, t, "время простоя не отыгрывается");
        host.advance(MS_PER_TICK);
        assert_eq!(host.world().tick, t + 1);
        assert_eq!(host.journal.batch(t as usize).len(), 2);
        send(
            &mut host,
            &net,
            &mut [(20, &mut local), (21, &mut former)],
            MS_PER_TICK,
            4,
        );
        for k in 2..=80 {
            host.advance(k * MS_PER_TICK);
            send(
                &mut host,
                &net,
                &mut [(20, &mut local), (21, &mut former)],
                k * MS_PER_TICK,
                4,
            );
        }
        assert_eq!(host.world().tick, 900);
        assert_eq!(
            host.journal.batch(860),
            &vec![Command::Stop { units: vec![] }; 2]
        );
        let hash = state_hash(host.world());
        assert_eq!(state_hash(local.world().unwrap()), hash);
        assert_eq!(state_hash(former.world().unwrap()), hash);
        assert_eq!(state_hash(&host.replay().run_with(|_, _| {})), hash);
        local.on_msg(HostMsg::Closing {
            tick: 900,
            hash,
            replay: false,
        });
        local.on_disconnected();
        assert!(!local.migration_available());
    }
}

#[test]
fn sparse_room_sides_and_bot_keep_roles_on_migrated_host() {
    let mut setup = scenario::MatchSetup {
        map_size: 96,
        seed: 95,
        ..Default::default()
    };
    setup.slots[1].owner = 3;
    setup.slots[1].cid = 0;
    let mut bot = setup.slots[1];
    bot.owner = 5;
    bot.bot = Some(0);
    setup.slots.push(bot);
    let mut peasant = scenario::m1_classes().remove(0);
    peasant.sid = "peaaus".into();
    peasant.usage = sim::start::USAGE_PEASANT;
    peasant.weapon = None;
    let replay = scenario::match_replay(
        &setup,
        vec![peasant],
        vec![],
        vec![],
        None,
        vec![
            V2::from_int(24, 24),
            V2::from_int(72, 72),
            V2::from_int(24, 72),
        ],
    );
    let mut host = HostSession::new_with_start_map(
        replay.world(),
        replay.commands,
        HostConfig {
            seed: replay.seed,
            start: replay.start,
            colors: vec![4, 0, 0, 8, 0, 2],
            ..Default::default()
        },
        replay.map,
    )
    .with_local_host();
    host.bind_room(BTreeMap::from([(11, (3, "guest".into()))]), true)
        .unwrap();
    host.enable_lan_migration(28, 0);
    host.register_peer(10, true);
    let mut net = MemNet::new(0);
    net.connect(10);
    net.connect(11);
    let mut local = ClientSession::new("owner", None);
    let mut guest = ClientSession::new("guest", None);
    for t in 0..50 {
        host.advance(t * MS_PER_TICK);
        send(
            &mut host,
            &net,
            &mut [(10, &mut local), (11, &mut guest)],
            t * MS_PER_TICK,
            4,
        );
    }
    assert_eq!(guest.side(), Some(3));
    let hash = state_hash(host.world());
    net.kill(11);
    receive(&mut guest, &mut net.endpoint(11));
    let recovery = guest.prepare_migration().unwrap();
    let mut host = recovery.into_host();
    assert_eq!(state_hash(host.world()), hash);
    assert!(host.world.is_bot(5));
    assert_eq!(host.reserved_side, Some(3));
    assert_eq!(
        host.slots.iter().map(|s| s.side).collect::<Vec<_>>(),
        vec![0, 3]
    );
    host.on_connect(20);
    host.on_msg(
        20,
        ClientMsg::Hello {
            session: None,
            proto: PROTO_VERSION,
            replay_version: REPLAY_VERSION,
            name: "guest".into(),
            side_hint: Some(5),
        },
    );
    assert!(matches!(&host.drain_outbox()[0].1, HostMsg::Refuse { .. }));
}

#[test]
#[ignore = "64 MiB transfer limit with a large command journal"]
fn oversized_prefix_is_not_rebuilt_every_two_seconds() {
    let mut host = scripted_host(20);
    host.register_peer(11, false);
    host.on_msg(
        11,
        ClientMsg::Hello {
            session: None,
            proto: PROTO_VERSION,
            replay_version: REPLAY_VERSION,
            name: "guest".into(),
            side_hint: Some(1),
        },
    );
    host.drain_outbox();
    // Future scripted batches are part of the prefix. Test the real 64 MiB
    // writer limit without advancing the simulation through a huge match.
    let units = vec![
        sim::UnitId {
            index: 500,
            generation: 1
        };
        20_000
    ];
    host.scripted = (0..1100)
        .map(|tick| {
            (
                tick,
                Command::Stop {
                    units: units.clone(),
                },
            )
        })
        .collect();
    host.on_msg(
        11,
        ClientMsg::ReplayRequest {
            id: MIGRATION_ID | 1,
        },
    );
    let out = host.drain_outbox();
    assert!(
        matches!(out.as_slice(), [(_, HostMsg::ReplayError {reason, ..})] if reason.contains("64 МиБ"))
    );
    host.scripted.clear();
    for now in [2_000, 59_999, 60_000] {
        host.advance_with_network_time(0, now);
        host.drain_outbox();
        host.on_msg(
            11,
            ClientMsg::ReplayRequest {
                id: MIGRATION_ID | now,
            },
        );
        let out = host.drain_outbox();
        assert_eq!(
            matches!(out.as_slice(), [(_, HostMsg::ReplayChunk { .. })]),
            now == 60_000
        );
    }
}
