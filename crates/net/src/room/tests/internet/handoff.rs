use super::*;
#[cfg(windows)]
use crate::udp::saved_matches;
use sim::{Command, V2};

struct Player {
    socket: UdpClientTransport,
    session: ClientSession,
}

impl Player {
    fn new(socket: UdpClientTransport, name: &str) -> Self {
        let session = ClientSession::from_transport(name, None, &socket);
        Self { socket, session }
    }

    fn poll(&mut self, now: u64) {
        for event in self.socket.poll() {
            match event {
                TransportEvent::Connected(_) => self.session.on_connected(),
                TransportEvent::Disconnected(_) => self.session.on_disconnected(),
                TransportEvent::Message(_, bytes) => {
                    self.session.on_msg(HostMsg::decode(&bytes).unwrap())
                }
            }
        }
        self.session.poll(now);
        self.session.poll_migration();
        for msg in self.session.drain_outbox() {
            self.socket.send(0, msg.encode().unwrap());
        }
        self.socket.flush();
    }
}

fn pump(server: &mut UdpServerTransport, host: &mut HostSession, link: &LocalHostLink, now: u64) {
    for event in server.poll() {
        match event {
            TransportEvent::Connected(peer) => link.on_connect(host, server, peer),
            TransportEvent::Disconnected(peer) => host.on_disconnect(peer),
            TransportEvent::Message(peer, bytes) => {
                host.on_msg(peer, ClientMsg::decode(&bytes).unwrap())
            }
        }
    }
    host.advance(now);
    host.poll_handoff(server);
    for (peer, msg) in host.drain_outbox() {
        server.send(peer, msg.encode().unwrap());
    }
    server.flush();
}

struct Match {
    _profile: Profile,
    server: UdpServerTransport,
    host: HostSession,
    link: LocalHostLink,
    players: Vec<Player>,
    now: u64,
}

impl Match {
    fn start(count: u8, password: bool) -> Self {
        let profile = Profile::new();
        let mut room = if password {
            RoomHost::new(
                UdpServerTransport::password_loopback(0, "secret").unwrap(),
                "host".into(),
                vec![7],
            )
            .unwrap()
        } else {
            room(0)
        };
        let addr = room.local_addr();
        let mut guests = Vec::new();
        for row in 1..count {
            let name = format!("guest{row}");
            let invitation = if password {
                Invitation::loopback_password(addr.port(), "secret", &name, profile.0.clone())
                    .unwrap()
            } else {
                Invitation::loopback_code(
                    &room.invitation_code(10 - row).unwrap(),
                    profile.0.clone(),
                    addr.port(),
                )
                .unwrap()
            };
            let mut guest = RoomGuest::invited(invitation, name).unwrap();
            until(|| {
                room.poll();
                guest.poll() == GuestStatus::Lobby
            });
            guests.push(guest);
        }
        until(|| {
            room.poll();
            guests
                .iter_mut()
                .all(|g| g.poll() == GuestStatus::Lobby && g.state() == room.state())
        });
        for guest in &mut guests {
            assert!(guest.ready());
        }
        until(|| {
            room.poll();
            for guest in &mut guests {
                guest.poll();
            }
            room.state().can_start()
        });
        let mut setup = scenario::MatchSetup {
            map_size: 96,
            seed: 95,
            ..Default::default()
        };
        setup.slots[1].cid = 0;
        if count == 3 {
            let mut third = setup.slots[1];
            third.owner = 2;
            setup.slots.push(third);
        }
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
                ..Default::default()
            },
            replay.map,
        )
        .with_local_host();
        host.enable_lan_migration(28, 900);
        let mut server = room.start().ok().unwrap().attach(&mut host).unwrap();
        until(|| {
            server.poll();
            server.flush();
            guests.iter_mut().all(|g| g.poll() == GuestStatus::Match)
        });
        let link = LocalHostLink::default();
        server.authorize_local(&link);
        let mut players = vec![Player::new(
            UdpClientTransport::connect_with_host(addr, Some(&link)).unwrap(),
            "host",
        )];
        for (i, guest) in guests.into_iter().enumerate() {
            players.push(Player::new(
                guest.into_transport(),
                &format!("guest{}", i + 1),
            ));
        }
        Self {
            _profile: profile,
            server,
            host,
            link,
            players,
            now: 0,
        }
    }

    fn poll(&mut self) {
        self.now += 10;
        for player in &mut self.players {
            player.poll(self.now);
        }
        pump(&mut self.server, &mut self.host, &self.link, self.now);
    }

    fn wait_ready(&mut self, candidate: usize) {
        until(|| {
            self.poll();
            self.players[candidate].session.handoff_ready_for_test()
        });
    }

    fn transfer(&mut self) {
        std::thread::scope(|scope| {
            let host = &mut self.host;
            let server = &mut self.server;
            let exit = scope.spawn(|| host.transfer_on_exit(server));
            until(|| {
                for player in &mut self.players {
                    player.poll(self.now);
                }
                exit.is_finished()
            });
            assert!(exit.join().unwrap());
        });
        self.link
            .retain_match_return(self.host.take_match_return().unwrap());
    }

    fn promote(&mut self, candidate: usize) {
        let mut recovery = self.players[candidate].session.prepare_migration().unwrap();
        let addr = recovery.secure_address().unwrap();
        assert!(addr.ip().is_loopback());
        let name = recovery.name().to_owned();
        self.server = recovery.take_transport().unwrap();
        self.host = recovery.into_host();
        self.link = LocalHostLink::default();
        self.server.authorize_local(&self.link);
        self.players[candidate] = Player::new(
            UdpClientTransport::connect_with_host(addr, Some(&self.link)).unwrap(),
            &name,
        );
        self.now = 0;
    }
}

