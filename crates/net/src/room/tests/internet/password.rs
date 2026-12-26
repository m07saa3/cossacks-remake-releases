use super::*;

const PASSWORD: &str = "Казаки 123";

fn password_room(port: u16) -> RoomHost {
    let start = Instant::now();
    let host = RoomHost::new(
        UdpServerTransport::password_loopback(port, PASSWORD).unwrap(),
        "host".into(),
        vec![7],
    )
    .unwrap();
    eprintln!("Регистрация комнаты: {:?}", start.elapsed());
    assert!(host.password_enabled());
    assert!(host.invitation_code(1).is_none());
    host
}

fn invitation(port: u16, password: &str, name: &str, path: &std::path::Path) -> Invitation {
    Invitation::loopback_password(port, password, name, path.into()).unwrap()
}

fn join(port: u16, password: &str, name: &str, path: &std::path::Path) -> RoomGuest {
    RoomGuest::invited(invitation(port, password, name, path), name.into()).unwrap()
}

fn status(host: &mut RoomHost, guest: &mut RoomGuest) -> GuestStatus {
    let mut result = GuestStatus::Connecting;
    until(|| {
        host.poll();
        result = guest.poll();
        result != GuestStatus::Connecting
    });
    result
}

// Stop between ticket issuance and the lobby request. This makes the order of
// two grants independent of the order in which the host admits the guests.
fn connect_without_join(host: &mut RoomHost, guest: &mut RoomGuest) {
    until(|| {
        host.poll();
        guest
            .transport
            .poll()
            .iter()
            .any(|event| matches!(event, TransportEvent::Connected(_)))
    });
}

fn request_join(guest: &mut RoomGuest) {
    send(
        &mut guest.transport,
        0,
        Request::Join(sim::replay::REPLAY_VERSION, guest.name.clone()),
    );
    guest.transport.flush();
}

#[test]
fn wrong_password_duplicate_name_and_fresh_room() {
    let profile = Profile::new();
    let mut host = password_room(0);
    let port = host.local_addr().port();
    let mut wrong = join(port, "неверно", "guest", &profile.0);
    assert_eq!(
        status(&mut host, &mut wrong),
        GuestStatus::Refused("Неверный пароль".into())
    );
    assert!(!profile.0.exists());
    assert!(host.members.is_empty());
    let mut guest = join(port, PASSWORD, "guest", &profile.0);
    assert_eq!(status(&mut host, &mut guest), GuestStatus::Lobby);
    assert_eq!(guest.password_persisted(), Some(cfg!(windows)));
    let mut duplicate = join(port, PASSWORD, "guest", &profile.0.join("other"));
    assert_eq!(
        status(&mut host, &mut duplicate),
        GuestStatus::Refused("Имя занято или нет доступа к месту".into())
    );
    assert_eq!(host.members.len(), 1);
    drop(guest);
    drop(host);
    let mut host = password_room(port);
    let mut guest = join(port, PASSWORD, "guest", &profile.0);
    assert_eq!(status(&mut host, &mut guest), GuestStatus::Lobby);
}

#[test]
fn cancelled_login_allows_immediate_retry() {
    let profile = Profile::new();
    let mut host = password_room(0);
    let port = host.local_addr().port();
    let mut guest = join(port, PASSWORD, "guest", &profile.0);
    connect_without_join(&mut host, &mut guest);
    drop(guest);
    assert!(host.members.is_empty());
    assert!(!profile.0.exists());
    let mut guest = join(port, PASSWORD, "guest", &profile.0);
    assert_eq!(status(&mut host, &mut guest), GuestStatus::Lobby);
}

#[test]
fn rejected_grant_cannot_replace_the_admitted_guests_profile() {
    let profile = Profile::new();
    let mut host = password_room(0);
    let port = host.local_addr().port();
    let mut first = join(port, PASSWORD, "guest", &profile.0);
    connect_without_join(&mut host, &mut first);
    let mut second = join(port, PASSWORD, "guest", &profile.0);
    connect_without_join(&mut host, &mut second);
    assert!(host.members.is_empty());
    assert!(!profile.0.exists());

    request_join(&mut first);
    assert_eq!(status(&mut host, &mut first), GuestStatus::Lobby);
    assert_eq!(first.password_persisted(), Some(cfg!(windows)));
    request_join(&mut second);
    assert_eq!(
        status(&mut host, &mut second),
        GuestStatus::Refused("Имя или приглашение уже занято".into())
    );
    assert_eq!(host.members.len(), 1);
    let peer = *host.members.keys().next().unwrap();
    let original = first.transport.invitation().unwrap();
    drop(second);

    // Keep the seat frozen as in a match, then reopen the profile on a new socket.
    host.transport.password_room().unwrap().freeze();
    drop(first);
    let mut next = if cfg!(windows) {
        join(port, PASSWORD, "guest", &profile.0)
    } else {
        RoomGuest::invited(original, "guest".into()).unwrap()
    };
    let mut restored = None;
    until(|| {
        for event in host.transport.poll() {
            if let TransportEvent::Connected(id) = event {
                restored = Some(id);
            }
        }
        next.transport.poll();
        restored.is_some()
    });
    let restored = restored.unwrap();
    assert_eq!(restored >> 8, peer >> 8);
    assert_ne!(restored, peer);
    assert_eq!(next.password_persisted(), Some(cfg!(windows)));
}

