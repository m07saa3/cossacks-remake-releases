//! Основное меню в отдельном профиле, без окна. Для продолжения Solo
//! подключаемся по UDP к новому хосту на loopback.
use super::{control, finish, playing, Watching};
use crate::{
    bitfont::BitFonts,
    fow,
    game::{self, Game, NetRes},
    hud,
    hudatlas::HudAtlasRes,
    input,
    lobby::LobbyState,
    menu::{self, MenuButton, MenuState, Screen},
    pause::{self, PauseButton},
    save_replay::Action,
    statistics,
    stats_flow::{self, StatsAction, StatsFlow},
    ui::{self, UiFont},
    AppState, GameDirRes,
};
use bevy::{
    input::{keyboard::KeyboardInput, mouse::MouseWheel},
    prelude::*,
};
use std::{
    env, fs, process,
    time::{Duration, Instant},
};

fn client() -> App {
    client_with(|_| {})
}

fn client_with(configure: impl FnOnce(&mut App)) -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            Duration::from_millis(net::MS_PER_TICK),
        ))
        .init_state::<AppState>()
        .add_message::<KeyboardInput>()
        .add_message::<MouseWheel>()
        .init_resource::<crate::perfprobe::FrameProbe>()
        .insert_resource(GameDirRes(None))
        .insert_resource(MenuState::new(false))
        .init_resource::<LobbyState>()
        .insert_resource(UiFont(default()))
        .insert_resource(ui::UiSerif(None))
        .init_resource::<BitFonts>()
        .init_resource::<HudAtlasRes>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<crate::render::FogVeilRes>()
        .insert_resource(Game::new())
        .init_resource::<input::FiredShortcuts>()
        .init_resource::<input::OrderModes>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<crate::settings::SettingsStore>()
        .init_resource::<crate::settings::SettingsScreen>()
        .init_resource::<crate::minimap::MinimapRes>()
        .init_resource::<crate::resbar::UiHover>()
        .add_systems(PreUpdate, input::shortcuts)
        .add_systems(
            OnEnter(AppState::Menu),
            (menu::enter, menu::restart).chain(),
        )
        .add_systems(OnExit(AppState::Menu), menu::exit)
        .add_systems(
            OnEnter(AppState::Game),
            (crate::game_enter, pause::setup).chain(),
        )
        .add_systems(OnExit(AppState::Game), crate::game_exit)
        .add_systems(
            Update,
            (
                menu::sync_screen,
                super::input,
                menu::buttons,
                menu::host_poll,
            )
                .chain()
                .run_if(in_state(AppState::Menu)),
        )
        .add_systems(
            Update,
            (
                crate::game_input_gate(),
                pause::toggle,
                control.run_if(resource_exists::<Watching>),
                game::pump,
                fow::update,
                pause::surrender_visibility,
                pause::buttons,
                crate::modal::build,
                hud::outcome_pause.run_if(playing),
                stats_flow::input,
                pause::sim_pause,
                finish.run_if(resource_exists::<Watching>),
                statistics::draw,
            )
                .chain()
                .run_if(in_state(AppState::Game)),
        );
    configure(&mut app);
    app.update();
    app
}

#[path = "picking.rs"]
mod picking;

fn click<T: Component + PartialEq>(app: &mut App, target: T) {
    let w = app.world_mut();
    let id = w
        .query::<(Entity, &T)>()
        .iter(w)
        .find(|(_, b)| **b == target)
        .unwrap_or_else(|| panic!("нет кнопки {}", std::any::type_name::<T>()))
        .0;
    for state in [Interaction::Pressed, Interaction::Hovered] {
        let w = app.world_mut();
        *w.get_mut::<Interaction>(id).unwrap() = state;
        let mut mouse = w.resource_mut::<ButtonInput<MouseButton>>();
        mouse.clear();
        if state == Interaction::Pressed {
            mouse.press(MouseButton::Left);
        } else {
            mouse.release(MouseButton::Left);
        }
        app.update();
    }
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .clear();
    app.update();
}

