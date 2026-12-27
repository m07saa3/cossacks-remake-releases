use super::*;

#[test]
fn handoff_promotion_retires_the_guest_right_on_exit() {
    let shared = Shared::new();
    let addr = SocketAddr::from(([127, 0, 0, 1], 7777));
    let mut c = Connection::new(addr, addr.to_string(), "guest".into(), None, None, None);
    let mut handoff = Handoff::init(addr);
    let host = HostHandle::spawn_migrated_thread(move |stop, _, link, tx, _| {
        tx.send(HostEvent::Listening(addr))?;
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(IDLE_STEP);
        }
        assert!(link.migration_suppressed());
        Ok(())
    })
    .unwrap();
    handoff.pending = Some(PendingHost {
        host,
        name: "guest".into(),
        side: 1,
        secure: Some(addr),
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while handoff.pending() {
        assert!(Instant::now() < deadline);
        handoff.step(&mut c, &shared, &mut Vec::new(), &mut None);
        std::thread::yield_now();
    }
    let mut host = shared.take_migrated_host().unwrap();
    host.local_host.as_ref().unwrap().suppress_migration();
    host.stop().unwrap();
    assert!(matches!(
        handoff.return_outcome(&c.session),
        ReturnOutcome::Retired
    ));
}

#[test]
fn handoff_closing_retires_the_right_before_replay_is_ready() {
    let replay = sim::scenario::battle(2, 900, 83);
    let mut host = net::HostSession::new(replay.world(), Vec::new(), Default::default());
    let mut guest = ClientSession::new("guest", Some(1));
    host.on_connect(1);
    guest.on_connected();
    for msg in guest.drain_outbox() {
        host.on_msg(1, msg);
    }
    host.advance(0);
    for (_, msg) in host.drain_outbox() {
        guest.on_msg(msg);
    }
    guest.poll(0);
    assert_eq!(guest.state(), ClientState::Live);
    assert!(matches!(
        Handoff::default().return_outcome(&guest),
        ReturnOutcome::Keep
    ));
    let world = guest.world().unwrap();
    guest.on_msg(HostMsg::Closing {
        tick: world.tick,
        hash: sim::snapshot::state_hash(world),
        replay: true,
    });
    assert!(guest.closing() && !guest.closed());
    assert!(matches!(
        Handoff::default().return_outcome(&guest),
        ReturnOutcome::Retired
    ));
}

#[test]
fn handoff_failed_secure_host_never_rejoins_dead_branch() {
    let shared = Shared::new();
    let addr = SocketAddr::from(([127, 0, 0, 1], 7777));
    let mut c = Connection::new(addr, addr.to_string(), "guest".into(), None, None, None);
    let mut handoff = Handoff::init(addr);
    let host =
        HostHandle::spawn_migrated_thread(|_, _, _, _, _| anyhow::bail!("Нет резерва")).unwrap();
    handoff.pending = Some(PendingHost {
        host,
        name: "guest".into(),
        side: 1,
        secure: Some(addr),
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while handoff.pending() {
        assert!(Instant::now() < deadline);
        handoff.step(&mut c, &shared, &mut Vec::new(), &mut None);
        std::thread::yield_now();
    }
    let mut mirror = Mirror::from_session(&c.session, 0.0);
    handoff.update_status(&mut mirror);
    assert!(mirror.state.is_terminal());
    assert_eq!(
        mirror.migration,
        MigrationStatus::Failed {
            reason: "Нет резерва".into(),
            retry: false
        }
    );
    assert!(shared.take_migrated_host().is_none());
}

#[test]
fn handoff_commit_preserves_unread_stop_rejections() {
    let shared = Shared::new();
    let order = || vec![Command::Surrender { owner: 2 }];
    shared.send_commands(order());
    shared.stop_input();
    shared.send_commands(order());
    lock(&shared.inbox).push_back(SimOut::Log("old".into()));
    Handoff::default().reset(&shared, &mut Vec::new(), &mut None);
    assert!(shared.take_test_commands().is_empty());
    assert!(matches!(
        shared.drain().as_slice(),
        [SimOut::Log(first), SimOut::Log(second)]
            if first == ORDERS_REJECTED && second == ORDER_REJECTED
    ));
    assert!(shared.drain().is_empty());
}

#[test]
fn handoff_reset_discards_pending_commands_budget_and_replay() {
    let shared = Shared::new();
    shared.add_budget(4);
    shared.send_commands(vec![Command::Surrender { owner: 2 }]);
    lock(&shared.inbox).push_back(SimOut::Log("old".into()));
    let queued = shared.request_replay();
    let (tx, rx) = mpsc::channel();
    let mut out = vec![SimOut::Log("old".into())];
    Handoff::default().reset(&shared, &mut out, &mut Some(tx));
    assert!(matches!(out.as_slice(), [SimOut::Log(text)] if text.contains("отклонены")));
    assert!(shared.drain().is_empty());
    shared.send_commands(vec![Command::Surrender { owner: 2 }]);
    assert!(matches!(shared.drain().as_slice(), [SimOut::Log(text)] if text.contains("отклонён")));
    assert_eq!(shared.budget.load(Ordering::Relaxed), 0);
    assert!(shared.take_test_commands().is_empty());
    for response in [queued, rx] {
        assert_eq!(
            response.try_recv().unwrap().unwrap_err(),
            "Сессия перенесена"
        );
    }
}

#[test]
fn handoff_stale_confirmation_is_consumed() {
    let shared = Shared::new();
    let addr = SocketAddr::from(([127, 0, 0, 1], 7777));
    let mut c = Connection::new(addr, addr.to_string(), "guest".into(), None, None, None);
    let mut handoff = Handoff::init(addr);
    shared.confirm_migration();
    c.session.on_connected();
    assert!(!handoff.step(&mut c, &shared, &mut Vec::new(), &mut None));
    assert!(!shared.test_migration_requested());
    assert!(!handoff.pending());
    assert!(shared.take_migrated_host().is_none());
}
