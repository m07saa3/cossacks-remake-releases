use super::*;
use crate::{ClientMsg, HostConfig, HostMsg};
use sim::{scenario, Map, World};
mod internet;

fn host() -> RoomHost {
    RoomHost::new(
        UdpServerTransport::bind(0, false).unwrap(),
        "host".into(),
        vec![7],
    )
    .unwrap()
}

fn guest(room: &RoomHost) -> RoomGuest {
    RoomGuest::connect(room.local_addr(), "guest".into()).unwrap()
}

fn until(mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(5), "таймаут LAN");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn hello(side_hint: Option<u8>) -> ClientMsg {
    ClientMsg::Hello {
        session: None,
        proto: crate::PROTO_VERSION,
        replay_version: sim::replay::REPLAY_VERSION,
        name: "guest".into(),
        side_hint,
    }
}

fn game() -> HostSession {
    HostSession::new(
        World::new(1, Map::open(64, 64), scenario::m1_classes()),
        vec![],
        HostConfig::default(),
    )
    .with_local_host()
}

#[test]
fn exhausted_invitation_is_visible_and_does_not_retry() {
    let mut client = crate::ClientSession::new("guest", None);
    client.refuse_connection("Приглашение исчерпано".into());
    client.on_connected();
    assert!(
        matches!(client.state(),crate::ClientState::Refused(reason) if &*reason=="Приглашение исчерпано")
    );
    assert!(client.drain_outbox().is_empty());
}

#[test]
fn internet_name_and_invitation_must_match_the_original_seat() {
    let mut host = game();
    let peer = 1u64 << 56;
    host.bind_room(BTreeMap::from([(peer, (1, "guest".into()))]), true)
        .unwrap();
    host.internet_names = Some(BTreeMap::from([(peer >> 8, "guest".into())]));
    host.enable_lan_migration(28, 0);
    for (p, hint) in [(2u64 << 56, None), (peer + 256, None), (peer, Some(0))] {
        host.on_connect(p);
        host.on_msg(p, hello(hint));
        assert!(host
            .drain_outbox()
            .iter()
            .any(|(_, m)| matches!(m, HostMsg::Refuse { .. })));
    }
    host.on_msg(peer, hello(None));
    let out = host.drain_outbox();
    assert!(out
        .iter()
        .any(|(_, m)| matches!(m, HostMsg::Welcome { side: 1, .. })));
    assert!(!out
        .iter()
        .any(|(_, m)| matches!(m, HostMsg::MigrationAvailable)));
    host.on_disconnect(peer);
    host.on_connect(peer + 1);
    host.on_msg(peer + 1, hello(None));
    assert!(host
        .drain_outbox()
        .iter()
        .any(|(_, m)| matches!(m, HostMsg::Welcome { side: 1, .. })));
}

#[test]
fn only_members_change_their_own_settings_and_ready_refers_to_a_revision() {
    fn resource<T: Send + Sync>() {}
    resource::<RoomHost>();
    resource::<RoomGuest>();
    let mut h = host();
    let v = sim::replay::REPLAY_VERSION;
    h.set_exp1(false);
    assert!(h.state.can_start());
    assert!(h.join(1, v + 1, "x".into()).is_err());
    h.join(1, v, "a".into()).unwrap();
    h.join(2, v, "b".into()).unwrap();
    let edit = |cid, team, color| Request::Edit { cid, team, color };
    let initial = h.state.clone();
    // Ни чужой слот, ни служебная нация, ни цвет хоста не проходят.
    h.request(99, edit(2, 4, 4));
    h.request(2, edit(12, 4, 4));
    h.request(2, edit(21, 4, 4));
    h.request(2, edit(20, 4, 0));
    h.request(2, edit(20, 14, 4));
    assert!(!h.edit(1, RoomSlot::empty(1)));
    assert_eq!(h.state, initial);
    h.request(1, Request::Ready(initial.revision));
    h.request(2, edit(20, 15, 4));
    assert!(!h.state.slots[1].ready);
    assert_eq!(h.state.slots[2].cid, 20);
    assert_eq!(h.state.slots[2].team, 15);
    assert_eq!(h.state.slots[2].color, 4);
    assert_eq!(h.state.slots[1], initial.slots[1]);
    h.request(1, Request::Ready(initial.revision));
    assert!(!h.state.slots[1].ready);
    for id in 1..=2 {
        h.request(id, Request::Ready(h.state.revision));
    }
    assert!(h.state.can_start());
    assert!(h.options(vec![8]));
    assert!(!h.state.can_start());
    assert!(h.kick(1));
    assert!(h.join(1, v, "a".into()).is_err());
    assert!(!h.kick(0));
}