#[test]
fn two_transfers_and_late_guest() {
    if std::env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    let mut game = Match::start(3, false);
    game.wait_ready(1);
    let mut late = game.players.pop().unwrap();
    let invite = late.socket.invitation().unwrap();
    drop(late.socket);
    late.session.on_disconnected();
    until(|| {
        game.poll();
        game.host.guests().count() == 1
    });
    late.socket = UdpClientTransport::connect_invited(invite).unwrap();
    game.players.push(late);
    until(|| {
        game.poll();
        game.players[2].session.side() == Some(2)
    });
    game.transfer();
    let old = game.link.take_match_return().unwrap();
    let late = game.players[2].session.take_redirect().unwrap();
    game.promote(1);
    game.players[0] = Player::new(old.connect().unwrap(), old.name());
    game.players[2] = Player::new(late.connect().unwrap(), late.name());
    game.wait_ready(0);
    let hash = state_hash(game.host.world());
    game.transfer();
    let old = game.link.take_match_return().unwrap();
    let late = game.players[2].session.take_redirect().unwrap();
    game.promote(0);
    assert_eq!(state_hash(game.host.world()), hash);
    game.players[1] = Player::new(old.connect().unwrap(), old.name());
    game.players[2] = Player::new(late.connect().unwrap(), late.name());
    until(|| {
        game.poll();
        game.players
            .iter()
            .all(|p| p.session.state() == ClientState::Live)
    });
    for (i, player) in game.players.iter().enumerate() {
        assert_eq!(player.session.side(), Some(i as u8));
    }
    game.host.finish_handoff();
}

