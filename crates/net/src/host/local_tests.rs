//! Стартовая карта реплея и резерв локального клиента.
use super::*;
use sim::{scenario, Map};

#[test]
fn host_replay_preserves_capture_option() {
    let mut world = World::new(1, Map::open(24, 24), scenario::m1_classes());
    world.set_capture_option(2);
    let host = HostSession::new(world, vec![], HostConfig::default());
    assert_eq!(host.replay().world().capture_option(), 2);
}

#[test]
fn replay_keeps_map_before_deployment_and_later_construction() {
    use sim::{BuildingClass, Footprint, V2};

    let mut map = Map::open(24, 24);
    map.set_blocked(1, 1, true);
    let house = BuildingClass::simple("aushou", 4000, Footprint::rect(2, 2));
    let mut world =
        World::new(1, map.clone(), scenario::m1_classes()).with_building_classes(vec![house]);
    world
        .place_building_forced(0, 0, V2::from_int(6, 6))
        .unwrap();
    assert_ne!(world.map, map);
    let mut host =
        HostSession::new_with_start_map(world, vec![], HostConfig::default(), map.clone());
    assert_eq!(host.replay().map, map);
    host.world
        .place_building_forced(0, 0, V2::from_int(16, 16))
        .unwrap();
    assert_eq!(host.replay().map, map);
}

#[test]
fn mine_commands_require_both_own_workers_and_own_target() {
    use sim::{BuildingClass, Footprint, V2};

    let mut mine = BuildingClass::simple("eurgol", 2500, Footprint::rect(2, 2));
    mine.peasant_absorber = 5;
    let mut world =
        World::new(1, Map::open(24, 24), scenario::m1_classes()).with_building_classes(vec![mine]);
    let own = world
        .place_building_forced(0, 0, V2::from_int(6, 6))
        .unwrap();
    let other = world
        .place_building_forced(1, 0, V2::from_int(16, 16))
        .unwrap();
    let a = world.spawn(0, 0, V2::from_int(8, 8));
    let b = world.spawn(1, 0, V2::from_int(10, 10));
    let host = HostSession::new(world, Vec::new(), HostConfig::default());
    for (units, target, permitted) in [
        (vec![a], own, true),
        (vec![a], other, false),
        (vec![a, b], own, false),
    ] {
        for cmd in [
            Command::GoInside {
                units: units.clone(),
                target,
            },
            Command::Enqueue {
                units,
                order: sim::OrderRequest::GoInside { target },
            },
        ] {
            assert_eq!(host.command_valid(&cmd, 0), permitted);
        }
    }
}

fn host() -> HostSession {
    let world = World::new(1, Map::open(24, 24), scenario::m1_classes());
    HostSession::new(world, Vec::new(), HostConfig::default())
}

fn hello(host: &mut HostSession, peer: PeerId, hint: Option<u8>) -> Vec<HostMsg> {
    named_hello(host, peer, hint, "same")
}

fn named_hello(host: &mut HostSession, peer: PeerId, hint: Option<u8>, name: &str) -> Vec<HostMsg> {
    host.on_msg(
        peer,
        ClientMsg::Hello {
            session: None,
            proto: PROTO_VERSION,
            replay_version: REPLAY_VERSION,
            name: name.into(),
            side_hint: hint,
        },
    );
    host.drain_outbox()
        .into_iter()
        .filter_map(|(id, msg)| (id == peer).then_some(msg))
        .collect()
}

fn join(host: &mut HostSession, peer: PeerId, local: bool, side: u8) {
    host.register_peer(peer, local);
    let out = hello(host, peer, None);
    assert!(matches!(out.first(), Some(HostMsg::Welcome { side: s, .. }) if *s == side));
}

#[test]
fn local_reserved_across_both_join_orders_and_disconnect() {
    for local_first in [true, false] {
        let mut h = host().with_local_host();
        assert!(matches!(
            hello(&mut h, 5, Some(0)).as_slice(),
            [HostMsg::Refuse { .. }]
        ));
        if local_first {
            join(&mut h, 1, true, 0);
            join(&mut h, 2, false, 1);
        } else {
            join(&mut h, 2, false, 1);
            join(&mut h, 1, true, 0);
        }
        assert!(matches!(
            named_hello(&mut h, 3, None, "viewer").first(),
            Some(HostMsg::Welcome {
                side: SIDE_OBSERVER,
                ..
            })
        ));
        h.on_disconnect(1);
        assert!(matches!(
            named_hello(&mut h, 4, None, "viewer").first(),
            Some(HostMsg::Welcome {
                side: SIDE_OBSERVER,
                ..
            })
        ));
        assert!(matches!(
            hello(&mut h, 5, Some(0)).as_slice(),
            [HostMsg::Refuse { .. }]
        ));
        join(&mut h, 6, true, 0);
        h.on_disconnect(2);
        join(&mut h, 7, false, 1);
    }
}

