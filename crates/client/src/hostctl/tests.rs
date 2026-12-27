//! M4-S4. Клавиши проходят через системы кадра, включая баннер итога.
use super::*;
use crate::stats_flow::{self, StatsAction, StatsFlow};
use crate::{game, hud, input, lobby, pause, perfprobe, resbar, unitpanel, GameDirRes};

#[test]
fn pending_stop_keeps_window_and_host_until_final_write() {
    use bevy::ecs::system::RunSystemOnce;
    for (quit, fail) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<NextState<crate::AppState>>()
            .insert_resource(crate::ui::UiFont(default()))
            .add_message::<AppExit>()
            .add_message::<WindowCloseRequested>()
            .add_systems(
                First,
                (
                    close_window,
                    poll_stop.run_if(resource_exists::<PendingStop>),
                )
                    .chain(),
            );
        let window = app.world_mut().spawn_empty().id();
        let (release, wait) = std::sync::mpsc::channel();
        let host = HostHandle::spawn_migrated_thread(move |stop, _, _, _, _| {
            wait.recv_timeout(Duration::from_secs(5))?;
            assert!(stop.load(Ordering::Relaxed));
            if fail {
                anyhow::bail!("ошибка финальной записи");
            }
            Ok(())
        })
        .unwrap();
        app.insert_resource(HostGuard(host));
        if quit {
            app.world_mut()
                .write_message(WindowCloseRequested { window });
        } else {
            app.world_mut()
                .run_system_once(
                    |mut commands: Commands,
                     mut host: ResMut<HostGuard>,
                     mut next: ResMut<NextState<crate::AppState>>| {
                        pause::leave(&mut commands, Some(&mut host), &mut next).unwrap();
                    },
                )
                .unwrap();
        }
        app.update();
        app.update();
        assert!(app.world().get_entity(window).is_ok());
        assert!(app.world().resource::<HostGuard>().0.stopping());
        assert!(app.world().contains_resource::<PendingStop>());
        assert!(app.should_exit().is_none());
        assert!(matches!(
            app.world().resource::<NextState<crate::AppState>>(),
            NextState::Unchanged
        ));
        let mut text = app.world_mut().query_filtered::<&Text, With<StopNotice>>();
        assert!(text
            .single(app.world())
            .unwrap()
            .contains("Завершение матча"));
        assert!(!text
            .single(app.world())
            .unwrap()
            .contains("передача гостям"));
        app.world()
            .resource::<HostGuard>()
            .0
            .guests
            .store(true, Ordering::Relaxed);
        app.update();
        assert!(text
            .single(app.world())
            .unwrap()
            .contains("передача гостям"));
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.world().contains_resource::<HostGuard>() {
            assert!(Instant::now() < deadline);
            app.update();
            std::thread::yield_now();
        }
        if fail {
            assert!(text
                .single(app.world())
                .unwrap()
                .contains("ошибка финальной записи"));
            app.world_mut()
                .write_message(WindowCloseRequested { window });
            app.update();
            assert!(app.world().get_entity(window).is_ok());
            assert!(app.world().contains_resource::<PendingStop>());
            assert!(matches!(
                app.world().resource::<NextState<crate::AppState>>(),
                NextState::Unchanged
            ));
            assert!(text
                .single(app.world())
                .unwrap()
                .contains("ошибка финальной записи"));
            assert!(app.should_exit().is_none());
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::Enter);
            app.update();
        }
        assert!(!app.world().contains_resource::<PendingStop>());
        assert!(text.single(app.world()).is_err());
        assert_eq!(app.should_exit().is_some(), quit);
        assert_eq!(
            matches!(
                app.world().resource::<NextState<crate::AppState>>(),
                NextState::Pending(crate::AppState::Menu)
            ),
            !quit
        );
    }
}

fn custom_mode(guest: bool) -> HostMode {
    let mut lobby = lobby::LobbyState::default();
    lobby.slots[1].ai = !guest;
    let args = lobby::to_host_args(&lobby, 0, 77);
    assert!(args.lan);
    HostMode::from_menu(&args)
}

/// M4-S7. Сетевой слот запрещает автосейв даже до захода гостя.
#[test]
fn lobby_autosave_settings() {
    let path = std::path::Path::new("profile/settings.ron");
    let mut lobby = lobby::LobbyState::default();
    let mut settings = crate::settings::SettingsStore::default();
    let args = lobby::start_args(&lobby, 0, 77, &settings, path);
    assert!(args.lan);
    assert_eq!(args.saves, Some("profile/saves".into()));
    settings.game.autosave = false;
    assert!(lobby::start_args(&lobby, 0, 77, &settings, path)
        .saves
        .is_none());
    settings.game.autosave = true;
    lobby.slots[1].ai = false;
    assert!(lobby::start_args(&lobby, 0, 77, &settings, path)
        .saves
        .is_none());
}

/// Сверяем сохранённый мир с независимым прогоном реплея этого же матча.
#[test]
#[ignore = "M4-S7: реальный хост, 450 секунд до первого автосейва"]
fn lobby_autosave_roundtrip() {
    resume_from_file(
        "hostctl::tests::lobby_autosave_roundtrip",
        sim::saveload::autosave::PERIOD_TICKS,
    );
}

/// Для проверки кнопок после локальных правок. Длинный тест выше проверяет
/// ещё и штатную запись файла таймером хоста.
#[test]
#[ignore = "M4: импорт классов, локальный хост Solo"]
fn lobby_resume_short() {
    resume_from_file("hostctl::tests::lobby_resume_short", 20);
}