#[test]
fn guest_waits_for_confirmed_successor_after_crash() {
    if std::env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    let mut game = Match::start(3, false);
    game.wait_ready(1);
    assert!(game.players[2]
        .session
        .migration_notice()
        .unwrap()
        .contains("guest1"));
    let hash = state_hash(game.host.world());
    game.server.disconnect_all();
    until(|| {
        for p in &mut game.players {
            p.poll(game.now);
        }
        game.players[1].session.migration_available()
            && game.players[2].session.state() == ClientState::Connecting
    });
    for _ in 0..20 {
        game.players[2].poll(game.now);
        game.players[1].poll(game.now);
        assert!(game.players[2].session.take_redirect().is_none());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    game.promote(1);
    assert_eq!(state_hash(game.host.world()), hash);
    let mut entry = None;
    until(|| {
        game.poll();
        entry = game.players[2].session.take_redirect();
        entry.is_some()
    });
    let entry = entry.unwrap();
    game.players[2] = Player::new(entry.connect().unwrap(), entry.name());
    until(|| {
        game.poll();
        game.players[1..]
            .iter()
            .all(|p| p.session.state() == ClientState::Live)
    });
    assert_eq!(game.players[2].session.side(), Some(2));
    assert_eq!(
        state_hash(game.players[2].session.world().unwrap()),
        state_hash(game.players[1].session.world().unwrap())
    );
    game.host.finish_handoff();
}

#[test]
fn rejoined_only_candidate_receives_fresh_assignment() {
    if std::env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    let mut game = Match::start(2, false);
    game.wait_ready(1);
    let mut guest = game.players.pop().unwrap();
    let invite = guest.socket.invitation().unwrap();
    drop(guest.socket);
    guest.session.on_disconnected();
    until(|| {
        game.poll();
        game.host.guests().count() == 0
    });
    guest.socket = UdpClientTransport::connect_invited(invite).unwrap();
    game.players.push(guest);
    until(|| {
        game.poll();
        game.players[1].session.state() == ClientState::Live
            && game.players[1].session.handoff_ready_for_test()
    });
    game.transfer();
    assert!(game.players[1].session.prepare_migration().is_ok());
}

#[test]
fn surrender_before_crash_with_two_survivors() {
    if std::env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    let mut game = Match::start(3, false);
    game.wait_ready(1);
    // The last batch arrived, but the connection failed before Cancel.
    let candidate = &mut game.players[1].session;
    let tick = candidate.world().unwrap().tick;
    candidate.on_msg(HostMsg::Batch {
        tick,
        cmds: vec![Command::Surrender { owner: 0 }],
    });
    candidate.poll(game.now);
    assert!(!candidate.world().unwrap().match_over());
    assert_ne!(candidate.world().unwrap().victory(0), sim::Victory::None);
    candidate.on_disconnected();
    assert_eq!(candidate.migration_error(), Some("Ведущий выбыл из матча"));
    assert!(candidate.prepare_migration().is_err());
    assert!(!candidate.migration_available());
}

#[cfg(windows)]
#[test]
fn failed_dpapi_keeps_local_return_in_process() {
    if std::env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    if std::env::var_os("CR_TEST_MATCH_DPAPI_FAILURE").is_none() {
        let profile = Profile::new();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "room::tests::internet::handoff::failed_dpapi_keeps_local_return_in_process",
            ])
            .env("APPDATA", &profile.0)
            .env("CR_TEST_MATCH_DPAPI_FAILURE", "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let mut game = Match::start(2, false);
    game.wait_ready(1);
    assert!(game.players[0]
        .session
        .migration_notice()
        .unwrap()
        .contains("только до закрытия"));
    game.transfer();
    assert!(saved_matches().unwrap().is_empty());
    let entry = game.link.take_match_return().unwrap();
    assert!(game.link.take_match_return().is_none());
    game.promote(1);
    game.players[0] = Player::new(entry.connect().unwrap(), entry.name());
    until(|| {
        game.poll();
        game.players[0].session.state() == ClientState::Live
    });
    assert_eq!(game.players[0].session.side(), Some(0));
    game.host.finish_handoff();
}

#[test]
fn secure_exit_restarts_with_same_hash_and_old_host_right() {
    if std::env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    let mut game = Match::start(3, true);
    until(|| {
        game.poll();
        game.host.world().tick > 5 && game.players[1].session.handoff_ready_for_test()
    });
    let tick = game.host.world().tick;
    let hash = state_hash(game.host.world());
    let mut players = game.players;
    let mut host = game.host;
    let mut server = game.server;
    std::thread::scope(|scope| {
        let exit = scope.spawn(|| host.transfer_on_exit(&mut server));
        until(|| {
            for player in &mut players {
                player.poll(game.now);
            }
            exit.is_finished()
        });
        assert!(exit.join().unwrap());
    });
    assert!(players[1].session.migration_committed());
    assert!(!players[2].session.migration_available());
    let mut recovery = players[1].session.prepare_migration().unwrap();
    assert_eq!(recovery.tick(), tick);
    assert_eq!(recovery.side(), 1);
    assert_eq!(recovery.tick_rate(), 28);
    assert_eq!(recovery.ticks(), 900);
    let addr = recovery.secure_address().unwrap();
    let mut server = recovery.take_transport().unwrap();
    let mut host = recovery.into_host();
    assert_eq!(hash, state_hash(host.world()));
    let link = LocalHostLink::default();
    server.authorize_local(&link);
    let mut new = Player::new(
        UdpClientTransport::connect_with_host(addr, Some(&link)).unwrap(),
        "guest1",
    );
    let entry = players[2].session.take_redirect().unwrap();
    let mut second = Player::new(entry.connect().unwrap(), "guest2");
    let mut impostor = Player::new(entry.connect().unwrap(), "host");
    until(|| {
        new.poll(game.now);
        second.poll(game.now);
        impostor.poll(game.now);
        pump(&mut server, &mut host, &link, 0);
        new.session.state() == ClientState::Live
            && second.session.state() == ClientState::Live
            && impostor.session.state().is_terminal()
    });
    assert_eq!(new.session.side(), Some(1));
    assert_eq!(second.session.side(), Some(2));
    assert_eq!(state_hash(second.session.world().unwrap()), hash);
    assert_eq!(state_hash(new.session.world().unwrap()), hash);
    #[cfg(windows)]
    {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "room::tests::internet::handoff::return_child"])
            .env("CR_TEST_MATCH_RETURN", addr.to_string())
            .spawn()
            .unwrap();
        until(|| {
            new.poll(game.now);
            second.poll(game.now);
            pump(&mut server, &mut host, &link, 0);
            child.try_wait().unwrap().is_some()
        });
        assert!(child.wait().unwrap().success());
    }
    let (index, unit) = host
        .world()
        .units
        .iter()
        .enumerate()
        .find(|(_, u)| u.owner == 1)
        .unwrap();
    let id = sim::UnitId {
        index: index as u32,
        generation: unit.generation,
    };
    let start = unit.pos;
    let command = Command::Move {
        units: vec![id],
        goal: V2::from_int(52, 64),
        attack: false,
        dir: V2::ZERO,
    };
    new.session.send_commands(vec![command.clone()]);
    let mut now = 0;
    until(|| {
        now += 10;
        new.poll(now);
        second.poll(now);
        pump(&mut server, &mut host, &link, now);
        host.world().unit(id).unwrap().pos != start
    });
    assert!(host
        .replay()
        .commands
        .iter()
        .any(|(t, cmd)| *t >= tick && *cmd == command));
    let hash = state_hash(host.world());
    until(|| {
        new.poll(now);
        second.poll(now);
        pump(&mut server, &mut host, &link, now);
        state_hash(new.session.world().unwrap()) == hash
            && state_hash(second.session.world().unwrap()) == hash
    });
    assert_eq!(
        state_hash(new.session.world().unwrap()),
        state_hash(host.world())
    );
    assert_eq!(
        host.replay().expected_hash,
        state_hash(&host.replay().run_with(|_, _| {}))
    );
    host.finish_handoff();
}