#[test]
fn late_disconnect_does_not_clear_new_local_registration() {
    let mut h = host().with_local_host();
    join(&mut h, 1, true, 0);
    join(&mut h, 2, true, 0);
    h.on_disconnect(1);
    assert_eq!(h.local_peer, Some(2));
    assert_eq!(h.slots[0].peer, Some(2));
    assert!(matches!(
        hello(&mut h, 1, Some(0)).as_slice(),
        [HostMsg::Refuse { .. }]
    ));
}

#[test]
fn dedicated_host_has_no_reservation_and_duplicate_hello_is_ignored() {
    let mut h = host();
    join(&mut h, 1, false, 0);
    h.on_connect(1);
    assert!(hello(&mut h, 1, Some(1)).is_empty());
    join(&mut h, 2, false, 1);
    h.on_disconnect(1);
    let out = hello(&mut h, 3, Some(0));
    assert!(matches!(
        out.first(),
        Some(HostMsg::Welcome { side: 0, .. })
    ));
}

#[test]
fn room_roles_and_name_collisions_are_distinct() {
    let mut h = host().with_local_host();
    h.slots.push(Slot {
        side: 2,
        peer: None,
        name: None,
    });
    h.bind_room(
        BTreeMap::from([
            (1, (1, "same".into())),
            (2, (2, "same".into())),
            (3, (SIDE_OBSERVER, "other".into())),
        ]),
        true,
    )
    .unwrap();
    join(&mut h, 1, false, 1);
    join(&mut h, 2, false, 2);
    h.on_disconnect(1);
    assert!(matches!(
        hello(&mut h, 4, None).as_slice(),
        [HostMsg::Refuse { .. }]
    ));
    assert!(matches!(
        hello(&mut h, 4, Some(1)).first(),
        Some(HostMsg::Welcome { side: 1, .. })
    ));
}

fn observer_room(player: &str, observer: &str) -> HostSession {
    let mut h = host().with_local_host();
    h.bind_room(
        BTreeMap::from([
            (1, (1, player.into())),
            (2, (SIDE_OBSERVER, observer.into())),
        ]),
        true,
    )
    .unwrap();
    h
}

#[test]
fn observer_collision_survives_disconnect_in_either_order() {
    for (first, last) in [(1, 2), (2, 1)] {
        for greeted in [false, true] {
            let mut h = observer_room("same", "same");
            if greeted {
                join(&mut h, 1, false, 1);
                join(&mut h, 2, false, SIDE_OBSERVER);
            }
            h.on_disconnect(first);
            assert!(matches!(
                hello(&mut h, 3, None).as_slice(),
                [HostMsg::Refuse { .. }]
            ));
            h.on_disconnect(last);
            assert_eq!(h.slots[1].peer, None);
            assert!(matches!(
                hello(&mut h, 4, None).as_slice(),
                [HostMsg::Refuse { .. }]
            ));
            assert!(matches!(
                hello(&mut h, 4, Some(1)).first(),
                Some(HostMsg::Welcome { side: 1, .. })
            ));
        }
    }
}

#[test]
fn observer_stays_observer_and_player_can_wait_before_first_hello() {
    let mut h = observer_room("same", "viewer");
    h.slots.push(Slot {
        side: 2,
        peer: None,
        name: None,
    });
    h.on_disconnect(2);
    assert!(matches!(
        named_hello(&mut h, 3, None, "viewer").first(),
        Some(HostMsg::Welcome {
            side: SIDE_OBSERVER,
            ..
        })
    ));
    assert!(hello(&mut h, 4, None).is_empty());
    h.on_disconnect(1);
    assert_eq!(h.slots[1].peer, Some(4));
    assert_eq!(h.slots[2].peer, None);
}

#[test]
fn observer_hello_can_reveal_a_collision_while_waiting() {
    let mut h = observer_room("same", "viewer");
    join(&mut h, 1, false, 1);
    assert!(hello(&mut h, 3, None).is_empty());
    join(&mut h, 2, false, SIDE_OBSERVER);
    h.on_disconnect(2);
    h.on_disconnect(1);
    assert_eq!(h.slots[1].peer, None);
    assert!(h
        .drain_outbox()
        .iter()
        .any(|(id, m)| *id == 3 && matches!(m, HostMsg::Refuse { .. })));
}

