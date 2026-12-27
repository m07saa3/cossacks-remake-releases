//! M4-S2. «Своя игра» выдаёт хосту сторону 0, гость входит без подсказки.
use net::{ClientSession, ClientState, HostConfig, HostMsg, HostSession, PeerId, SIDE_OBSERVER};
use sim::{scenario, Command, Map, World};

mod common;
use common::start;

fn join(host: &mut HostSession, peer: PeerId, name: &str, hint: Option<u8>) -> ClientSession {
    let mut client = ClientSession::new(name, hint);
    host.on_connect(peer);
    client.on_connected();
    for msg in client.drain_outbox() {
        host.on_msg(peer, msg);
    }
    for (recipient, msg) in host.drain_outbox() {
        if recipient == peer {
            client.on_msg(msg);
        }
    }
    client.poll(0);
    assert_eq!(client.state(), ClientState::Live);
    client
}

#[test]
fn guest_can_take_a_free_human_side() {
    let mut host = start(None);
    assert_eq!(join(&mut host, 1, "host", Some(0)).side(), Some(0));
    assert_eq!(join(&mut host, 2, "guest", None).side(), Some(1));
}

#[test]
fn guest_cannot_control_a_bot() {
    let mut host = start(Some(0));
    assert_eq!(join(&mut host, 1, "host", Some(0)).side(), Some(0));
    let mut guest = join(&mut host, 2, "guest", None);
    assert!(host.world().is_bot(1));
    guest.send_commands(vec![Command::Surrender { owner: 1 }]);
    for msg in guest.drain_outbox() {
        host.on_msg(2, msg);
    }
    host.advance(0);
    let accepted = host
        .replay()
        .commands
        .iter()
        .any(|(_, cmd)| matches!(cmd, Command::Surrender { owner: 1 }));
    assert_eq!((guest.side(), accepted), (Some(SIDE_OBSERVER), false));
}

#[test]
fn bot_hint_is_refused_and_a_disconnected_human_can_rejoin() {
    let mut host = start(Some(2));
    assert_eq!(join(&mut host, 1, "host", Some(0)).side(), Some(0));
    host.on_disconnect(1);
    let mut client = ClientSession::new("guest", Some(1));
    host.on_connect(2);
    client.on_connected();
    for msg in client.drain_outbox() {
        host.on_msg(2, msg);
    }
    assert!(matches!(
        host.drain_outbox().as_slice(),
        [(2, HostMsg::Refuse { .. })]
    ));
    assert_eq!(
        join(&mut host, 3, "guest", None).side(),
        Some(SIDE_OBSERVER)
    );
    assert_eq!(join(&mut host, 4, "host", None).side(), Some(0));
}

#[test]
fn all_bot_sides_stay_unavailable_even_in_fallbacks() {
    for source in ["units", "script", "sandbox"] {
        let mut world = World::new(1, Map::open(64, 64), scenario::m1_classes());
        let class = scenario::CLASS_PIKEMAN;
        let pos = Map::tile_center(16, 16);
        let mut commands = Vec::new();
        // Слоты 0 и 1 существуют только в песочнице. Если фильтрация
        // сработает слишком рано, остальные случаи свалятся в песочницу.
        if source == "sandbox" {
            world.set_bot(0, true);
            world.set_bot(1, true);
        } else if source == "units" {
            world.set_bot(2, true);
            world.spawn(2, class, pos);
        } else {
            world.set_bot(2, true);
            for owner in [2, sim::MAX_PLAYERS as u8] {
                commands.push((0, Command::Spawn { owner, class, pos }));
            }
        }
        let mut host = HostSession::new(world, commands, HostConfig::default());
        assert_eq!(
            join(&mut host, 1, "guest", None).side(),
            Some(SIDE_OBSERVER),
            "{source}"
        );
    }
}

#[test]
fn reconnect_cannot_cross_match_boundary() {
    let mut first = start(None);
    first.set_session_id(1);
    let mut guest = join(&mut first, 2, "guest", Some(1));
    guest.on_disconnected();
    assert!(!guest.closed());
    let mut second = start(None);
    second.set_session_id(2);
    second.on_connect(3);
    guest.on_connected();
    for msg in guest.drain_outbox() {
        second.on_msg(3, msg);
    }
    for (_, msg) in second.drain_outbox() {
        guest.on_msg(msg);
    }
    assert!(matches!(guest.state(), ClientState::Refused(_)));
    assert_eq!(second.guests().count(), 0);
}