#[test]
fn ten_guests_behind_one_ipv4_can_join_and_retry() {
    let profile = Profile::new();
    let mut host = password_room(0);
    let port = host.local_addr().port();
    let mut guests: Vec<_> = (0..10)
        .map(|i| join(port, PASSWORD, &format!("guest{i}"), &profile.0))
        .collect();
    until(|| {
        host.poll();
        for guest in &mut guests {
            guest.poll();
        }
        guests
            .iter()
            .all(|guest| guest.status == GuestStatus::Lobby)
    });
    assert_eq!(host.members.len(), 10);
    assert_eq!(
        host.state.slots.iter().filter(|s| s.playing()).count(),
        PLAYERS
    );
    for _ in 0..3 {
        drop(guests.pop());
        until(|| {
            host.poll();
            for guest in &mut guests {
                guest.poll();
            }
            host.members.len() == 9
        });
        let mut retry = join(port, PASSWORD, "guest9", &profile.0);
        assert_eq!(status(&mut host, &mut retry), GuestStatus::Lobby);
        guests.push(retry);
    }
}

#[cfg(windows)]
#[test]
fn password_rejoin_child() {
    let Some(port) = std::env::var_os("CR_TEST_PASSWORD_PORT") else {
        return;
    };
    let profile = std::env::var_os("CR_TEST_PASSWORD_PROFILE").unwrap();
    let mut guest = join(
        port.to_str().unwrap().parse().unwrap(),
        PASSWORD,
        "guest",
        std::path::Path::new(&profile),
    );
    until(|| guest.poll() == GuestStatus::Match);
    assert_eq!(guest.password_persisted(), Some(true));
}

#[test]
fn in_memory_rejoin_when_profile_is_unavailable() {
    let profile = Profile::new();
    std::fs::write(&profile.0, b"not a directory").unwrap();
    let mut host = password_room(0);
    let mut guest = join(host.local_addr().port(), PASSWORD, "guest", &profile.0);
    assert_eq!(status(&mut host, &mut guest), GuestStatus::Lobby);
    assert_eq!(guest.password_persisted(), Some(false));
    let ticket = guest.transport.invitation().unwrap();
    assert!(RoomGuest::invited(ticket.clone(), "other".into()).is_err());
    let mut next = UdpClientTransport::connect_invited(ticket).unwrap();
    until(|| {
        host.poll();
        next.poll()
            .iter()
            .any(|e| matches!(e, TransportEvent::Connected(_)))
    });
    std::fs::remove_file(&profile.0).unwrap();
}

#[test]
fn two_players_match_rejoin_and_hash() {
    match_rejoin(None);
}

#[test]
fn two_routes_one_match_and_rejoin() {
    let relay = std::net::UdpSocket::bind(std::net::SocketAddr::from(([127, 0, 0, 2], 0))).unwrap();
    match_rejoin(Some(relay));
}