fn key(app: &mut App, key: KeyCode) {
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(key);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.update();
}

fn progress(app: &App) -> crate::simthread::Playback {
    app.world().resource::<NetRes>().playback().unwrap()
}

fn drive(app: &mut App, stage: &str, done: impl Fn(&mut World) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(app.world_mut()) {
        assert!(Instant::now() < deadline, "таймаут {stage}");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn stats(app: &mut App) {
    key(app, KeyCode::F10);
    assert!(app.world().resource::<pause::PauseRes>().open);
    click(app, PauseButton::Statistics);
    assert!(app.world().resource::<StatsFlow>().open);
}

pub(crate) fn isolated_profile(test: &str) -> Option<std::path::PathBuf> {
    if env::var_os("CR_PLAYBACK_TEST_PROFILE").is_none() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let profile = env::temp_dir().join(format!(
            "{}-{}-{nonce}",
            test.replace("::", "-"),
            process::id()
        ));
        fs::create_dir(&profile).unwrap();
        let result = process::Command::new(env::current_exe().unwrap())
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .env("APPDATA", &profile)
            .env("CR_PLAYBACK_TEST_PROFILE", &profile)
            .env("CR_RECORD_DIR", profile.join("matches"))
            .env("CR_LOOPBACK_ONLY", "1")
            .args(["--include-ignored", "--nocapture", "--exact", test])
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        print!("{stdout}");
        eprint!("{}", String::from_utf8_lossy(&result.stderr));
        assert!(
            result.status.success() && stdout.contains("test result: ok. 1 passed;"),
            "сбой {test}, профиль {}",
            profile.display()
        );
        fs::remove_dir_all(profile).unwrap();
        return None;
    }
    let dir = crate::save_replay::storage::directory();
    assert_eq!(
        dir,
        std::path::PathBuf::from(env::var_os("CR_PLAYBACK_TEST_PROFILE").unwrap())
            .join("cossacks-remake/replays")
    );
    fs::create_dir_all(&dir).unwrap();
    Some(dir)
}

/// Проверка через те же кнопки и host_poll, что у главного меню.
pub(crate) fn continue_solo(args: &server::HostArgs, mut baseline: sim::World) {
    use crate::hostctl::{HostGuard, HostMode};
    use sim::{snapshot::state_hash, victory::Victory, Command, Replay};
    let saved_tick = baseline.tick;
    let path = server::record_path(args);
    let root = std::path::PathBuf::from(env::var_os("CR_PLAYBACK_TEST_PROFILE").unwrap());
    assert_eq!(path.parent().unwrap(), root.join("matches"));
    let previous = fs::read(&path).unwrap();
    let old = Replay::decode(&previous).unwrap();
    assert_eq!(old.ticks, saved_tick);
    let mut app = client();
    click(&mut app, MenuButton::OpenGame);
    assert_eq!(app.world().resource::<MenuState>().screen, Screen::LoadGame);
    drive(&mut app, "список сохранений", |w| {
        w.query::<&Action>()
            .iter(w)
            .any(|a| *a == Action::Select(0))
    });
    click(&mut app, Action::Select(0));
    // Повреждение контрольной суммы обнаруживается до старта хоста. В этом
    // же окне должна работать повторная загрузка исправленного файла.
    let saves = server::saves::SaveDir::new(root.join("cossacks-remake").join("saves"));
    let slot = server::saves::AUTOSAVE_NAME;
    let original = saves.read_bytes(slot).unwrap();
    let mut damaged = original.clone();
    *damaged.last_mut().unwrap() ^= 1;
    saves.write_bytes(slot, &damaged).unwrap();
    click(&mut app, Action::Load);
    drive(
        &mut app,
        "ошибка контрольной суммы",
        |w| {
            w.query::<&Text>()
                .iter(w)
                .any(|t| t.0.contains("повреждено сохранение"))
        },
    );
    assert!(!app.world().contains_resource::<HostGuard>());
    assert!(!app.world().contains_resource::<NetRes>());
    assert_eq!(fs::read(&path).unwrap(), previous);
    assert_eq!(saves.read_bytes(slot).unwrap(), damaged);
    assert_eq!(fs::read_dir(root.join("matches")).unwrap().count(), 1);
    assert_eq!(fs::read_dir(saves.root()).unwrap().count(), 1);
    saves.write_bytes(slot, &original).unwrap();
    click(&mut app, Action::Load);
    drive(&mut app, "Live", |w| {
        w.get_resource::<NetRes>()
            .is_some_and(|n| n.state() == net::ClientState::Live && n.world().is_some())
    });
    assert!(!app.world().contains_resource::<Watching>());
    let host = &app.world().resource::<HostGuard>().0;
    assert_eq!(host.mode(), HostMode::Solo);
    assert_eq!(host.restart_args().unwrap().lobby.slots, args.lobby.slots);
    assert_eq!(
        host.solo_tick_rate(),
        Some(sim::TICK_RATE * args.speed_factor() / 10)
    );
    let pending = app.world().resource::<menu::PendingSession>();
    assert!(pending.addr.ip().is_loopback());
    assert_eq!(pending.colors[0], args.lobby.slots[0].color);
    let net = app.world().resource::<NetRes>();
    assert_eq!(net.side(), Some(0));
    assert!(net.world().unwrap().tick >= saved_tick);
    net.send_commands(vec![Command::Surrender { owner: 0 }]);
    drive(&mut app, "итог", |w| {
        w.resource::<hud::BannerRes>().sim_paused()
    });
    let live = app.world().resource::<NetRes>().world().unwrap();
    assert_eq!(live.victory(0), Victory::Lose);
    assert_eq!(live.victory(1), Victory::Win);
    let tick = live.tick;
    let hash = state_hash(live);
    app.world_mut()
        .remove_resource::<HostGuard>()
        .unwrap()
        .0
        .stop()
        .unwrap();
    crate::replay_writer::shutdown().unwrap();
    assert_eq!(previous, fs::read(&path).unwrap());
    let continued = path.with_file_name(format!("match-{}-1.replay", args.seed));
    let replay = Replay::decode(&fs::read(continued).unwrap()).unwrap();
    assert!(replay.commands.starts_with(&old.commands));
    let [(at, Command::Surrender { owner: 0 })] = &replay.commands[old.commands.len()..] else {
        panic!("ожидался приказ завершения после загрузки")
    };
    assert!(*at >= saved_tick);
    assert!(replay.ticks >= tick);
    while baseline.tick < replay.ticks {
        if baseline.tick == *at {
            baseline.step(&[Command::Surrender { owner: 0 }]);
        } else {
            baseline.step(&[]);
        }
        if baseline.tick == tick {
            assert_eq!(state_hash(&baseline), hash);
        }
    }
    let end = replay.run_with(|_, _| {});
    assert_eq!(state_hash(&end), replay.expected_hash);
    assert_eq!(state_hash(&baseline), replay.expected_hash);
    for side in [0, 1] {
        assert_eq!(end.stat(side), baseline.stat(side));
        assert_eq!(end.victory(side), baseline.victory(side));
    }
    println!(
        "M4_RESUME_OK saved={saved_tick} ticks={} hash={:016x}",
        replay.ticks, replay.expected_hash
    );
}

#[test]
fn legacy_solo_keeps_file_and_returns_to_menu() {
    let Some(profile) =
        isolated_profile("replay_menu::cycle::legacy_solo_keeps_file_and_returns_to_menu")
    else {
        return;
    };
    let saves = server::saves::SaveDir::new(profile.with_file_name("saves"));
    let world = sim::scenario::battle(2, 3, 42).world();
    let path = saves.save_world("autosave", &world, &[]).unwrap();
    let bytes = fs::read(&path).unwrap();
    let record = server::record_path(&server::HostArgs::default());
    assert_eq!(
        record.parent().unwrap(),
        profile.parent().unwrap().parent().unwrap().join("matches")
    );
    fs::create_dir_all(record.parent().unwrap()).unwrap();
    fs::write(&record, b"old replay").unwrap();
    let mut app = client();
    key(&mut app, KeyCode::KeyL);
    drive(
        &mut app,
        "выбор старого сохранения",
        |w| {
            w.query::<&Action>()
                .iter(w)
                .any(|a| *a == Action::Select(0))
        },
    );
    assert_eq!(app.world().resource::<MenuState>().screen, Screen::LoadGame);
    click(&mut app, Action::Select(0));
    // Один и тот же слот повторно открывается после отказа. Каждый раз
    // ожидаем новую диагностику и неизменность обоих файлов.
    let mut future = bytes.clone();
    let version = sim::saveload::SAVE_VERSION + 1;
    future[4..8].copy_from_slice(&version.to_le_bytes());
    let mut wrong_magic = bytes.clone();
    wrong_magic[0] ^= 1;
    let version_message = format!(
        "версия сейва {version}, ядро ждёт {}",
        sim::saveload::SAVE_VERSION
    );
    for (source, message) in [
        (&bytes[..4], "короче заголовка"),
        (wrong_magic.as_slice(), "неверная магия"),
        (future.as_slice(), version_message.as_str()),
        (bytes.as_slice(), "нет истории"),
    ] {
        fs::write(&path, source).unwrap();
        key(&mut app, KeyCode::Enter);
        drive(&mut app, message, |w| {
            w.query::<&Text>().iter(w).any(|t| t.0.contains(message))
        });
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::LoadGame);
        assert!(!app.world().contains_resource::<crate::hostctl::HostGuard>());
        assert!(!app.world().contains_resource::<NetRes>());
        assert_eq!(fs::read(&path).unwrap(), source);
        assert_eq!(fs::read(&record).unwrap(), b"old replay");
        assert_eq!(fs::read_dir(record.parent().unwrap()).unwrap().count(), 1);
        assert_eq!(fs::read_dir(saves.root()).unwrap().count(), 1);
    }
    click(&mut app, Action::Close);
    assert_eq!(app.world().resource::<MenuState>().screen, Screen::Main);
    assert_eq!(fs::read(record).unwrap(), b"old replay");
    assert_eq!(fs::read(path).unwrap(), bytes);
}
fn open_record(app: &mut App) {
    click(app, MenuButton::OpenReplay);
    assert_eq!(app.world().resource::<MenuState>().screen, Screen::Replay);
    drive(app, "список", |w| {
        w.query::<&Action>()
            .iter(w)
            .any(|a| *a == Action::Select(0))
    });
    click(app, Action::Select(0));
    key(app, KeyCode::Enter);
    drive(app, "старт", |w| w.contains_resource::<Watching>());
    let w = app.world();
    assert_eq!(w.resource::<State<AppState>>().get(), &AppState::Game);
    assert!(!w.contains_resource::<crate::hostctl::HostGuard>());
    assert!(!w.contains_resource::<menu::PendingSession>());
    assert!(w.resource::<NetRes>().is_replay());
}
fn check_armies(w: &World, side: u8) {
    let world = w.resource::<NetRes>().world().unwrap();
    let game = w.resource::<Game>();
    let fog = w.resource::<fow::FowRes>();
    assert!(fog.fow.enabled());
    assert_eq!(game.play_side(), Some(side));
    for owner in [2, 5] {
        assert!(world.player(owner).present());
        assert_eq!(
            world
                .units
                .iter()
                .filter(|u| u.alive && u.owner == owner)
                .count(),
            4
        );
        let mut count = 0;
        for u in game.units.iter().filter(|u| u.alive && u.owner == owner) {
            assert_eq!(fog.fow.is_visible(u.x, u.y), owner == side);
            assert_eq!(fog.shows(owner, u.x, u.y), owner == side);
            count += 1;
        }
        assert_eq!(count, 4);
    }
}