#[cfg(windows)]
#[test]
fn return_child() {
    let Ok(address) = std::env::var("CR_TEST_MATCH_RETURN") else {
        return;
    };
    let entry = saved_matches()
        .unwrap()
        .into_iter()
        .find(|e| e.name() == "host" && e.address().to_string() == address)
        .unwrap();
    let mut player = Player::new(entry.connect().unwrap(), entry.name());
    until(|| {
        player.poll(0);
        player.session.state() == ClientState::Live
    });
    assert_eq!(player.session.side(), Some(0));
}

#[test]
fn secure_disconnect_requires_assignment_and_confirmation() {
    if std::env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    let mut game = Match::start(2, false);
    until(|| {
        game.poll();
        game.players[1].session.handoff_ready_for_test()
    });
    let hash = state_hash(game.host.world());
    drop(game.server);
    until(|| {
        game.players[1].poll(game.now);
        game.players[1].session.migration_available()
    });
    assert!(!game.players[1].session.migration_committed());
    let recovery = game.players[1].session.prepare_migration().unwrap();
    assert!(recovery.secure_address().is_some());
    assert_eq!(state_hash(recovery.into_host().world()), hash);
    game.host.finish_handoff();
}

#[test]
fn disconnected_candidate_cannot_reuse_assignment_after_rejoin() {
    if std::env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    let mut game = Match::start(3, false);
    until(|| {
        game.poll();
        game.players[1].session.handoff_ready_for_test()
    });
    let mut former = game.players.remove(1);
    let invite = former.socket.invitation().unwrap();
    drop(former.socket);
    former.session.on_disconnected();
    until(|| {
        game.poll();
        game.players[1].session.handoff_ready_for_test()
    });
    assert!(former.session.migration_available());
    former.socket = UdpClientTransport::connect_invited(invite).unwrap();
    until(|| {
        former.poll(game.now);
        game.poll();
        former.session.state() == ClientState::Live
    });
    assert_eq!(former.session.side(), Some(1));
    assert!(former.session.prepare_migration().is_err());
    former.session.on_disconnected();
    assert!(!former.session.migration_available());
    game.host.finish_handoff();
}

