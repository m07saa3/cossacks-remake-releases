//! Large history transfer over real loopback UDP (lan-migration §3.1, §8).
use net::{
    udp::{LocalHostLink, SERVER_PEER},
    ClientEvent, ClientMsg, ClientSession, ClientState, HostConfig, HostMsg, HostSession,
    Transport, TransportEvent, UdpClientTransport, UdpServerTransport, MS_PER_TICK,
};
use sim::{scenario, snapshot::state_hash, Command, Replay, UnitId};
use std::time::{Duration, Instant};

const PREFIX_TICKS: u64 = 72_000;
const LIMIT_TICKS: u64 = PREFIX_TICKS + 4096;
const BLOCK: usize = 64 * 1024;
const CHANNEL_CAP: usize = 8 * 1024 * 1024;

fn source() -> (HostSession, Vec<(u64, Command)>) {
    let start = scenario::battle(1, LIMIT_TICKS, 401);
    let mut commands: Vec<_> = start
        .commands
        .iter()
        .filter(|(_, cmd)| matches!(cmd, Command::Spawn { .. }))
        .cloned()
        .collect();
    // Five group orders per simulated second. One live unit per side changes
    // its stand-ground flag; the other handles are synthetic stale selections.
    // This gives a large real command journal without simulating huge armies.
    for tick in (4..LIMIT_TICKS).step_by(4) {
        let side = ((tick / 4) % 2) as u32;
        let units = std::iter::once(UnitId {
            index: side,
            generation: 0,
        })
        .chain((2..=256).map(|index| UnitId {
            index,
            generation: 1,
        }))
        .collect();
        commands.push((
            tick,
            Command::StandGround {
                units,
                on: (tick / 8).is_multiple_of(2),
            },
        ));
    }
    let mut host = HostSession::new_with_start_map(
        start.world(),
        commands.clone(),
        HostConfig {
            seed: start.seed,
            colors: vec![4, 7],
            ..Default::default()
        },
        start.map,
    )
    .with_local_host();
    host.enable_lan_migration(20, LIMIT_TICKS);
    (host, commands)
}

fn advance_udp_host(
    host: &mut HostSession,
    udp: &mut UdpServerTransport,
    local: &LocalHostLink,
    sim_ms: u64,
    net_ms: u64,
    mut observe: impl FnMut(&HostSession, &ClientMsg),
) {
    for event in udp.poll() {
        match event {
            TransportEvent::Connected(peer) => local.on_connect(host, udp, peer),
            TransportEvent::Disconnected(peer) => host.on_disconnect(peer),
            TransportEvent::Message(peer, bytes) => {
                let msg = ClientMsg::decode(&bytes).unwrap();
                observe(host, &msg);
                host.on_msg(peer, msg);
            }
        }
    }
    host.advance_with_network_time(sim_ms, net_ms);
    for (peer, msg) in host.drain_outbox() {
        udp.send(peer, msg.encode().unwrap());
    }
    udp.flush();
}

fn receive(
    session: &mut ClientSession,
    udp: &mut UdpClientTransport,
    now: u64,
    mut observe: impl FnMut(&HostMsg),
) {
    for event in udp.poll() {
        match event {
            TransportEvent::Connected(_) => session.on_connected(),
            TransportEvent::Disconnected(_) => session.on_disconnected(),
            TransportEvent::Message(_, bytes) => {
                let msg = HostMsg::decode(&bytes).unwrap();
                observe(&msg);
                session.on_msg(msg);
            }
        }
    }
    for event in session.poll_paced(now, 64).0 {
        assert!(
            !matches!(
                event,
                ClientEvent::Desync { .. }
                    | ClientEvent::Healing
                    | ClientEvent::SnapshotRetry(_)
                    | ClientEvent::SnapshotFailed(_)
                    | ClientEvent::Refused { .. }
            ),
            "unexpected client event: {event:?}"
        );
    }
}

fn flush(session: &mut ClientSession, udp: &mut UdpClientTransport) {
    for msg in session.drain_outbox() {
        udp.send(SERVER_PEER, msg.encode().unwrap());
    }
    udp.flush();
}

#[derive(Default, Debug)]
struct Chunks {
    total: usize,
    received: usize,
    count: usize,
}