#[test]
fn room_bye_keeps_reservation_until_disconnect() {
    let mut h = host().with_local_host();
    h.bind_room(BTreeMap::from([(1, (1, "same".into()))]), true)
        .unwrap();
    join(&mut h, 1, false, 1);
    h.on_msg(1, ClientMsg::Bye);
    assert!(hello(&mut h, 2, None).is_empty());
    h.on_disconnect(1);
    assert_eq!(h.slots[1].peer, Some(2));
}

#[test]
fn waiting_guest_cannot_take_other_side_or_renew_deadline() {
    let mut h = host().with_local_host();
    h.slots.push(Slot {
        side: 2,
        peer: None,
        name: None,
    });
    join(&mut h, 1, false, 1);
    assert!(hello(&mut h, 2, None).is_empty());
    h.advance_with_network_time(0, 100);
    assert!(hello(&mut h, 2, Some(2)).is_empty());
    assert!(matches!(
        hello(&mut h, 3, None).as_slice(),
        [HostMsg::Refuse { .. }]
    ));
    h.advance_with_network_time(0, 20_099);
    assert!(hello(&mut h, 2, None).is_empty());
    h.advance_with_network_time(0, 20_100);
    assert!(matches!(
        h.drain_outbox().as_slice(),
        [(2, HostMsg::Refuse { .. })]
    ));
    assert_eq!(h.slots[1].peer, Some(1));
    assert!(h.slots[2].peer.is_none());
    h.on_disconnect(1);
    join(&mut h, 4, false, 1);
}

#[test]
fn waiting_guest_can_leave_and_another_can_rejoin_on_bye() {
    let mut h = host().with_local_host();
    join(&mut h, 1, false, 1);
    assert!(hello(&mut h, 2, None).is_empty());
    h.on_disconnect(2);
    assert!(hello(&mut h, 3, None).is_empty());
    h.on_msg(1, ClientMsg::Bye);
    assert_eq!(h.slots[1].peer, Some(3));
}

#[test]
fn snapshot_fence_tracks_receiver_progress_per_peer_and_transfer() {
    let world = World::new(1, Map::open(24, 24), scenario::m1_classes());
    let mut host = HostSession::new(world, vec![], HostConfig::default());
    host.checkpoint.bytes = vec![1; (SNAPSHOT_FLIGHT + 1) * SNAPSHOT_CHUNK].into();
    let drain =
        |host: &mut HostSession| host.drain_with_capacity(true, |_| (usize::MAX, usize::MAX));
    // Model the most optimistic transport-side ACKs. The application has
    // consumed nothing yet, even though there is always room to send.
    let window = |host: &mut HostSession, peer: PeerId| {
        host.send_state(peer);
        let mut chunks = 0;
        for _ in 0..=SNAPSHOT_FLIGHT {
            for (recipient, msg) in drain(host) {
                assert_eq!(recipient, peer);
                match msg {
                    HostMsg::SnapshotBegin { .. } => (),
                    HostMsg::SnapshotChunk { .. } => chunks += 1,
                    HostMsg::SnapshotFence { serial } => {
                        assert_eq!(chunks, SNAPSHOT_FLIGHT);
                        return serial;
                    }
                    _ => panic!("premature end or tail"),
                }
            }
        }
        panic!("missing receiver fence");
    };
    host.on_connect(101);
    host.on_connect(202);
    let first = window(&mut host, 101);
    assert!(drain(&mut host).is_empty());
    let next = window(&mut host, 101);
    assert_ne!(first, next);
    let other = window(&mut host, 202);
    host.on_msg(101, ClientMsg::SnapshotAck { serial: first });
    host.on_msg(202, ClientMsg::SnapshotAck { serial: next });
    assert!(drain(&mut host).is_empty());
    for (peer, serial) in [(202, other), (101, next)] {
        host.on_msg(peer, ClientMsg::SnapshotAck { serial });
        let out = drain(&mut host);
        assert!(out.iter().all(|(to, _)| *to == peer));
        assert!(out
            .iter()
            .any(|(_, msg)| matches!(msg, HostMsg::SnapshotEnd { .. })));
        host.on_msg(peer, ClientMsg::SnapshotAck { serial });
        assert!(drain(&mut host).is_empty());
    }
}

#[test]
fn pending_close_preserves_snapshot_receipts_in_both_orders() {
    for pending_first in [false, true] {
        let mut client = crate::ClientSession::new("guest", None);
        client.on_connected();
        client.drain_outbox();
        if pending_first {
            client.on_msg(HostMsg::PendingClosing);
        }
        client.on_msg(HostMsg::SnapshotFence { serial: 123 });
        if !pending_first {
            client.on_msg(HostMsg::PendingClosing);
        }
        assert_eq!(
            client.drain_outbox(),
            vec![ClientMsg::SnapshotAck { serial: 123 }]
        );
    }
}
