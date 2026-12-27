use super::*;
use net::{ClientMsg, HostConfig, HostSession, UdpServerTransport};
use std::thread;

#[test]
fn migration_address_uses_route_and_actual_listening_port() {
    assert_eq!(
        route_ipv4(SocketAddr::from(([127, 0, 0, 1], 12345))),
        Some(Ipv4Addr::LOCALHOST)
    );
    assert_eq!(route_ipv4("[::1]:12345".parse().unwrap()), None);
    let route = Ipv4Addr::new(192, 168, 31, 12);
    let bound = SocketAddr::from(([0, 0, 0, 0], 39123));
    assert_eq!(
        hosted_status(bound, Some(route)).host_label().as_deref(),
        Some("Новый хост: 192.168.31.12:39123")
    );
    assert_eq!(
        hosted_status(bound, None).host_label().as_deref(),
        Some("Новый хост: порт 39123. Сообщите игроку LAN IPv4 этого ПК")
    );
    assert_eq!(
        hosted_status(bound, Some(Ipv4Addr::LOCALHOST)),
        hosted_status(bound, None)
    );
}

struct RunningClient {
    shared: Arc<Shared>,
    join: Option<thread::JoinHandle<()>>,
}

impl Drop for RunningClient {
    fn drop(&mut self) {
        self.shared.stop();
        self.join.take().unwrap().join().unwrap();
    }
}

fn until(mut step: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !step() {
        assert!(Instant::now() < deadline, "migration rollback timeout");
        thread::sleep(Duration::from_millis(2));
    }
}

/// The original authoritative match keeps its UDP port and session id during
/// the outage. A failure in the successor's host thread must return ownership
/// to the unchanged client session; a second confirmation proves the complete
/// archive survived the attempted transfer.
#[test]
fn migration_bind_failure_rolls_back_real_simthread_and_reconnects() {
    let replay = sim::scenario::battle(2, 900, 83);
    let scripted = replay
        .commands
        .iter()
        .filter(|(_, cmd)| !matches!(cmd, Command::Move { .. }))
        .cloned()
        .collect();
    let mut old = HostSession::new_with_start_map(
        replay.world(),
        scripted,
        HostConfig {
            seed: replay.seed,
            ..Default::default()
        },
        replay.map,
    );
    old.enable_lan_migration(20, 900);
    let mut original = UdpServerTransport::bind(0, false).unwrap();
    original.identify_match(&mut old);
    let addr = original.local_addr();
    let owner = 1;
    old.on_connect(owner);
    old.on_msg(
        owner,
        ClientMsg::Hello {
            session: None,
            proto: net::PROTO_VERSION,
            replay_version: sim::replay::REPLAY_VERSION,
            name: "owner".into(),
            side_hint: Some(0),
        },
    );
    old.drain_outbox();

    let (client, join) = spawn(addr, addr.to_string(), "guest".into(), Some(1), None, None);
    let client = RunningClient {
        shared: client,
        join: Some(join),
    };
    let shared = &client.shared;
    let (attempt_tx, attempt_rx) = mpsc::channel();
    *lock(&shared.migration_launcher) = Some(Box::new(move |port, recovery| {
        assert_eq!(port, addr.port());
        assert_eq!(recovery.side(), 1);
        assert_eq!(recovery.name(), "guest");
        let recovered = recovery.into_host().replay();
        let attempt = attempt_tx.clone();
        crate::hostctl::HostHandle::spawn_migrated_thread(move |_, _, _, _, _| {
            // Real OS bind failure on the original occupied local port. The
            // production runner retries AddrInUse with port 0, so the test
            // injects terminal failure at the same async host-thread boundary.
            let error = UdpSocket::bind(addr).unwrap_err();
            assert!(matches!(
                error.kind(),
                std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied
            ));
            attempt.send(recovered).unwrap();
            anyhow::bail!("migration bind failed: {error}")
        })
    }));

    let start = Instant::now();
    let mut transfer = None;
    let mut prefix_acked = false;
    let mut tick = 0;
    let mut last_client_tick = 0;
    let mut pump = |old: &mut HostSession, original: &mut UdpServerTransport, advance: bool| {
        for event in original.poll() {
            match event {
                TransportEvent::Connected(peer) => old.on_connect(peer),
                TransportEvent::Disconnected(peer) => old.on_disconnect(peer),
                TransportEvent::Message(peer, bytes) => {
                    let msg = ClientMsg::decode(&bytes).unwrap();
                    if let ClientMsg::ReplayAck { id, offset } = &msg {
                        prefix_acked |= transfer == Some((*id, *offset));
                    }
                    old.on_msg(peer, msg);
                }
            }
        }
        let now = start.elapsed().as_millis() as u64;
        if advance {
            tick = now;
        }
        old.advance_with_network_time(tick, now);
        for (peer, msg) in old.drain_outbox() {
            if peer != owner {
                if let HostMsg::ReplayChunk { id, total, .. } = &msg {
                    transfer = Some((*id, *total));
                }
                original.send(peer, msg.encode().unwrap());
            }
        }
        original.flush();
        shared.add_budget(8);
        shared.drain();
        let (mirror, world) = shared.take_frame();
        if let Some(world) = world {
            last_client_tick = world.tick;
        }
        (mirror, last_client_tick, prefix_acked)
    };

    // Wait for a real prefix ACK and a nonempty tail. Pause the old host at a
    // known boundary and make sure the client's rendered world caught up.
    until(|| {
        let (mirror, _, acked) = pump(&mut old, &mut original, true);
        acked && mirror.state == ClientState::Live && old.world().tick >= 20
    });
    let expected = old.replay();
    until(|| {
        let (mirror, tick, _) = pump(&mut old, &mut original, false);
        mirror.state == ClientState::Live && tick == expected.ticks
    });
    original.disconnect_all();
    for peer in old
        .guests()
        .filter(|peer| *peer != owner)
        .collect::<Vec<_>>()
    {
        old.on_disconnect(peer);
    }
    // Keep the original socket bound but stop polling it during the outage.
    until(|| shared.take_frame().0.migration == MigrationStatus::Available);

    for _ in 0..2 {
        shared.confirm_migration();
        let mut recovered = None;
        until(|| {
            recovered = recovered.take().or_else(|| attempt_rx.try_recv().ok());
            let mirror = shared.take_frame().0;
            recovered.is_some()
                && matches!(mirror.migration, MigrationStatus::Failed { retry: true, ref reason } if reason.contains("migration bind failed"))
        });
        let recovered = recovered.unwrap();
        assert_eq!(recovered.ticks, expected.ticks);
        assert_eq!(recovered.expected_hash, expected.expected_hash);
        assert_eq!(recovered.commands, expected.commands);
        assert!(shared.take_migrated_host().is_none());
    }

    until(|| {
        let (mirror, _, _) = pump(&mut old, &mut original, true);
        mirror.state == ClientState::Live
            && mirror.side == Some(1)
            && mirror.migration == MigrationStatus::Unavailable
    });
    // Ask the original server for its replay through the recovered session.
    let downloaded = shared.request_replay();
    let mut result = None;
    until(|| {
        pump(&mut old, &mut original, true);
        result = downloaded.try_recv().ok();
        result.is_some()
    });
    let replay = sim::Replay::decode(&result.unwrap().unwrap()).unwrap();
    assert!(replay.ticks >= expected.ticks);
    assert_eq!(
        &replay.commands[..expected.commands.len()],
        expected.commands.as_slice()
    );
    assert!(shared.take_migrated_host().is_none());
}