#[test]
fn surrender_and_terminal_limit_never_transfer() {
    if std::env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    for surrender in [true, false] {
        let mut game = Match::start(2, false);
        until(|| {
            game.poll();
            game.players[1].session.handoff_ready_for_test()
        });
        if surrender {
            game.players[0]
                .session
                .send_commands(vec![Command::Surrender { owner: 0 }]);
            game.players[0].poll(game.now);
            until(|| {
                for event in game.server.poll() {
                    if let TransportEvent::Message(p, bytes) = event {
                        let msg = ClientMsg::decode(&bytes).unwrap();
                        let command = matches!(msg, ClientMsg::Commands { .. });
                        game.host.on_msg(p, msg);
                        if command {
                            return true;
                        }
                    }
                }
                false
            });
        } else {
            game.host.enable_lan_migration(28, game.host.world().tick);
        }
        assert!(!game.host.transfer_on_exit(&mut game.server));
        assert!(!game.players[1].session.migration_committed());
    }
}

#[test]
fn resync_before_stopped_survives_candidate_refusal() {
    use crate::handoff::Request;

    if std::env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    let mut game = Match::start(2, false);
    game.wait_ready(1);
    let guest = &mut game.players[1];
    assert_eq!(guest.session.state(), ClientState::Live);
    let attempt = game.host.handoff.as_ref().unwrap().attempt().unwrap();
    let target = game.host.world().tick + 513;
    while game.host.world().tick < target {
        game.now += crate::MS_PER_TICK;
        game.host.advance(game.now);
    }
    for (peer, msg) in game.host.drain_udp(&game.server) {
        game.server.send(peer, msg.encode().unwrap());
    }
    game.server.flush();

    std::thread::scope(|scope| {
        let host = &mut game.host;
        let server = &mut game.server;
        let exit = scope.spawn(|| {
            assert!(!host.transfer_on_exit(server));
            server.close_match(host);
        });
        // Не исполняем батчи до Stop. Resync и Stopped уходят по одному
        // упорядоченному каналу до отказа того же преемника.
        until(|| {
            for event in guest.socket.poll() {
                if let TransportEvent::Message(_, bytes) = event {
                    guest.session.on_msg(HostMsg::decode(&bytes).unwrap());
                }
            }
            guest.session.input_stopped()
        });
        assert_eq!(guest.session.state(), ClientState::Loading);
        let messages = guest.session.drain_outbox();
        let resync = messages.iter().position(|m| matches!(m, ClientMsg::Resync));
        let stopped = messages
            .iter()
            .position(|m| matches!(m, ClientMsg::Handoff(Request::Stopped(_))));
        assert!(resync.unwrap() < stopped.unwrap());
        for msg in messages
            .into_iter()
            .chain([ClientMsg::Handoff(Request::Failed(attempt))])
        {
            guest.socket.send(0, msg.encode().unwrap());
        }
        guest.socket.flush();
        until(|| {
            guest.poll(game.now);
            guest.session.closed()
        });
        exit.join().unwrap();
    });
    let world = guest.session.world().unwrap();
    assert_eq!(world.tick, target);
    assert_eq!(state_hash(world), state_hash(game.host.world()));
    assert_eq!(guest.session.state(), ClientState::Live);
}

