use crate::{
    game::{pump, Game, NetRes},
    hud, pause, save_replay, simthread, statistics,
    stats_flow::StatsFlow,
};
use bevy::{input::keyboard::KeyboardInput, input::mouse::MouseWheel, prelude::*};
use net::{client::SnapshotError, ClientSession, ClientState, HostMsg, HostSession};
use sim::{Map, MatchStage, Victory};

#[test]
fn missing_snapshot_chunk_retries_once_then_releases_loading_screen() {
    check_failed_snapshot(SnapshotError::Invalid);
}

#[test]
#[ignore = "два реальных таймаута снимка по 30 секунд на loopback"]
fn missing_snapshot_end_times_out_then_releases_loading_screen() {
    check_failed_snapshot(SnapshotError::Timeout);
}

fn check_failed_snapshot(reason: SnapshotError) {
    use crate::loading::{hide, LoadingRes, LoadingRoot};
    use net::{
        client::SNAPSHOT_TIMEOUT_MS, ClientMsg, Transport, TransportEvent, UdpServerTransport,
    };
    use std::time::{Duration, Instant};

    let mut server = UdpServerTransport::bind(0, false).unwrap();
    let addr = server.local_addr();
    let mut net = NetRes::new(addr, addr.to_string(), "guest".into(), Some(1), None, None);
    let worker = net.join.take().unwrap();
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<crate::perfprobe::FrameProbe>()
        .insert_resource(crate::GameDirRes(None))
        .insert_resource(Game::new())
        .init_resource::<LoadingRes>()
        .insert_resource(net)
        .add_systems(Update, (pump, hide).chain());
    app.world_mut().resource_mut::<LoadingRes>().shown = true;
    let root = app.world_mut().spawn(LoadingRoot).id();

    let start = Instant::now();
    let wait = match reason {
        SnapshotError::Invalid => Duration::ZERO,
        SnapshotError::Timeout => Duration::from_millis(2 * SNAPSHOT_TIMEOUT_MS),
    };
    let deadline = start + wait + Duration::from_secs(10);
    let mut requests = 0;
    loop {
        for event in server.poll() {
            let TransportEvent::Message(peer, bytes) = event else {
                continue;
            };
            let ClientMsg::Hello { .. } = ClientMsg::decode(&bytes).unwrap() else {
                continue;
            };
            requests += 1;
            assert!(requests <= 2);
            assert!(app.world().resource::<LoadingRes>().shown);
            assert!(app.world().get::<LoadingRoot>(root).is_some());
            // Транспорт остаётся жив. Снимок либо заканчивается без
            // обещанного блока, либо вообще не получает завершающий пакет.
            for msg in [
                HostMsg::Welcome {
                    session: 1,
                    side: 1,
                    tick_rate: sim::TICK_RATE,
                    colors: vec![],
                    roster: vec![],
                },
                HostMsg::SnapshotBegin {
                    tick: 0,
                    total_bytes: 1,
                    chunks: 1,
                },
            ] {
                server.send(peer, msg.encode().unwrap());
            }
            if reason == SnapshotError::Invalid {
                let end = HostMsg::SnapshotEnd { state_hash: 0 };
                server.send(peer, end.encode().unwrap());
            }
        }
        server.flush();
        if worker.is_finished() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "simulation thread failed to stop"
        );
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
    worker.join().unwrap();
    assert!(start.elapsed() >= wait);
    app.update();
    assert_eq!(requests, 2);
    let game = app.world().resource::<Game>();
    assert_eq!(game.state, ClientState::SnapshotFailed(reason));
    assert_eq!(game.side, None);
    assert!(app.world().resource::<NetRes>().world().is_none());
    assert!(!app.world().resource::<LoadingRes>().shown);
    assert!(app.world().get_entity(root).is_err());
    let lines: Vec<_> = game
        .log
        .iter()
        .filter(|s| s.starts_with("snapshot"))
        .map(String::as_str)
        .collect();
    assert_eq!(
        lines,
        [
            format!("snapshot: {reason:?}, retrying once"),
            format!("snapshot failed: {reason:?}")
        ]
    );
}

fn finished_guest() -> ClientSession {
    let mut w = sim::World::new(7, Map::open(32, 32), sim::scenario::m1_classes());
    w.spawn(0, 0, Map::tile_center(8, 8));
    w.spawn(1, 0, Map::tile_center(24, 24));
    w.start_match(&[0, 1]);
    let mut host = HostSession::new(
        w,
        vec![(0, sim::Command::Surrender { owner: 1 })],
        default(),
    );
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
    assert_eq!(guest.world().unwrap().stage(), MatchStage::Over);
    guest
}