#[test]
fn single_player_can_start_alone_or_with_ready_spectator() {
    assert!(host().start().is_ok());
    let mut h = host();
    h.join(1, sim::replay::REPLAY_VERSION, "watcher".into())
        .unwrap();
    h.request(
        1,
        Request::Edit {
            cid: SPECTATOR,
            team: 0,
            color: 1,
        },
    );
    assert!(!h.state.slots[1].playing());
    assert!(!h.state.can_start());
    h.request(1, Request::Ready(h.state.revision));
    let mut session = game();
    let _transport = h.start().ok().unwrap().attach(&mut session).unwrap();
    session.on_msg(1, hello(Some(0)));
    assert!(matches!(
        session.drain_outbox().first(),
        Some((
            1,
            HostMsg::Welcome {
                side: SIDE_OBSERVER,
                ..
            }
        ))
    ));
}

#[test]
fn observing_host_keeps_zero_reserved_and_needs_a_player() {
    let mut h = host();
    assert!(h.edit(
        0,
        RoomSlot {
            cid: SPECTATOR,
            ..h.state.slots[0].clone()
        }
    ));
    assert!(!h.state.can_start());
    h.join(1, sim::replay::REPLAY_VERSION, "player".into())
        .unwrap();
    assert!(h.state.valid_for(1));
    h.request(1, Request::Ready(h.state.revision));
    assert!(h.state.can_start());
    let mut session = game();
    let _transport = h.start().ok().unwrap().attach(&mut session).unwrap();
    for peer in [5, 6] {
        session.register_peer(peer, true);
        session.on_msg(peer, hello(Some(1)));
        assert!(matches!(
            session.drain_outbox().first(),
            Some((p, HostMsg::Welcome { side: SIDE_OBSERVER, .. })) if *p == peer
        ));
        session.on_disconnect(peer);
    }
    session.on_msg(2, hello(Some(0)));
    assert!(matches!(
        session.drain_outbox().first(),
        Some((2, HostMsg::Refuse { .. }))
    ));
    session.on_msg(1, hello(Some(0)));
    assert!(matches!(
        session.drain_outbox().first(),
        Some((1, HostMsg::Welcome { side: 1, .. }))
    ));
}

#[test]
fn closed_rows_bots_and_spectators() {
    let mut h = host();
    assert!(h.edit(
        1,
        RoomSlot {
            closed: true,
            ..RoomSlot::empty(1)
        }
    ));
    assert!(h.edit(
        2,
        RoomSlot {
            exists: true,
            ai: true,
            ai_difficulty: 4,
            ..RoomSlot::empty(2)
        }
    ));
    for peer in 3..=10 {
        h.join(peer, sim::replay::REPLAY_VERSION, format!("peer{peer}"))
            .unwrap();
        assert_eq!(h.members[&peer], peer as usize);
        assert_eq!(h.state.slots[peer as usize].playing(), peer <= 8);
    }
    h.request(
        10,
        Request::Edit {
            cid: 2,
            team: 1,
            color: 10,
        },
    );
    assert_eq!(h.state.slots[10].cid, SPECTATOR);
    assert!(!h.state.can_start());
    h.leave(4);
    h.request(
        10,
        Request::Edit {
            cid: 2,
            team: 1,
            color: 10,
        },
    );
    assert!(h.state.slots[10].playing());
    assert!(!h.state.slots[4].exists);
    assert!(h.state.valid_for(10));
}

#[test]
fn loopback_ready_chat_match_and_rejoin() {
    let mut h = host();
    let mut g = guest(&h);
    until(|| {
        h.poll();
        g.poll() == GuestStatus::Lobby
    });
    assert_eq!(g.index(), 1);
    assert_eq!(g.state(), h.state());
    assert!(!h.state.can_start());
    let mut row = g.state.slots[1].clone();
    row.cid = 7;
    row.team = 1;
    row.name = "renamed".into();
    row.ai = true;
    assert!(g.edit(row));
    assert!(g.chat("hello".into()));
    until(|| {
        h.poll();
        g.poll();
        !g.state.chat.is_empty()
    });
    assert_eq!(g.state.chat[0], ("guest".into(), "hello".into()));
    assert!(!g.state.slots[1].ai);
    assert_eq!(g.state.slots[1].cid, 7);
    assert!(g.ready());
    until(|| {
        h.poll();
        g.poll();
        g.state.can_start()
    });
    let mut session = game();
    let mut server = h.start().ok().unwrap().attach(&mut session).unwrap();
    // Даже до Hello участника его слот недоступен через прямой вход.
    session.on_msg(33, hello(Some(1)));
    assert!(matches!(
        session.drain_outbox().as_slice(),
        [(33, HostMsg::Refuse { .. })]
    ));
    until(|| {
        server.poll();
        server.flush();
        g.poll() == GuestStatus::Match
    });
    let mut client = g.into_transport();
    let mut peer = None;
    until(|| {
        for event in client.poll() {
            if matches!(event, TransportEvent::Connected(_)) {
                // Подсказка на сторону 0 не перебивает согласованную сторону.
                client.send(0, hello(Some(0)).encode().unwrap());
            }
        }
        client.flush();
        for event in server.poll() {
            if let TransportEvent::Message(p, bytes) = event {
                session.on_msg(p, ClientMsg::decode(&bytes).unwrap());
                peer = Some(p);
            }
        }
        server.flush();
        peer.is_some()
    });
    let p = peer.unwrap();
    assert!(
        matches!(session.drain_outbox().first(),Some((id,HostMsg::Welcome{side:1,..})) if *id==p)
    );
    session.on_disconnect(p);
    session.on_msg(44, hello(None));
    assert!(matches!(
        session.drain_outbox().first(),
        Some((44, HostMsg::Welcome { side: 1, .. }))
    ));
}