impl Chunks {
    fn record(&mut self, offset: usize, total: usize, len: usize) {
        if self.count == 0 {
            self.total = total;
            assert!(
                total > CHANNEL_CAP,
                "history must exceed reliable channel capacity"
            );
        }
        assert_eq!(self.total, total);
        assert_eq!(offset, self.received);
        assert_eq!(len, BLOCK.min(total - offset));
        self.received += len;
        self.count += 1;
    }

    fn complete(&self) -> bool {
        self.count != 0 && self.received == self.total
    }
}

#[test]
#[ignore = "hour-long simulated history, two >8 MiB live UDP transfers"]
fn large_history_and_user_replay_over_udp() {
    let started = Instant::now();
    let (mut host, commands) = source();
    for tick in 0..PREFIX_TICKS {
        host.advance_with_network_time(tick * MS_PER_TICK, 0);
    }
    assert_eq!(host.world().tick, PREFIX_TICKS);
    assert_eq!(host.world().units.iter().filter(|u| u.alive).count(), 2);
    let base_sim_ms = (PREFIX_TICKS - 1) * MS_PER_TICK;
    let baseline = host.replay();
    let history_bytes = baseline.encode().unwrap().len();
    assert!(
        history_bytes > CHANNEL_CAP,
        "encoded replay is only {history_bytes} bytes"
    );
    eprintln!(
        "generated {} ticks, {} commands, {history_bytes} bytes in {:?}",
        baseline.ticks,
        baseline.commands.len(),
        started.elapsed()
    );
    drop(baseline);

    let mut server = UdpServerTransport::bind(0, false).unwrap();
    let address = server.local_addr();
    assert!(address.ip().is_loopback());
    assert_ne!(address.port(), 7777);
    server.identify_match(&mut host);
    let link = LocalHostLink::default();
    let mut first_udp = UdpClientTransport::connect_with_host(address, Some(&link)).unwrap();
    let mut first = ClientSession::new("old-host", None);
    let network = Instant::now();
    let now = || network.elapsed().as_millis() as u64;
    while first.state() != ClientState::Live {
        advance_udp_host(&mut host, &mut server, &link, base_sim_ms, now(), |_, _| {});
        receive(&mut first, &mut first_udp, now(), |_| {});
        flush(&mut first, &mut first_udp);
        assert!(
            network.elapsed() < Duration::from_secs(10),
            "local join timed out"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(first.side(), Some(0));
    drop(first_udp);

    let mut udp = UdpClientTransport::connect(address).unwrap();
    let mut guest = ClientSession::new("successor", None);
    let transfer = Instant::now();
    let mut migration_id = None;
    let mut migration = Chunks::default();
    let mut ordinary = Chunks::default();
    let mut ordinary_request = None;
    let mut ordinary_result = None;
    let mut requested_ordinary = false;
    let mut delayed_ack = None;
    let mut held_ack = false;
    let mut sim_ms = base_sim_ms;
    let mut iteration = 0u64;
    loop {
        if !migration.complete() || !ordinary.complete() {
            // Virtual simulation time advances independently of the real UDP
            // clock, avoiding scheduler-induced catch-up shifts on test PCs.
            if iteration.is_multiple_of(20) {
                sim_ms += MS_PER_TICK;
            }
        }
        advance_udp_host(&mut host, &mut server, &link, sim_ms, now(), |host, msg| {
            if let ClientMsg::ReplayRequest { id } = msg {
                if Some(*id) != migration_id {
                    assert!(ordinary_request
                        .replace((host.world().tick, state_hash(host.world())))
                        .is_none());
                }
            }
        });
        receive(&mut guest, &mut udp, now(), |msg| match msg {
            HostMsg::ReplayChunk {
                id,
                offset,
                total,
                bytes,
                ..
            } => {
                let trace = if Some(*id) == migration_id {
                    if delayed_ack.is_some() {
                        panic!("second migration block arrived before the first ACK");
                    }
                    &mut migration
                } else {
                    &mut ordinary
                };
                trace.record(*offset as usize, *total as usize, bytes.len());
            }
            HostMsg::ReplayError { id, reason } => panic!("transfer {id}: {reason}"),
            _ => {}
        });
        if migration.count != 0 && !requested_ordinary {
            guest.request_replay().unwrap();
            requested_ordinary = true;
        }
        for msg in guest.drain_outbox() {
            match msg {
                ClientMsg::ReplayRequest { id } if migration_id.is_none() => {
                    migration_id = Some(id)
                }
                ClientMsg::ReplayAck { id, .. } if Some(id) == migration_id && !held_ack => {
                    held_ack = true;
                    delayed_ack = Some((msg, Instant::now()));
                    continue;
                }
                _ => {}
            }
            udp.send(SERVER_PEER, msg.encode().unwrap());
        }
        if let Some((_, since)) = &delayed_ack {
            // The ordinary replay must make progress while migration's ACK is
            // held. Neither live ticks nor the user download wait for it.
            assert!(
                since.elapsed() < Duration::from_secs(5),
                "user replay stalled behind migration ACK"
            );
            if ordinary.count != 0 && since.elapsed() >= Duration::from_millis(100) {
                let (ack, _) = delayed_ack.take().unwrap();
                udp.send(SERVER_PEER, ack.encode().unwrap());
            }
        }
        udp.flush();
        if let Some(result) = guest.take_replay_result() {
            assert!(ordinary_result.replace(result.unwrap()).is_none());
        }
        if migration.complete()
            && ordinary_result.is_some()
            && guest.world().is_some_and(|w| w.tick == host.world().tick)
        {
            break;
        }
        assert!(
            transfer.elapsed() < Duration::from_secs(90),
            "UDP transfer timed out: migration={migration:?}, ordinary={ordinary:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
        iteration += 1;
    }
    assert!(held_ack && ordinary.complete());
    assert!(migration.count > CHANNEL_CAP / BLOCK);
    assert!(ordinary.count > CHANNEL_CAP / BLOCK);
    assert_eq!(host.schedule_shifts(), 0);
    assert_eq!(guest.state(), ClientState::Live);
    assert_eq!(guest.side(), Some(1));
    assert!(!guest.migration_available());
    let ordinary_replay = Replay::decode(&ordinary_result.unwrap()).unwrap();
    assert_eq!(
        (ordinary_replay.ticks, ordinary_replay.expected_hash),
        ordinary_request.unwrap()
    );
    assert_eq!(
        ordinary_replay.commands.as_slice(),
        &commands[..commands.partition_point(|c| c.0 < ordinary_replay.ticks)]
    );
    let before = host.replay();
    assert!(before.ticks > PREFIX_TICKS);
    assert_eq!(state_hash(guest.world().unwrap()), before.expected_hash);
    eprintln!(
        "UDP {:?}: migration={migration:?}, ordinary={ordinary:?}; head={}, hash={:016x}",
        transfer.elapsed(),
        before.ticks,
        before.expected_hash
    );

    // Close just the transport, without a HostMsg::Closing or final replay.
    // This delivers the same Disconnected event without waiting 15 seconds.
    server.disconnect_all();
    let disconnect = Instant::now();
    while !udp.is_disconnected() {
        receive(&mut guest, &mut udp, now(), |_| {});
        assert!(disconnect.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(guest.migration_available(), "{:?}", guest.migration_error());
    let recovery = guest.prepare_migration().unwrap();
    assert_eq!(recovery.side(), 1);
    assert_eq!(recovery.name(), "successor");
    assert_eq!(recovery.tick(), before.ticks);
    assert_eq!(recovery.tick_rate(), 20);
    assert_eq!(recovery.ticks(), LIMIT_TICKS);
    let mut successor = recovery.into_host();
    let replay = successor.replay();
    assert_eq!(replay.commands, before.commands);
    assert_eq!(replay.expected_hash, before.expected_hash);
    assert_eq!(replay.encode().unwrap(), before.encode().unwrap());
    assert_eq!(replay.final_hash(), before.expected_hash);

    // A new server's clock starts from zero. Future scripted orders execute
    // once, in order, beginning at the exact recovered boundary.
    successor.advance(0);
    assert_eq!(successor.world().tick, before.ticks);
    for i in 1..=8 {
        successor.advance(i * MS_PER_TICK);
        host.advance_with_network_time(sim_ms + i * MS_PER_TICK, now());
    }
    let after = successor.replay();
    assert_eq!(after.ticks, before.ticks + 8);
    assert_eq!(after.expected_hash, state_hash(host.world()));
    assert_eq!(
        after.commands.as_slice(),
        &commands[..commands.partition_point(|c| c.0 < after.ticks)]
    );
    eprintln!(
        "recovery and replay verified in {:?}, total {:?}; final head={}, hash={:016x}",
        transfer.elapsed(),
        started.elapsed(),
        after.ticks,
        after.expected_hash
    );
}