fn match_rejoin(relay: Option<std::net::UdpSocket>) {
    let profile = Profile::new();
    let mut room = if let Some(socket) = &relay {
        RoomHost::new(
            UdpServerTransport::password_loopback_relay(socket.local_addr().unwrap(), PASSWORD)
                .unwrap(),
            "host".into(),
            vec![7],
        )
        .unwrap()
    } else {
        password_room(0)
    };
    let addr = room.local_addr();
    let port = room.local_addr().port();
    let mut a = join(port, PASSWORD, "guest", &profile.0);
    let (_stop, stopped) = std::sync::mpsc::channel::<()>();
    let mut b = if let Some(socket) = relay {
        let via = socket.local_addr().unwrap();
        let invitation =
            Invitation::relay_password(via, PASSWORD, "second", profile.0.clone()).unwrap();
        // A one-client UDP forwarder models a second route without binding
        // any external interface. The host still has one socket and session.
        socket
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        std::thread::spawn(move || {
            let mut client = None;
            let mut buf = [0; 2048];
            while stopped.try_recv() == Err(std::sync::mpsc::TryRecvError::Empty) {
                let Ok((n, from)) = socket.recv_from(&mut buf) else {
                    continue;
                };
                let to = if from == addr {
                    client.unwrap()
                } else {
                    client = Some(from);
                    addr
                };
                socket.send_to(&buf[..n], to).unwrap();
            }
        });
        RoomGuest::invited(invitation, "second".into()).unwrap()
    } else {
        join(port, PASSWORD, "second", &profile.0)
    };
    until(|| {
        room.poll();
        a.poll() == GuestStatus::Lobby
            && b.poll() == GuestStatus::Lobby
            && a.state() == room.state()
            && b.state() == room.state()
    });
    assert_ne!(a.index(), b.index());
    assert!(a.state().slots[a.index()].playing());
    assert!(b.state().slots[b.index()].playing());
    assert!(a.ready() && b.ready());
    until(|| {
        room.poll();
        a.poll();
        b.poll();
        room.state().can_start()
    });
    let mut world = World::new(1, Map::open(64, 64), scenario::m1_classes());
    for owner in 0..3 {
        world.spawn(owner, 0, sim::V2::from_int(8 + i32::from(owner) * 10, 8));
    }
    let mut host = HostSession::new(world, vec![], HostConfig::default()).with_local_host();
    let mut server = room.start().ok().unwrap().attach(&mut host).unwrap();
    until(|| {
        server.poll();
        server.flush();
        a.poll() == GuestStatus::Match && b.poll() == GuestStatus::Match
    });
    let mut socket = a.into_transport();
    let ticket = socket.invitation().unwrap();
    let mut client = ClientSession::from_transport("guest", None, &socket);
    let mut second_socket = b.into_transport();
    let second_ticket = second_socket.invitation().unwrap();
    let mixed = ticket.address() != second_ticket.address();
    let mut second = ClientSession::from_transport("second", None, &second_socket);
    let link = LocalHostLink::default();
    server.authorize_local(&link);
    let mut local = UdpClientTransport::connect_with_host(addr, Some(&link)).unwrap();
    let mut player = ClientSession::new("host", Some(0));
    until(|| {
        exchange(&mut server, &mut host, &mut local, &mut player, &link);
        player.state() == ClientState::Live
    });
    assert_eq!(player.side(), Some(0));
    until(|| {
        exchange(&mut server, &mut host, &mut socket, &mut client, &link);
        exchange(
            &mut server,
            &mut host,
            &mut second_socket,
            &mut second,
            &link,
        );
        client.state() == ClientState::Live && second.state() == ClientState::Live
    });
    let side = client.side();
    assert_ne!(side, second.side());
    assert_ne!(second.side(), Some(SIDE_OBSERVER));
    host.advance(0);
    until(|| {
        exchange(
            &mut server,
            &mut host,
            &mut second_socket,
            &mut second,
            &link,
        );
        second.world().unwrap().tick == host.world().tick
    });
    assert_eq!(
        state_hash(second.world().unwrap()),
        state_hash(host.world())
    );
    if mixed {
        let second_side = second.side();
        drop(second_socket);
        let mut second_socket = UdpClientTransport::connect_invited(second_ticket).unwrap();
        let mut resumed = ClientSession::new("second", None);
        until(|| {
            exchange(
                &mut server,
                &mut host,
                &mut second_socket,
                &mut resumed,
                &link,
            );
            resumed.state() == ClientState::Live
                && resumed.world().unwrap().tick == host.world().tick
        });
        assert_eq!(resumed.side(), second_side);
        assert_eq!(
            state_hash(resumed.world().unwrap()),
            state_hash(host.world())
        );
    }
    drop(socket);
    drop(client);
    let mut impostor = join(port, PASSWORD, "guest", &profile.0.join("other"));
    until(|| {
        for event in server.poll() {
            if let TransportEvent::Disconnected(peer) = event {
                host.on_disconnect(peer);
            }
        }
        matches!(impostor.poll(), GuestStatus::Refused(_))
    });
    let mut socket = UdpClientTransport::connect_invited(ticket).unwrap();
    let mut client = ClientSession::new("guest", None);
    until(|| {
        exchange(&mut server, &mut host, &mut socket, &mut client, &link);
        client.state() == ClientState::Live && client.world().unwrap().tick == host.world().tick
    });
    assert_eq!(client.side(), side);
    assert_eq!(
        state_hash(client.world().unwrap()),
        state_hash(host.world())
    );
    #[cfg(windows)]
    {
        drop(socket);
        drop(client);
        let mut process = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("room::tests::internet::password::password_rejoin_child")
            .env("CR_TEST_PASSWORD_PORT", port.to_string())
            .env("CR_TEST_PASSWORD_PROFILE", &profile.0)
            .spawn()
            .unwrap();
        until(|| {
            for event in server.poll() {
                if let TransportEvent::Disconnected(peer) = event {
                    host.on_disconnect(peer);
                }
            }
            process.try_wait().unwrap().is_some_and(|status| {
                assert!(status.success());
                true
            })
        });
        let mut guest = join(port, PASSWORD, "guest", &profile.0);
        until(|| {
            for event in server.poll() {
                if let TransportEvent::Disconnected(peer) = event {
                    host.on_disconnect(peer);
                }
            }
            guest.poll() == GuestStatus::Match
        });
        let mut socket = guest.into_transport();
        let mut client = ClientSession::new("guest", None);
        until(|| {
            exchange(&mut server, &mut host, &mut socket, &mut client, &link);
            client.state() == ClientState::Live && client.world().unwrap().tick == host.world().tick
        });
        assert_eq!(client.side(), side);
        assert_eq!(
            state_hash(client.world().unwrap()),
            state_hash(host.world())
        );
    }
}