fn resume_from_file(test: &str, ticks: u64) {
    use server::saves::{SaveDir, AUTOSAVE_NAME};
    use sim::saveload::autosave::PERIOD_TICKS;
    use sim::snapshot::state_hash;
    // cargo test запускает бинарник из crates/client. Хост ищет классы
    // относительно рабочей папки. Не меняем её у параллельных тестов.
    let Some(profile) = crate::replay_menu::cycle::isolated_profile(test) else {
        return;
    };
    crate::replay_writer::test_start();
    // Без классов крестьян обе стороны проиграют до окна автосейва.
    data::SpecDb::load(std::path::Path::new("extracted/units.ron")).unwrap();
    data::BuildingDb::load(std::path::Path::new("extracted/buildings.ron")).unwrap();
    let root = profile.parent().unwrap();
    let mut lobby = lobby::LobbyState::default();
    lobby.gen.resource_start = sim::start::RESOURCE_START_MILLIONS;
    lobby.add.peacetime = 9;
    lobby.add.gamespeed = 1;
    lobby.slots[0].color = 3;
    let mut args = lobby::start_args(
        &lobby,
        0,
        77,
        &crate::settings::SettingsStore::default(),
        &root.join("settings.ron"),
    );
    assert_eq!(args.saves, Some(root.join("saves")));
    args.lan = false; // порт только на loopback
    let file = server::record_path(&args);
    assert_eq!(
        file.parent().unwrap(),
        root.parent().unwrap().join("matches")
    );
    args.ticks = ticks;
    let mode = HostMode::from_menu(&args);
    let host = HostHandle::spawn(args.clone(), mode);
    let addr = host.wait_listening(Duration::from_secs(30)).unwrap();
    assert!(addr.ip().is_loopback());
    let event = host
        .rx
        .lock()
        .unwrap()
        .recv_timeout(Duration::from_secs(600))
        .unwrap();
    let HostEvent::Finished(result) = event else {
        panic!("повторный Listening");
    };
    result.unwrap();
    drop(host);
    crate::replay_writer::wait_for_record(&file);
    let replay = sim::Replay::decode(&std::fs::read(&file).unwrap()).unwrap();
    let saves = SaveDir::new(root.join("saves"));
    if ticks < PERIOD_TICKS {
        let prefix =
            net::HostSession::resume_solo(replay.clone(), args.lobby.colors.clone(), || false)
                .unwrap();
        saves.save_solo(AUTOSAVE_NAME, &args, &prefix).unwrap();
    }
    let mut loaded = saves.load_world(AUTOSAVE_NAME).unwrap();
    let mut reference = replay.run_with(|_, _| {});
    assert!(loaded.tick >= ticks);
    assert_eq!(loaded.stage(), sim::MatchStage::Running);
    assert_eq!(loaded.tick, reference.tick);
    assert_eq!(state_hash(&loaded), replay.expected_hash);
    assert_eq!(state_hash(&loaded), state_hash(&reference));
    println!(
        "autosave tick={} hash={:016x}",
        loaded.tick,
        state_hash(&loaded)
    );
    loaded.step(&[]);
    reference.step(&[]);
    assert_eq!(state_hash(&loaded), state_hash(&reference));
    println!(
        "continued tick={} hash={:016x}",
        loaded.tick,
        state_hash(&loaded)
    );
    crate::replay_menu::cycle::continue_solo(&args, saves.load_world(AUTOSAVE_NAME).unwrap());
}

fn client() -> App {
    let mut app = App::new();
    app.init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<input::FiredShortcuts>()
        .init_resource::<crate::settings::SettingsStore>()
        .add_systems(PreUpdate, input::shortcuts)
        .init_resource::<unitpanel::PanelRes>()
        .init_resource::<input::OrderModes>()
        .init_resource::<pause::PauseRes>()
        .init_resource::<StatsFlow>()
        .init_resource::<hud::BannerRes>()
        .init_resource::<resbar::UiHover>()
        .insert_resource(game::Game::new())
        .add_systems(
            Update,
            (pause::toggle, hud::outcome_pause, pause::sim_pause).chain(),
        );
    app
}

fn escape(app: &mut App, open: bool) {
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Escape);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.update();
    assert_eq!(app.world().resource::<pause::PauseRes>().open, open);
}

/// Тот же флаг, который читает сервер. Для проверки одного кадра поток не нужен.
pub(crate) fn install(app: &mut App, mode: HostMode) -> Arc<AtomicBool> {
    install_events(app, mode).0
}

pub(crate) fn install_events(
    app: &mut App,
    mode: HostMode,
) -> (Arc<AtomicBool>, std::sync::mpsc::Sender<HostEvent>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let pause = Arc::new(AtomicBool::new(false));
    app.insert_resource(HostGuard(HostHandle {
        stop: Arc::default(),
        guests: Arc::default(),
        mode,
        restart: None,
        manual_pause: false,
        speed: Arc::new(AtomicU8::new(server::DEFAULT_MATCH_SPEED)),
        pause: pause.clone(),
        thread: None,
        rx: Mutex::new(rx),
        local_host: None,
    }));
    (pause, tx)
}

#[test]
fn menu_mode_follows_human_slots() {
    assert_eq!(custom_mode(false), HostMode::Solo);
    assert_eq!(custom_mode(true), HostMode::Multiplayer);
    let mut lobby = lobby::LobbyState::default();
    lobby.slots[7].exists = true;
    let mut args = lobby::to_host_args(&lobby, 0, 77);
    assert_eq!(HostMode::from_menu(&args), HostMode::Multiplayer);
    args.scenario = server::Scenario::Sandbox;
    assert_eq!(HostMode::from_menu(&args), HostMode::Solo);
    args.scenario = server::Scenario::Formation;
    assert_eq!(HostMode::from_menu(&args), HostMode::Multiplayer);
}

fn tap(app: &mut App, keys: &[KeyCode]) {
    let mut keyboard = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    for &key in keys {
        keyboard.press(key);
    }
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.update();
}