#[test]
fn guest_leaves_or_host_closes_room() {
    let mut h = host();
    let mut g = guest(&h);
    until(|| {
        h.poll();
        g.poll() == GuestStatus::Lobby
    });
    drop(g);
    until(|| {
        h.poll();
        !h.state.slots[1].exists
    });
    let mut g = guest(&h);
    until(|| {
        h.poll();
        g.poll() == GuestStatus::Lobby
    });
    drop(h);
    until(|| g.poll() == GuestStatus::Disconnected);
}

#[test]
fn reconnect_before_first_welcome_stays_in_original_match() {
    for restart in [false, true] {
        let mut h = host();
        let addr = h.local_addr();
        let mut g = guest(&h);
        until(|| {
            h.poll();
            g.poll() == GuestStatus::Lobby
        });
        assert!(g.ready());
        until(|| {
            h.poll();
            g.poll();
            g.state.can_start()
        });
        let mut session = game();
        let mut server = h.start().ok().unwrap().attach(&mut session).unwrap();
        until(|| {
            server.poll();
            server.flush();
            g.poll() == GuestStatus::Match
        });
        let socket = g.into_transport();
        let mut client = crate::ClientSession::from_transport("guest", None, &socket);
        drop(socket);
        client.on_disconnected();
        until(|| {
            server.poll().into_iter().any(|event| {
                if let TransportEvent::Disconnected(p) = event {
                    session.on_disconnect(p);
                    return true;
                }
                false
            })
        });
        if restart {
            drop(server);
            server = UdpServerTransport::bind(addr.port(), false).unwrap();
            session = game();
            server.identify_match(&mut session);
        }
        let mut socket = UdpClientTransport::connect(addr).unwrap();
        until(|| {
            for event in socket.poll() {
                match event {
                    TransportEvent::Connected(_) => client.on_connected(),
                    TransportEvent::Message(_, bytes) => {
                        client.on_msg(HostMsg::decode(&bytes).unwrap())
                    }
                    TransportEvent::Disconnected(_) => panic!("обрыв при возврате"),
                }
            }
            for msg in client.drain_outbox() {
                socket.send(0, msg.encode().unwrap());
            }
            socket.flush();
            for event in server.poll() {
                match event {
                    TransportEvent::Connected(p) => session.on_connect(p),
                    TransportEvent::Message(p, bytes) => {
                        session.on_msg(p, ClientMsg::decode(&bytes).unwrap())
                    }
                    TransportEvent::Disconnected(p) => session.on_disconnect(p),
                }
            }
            for (peer, msg) in session.drain_outbox() {
                server.send(peer, msg.encode().unwrap());
            }
            server.flush();
            client.side().is_some() || client.state().is_terminal()
        });
        if restart {
            assert_eq!(
                client.state(),
                crate::ClientState::Refused("Матч уже закрыт".into())
            );
        } else {
            assert_eq!(client.side(), Some(1));
        }
    }
}

#[test]
fn active_server_redirects_to_match_without_room() {
    let mut server = UdpServerTransport::bind(0, false).unwrap();
    let mut g = RoomGuest::connect(server.local_addr(), "late".into()).unwrap();
    let mut answered = false;
    until(|| {
        for ev in server.poll() {
            if let TransportEvent::Message(p, bytes) = ev {
                answered = answer_probe(&mut server, p, &bytes);
            }
        }
        server.flush();
        g.poll() == GuestStatus::Match
    });
    assert!(answered);
    assert_eq!(g.into_transport().room_session, Some(server.session));
    assert!(!answer_probe(
        &mut server,
        0,
        &hello(None).encode().unwrap()
    ));
}