#[test]
#[ignore = "Изолированный профиль и настоящий поток локального просмотра"]
fn playback_menu_cycle() {
    let Some(dir) = isolated_profile("replay_menu::cycle::playback_menu_cycle") else {
        return;
    };
    let path = dir.join("Партия.replay");
    let mut app = client();
    let ticks = 36;
    let mut replay = sim::scenario::battle(4, ticks, 123);
    // Ресурсы индексируются по owner, а не по порядку в MatchStart::slots.
    replay.start_resources.resize(6, default());
    replay.start_resources.swap(0, 2);
    replay.start_resources.swap(1, 5);
    replay.start = Some(sim::start::MatchStart {
        slots: vec![2, 5],
        bots: vec![Some(1), None],
        colors: vec![4, 3],
        ..default()
    });
    for (_, cmd) in &mut replay.commands {
        if let sim::Command::Spawn { owner, .. } = cmd {
            *owner = [2, 5][*owner as usize];
        }
    }
    let expected = replay.final_hash();
    assert_ne!(expected, 0);
    assert_eq!(replay.commands.len(), 10);
    let mut actual = 0;
    for corrupt in [false, true] {
        replay.expected_hash = expected ^ u64::from(corrupt);
        fs::write(&path, replay.encode().unwrap()).unwrap();
        open_record(&mut app);
        let w = app.world();
        assert_eq!(w.resource::<Game>().play_side(), Some(5));
        assert_eq!(w.resource::<Game>().color_of(5), 3);
        assert!(w.resource::<fow::FowRes>().ours(5));
        let start = progress(&app);
        assert_eq!(start.tick, 0);
        assert!(!start.paused && start.error.is_none() && start.actual_hash.is_none());
        assert_eq!(start.expected_hash, replay.expected_hash);
        assert_eq!(start.speed, 10);
        assert!(!w.resource::<StatsFlow>().open);
        if !corrupt {
            drive(&mut app, "первые команды", |w| {
                w.resource::<NetRes>().playback().unwrap().tick >= 2
            });
            key(&mut app, KeyCode::Pause);
            let frozen = progress(&app);
            assert!(frozen.paused);
            check_armies(app.world(), 5);
            key(&mut app, KeyCode::Numpad1);
            let w = app.world();
            check_armies(w, 0);
            let empty = w.resource::<Game>();
            assert_eq!(empty.play_side(), Some(0));
            assert!(!w.resource::<NetRes>().world().unwrap().player(0).present());
            let fog = w.resource::<fow::FowRes>();
            assert!(fog.fow.enabled() && fog.ours(0));
            assert!(!fog.ours(2) && !fog.ours(5));
            assert!(!fog.fow.cells().is_empty());
            assert!(fog.fow.cells().iter().all(|&cell| {
                use client::logic::fow::Vis;
                Vis::from(cell) == Vis::Unknown
            }));
            app.world_mut()
                .resource_mut::<input::SelRes>()
                .current
                .push(sim::UnitId {
                    index: 0,
                    generation: 0,
                });
            key(&mut app, KeyCode::Numpad3);
            let w = app.world();
            check_armies(w, 2);
            assert_eq!(w.resource::<Game>().play_side(), Some(2));
            assert!(w.resource::<input::SelRes>().current.is_empty());
            let fog = w.resource::<fow::FowRes>();
            assert!(fog.ours(2) && !fog.ours(5));
            assert_eq!(fog.switch, Some(true));
            stats(&mut app);
            assert_eq!(app.world().resource::<StatsFlow>().player, 2);
            click(&mut app, StatsAction::Resume);
            click(&mut app, PauseButton::Resume);
            assert!(progress(&app).paused);
            assert_eq!(progress(&app).tick, frozen.tick);
            key(&mut app, KeyCode::Pause);
            assert!(!progress(&app).paused);
            key(&mut app, KeyCode::Equal);
            assert_eq!(progress(&app).speed, 14);
            // Лишний Spawn изменил бы хеш финального мира.
            app.world()
                .resource::<NetRes>()
                .send_commands(vec![replay.commands[0].1.clone()]);
        }
        drive(&mut app, "финиш", |w| {
            w.resource::<NetRes>()
                .playback()
                .unwrap()
                .actual_hash
                .is_some()
        });
        let end = progress(&app);
        assert_eq!(end.tick, ticks);
        assert_eq!(end.actual_hash, Some(expected));
        assert_eq!(end.error.is_some(), corrupt);
        let hash = sim::snapshot::state_hash(app.world().resource::<NetRes>().world().unwrap());
        assert_eq!(hash, expected);
        let w = app.world_mut();
        let notice = w
            .query_filtered::<&Text, With<super::Notice>>()
            .single(w)
            .unwrap();
        assert!(notice.0.contains(&format!("{hash:016x}")));
        assert!(notice.0.contains(if corrupt {
            "не совпал"
        } else {
            "совпал"
        }));
        if corrupt {
            key(&mut app, KeyCode::Escape);
            click(&mut app, PauseButton::Leave);
            key(&mut app, KeyCode::Enter);
            app.update();
        } else {
            actual = hash;
            stats(&mut app);
            click(&mut app, StatsAction::Exit);
        }
        let w = app.world();
        assert_eq!(w.resource::<State<AppState>>().get(), &AppState::Menu);
        assert_eq!(w.resource::<MenuState>().screen, Screen::Main);
        assert!(!w.contains_resource::<Watching>());
        assert!(!w.contains_resource::<NetRes>());
        assert!(!w.contains_resource::<StatsFlow>());
        assert_eq!(w.resource::<Game>().tick, None);
    }
    println!("M4_PLAYBACK_OK ticks={ticks} expected={expected:016x} actual={actual:016x}");
}