#[test]
fn solo_speed_keys_and_lan_lock() {
    use KeyCode::*;
    for mode in [HostMode::Solo, HostMode::Multiplayer] {
        let mut app = client();
        let flag = install(&mut app, mode);
        if mode == HostMode::Solo {
            app.world_mut().resource_mut::<HostGuard>().0.restart = Some(HostArgs::default());
        }
        let mut game = app.world_mut().resource_mut::<game::Game>();
        game.side = Some(0);
        game.stage = sim::MatchStage::Running;
        let speed = |app: &App| {
            app.world()
                .resource::<HostGuard>()
                .0
                .speed
                .load(Ordering::Relaxed)
        };
        tap(&mut app, &[ControlLeft, Minus]);
        assert_eq!(speed(&app), 2);
        tap(&mut app, &[F10]);
        tap(&mut app, &[Minus]);
        assert_eq!(speed(&app), 2);
        tap(&mut app, &[F10]);
        tap(&mut app, &[Minus]);
        if mode == HostMode::Multiplayer {
            assert_eq!(speed(&app), 2);
            assert!(!flag.load(Ordering::Relaxed));
            continue;
        }
        assert_eq!(speed(&app), 1);
        tap(&mut app, &[NumpadSubtract]);
        assert_eq!(speed(&app), 0);
        tap(&mut app, &[Minus]);
        assert!(flag.load(Ordering::Relaxed));
        tap(&mut app, &[Equal]);
        assert!(!flag.load(Ordering::Relaxed));
        assert_eq!(speed(&app), 0);
        tap(&mut app, &[NumpadAdd]);
        assert_eq!(speed(&app), 1);
        tap(&mut app, &[Equal]);
        assert_eq!(speed(&app), 2);
    }
}

