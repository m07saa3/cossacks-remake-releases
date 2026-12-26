//! M4-S6. Повреждение и пропуск снимка без обрыва транспорта.
mod common;

use net::client::{SnapshotError, SNAPSHOT_TIMEOUT_MS};
use net::{ClientEvent, ClientMsg, ClientSession, ClientState, HostMsg, HostSession, Info};
use sim::snapshot::state_hash;

fn join() -> (HostSession, ClientSession, Vec<HostMsg>) {
    let mut host = common::start(None);
    let mut client = ClientSession::new("guest", Some(1));
    host.on_connect(1);
    client.on_connected();
    for msg in client.drain_outbox() {
        host.on_msg(1, msg);
    }
    let stream = host.drain_outbox().into_iter().map(|(_, m)| m).collect();
    (host, client, stream)
}

#[test]
fn disconnect_retries_but_refusal_survives_late_transport_events() {
    let (_, mut client, stream) = join();
    client.on_disconnected();
    client.on_connected();
    assert!(matches!(
        client.drain_outbox().as_slice(),
        [ClientMsg::Hello { .. }]
    ));
    let reason = "slot occupied";
    client.on_msg(HostMsg::Refuse {
        reason: reason.into(),
    });
    client.on_disconnected();
    client.on_connected();
    for msg in stream {
        client.on_msg(msg);
    }
    assert_eq!(
        client.poll(0),
        [ClientEvent::Refused {
            reason: reason.into()
        }]
    );
    assert!(client.poll(u64::MAX).is_empty());
    assert!(client.drain_outbox().is_empty());
    assert_eq!(client.side(), None);
    assert_eq!(client.state(), ClientState::Refused(reason.into()));
}

#[test]
fn missing_end_then_silent_host_times_out_once() {
    let (_, mut client, stream) = join();
    for msg in stream {
        if !matches!(msg, HostMsg::SnapshotEnd { .. }) {
            client.on_msg(msg);
        }
    }
    let start = 100_000;
    client.poll(start);
    let deadline = start + SNAPSHOT_TIMEOUT_MS;
    assert!(client.poll(deadline - 1).is_empty());
    assert_eq!(
        client.poll_paced(deadline, 0).0,
        [ClientEvent::SnapshotRetry(SnapshotError::Timeout)]
    );
    assert!(matches!(
        client.drain_outbox().as_slice(),
        [ClientMsg::Hello { .. }]
    ));
    client.on_msg(HostMsg::Batch {
        tick: 1,
        cmds: vec![],
    });
    assert_eq!(client.lag_ticks(), 0);
    assert_eq!(
        client.poll(deadline + SNAPSHOT_TIMEOUT_MS),
        [ClientEvent::SnapshotFailed(SnapshotError::Timeout)]
    );
    client.on_msg(HostMsg::SnapshotBegin {
        tick: 1,
        total_bytes: 10,
        chunks: 1,
    });
    assert!(client.poll(u64::MAX).is_empty());
    assert!(client.drain_outbox().is_empty());
    assert_eq!(
        client.state(),
        ClientState::SnapshotFailed(SnapshotError::Timeout)
    );
    assert_eq!(client.side(), None);
}

#[test]
fn late_snapshot_tail_neither_spends_nor_extends_retry() {
    for reply in [false, true] {
        let (mut host, mut client, stream) = join();
        let mut tail = stream.into_iter();
        for msg in tail.by_ref() {
            let first_chunk = matches!(msg, HostMsg::SnapshotChunk { idx: 0, .. });
            client.on_msg(msg);
            if first_chunk {
                break;
            }
        }
        assert_eq!(client.side(), Some(1));
        client.poll(0);
        assert_eq!(
            client.poll(SNAPSHOT_TIMEOUT_MS),
            [ClientEvent::SnapshotRetry(SnapshotError::Timeout)]
        );
        let mut retry = client.drain_outbox();
        assert!(matches!(retry.as_slice(), [ClientMsg::Hello { .. }]));

        // Канал упорядочен: старый End придёт раньше ответа на повторный Hello.
        let mut saw_end = false;
        for msg in tail {
            saw_end |= matches!(msg, HostMsg::SnapshotEnd { .. });
            client.on_msg(msg);
        }
        assert!(saw_end);
        let deadline = 2 * SNAPSHOT_TIMEOUT_MS;
        assert!(client.poll(deadline - 1).is_empty());
        assert_eq!(client.state(), ClientState::Loading);
        assert!(client.world().is_none());
        if !reply {
            assert_eq!(
                client.poll(deadline),
                [ClientEvent::SnapshotFailed(SnapshotError::Timeout)]
            );
            continue;
        }

        host.advance(0);
        host.on_msg(1, retry.pop().unwrap());
        for (_, msg) in host.drain_outbox() {
            client.on_msg(msg);
        }
        client.poll(deadline - 1);
        assert_eq!(client.state(), ClientState::Live);
        assert_eq!(
            state_hash(client.world().unwrap()),
            state_hash(host.world())
        );
    }
}

#[test]
fn malformed_streams_exhaust_one_retry_without_panicking() {
    for fault in 0..5 {
        let (_, mut client, mut stream) = join();
        for msg in &mut stream {
            match (fault, msg) {
                (0, HostMsg::SnapshotBegin { total_bytes, .. }) => *total_bytes = u64::MAX,
                (1, HostMsg::SnapshotBegin { chunks, .. }) => *chunks += 1,
                (2, HostMsg::SnapshotBegin { tick, .. }) => *tick += 1,
                (3, HostMsg::SnapshotChunk { idx, .. }) => *idx += 1,
                (4, HostMsg::SnapshotChunk { bytes, .. }) => bytes.fill(0),
                _ => {}
            }
        }
        for attempt in 0..2 {
            for msg in &stream {
                if attempt == 0 || !matches!(msg, HostMsg::Welcome { .. }) {
                    client.on_msg(msg.clone());
                }
            }
            assert!(client.world().is_none());
            assert_eq!(client.drain_outbox().len(), usize::from(attempt == 0));
        }
        assert_eq!(
            client.state(),
            ClientState::SnapshotFailed(SnapshotError::Invalid)
        );
    }
}

#[test]
fn retry_also_works_during_healing_and_keeps_slot() {
    let (mut host, mut client, stream) = join();
    for msg in stream {
        client.on_msg(msg);
    }
    client.poll(0);
    client.drain_outbox();
    host.on_msg(
        1,
        ClientMsg::HashReport {
            tick: 0,
            hash: !state_hash(host.world()),
        },
    );
    let mut healing = false;
    for (_, msg) in host.drain_outbox() {
        healing |= matches!(msg, HostMsg::Info(Info::Healing));
        if !matches!(msg, HostMsg::SnapshotChunk { .. }) {
            client.on_msg(msg);
        }
    }
    assert!(healing);
    assert!(client
        .poll(1)
        .contains(&ClientEvent::SnapshotRetry(SnapshotError::Invalid)));
    let retry = client.drain_outbox().pop().unwrap();
    host.advance(0);
    host.on_msg(1, retry.clone());
    for (_, msg) in host.drain_outbox() {
        assert!(!matches!(msg, HostMsg::Welcome { .. } | HostMsg::Info(_)));
        client.on_msg(msg);
    }
    host.on_msg(1, retry);
    assert!(host.drain_outbox().is_empty());
    client.poll(2);
    assert_eq!(client.state(), ClientState::Live);
    assert_eq!(client.side(), Some(1));
    assert_eq!(
        state_hash(client.world().unwrap()),
        state_hash(host.world())
    );
}