#[test]
fn stop_orders_before_ack_are_replayed_once_and_later_orders_are_rejected() {
    if std::env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    let mut game = Match::start(3, false);
    game.wait_ready(1);
    let tick = game.host.world().tick;
    let order = Command::Stop { units: vec![] };
    game.players[2].session.send_commands(vec![order.clone()]);
    game.transfer();
    assert_eq!(game.host.world().tick, tick + 1);
    let replay = game.host.replay();
    assert_eq!(
        replay
            .commands
            .iter()
            .filter(|c| c.0 == tick && c.1 == order)
            .count(),
        1
    );
    let candidate = &mut game.players[1].session;
    assert!(candidate.input_stopped());
    candidate.send_commands(vec![order]);
    assert!(candidate.migration_notice().unwrap().contains("отклонён"));
    assert!(!candidate
        .drain_outbox()
        .iter()
        .any(|m| matches!(m, ClientMsg::Commands { .. })));
    let recovery = candidate.prepare_migration().unwrap();
    assert!(candidate.prepare_migration().is_err());
    let migrated = recovery.into_host();
    assert_eq!(migrated.replay().commands, replay.commands);
    assert_eq!(replay.final_hash(), state_hash(migrated.world()));
    game.host.finish_handoff();
}

#[test]
fn overdue_reserve_retries_same_connected_guest_after_cooldown() {
    if std::env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    let mut game = Match::start(2, false);
    game.wait_ready(1);
    for assigned in [false, true] {
        let plan = game.host.handoff.as_mut().unwrap();
        let old = plan.attempt().unwrap();
        plan.expire_attempt(assigned);
        game.host.poll_handoff(&game.server);
        game.poll();
        assert!(game.host.handoff.as_ref().unwrap().attempt().is_none());
        game.host.handoff.as_mut().unwrap().expire_cooldown();
        until(|| {
            game.poll();
            game.host
                .handoff
                .as_ref()
                .unwrap()
                .attempt()
                .is_some_and(|a| a.number > old.number)
                && game.players[1].session.handoff_ready_for_test()
        });
    }
    game.transfer();
    let recovery = game.players[1].session.prepare_migration().unwrap();
    assert_eq!(
        state_hash(game.host.world()),
        state_hash(recovery.into_host().world())
    );
    game.host.finish_handoff();
}

#[test]
fn late_candidate_prepares_history_and_follows_live_tail_before_freeze() {
    if std::env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    let mut game = Match::start(2, false);
    game.host.enable_lan_migration(28, 12_000);
    for tick in 0..9_000 {
        game.host.advance(tick * 50);
    }
    game.now = 450_000;
    game.wait_ready(1);
    let original = game.players[1].session.prepared_tick().unwrap();
    assert!(original >= 9_000);
    until(|| {
        game.now += 40;
        game.poll();
        game.players[1]
            .session
            .prepared_tick()
            .is_some_and(|t| t >= original + 64)
    });
    game.transfer();
    let replay = game.host.replay();
    let migrated = game.players[1]
        .session
        .prepare_migration()
        .unwrap()
        .into_host();
    assert_eq!(state_hash(migrated.world()), replay.final_hash());
    assert_eq!(migrated.replay().commands, replay.commands);
    game.host.finish_handoff();
}