#[test]
fn manual_pause_menu_keys_wait_for_release_and_filter_modifiers() {
    use KeyCode::*;
    for key in [Escape, F10] {
        let mut app = client();
        let flag = install(&mut app, HostMode::Solo);
        let mut game = app.world_mut().resource_mut::<game::Game>();
        game.side = Some(0);
        game.stage = sim::MatchStage::Running;
        tap(&mut app, &[Pause]);
        for modifier in [ControlLeft, ShiftRight, AltLeft] {
            tap(&mut app, &[modifier, key]);
            assert!(flag.load(Ordering::Relaxed), "{modifier:?}+{key:?}");
            assert!(!app.world().resource::<pause::PauseRes>().open);
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        for _ in 0..3 {
            app.update();
            assert!(flag.load(Ordering::Relaxed));
            assert!(!app.world().resource::<pause::PauseRes>().open);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .clear();
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(key);
        app.update();
        assert_eq!(flag.load(Ordering::Relaxed), key == F10);
        assert_eq!(app.world().resource::<pause::PauseRes>().open, key == F10);
    }
}

#[test]
fn manual_pause_consumed_escape_does_not_reach_menu_on_release() {
    use crate::settings::{self, SettingsScreen, SettingsStore};
    for open in [false, true] {
        let mut app = client();
        let mut screen = SettingsScreen::default();
        screen.enter(app.world().resource::<SettingsStore>(), true);
        app.insert_resource(screen)
            .add_systems(Update, settings::keys.before(pause::toggle));
        app.world_mut().resource_mut::<pause::PauseRes>().open = open;
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        app.update();
        assert!(!app.world().resource::<SettingsScreen>().open);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Escape);
        app.update();
        assert_eq!(app.world().resource::<pause::PauseRes>().open, open);
        escape(&mut app, !open);
    }
}

#[test]
fn manual_pause_survives_f10_and_cancels_after_modes() {
    use KeyCode::*;
    let mut app = client();
    let flag = install(&mut app, HostMode::Solo);
    let notice = app
        .world_mut()
        .spawn((pause::ManualNotice, Visibility::Hidden))
        .id();
    let mut game = app.world_mut().resource_mut::<game::Game>();
    game.side = Some(0);
    game.stage = sim::MatchStage::Running;
    for keys in [
        &[Pause][..],
        &[ControlLeft, ShiftLeft, KeyP],
        &[ControlRight, ShiftRight, KeyP],
    ] {
        tap(&mut app, keys);
        assert!(flag.load(Ordering::Relaxed));
        assert_eq!(
            app.world().get::<Visibility>(notice),
            Some(&Visibility::Visible)
        );
        tap(&mut app, &[F10]);
        assert!(app.world().resource::<pause::PauseRes>().open);
        assert_eq!(
            app.world().get::<Visibility>(notice),
            Some(&Visibility::Hidden)
        );
        tap(&mut app, keys);
        tap(&mut app, &[F10]);
        assert!(!app.world().resource::<pause::PauseRes>().open);
        assert!(flag.load(Ordering::Relaxed));
        app.world_mut().resource_mut::<input::OrderModes>().guard = true;
        escape(&mut app, false);
        assert!(!app.world().resource::<input::OrderModes>().any());
        assert!(flag.load(Ordering::Relaxed));
        escape(&mut app, false);
        assert!(!flag.load(Ordering::Relaxed));
    }
}

#[test]
fn manual_pause_is_scoped_to_one_solo_match() {
    use KeyCode::*;
    let mut app = client();
    let flag = install(&mut app, HostMode::Solo);
    app.world_mut().resource_mut::<game::Game>().side = Some(0);
    tap(&mut app, &[Pause]); // Sandbox
    assert!(!flag.load(Ordering::Relaxed));
    app.world_mut().resource_mut::<game::Game>().stage = sim::MatchStage::Running;
    tap(&mut app, &[ControlLeft, ShiftRight, AltLeft, KeyP]);
    assert!(!flag.load(Ordering::Relaxed));
    let field = app
        .world_mut()
        .spawn(crate::ui::TextField {
            id: crate::ui::FieldId::Name,
            focused: true,
            value: String::new(),
            max_len: 16,
            numeric: false,
        })
        .id();
    tap(&mut app, &[Pause]);
    assert!(!flag.load(Ordering::Relaxed));
    app.world_mut().despawn(field);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(Pause);
    for _ in 0..4 {
        app.update();
        assert!(flag.load(Ordering::Relaxed));
    }
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    let next = install(&mut app, HostMode::Solo);
    app.update();
    assert!(!next.load(Ordering::Relaxed));
    let lan = install(&mut app, HostMode::Multiplayer);
    tap(&mut app, &[Pause]);
    assert!(!app.world().resource::<HostGuard>().0.manual_paused());
    assert!(!lan.load(Ordering::Relaxed));
    app.world_mut().remove_resource::<HostGuard>();
    tap(&mut app, &[Pause]);
    assert!(!app.world().resource::<pause::PauseRes>().open);
}

#[test]
fn menu_and_outcome_pause_only_solo() {
    for mode in [HostMode::Solo, HostMode::Multiplayer] {
        let mut app = client();
        let flag = install(&mut app, mode);
        let solo = mode == HostMode::Solo;
        escape(&mut app, true);
        assert_eq!(flag.load(Ordering::Relaxed), solo);
        {
            let mut game = app.world_mut().resource_mut::<game::Game>();
            game.side = Some(0);
            game.stage = sim::MatchStage::Over;
            game.victory = sim::Victory::Win;
        }
        escape(&mut app, false);
        assert!(app.world().resource::<hud::BannerRes>().sim_paused());
        assert_eq!(flag.load(Ordering::Relaxed), solo);
        escape(&mut app, false);
        app.world_mut().resource_mut::<game::Game>().victory = sim::Victory::None;
        app.update();
        escape(&mut app, true);
        assert_eq!(flag.load(Ordering::Relaxed), solo);
        // Между матчами sim_pause не запускается в главном меню.
        let next = install(&mut app, HostMode::Solo);
        app.update();
        assert!(next.load(Ordering::Relaxed));
        escape(&mut app, false);
        assert!(!next.load(Ordering::Relaxed));
    }
}

fn connect(addr: SocketAddr, side: u8, link: Option<net::udp::LocalHostLink>) -> App {
    let mut app = client();
    app.init_resource::<Time>()
        .init_resource::<perfprobe::FrameProbe>()
        .insert_resource(GameDirRes(None))
        .insert_resource(game::NetRes::new(
            addr,
            addr.to_string(),
            format!("p{side}"),
            Some(side),
            link,
            None,
        ))
        .add_systems(Update, game::pump.before(pause::toggle));
    app
}

fn tick(app: &App) -> u64 {
    app.world().resource::<game::Game>().tick.unwrap_or(0)
}

#[test]
#[ignore = "UDP loopback и дочерний процесс записи в отдельном профиле"]
fn background_replay() {
    use crate::replay_writer;
    use std::fs;
    let Some(dir) =
        crate::replay_menu::cycle::isolated_profile("hostctl::tests::background_replay")
    else {
        return;
    };
    replay_writer::test_start();
    let bytes = Arc::new(
        fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../replays/golden/battle_small.replay"
        ))
        .unwrap(),
    );
    let mut manual = replay_writer::save_manual("barrier", bytes.clone()).unwrap();
    let args = HostArgs {
        port: 0,
        per_side: 8,
        seed: 77,
        ..default()
    };
    let path = server::record_path(&args);
    let start = |mode| {
        let host = HostHandle::spawn(args.clone(), mode);
        let addr = host.wait_listening(Duration::from_secs(10)).unwrap();
        assert!(addr.ip().is_loopback());
        let mut app = connect(addr, 0, host.local_host.clone());
        app.insert_resource(HostGuard(host));
        drive(&mut [&mut app], |a| tick(a[0]) >= 3);
        assert!(!app
            .world()
            .resource::<HostGuard>()
            .0
            .guests
            .load(Ordering::Relaxed));
        (app, addr)
    };
    let (mut local, _) = start(HostMode::Solo);
    local
        .add_message::<WindowCloseRequested>()
        .add_message::<AppExit>()
        .insert_resource(crate::ui::UiFont(default()))
        .init_resource::<NextState<crate::AppState>>()
        .add_systems(
            First,
            (
                close_window,
                poll_stop.run_if(resource_exists::<PendingStop>),
            )
                .chain(),
        );
    let window = local.world_mut().spawn_empty().id();
    local
        .world_mut()
        .write_message(WindowCloseRequested { window });
    drive(&mut [&mut local], |a| a[0].should_exit().is_some());
    assert!(!local.world().contains_resource::<HostGuard>());
    drop(local);
    let (mut local, addr) = start(HostMode::Multiplayer);
    if std::env::var_os("CR_REPLAY_EXE").is_none() {
        assert!(!path.exists());
        assert!(manual.poll().is_none());
        fs::write(dir.join("barrier.release"), b"").unwrap();
    }
    let mut remote = connect(addr, 1, None);
    drive(&mut [&mut local, &mut remote], |a| tick(a[1]) >= 3);
    assert!(local
        .world()
        .resource::<HostGuard>()
        .0
        .guests
        .load(Ordering::Relaxed));
    drop(remote);
    // Даже при выходе runner без команды остановки Drop хоста ставит итог в очередь.
    local.set_runner(|_| AppExit::Success);
    assert_eq!(local.run(), AppExit::Success);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(result) = manual.poll() {
            result.unwrap();
            break;
        }
        assert!(Instant::now() < deadline, "таймаут ручной записи");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(fs::read(dir.join("barrier.replay")).unwrap(), *bytes);
    let conflict = replay_writer::save_manual("barrier", bytes).unwrap();
    drop(conflict);
    let err = replay_writer::shutdown().unwrap_err().to_string();
    assert!(err.contains("Такой повтор уже есть"), "{err}");
    for file in [path.clone(), path.with_file_name("match-77-1.replay")] {
        let replay = sim::Replay::decode(&fs::read(&file).unwrap()).unwrap();
        assert!(replay.ticks >= 3);
        assert_eq!(replay.final_hash(), replay.expected_hash);
        println!(
            "{} tick={} hash={:016x}",
            file.display(),
            replay.ticks,
            replay.expected_hash
        );
    }
}