fn open_statistics(guest: &mut ClientSession) -> App {
    let sim = simthread::Shared::new();
    sim.test_frame(guest);
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_message::<KeyboardInput>()
        .add_message::<MouseWheel>()
        .init_resource::<crate::perfprobe::FrameProbe>()
        .insert_resource(crate::GameDirRes(None))
        .insert_resource(Game::new())
        .insert_resource(NetRes {
            name: "guest".into(),
            sim,
            join: None,
            world: None,
            mirror: default(),
        })
        .insert_resource(StatsFlow {
            open: true,
            page: 1,
            player: 1,
            ..default()
        })
        .insert_resource(pause::PauseRes { open: true })
        .init_resource::<hud::BannerRes>()
        .init_resource::<save_replay::Form>()
        .init_resource::<crate::hudatlas::HudAtlasRes>()
        .init_resource::<crate::bitfont::BitFonts>()
        .init_resource::<Assets<Image>>()
        .init_resource::<crate::input::SelRes>()
        .init_resource::<crate::render::VatRes>()
        .init_resource::<bevy::diagnostic::DiagnosticsStore>()
        .insert_resource(crate::ui::UiFont(default()))
        .add_systems(Startup, hud::setup)
        .add_systems(
            Update,
            (
                pump,
                hud::outcome_pause,
                hud::update,
                save_replay::update,
                statistics::draw,
            )
                .chain(),
        );
    app.update();
    let w = app.world_mut();
    assert_eq!(w.resource::<Game>().victory, Victory::Lose);
    assert!(w.query::<&statistics::Screen>().single(w).is_ok());
    app
}

#[test]
fn closing_checks_world_before_retaining_result_and_open_screens() {
    for (bad_hash, save_open) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut guest = finished_guest();
        let mut app = open_statistics(&mut guest);
        if save_open {
            app.world_mut().resource_mut::<StatsFlow>().save_open = true;
            app.update();
            let w = app.world_mut();
            assert!(w.query::<&save_replay::Action>().iter(w).next().is_some());
            w.write_message(save_replay::tests::text(&format!(
                "closing-{}",
                std::process::id()
            )));
            w.write_message(KeyboardInput {
                logical_key: bevy::input::keyboard::Key::Enter,
                ..save_replay::tests::text("")
            });
            app.update();
            assert_eq!(
                app.world().resource::<StatsFlow>().save_status,
                "Получение повтора…"
            );
        }
        let world = guest.world().unwrap();
        guest.on_msg(HostMsg::Closing {
            tick: world.tick,
            hash: sim::snapshot::state_hash(world) ^ u64::from(bad_hash),
            replay: true,
        });
        if !bad_hash {
            assert!(guest.closing());
            guest.on_disconnected();
        }
        assert!(guest.closed() && guest.final_replay().is_err());
        app.world().resource::<NetRes>().sim.test_frame(&mut guest);
        app.update();
        app.update();
        let w = app.world_mut();
        let mut notice = w.query_filtered::<(&Text, &Visibility), With<hud::BigStateText>>();
        let mut screens = w.query::<&statistics::Screen>();
        let mut buttons = w.query::<&save_replay::Action>();
        let (text, visibility) = notice.single(w).unwrap();
        let game = w.resource::<Game>();
        let stats = w.resource::<StatsFlow>();
        assert!(game.host_closed);
        assert_eq!(w.resource::<NetRes>().world().is_none(), bad_hash);
        assert_eq!(screens.iter(w).next().is_none(), bad_hash || save_open);
        if bad_hash {
            assert_eq!(game.victory, Victory::None);
            assert!(!game.match_over && game.tick.is_none() && game.units.is_empty());
            assert_ne!(game.stage, MatchStage::Over);
            assert!(!stats.open && !stats.save_open && stats.save_status.is_empty());
            assert!(buttons.iter(w).next().is_none());
            assert!(!w.resource::<pause::PauseRes>().open);
            assert!(w.resource::<hud::BannerRes>().dismissed.is_none());
            assert_eq!(*visibility, Visibility::Visible);
            assert!(text.contains("хеш") && text.contains("F10"));
        } else {
            assert_eq!(game.victory, Victory::Lose);
            assert!(game.match_over && stats.open && stats.page == 1);
            if save_open {
                assert!(stats.save_open && buttons.iter(w).next().is_some());
                assert_eq!(stats.save_status, guest.final_replay().unwrap_err());
            }
            assert_eq!(*visibility, Visibility::Hidden);
        }
    }
}