#[test]
#[ignore = "CR_TEST_REPLAY — абсолютный путь к записи хоста"]
fn playback_exported_file() {
    let source =
        std::path::PathBuf::from(env::var_os("CR_TEST_REPLAY").expect("нужен CR_TEST_REPLAY"));
    assert!(source.is_absolute());
    let Some(dir) = isolated_profile("replay_menu::cycle::playback_exported_file") else {
        return;
    };
    let bytes = fs::read(&source).unwrap();
    let replay = sim::Replay::decode(&bytes).unwrap();
    let ticks = replay.ticks;
    let expected = replay.expected_hash;
    assert_ne!(expected, 0);
    fs::write(dir.join("Экспорт.replay"), &bytes).unwrap();
    let mut app = client();
    open_record(&mut app);
    assert_eq!(progress(&app).expected_hash, expected);
    assert_eq!(progress(&app).ticks, ticks);
    let deadline = Instant::now() + Duration::from_secs(30 + ticks / 10);
    loop {
        let p = progress(&app);
        assert!(p.error.is_none(), "{p:?}");
        if let Some(actual) = p.actual_hash {
            assert_eq!(p.tick, ticks);
            assert_eq!(actual, expected);
            assert_eq!(
                sim::snapshot::state_hash(app.world().resource::<NetRes>().world().unwrap()),
                expected
            );
            assert_eq!(fs::read(&source).unwrap(), bytes);
            println!("M4_EXPORTED_PLAYBACK_OK ticks={ticks} expected={expected:016x} actual={actual:016x}");
            break;
        }
        assert!(Instant::now() < deadline, "таймаут {p:?}");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
}
