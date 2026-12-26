//! Вход после чекпойнта с активной экономикой, без повторного лечения.
use net::{ClientSession, ClientState, HostConfig, HostSession, CHECKPOINT_PERIOD, MS_PER_TICK};
use sim::{scenario, snapshot::state_hash};

#[test]
fn join_after_economy_checkpoint() {
    for boundary in [CHECKPOINT_PERIOD, 2 * CHECKPOINT_PERIOD] {
        for target in [boundary - 1, boundary, boundary + 1] {
            check_join(target);
        }
    }
}

fn check_join(target: u64) {
    let replay = scenario::economy(32, target + 2, 12345);
    let mut host = HostSession::new(
        replay.world(),
        replay.commands,
        HostConfig {
            seed: 12345,
            ..HostConfig::default()
        },
    );
    for tick in 1..=target {
        host.advance(tick * MS_PER_TICK);
    }
    assert_eq!(host.world().tick, target);
    host.drain_outbox();
    let mut client = ClientSession::new("guest", None);
    client.on_connected();
    host.on_connect(1);
    for msg in client.drain_outbox() {
        host.on_msg(1, msg);
    }
    // Вход ровно на границе может скрыть ошибку до первого живого батча.
    // Ответы клиента больше не пересылаем, исключая лечение вторым снапшотом.
    for tick in target..=target + 2 {
        if tick > target {
            host.advance(tick * MS_PER_TICK);
        }
        for (_, msg) in host.drain_outbox() {
            client.on_msg(msg);
        }
        client.poll(tick * MS_PER_TICK);
        assert_eq!(client.state(), ClientState::Live, "join={target}");
        let guest = client.world().unwrap();
        assert_eq!(host.world().tick, tick);
        assert_eq!(guest.tick, tick);
        assert_eq!(
            state_hash(host.world()),
            state_hash(guest),
            "join={target} tick={tick}"
        );
    }
}