#[test]
fn closing_warning_is_terminal_on_disconnect_or_timeout() {
    for disconnect in [true, false] {
        let mut host = start(None);
        let mut guest = join(&mut host, 2, "guest", Some(1));
        guest.on_msg(HostMsg::PendingClosing);
        assert!(guest.closing() && guest.input_stopped());
        guest.poll(1_000);
        guest.on_msg(HostMsg::SnapshotBegin {
            tick: 0,
            total_bytes: 2,
            chunks: 1,
        });
        guest.poll(30_999);
        assert!(guest.closing());
        guest.on_msg(HostMsg::PendingClosing);
        if disconnect {
            guest.on_disconnected();
        } else {
            guest.poll(31_000);
        }
        assert!(guest.closed() && !guest.closing());
        assert!(guest.state().is_terminal());
        assert!(guest.world().is_none());
        assert!(guest.final_replay().is_err());
        assert_eq!(guest.drain_outbox(), [net::ClientMsg::ClosedAck]);
        guest.on_connected();
        assert!(guest.drain_outbox().is_empty());
    }
}

#[test]
fn closing_warning_replaces_an_existing_loading_deadline() {
    let mut host = start(None);
    let mut guest = join(&mut host, 2, "guest", Some(1));
    guest.on_msg(HostMsg::SnapshotBegin {
        tick: 0,
        total_bytes: 2,
        chunks: 1,
    });
    guest.poll(0);
    assert_eq!(guest.state(), ClientState::Loading);
    guest.on_msg(HostMsg::PendingClosing);
    guest.poll(29_999);
    for now in [30_000, 59_998] {
        guest.poll(now);
        assert_eq!(guest.state(), ClientState::Loading);
        assert!(guest.closing() && !guest.closed());
    }
    guest.poll(59_999);
    assert!(guest.closed() && guest.state().is_terminal());
    assert_eq!(guest.drain_outbox(), [net::ClientMsg::ClosedAck]);
}

#[test]
fn snapshot_fence_requires_protocol_nine() {
    for proto in [7, 8] {
        let mut host = start(None);
        host.on_connect(1);
        host.on_msg(
            1,
            net::ClientMsg::Hello {
                session: None,
                proto,
                replay_version: sim::replay::REPLAY_VERSION,
                name: "old".into(),
                side_hint: Some(1),
            },
        );
        assert!(matches!(
            host.drain_outbox().as_slice(),
            [(1, HostMsg::Refuse { .. })]
        ));
        assert_eq!(host.guests().count(), 0);
    }
    let fence = HostMsg::SnapshotFence { serial: 17 };
    assert_eq!(HostMsg::decode(&fence.encode().unwrap()).unwrap(), fence);
    let ack = net::ClientMsg::SnapshotAck { serial: 17 };
    assert_eq!(net::ClientMsg::decode(&ack.encode().unwrap()).unwrap(), ack);
    let warning = HostMsg::PendingClosing.encode().unwrap();
    assert_eq!(HostMsg::decode(&warning).unwrap(), HostMsg::PendingClosing);
    assert_eq!(net::PROTO_VERSION, 9);
}

#[test]
fn closing_validates_world_and_drops_partial_replay() {
    for case in 0..4 {
        let mut host = start(None);
        let mut guest = join(&mut host, 2, "guest", Some(1));
        guest.on_msg(HostMsg::Closing {
            tick: host.world().tick,
            hash: sim::snapshot::state_hash(host.world()) ^ u64::from(case == 0),
            replay: case != 1,
        });
        if case >= 2 {
            assert!(guest.closing());
            guest.on_msg(HostMsg::ReplayChunk {
                id: 0,
                offset: 0,
                total: 65537,
                hash: 0,
                bytes: vec![0; 24 * 1024],
            });
            assert!(guest.closing());
            if case == 2 {
                guest.on_disconnected();
            } else {
                guest.poll(16000);
            }
        }
        assert!(guest.closed());
        assert_eq!(guest.world().is_some(), case != 0);
        assert!(guest.final_replay().is_err());
        assert!(guest.request_replay().is_err());
        assert!(guest.drain_outbox().contains(&net::ClientMsg::ClosedAck));
        guest.on_connected();
        assert!(guest.drain_outbox().is_empty());
    }
}