/// Прокручиваем кадры, давая клиентам с запасом снять все доступные батчи.
fn drive(apps: &mut [&mut App], until: impl Fn(&[&mut App]) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !until(apps) {
        assert!(Instant::now() < deadline, "UDP: таймаут ожидания батчей");
        for app in apps.iter_mut() {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(net::MS_PER_TICK));
            app.update();
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

// При запуске со стенда CR_RECORD_DIR переопределяет HostArgs::record,
// даже если бинарник уже стартовал из корня проекта. Убираем переменную
// только у дочернего процесса, не затрагивая остальные тесты.
fn rerun_with_local_record(test: &str) -> bool {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    if std::env::current_dir().unwrap() == root && std::env::var_os("CR_RECORD_DIR").is_none() {
        return false;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .current_dir(root)
        .env("CR_LOOPBACK_ONLY", "1")
        .env_remove("CR_RECORD_DIR")
        .args(["--ignored", "--nocapture", "--exact", test])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    print!("{stdout}");
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed;"),
        "сбой изолированной проверки {test}"
    );
    true
}

#[test]
#[ignore = "N-R2-a: нужен импорт классов и хост Solo на loopback"]
fn udp_manual_pause() {
    if rerun_with_local_record("hostctl::tests::udp_manual_pause") {
        return;
    }
    data::SpecDb::load(std::path::Path::new("extracted/units.ron")).unwrap();
    let record = std::env::temp_dir().join(format!("manual-pause-{}", std::process::id()));
    std::fs::create_dir(&record).unwrap();
    let mut lobby = lobby::LobbyState::default();
    lobby.slots[1].ai = true;
    let mut args = lobby::to_host_args(&lobby, 0, 77);
    args.lan = false;
    args.record = record.clone();
    assert_eq!(server::record_path(&args), record.join("match-77.replay"));
    let mode = HostMode::from_menu(&args);
    assert_eq!(mode, HostMode::Solo);
    let host = HostHandle::spawn(args, mode);
    let addr = host.wait_listening(Duration::from_secs(30)).unwrap();
    assert!(addr.ip().is_loopback());
    let mut local = connect(addr, 0, host.local_host.clone());
    local.insert_resource(HostGuard(host));
    drive(&mut [&mut local], |a| tick(a[0]) >= 3);
    // Реальные батчи хоста на нескольких интервалах одного матча.
    for (key, rate) in [
        (None, 28),
        (Some(KeyCode::Minus), 20),
        (Some(KeyCode::Minus), 14),
        (Some(KeyCode::Equal), 20),
        (Some(KeyCode::Equal), 28),
    ] {
        if let Some(key) = key {
            tap(&mut local, &[key]);
        }
        let settled = Instant::now();
        drive(&mut [&mut local], |_| {
            settled.elapsed() >= Duration::from_millis(150)
        });
        let start_tick = tick(&local);
        let start = Instant::now();
        drive(&mut [&mut local], |_| {
            start.elapsed() >= Duration::from_secs(1)
        });
        let ticks = tick(&local) - start_tick;
        println!(
            "solo tempo {rate} Hz: {ticks} ticks in {:?}",
            start.elapsed()
        );
        assert!(ticks.abs_diff(rate) <= 3, "tempo {rate}: {ticks}");
    }
    tap(&mut local, &[KeyCode::Pause]);
    assert!(local.world().resource::<HostGuard>().0.manual_paused());
    let t = Instant::now();
    drive(&mut [&mut local], |_| {
        t.elapsed() > Duration::from_millis(200)
    });
    let frozen = tick(&local);
    drive(&mut [&mut local], |_| {
        t.elapsed() > Duration::from_millis(600)
    });
    assert_eq!(tick(&local), frozen);
    let resumed = Instant::now();
    tap(
        &mut local,
        &[KeyCode::ControlLeft, KeyCode::ShiftRight, KeyCode::KeyP],
    );
    drive(&mut [&mut local], |a| tick(a[0]) >= frozen + 3);
    assert!(resumed.elapsed() >= Duration::from_secs(1) / 28 * 3 / 2);
    tap(&mut local, &[KeyCode::Pause]);
    let t = Instant::now();
    drive(&mut [&mut local], |_| {
        t.elapsed() > Duration::from_millis(200)
    });
    let queued = tick(&local);
    local
        .world()
        .resource::<game::NetRes>()
        .send_commands(vec![sim::Command::Surrender { owner: 0 }]);
    drive(&mut [&mut local], |_| {
        t.elapsed() > Duration::from_millis(550)
    });
    assert_eq!(tick(&local), queued);
    assert_eq!(
        local.world().resource::<game::Game>().victory,
        sim::Victory::None
    );
    escape(&mut local, false);
    drive(&mut [&mut local], |a| {
        a[0].world().resource::<game::Game>().victory == sim::Victory::Lose
    });
    println!(
        "manual pause: frozen={frozen}, queued={queued}, applied={}",
        tick(&local)
    );
    drop(local);
    std::fs::remove_file(record.join("match-77.replay")).unwrap();
    std::fs::remove_dir(record).unwrap();
}

#[test]
#[ignore = "живой UDP, запускается tools/readiness.py --full"]
fn udp_pause() {
    if rerun_with_local_record("hostctl::tests::udp_pause") {
        return;
    }
    for guest in [true, false] {
        // Режим берём из реального лобби. Для транспорта хватает малого
        // встроенного сценария без импортированных данных и порта loopback.
        let record = std::env::temp_dir().join(format!("m4-s4-{}-{guest}", std::process::id()));
        std::fs::create_dir(&record).unwrap();
        let args = HostArgs {
            port: 0,
            per_side: 8,
            record: record.clone(),
            seed: 77,
            ..HostArgs::default()
        };
        assert_eq!(server::record_path(&args), record.join("match-77.replay"));
        let host = HostHandle::spawn(args, custom_mode(guest));
        let addr = host.wait_listening(Duration::from_secs(10)).unwrap();
        assert!(addr.ip().is_loopback());
        let mut local = connect(addr, 0, host.local_host.clone());
        local.insert_resource(HostGuard(host));
        drive(&mut [&mut local], |a| tick(a[0]) >= 3);
        assert_eq!(local.world().resource::<game::NetRes>().side(), Some(0));
        escape(&mut local, true);
        let start = tick(&local);
        if guest {
            drive(&mut [&mut local], |a| tick(a[0]) >= start + 3);
            let mut remote = connect(addr, 1, None);
            drive(&mut [&mut local, &mut remote], |a| tick(a[1]) >= start + 4);
            assert_eq!(remote.world().resource::<game::NetRes>().side(), Some(1));
            escape(&mut remote, true);
            let target = tick(&local).max(tick(&remote)) + 5;
            drive(&mut [&mut local, &mut remote], |a| {
                tick(a[0]) >= target && tick(a[1]) >= target
            });
            println!(
                "udp_pause lan_start={start} host={} guest={}",
                tick(&local),
                tick(&remote)
            );
            drop(remote);
            let after = tick(&local);
            drive(&mut [&mut local], |a| tick(a[0]) >= after + 4);
            escape(&mut local, false);
        } else {
            // Дать дойти батчам, отправленным до открытия меню.
            let t = Instant::now();
            drive(&mut [&mut local], |_| {
                t.elapsed() >= Duration::from_millis(150)
            });
            let frozen = tick(&local);
            drive(&mut [&mut local], |_| {
                t.elapsed() >= Duration::from_millis(550)
            });
            assert_eq!(tick(&local), frozen);
            let resumed = Instant::now();
            escape(&mut local, false);
            drive(&mut [&mut local], |a| tick(a[0]) >= frozen + 3);
            // Ускоренный догон послал бы сразу четыре батча в первом advance.
            // Без догона между первым и третьим — два периода, допускаем
            // половину периода на джиттер потока и передачу локальных пакетов.
            assert!(resumed.elapsed() >= Duration::from_millis(3 * net::MS_PER_TICK / 2));
            println!("udp_pause solo_frozen={frozen} resumed={}", tick(&local));
        }
        drop(local);
        std::fs::remove_file(record.join("match-77.replay")).unwrap();
        std::fs::remove_dir(record).unwrap();
    }
}

fn endgame_app(mode: Option<HostMode>) -> (App, Option<Arc<AtomicBool>>) {
    let mut app = client();
    let flag = mode.map(|mode| install(&mut app, mode));
    app.init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<input::SelRes>()
        .init_resource::<crate::minimap::MinimapRes>()
        .init_resource::<crate::settings::SettingsScreen>()
        .init_resource::<pause::trade::Dialog>()
        .init_resource::<NextState<crate::AppState>>()
        .add_systems(
            Update,
            stats_flow::input
                .after(hud::outcome_pause)
                .before(pause::sim_pause),
        )
        .add_systems(Update, crate::game_input_gate().before(pause::toggle));
    app.world_mut()
        .resource_mut::<crate::minimap::MinimapRes>()
        .visible = false;
    {
        let mut game = app.world_mut().resource_mut::<game::Game>();
        game.side = Some(2);
        game.stage = sim::MatchStage::Running;
        game.victory = sim::Victory::Lose;
    }
    app.update();
    (app, flag)
}

#[test]
fn endgame_minimap_hotkey_preserves_modal_and_pause() {
    use KeyCode::*;
    let (mut app, flag) = endgame_app(Some(HostMode::Solo));
    let flag = flag.unwrap();
    for visible in [true, false] {
        tap(&mut app, &[AltLeft, KeyM]);
        assert_eq!(
            app.world().resource::<crate::minimap::MinimapRes>().visible,
            visible
        );
        assert!(app.world().resource::<resbar::UiHover>().modal);
        assert!(app.world().resource::<hud::BannerRes>().sim_paused());
        assert!(flag.load(Ordering::Relaxed));
    }
}

#[test]
fn endgame_key_routes_and_pause_reach_host_and_guest() {
    use client::logic::endgame::Close;
    use KeyCode::*;
    for (mode, back, esc) in [
        (Some(HostMode::Solo), Close::Spectate, Close::Statistics),
        (
            Some(HostMode::Multiplayer),
            Close::Statistics,
            Close::Spectate,
        ),
        (None, Close::Statistics, Close::Spectate),
    ] {
        for (key, route) in [(Backspace, back), (Escape, esc)] {
            let (mut app, flag) = endgame_app(mode);
            tap(&mut app, &[F10]);
            tap(&mut app, &[ShiftLeft, Escape]);
            assert!(app.world().resource::<resbar::UiHover>().modal);
            assert!(!app.world().resource::<pause::PauseRes>().open);
            assert_eq!(
                flag.as_ref().map(|f| f.load(Ordering::Relaxed)),
                mode.map(|m| m == HostMode::Solo)
            );
            assert!(!app.world().resource::<crate::minimap::MinimapRes>().visible);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
            app.update();
            assert_eq!(
                app.world().resource::<hud::BannerRes>().sim_paused(),
                key == Escape
            );
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .reset_all();
            app.update();
            assert!(!app.world().resource::<pause::PauseRes>().open);
            assert_eq!(
                app.world().resource::<hud::BannerRes>().dismissed,
                Some(route)
            );
            let statistics = route == Close::Statistics;
            assert_eq!(app.world().resource::<StatsFlow>().open, statistics);
            assert_eq!(
                app.world().resource::<crate::minimap::MinimapRes>().visible,
                !statistics
            );
            assert_eq!(app.world().resource::<game::Game>().play_side(), Some(2));
            let paused = statistics && mode == Some(HostMode::Solo);
            assert_eq!(
                flag.as_ref().is_some_and(|f| f.load(Ordering::Relaxed)),
                paused
            );
            if statistics {
                for key in [Escape, F10, Enter, Backspace, Pause, F4] {
                    tap(&mut app, &[key]);
                    assert!(app.world().resource::<StatsFlow>().open);
                    assert!(!app.world().resource::<pause::PauseRes>().open);
                }
                tap(&mut app, &[AltLeft, KeyM]);
                assert!(!app.world().resource::<crate::minimap::MinimapRes>().visible);
                assert!(app.world().resource::<resbar::UiHover>().modal);
                assert_eq!(app.world().resource::<StatsFlow>().player, 2);
                stats_click(&mut app, StatsAction::Resume);
                assert!(!app.world().resource::<StatsFlow>().open);
                assert!(app.world().resource::<crate::minimap::MinimapRes>().visible);
                assert_eq!(
                    flag.as_ref().is_some_and(|f| f.load(Ordering::Relaxed)),
                    paused
                );
                if paused {
                    escape(&mut app, false);
                }
            }
            assert!(!flag.as_ref().is_some_and(|f| f.load(Ordering::Relaxed)));
            escape(&mut app, true);
            escape(&mut app, false);
            assert!(!app.world().resource::<hud::BannerRes>().sim_paused());
            app.world_mut().resource_mut::<game::Game>().victory = sim::Victory::None;
            app.update();
            assert_eq!(app.world().resource::<hud::BannerRes>().dismissed, None);
        }
    }
}

fn stats_click(app: &mut App, button: impl Component) {
    let entity = app
        .world_mut()
        .spawn((crate::GameEnt, button, Interaction::Pressed))
        .id();
    let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    mouse.clear();
    mouse.press(MouseButton::Left);
    app.update();
    let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    mouse.clear();
    mouse.release(MouseButton::Left);
    *app.world_mut().get_mut::<Interaction>(entity).unwrap() = Interaction::Hovered;
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .clear();
    app.world_mut().despawn(entity);
}

#[test]
fn endgame_cross_requires_both_edges_on_button() {
    use Interaction::{Hovered, Pressed};
    let (mut app, _) = endgame_app(Some(HostMode::Solo));
    let cross = app
        .world_mut()
        .spawn((crate::endgame::EndgameClose, Interaction::None))
        .id();
    for (down, up) in [
        (Interaction::None, Interaction::None),
        (Pressed, Interaction::None),
        (Interaction::None, Hovered),
        (Pressed, Hovered),
    ] {
        *app.world_mut().get_mut::<Interaction>(cross).unwrap() = down;
        let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        mouse.clear();
        mouse.press(MouseButton::Left);
        app.update();
        assert!(app.world().resource::<hud::BannerRes>().sim_paused());
        *app.world_mut().get_mut::<Interaction>(cross).unwrap() = up;
        let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        mouse.clear();
        mouse.release(MouseButton::Left);
        app.update();
        assert_eq!(
            app.world().resource::<hud::BannerRes>().sim_paused(),
            !(down == Pressed && up == Hovered)
        );
    }
    assert_eq!(
        app.world().resource::<hud::BannerRes>().dismissed,
        Some(client::logic::endgame::Close::Statistics)
    );
    assert!(app.world().resource::<StatsFlow>().open);
}

#[test]
fn endgame_stats_navigation_and_menu_layer() {
    use StatsAction::*;
    let (mut app, flag) = endgame_app(Some(HostMode::Solo));
    let flag = flag.unwrap();
    tap(&mut app, &[KeyCode::Escape]);
    for (action, page) in [
        (Prev, 0),
        (Next, 1),
        (Next, 2),
        (Next, 2),
        (Player(3), 2),
        (Prev, 1),
        (Prev, 0),
    ] {
        stats_click(&mut app, action);
        assert_eq!(app.world().resource::<StatsFlow>().page, page);
    }
    assert_eq!(app.world().resource::<StatsFlow>().player, 3);
    assert_eq!(app.world().resource::<game::Game>().side, Some(2));
    stats_click(&mut app, SaveReplay);
    assert!(app.world().resource::<StatsFlow>().save_open);
    stats_click(&mut app, Next);
    assert_eq!(app.world().resource::<StatsFlow>().page, 0);
    app.world_mut().resource_mut::<StatsFlow>().save_open = false;
    app.world_mut().resource_mut::<pause::PauseRes>().open = true;
    tap(&mut app, &[KeyCode::F10]);
    stats_click(&mut app, Resume);
    assert!(app.world().resource::<pause::PauseRes>().open);
    assert!(flag.load(Ordering::Relaxed));
    escape(&mut app, false);
    assert!(!flag.load(Ordering::Relaxed));
}

#[test]
fn endgame_restart_requires_terminal_event() {
    let mut app = App::new();
    install(&mut app, HostMode::Solo);
    let mut host = app.world_mut().resource_mut::<HostGuard>();
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(HostEvent::Listening(([127, 0, 0, 1], 7777).into()))
        .unwrap();
    drop(tx);
    host.0.rx = Mutex::new(rx);
    assert!(host.0.stop().unwrap_err().contains("не подтвердил"));
}

/// Реальный одиночный хост, клиент и переходы Game → Menu → Game. Только
/// отрисовку и физическую мышь заменяют компоненты кнопок и Input.
#[test]
#[ignore = "M4: импортированные данные матча и UDP loopback"]
fn endgame_stats_match_cycle() {
    use crate::{menu, AppState};
    use bevy::ecs::system::RunSystemOnce;
    if rerun_with_local_record("hostctl::tests::endgame_stats_match_cycle") {
        return;
    }
    data::SpecDb::load(std::path::Path::new("extracted/units.ron")).unwrap();
    let record = std::env::temp_dir().join(format!("stats-cycle-{}", std::process::id()));
    std::fs::create_dir(&record).unwrap();
    let mut app = App::new();
    app.add_plugins(bevy::state::app::StatesPlugin)
        .init_state::<AppState>()
        .init_resource::<Time>()
        .init_resource::<perfprobe::FrameProbe>()
        .insert_resource(GameDirRes(None))
        .insert_resource(menu::MenuState::new(false))
        .insert_resource(game::Game::new())
        .init_resource::<input::FiredShortcuts>()
        .init_resource::<input::OrderModes>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<crate::settings::SettingsStore>()
        .init_resource::<crate::settings::SettingsScreen>()
        .init_resource::<crate::minimap::MinimapRes>()
        .init_resource::<resbar::UiHover>()
        .add_systems(PreUpdate, input::shortcuts)
        .add_systems(
            OnEnter(AppState::Menu),
            (menu::enter, menu::restart).chain(),
        )
        .add_systems(OnExit(AppState::Menu), menu::exit)
        .add_systems(OnEnter(AppState::Game), crate::game_enter)
        .add_systems(OnExit(AppState::Game), crate::game_exit)
        .add_systems(
            Update,
            (menu::host_poll, menu::status_text)
                .chain()
                .run_if(in_state(AppState::Menu)),
        )
        .add_systems(
            Update,
            (
                crate::game_input_gate(),
                game::pump,
                pause::toggle,
                pause::surrender_visibility,
                pause::buttons,
                hud::outcome_pause,
                stats_flow::input,
                pause::sim_pause,
            )
                .chain()
                .run_if(in_state(AppState::Game)),
        );
    app.update();
    let mut lobby = lobby::LobbyState::default();
    lobby.slots[1].ai = true;
    lobby.slots[0].color = 3;
    let mut args = lobby::to_host_args(&lobby, 0, 77);
    args.lan = false;
    args.record = record.clone();
    assert_eq!(server::record_path(&args), record.join("match-77.replay"));
    let start = |app: &mut App| {
        let args = args.clone();
        app.world_mut()
            .run_system_once(
                move |mut cmd: Commands, mut menu: ResMut<menu::MenuState>| {
                    let colors = args.lobby.colors.clone();
                    menu::spawn_host(
                        &mut cmd,
                        &mut menu,
                        args.clone(),
                        "solo",
                        false,
                        Some(colors),
                    );
                },
            )
            .unwrap();
    };
    let status = app
        .world_mut()
        .spawn((menu::StatusText, Text::default(), TextColor::default()))
        .id();
    start(&mut app);
    for (action, fail_write) in [
        (StatsAction::Restart, false),
        (StatsAction::Exit, false),
        (StatsAction::Restart, true),
    ] {
        if fail_write {
            start(&mut app);
        }
        drive(&mut [&mut app], |a| tick(a[0]) >= 3);
        let session = app.world().resource::<menu::PendingSession>();
        assert_eq!(session.name, "solo");
        assert_eq!(session.colors[0], 3);
        let stats = app.world().resource::<StatsFlow>();
        assert!(!stats.open);
        assert_eq!((stats.page, stats.player), (0, 0));
        assert!(!app.world().resource::<resbar::UiHover>().modal);
        let button = app
            .world_mut()
            .spawn((
                crate::GameEnt,
                pause::PauseButton::Statistics,
                Node::default(),
            ))
            .id();
        app.update();
        assert_eq!(
            app.world().get::<Node>(button).unwrap().display,
            Display::None
        );
        app.world()
            .resource::<game::NetRes>()
            .send_commands(vec![sim::Command::Surrender { owner: 0 }]);
        drive(&mut [&mut app], |a| {
            a[0].world().resource::<hud::BannerRes>().sim_paused()
        });
        assert_eq!(
            app.world().get::<Node>(button).unwrap().display,
            Display::Flex
        );
        tap(&mut app, &[KeyCode::Escape]);
        assert!(app.world().resource::<StatsFlow>().open);
        stats_click(&mut app, StatsAction::Next);
        stats_click(&mut app, StatsAction::Next);
        stats_click(&mut app, StatsAction::Player(1));
        stats_click(&mut app, StatsAction::Resume);
        escape(&mut app, false);
        tap(&mut app, &[KeyCode::F10]);
        stats_click(&mut app, pause::PauseButton::Statistics);
        let stats = app.world().resource::<StatsFlow>();
        assert!(stats.open);
        assert_eq!((stats.page, stats.player), (2, 1));
        // Третий матч. Валидный повтор второго уже лежит по тому же пути.
        // Каталог на месте tmp гарантирует ошибку именно при финальной записи.
        let path = server::record_path(&args);
        let tmp = path.with_extension("replay.tmp");
        let stale = fail_write.then(|| {
            let bytes = std::fs::read(&path).unwrap();
            std::fs::create_dir(&tmp).unwrap();
            bytes
        });
        stats_click(&mut app, action);
        assert!(!app.world().contains_resource::<HostGuard>());
        app.update();
        assert!(app.world().get_entity(button).is_err());
        assert!(!app.world().contains_resource::<game::NetRes>());
        assert!(!app.world().contains_resource::<StatsFlow>());
        assert!(!app.world().contains_resource::<menu::Restart>());
        assert_eq!(
            app.world().resource::<State<AppState>>().get(),
            &AppState::Menu
        );
        assert_eq!(
            app.world().contains_resource::<HostGuard>(),
            action == StatsAction::Restart && !fail_write
        );
        if let Some(stale) = stale {
            app.update();
            let menu = app.world().resource::<menu::MenuState>();
            assert_eq!(menu.screen, menu::Screen::Custom);
            assert!(!menu.starting);
            assert!(!app.world().contains_resource::<HostGuard>());
            assert!(!app.world().contains_resource::<menu::PendingSession>());
            let err = menu.error.as_ref().unwrap();
            assert!(err.contains("Перезапуск отменён") && err.contains("match-77.replay.tmp"));
            assert_eq!(&app.world().get::<Text>(status).unwrap().0, err);
            assert_eq!(std::fs::read(path).unwrap(), stale);
            assert!(!record.join("match-77-2.replay").exists());
            std::fs::remove_dir(tmp).unwrap();
            println!("{err}");
        }
    }
    for name in ["match-77-1.replay", "match-77.replay"] {
        let file = record.join(name);
        let replay = sim::Replay::decode(&std::fs::read(&file).unwrap()).unwrap();
        let world = replay.run_with(|_, _| {});
        assert_eq!(sim::snapshot::state_hash(&world), replay.expected_hash);
        assert_eq!(world.victory(0), sim::Victory::Lose);
        println!(
            "{name} tick={} hash={:016x}",
            world.tick, replay.expected_hash
        );
        std::fs::remove_file(file).unwrap();
    }
    std::fs::remove_dir(record).unwrap();
}
