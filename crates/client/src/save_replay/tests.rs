use super::*;
use std::{fs, time::SystemTime};

pub(crate) fn text(value: &str) -> KeyboardInput {
    KeyboardInput {
        key_code: KeyCode::KeyA,
        logical_key: Key::Character(value.into()),
        state: bevy::input::ButtonState::Pressed,
        text: Some(value.into()),
        repeat: false,
        window: Entity::PLACEHOLDER,
    }
}

fn key(app: &mut App, logical_key: Key) {
    app.world_mut().write_message(KeyboardInput {
        logical_key,
        ..text("")
    });
    app.update();
}

fn open_form() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_message::<KeyboardInput>()
        .add_message::<MouseWheel>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<Form>()
        .init_resource::<crate::hudatlas::HudAtlasRes>()
        .init_resource::<crate::bitfont::BitFonts>()
        .init_resource::<Assets<Image>>()
        .insert_resource(crate::ui::UiFont(default()))
        .insert_resource(StatsFlow {
            open: true,
            page: 2,
            player: 3,
            save_open: true,
            ..default()
        })
        .add_systems(Update, update);
    app.world_mut().write_message(text("до открытия"));
    app.update();
    app
}

#[test]
fn edit_enter_cancel_preserves_page_and_discards_late_reply() {
    let mut app = open_form();
    assert!(app.world().resource::<Form>().name.is_empty());
    key(&mut app, Key::Enter);
    assert_eq!(
        app.world().resource::<StatsFlow>().save_status,
        "Введите имя повтора"
    );
    app.world_mut().write_message(text("Север!"));
    key(&mut app, Key::Backspace);
    assert_eq!(app.world().resource::<Form>().name, "Север");
    let (tx, rx) = mpsc::channel();
    app.world_mut().resource_mut::<Form>().pending = Some(Pending::Download(Mutex::new(rx)));
    key(&mut app, Key::Escape);
    let flow = app.world().resource::<StatsFlow>();
    assert!(flow.open && !flow.save_open);
    assert_eq!((flow.page, flow.player), (2, 3));
    app.world_mut().resource_mut::<StatsFlow>().save_open = true;
    app.update();
    assert!(tx.send(Ok(vec![].into())).is_err());
    assert!(app.world().resource::<Form>().name.is_empty());
}

#[test]
fn releasing_outside_close_after_redraw_keeps_form_open() {
    let mut app = open_form();
    let close = app
        .world_mut()
        .query::<(Entity, &Action)>()
        .iter(app.world())
        .find(|(_, action)| **action == Action::Close)
        .unwrap()
        .0;
    *app.world_mut().get_mut::<Interaction>(close).unwrap() = Interaction::Pressed;
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.world_mut().write_message(text("Итог"));
    app.update();
    *app.world_mut().get_mut::<Interaction>(close).unwrap() = Interaction::None;
    let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    mouse.clear();
    mouse.release(MouseButton::Left);
    app.update();
    assert!(app.world().resource::<StatsFlow>().save_open);
    assert_eq!(app.world().resource::<Form>().name, "Итог");
}

#[test]
fn leap_day_in_list() {
    let day = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_709_164_800);
    assert_eq!(view::timestamp(day), "29.02.24 00:00");
}

#[test]
fn filenames_are_local_and_extension_is_added_once() {
    for invalid in [
        "",
        "  ",
        ".replay",
        "../game",
        r"C:\test",
        r"folder\x",
        "game:stream",
        ".hidden",
        "test.",
        "Nul",
        "con.txt",
        "Aux .tmp",
        "COM1",
        "lpt²",
        "foo?",
        "x\n",
    ] {
        assert!(storage::filename(invalid).is_err(), "{invalid}");
    }
    assert_eq!(storage::filename("Тест 1.Replay").unwrap(), "Тест 1.replay");
    assert!(storage::filename(&"a".repeat(249)).is_err());
}

#[test]
fn publishes_only_complete_replays_and_keeps_existing_file() {
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("cr-replay-{}-{stamp}", std::process::id()));
    let bytes = fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../replays/golden/battle_small.replay"
    ))
    .unwrap();
    assert!(storage::save(&dir, "bad", &bytes[..7]).is_err());
    let mut garbage = bytes.clone();
    garbage.push(1);
    assert!(storage::save(&dir, "bad", &garbage).is_err());
    assert!(!dir.exists());
    storage::save(&dir, "Первый", &bytes).unwrap();
    let path = dir.join("Первый.replay");
    assert_eq!(fs::read(&path).unwrap(), bytes);
    fs::write(&path, b"existing").unwrap();
    assert_eq!(
        storage::save(&dir, "Первый.replay", &bytes).unwrap_err(),
        storage::CONFLICT
    );
    assert_eq!(fs::read(&path).unwrap(), b"existing");
    assert_eq!(storage::list(&dir).unwrap()[0].stem, "Первый");
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
#[ignore = "живой UDP и отдельный процесс с временным APPDATA"]
fn udp_save_replay_paused() {
    use crate::hostctl::{HostHandle, HostMode};
    use std::time::{Duration, Instant};

    // Меняем APPDATA только у дочернего процесса, не у остальных тестов.
    let Some(profile) = std::env::var_os("CR_UDP_EXPORT_TEST") else {
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let profile =
            std::env::temp_dir().join(format!("cr-export-{}-{stamp}", std::process::id()));
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .env("CR_UDP_EXPORT_TEST", &profile)
            .env("APPDATA", &profile)
            .env_remove("CR_RECORD_DIR")
            .args([
                "--exact",
                "save_replay::tests::udp_save_replay_paused",
                "--ignored",
                "--nocapture",
            ])
            .status()
            .unwrap();
        assert!(result.success());
        assert!(!profile.exists());
        return;
    };
    let profile = std::path::PathBuf::from(profile);
    crate::replay_writer::test_start();
    assert_eq!(profile.parent(), Some(std::env::temp_dir().as_path()));
    let client_dir = profile.join("cossacks-remake").join("replays");
    assert_eq!(storage::directory(), client_dir);
    fs::create_dir(&profile).unwrap();
    let args = server::HostArgs {
        port: 0,
        seed: 77,
        per_side: 8,
        record: profile.join("host"),
        ..default()
    };
    let host_file = server::record_path(&args);
    assert_eq!(host_file, profile.join("host/match-77.replay"));
    let mut host = HostHandle::spawn(args, HostMode::Solo);
    let addr = host.wait_listening(Duration::from_secs(10)).unwrap();
    assert!(addr.ip().is_loopback());
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            Duration::from_millis(net::MS_PER_TICK),
        ))
        .add_message::<KeyboardInput>()
        .add_message::<MouseWheel>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<Form>()
        .init_resource::<StatsFlow>()
        .init_resource::<crate::hudatlas::HudAtlasRes>()
        .init_resource::<crate::bitfont::BitFonts>()
        .init_resource::<Assets<Image>>()
        .insert_resource(crate::ui::UiFont(default()))
        .init_resource::<crate::perfprobe::FrameProbe>()
        .insert_resource(crate::GameDirRes(None))
        .insert_resource(crate::game::Game::new())
        .insert_resource(NetRes::new(
            addr,
            addr.to_string(),
            "p0".into(),
            Some(0),
            host.local_host.clone(),
            None,
        ))
        .add_systems(Update, (crate::game::pump, update).chain());

    let tick = |app: &App| {
        app.world()
            .resource::<crate::game::Game>()
            .tick
            .unwrap_or_default()
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    let advance = |app: &mut App| {
        assert!(
            Instant::now() < deadline,
            "UDP: {}",
            app.world().resource::<StatsFlow>().save_status
        );
        app.update();
        std::thread::sleep(Duration::from_millis(3));
    };
    while tick(&app) < 3 {
        advance(&mut app);
    }
    host.set_paused(true);
    app.insert_resource(StatsFlow {
        open: true,
        save_open: true,
        ..default()
    });
    let paused = Instant::now();
    while paused.elapsed() < Duration::from_millis(250)
        || app.world().resource::<Form>().listing.is_some()
    {
        advance(&mut app);
    }
    let frozen = tick(&app);
    assert!(!frozen.is_multiple_of(256));
    app.world_mut().write_message(text("На паузе"));
    app.update();
    let button = app
        .world_mut()
        .query::<(Entity, &Action)>()
        .iter(app.world())
        .find(|(_, action)| **action == Action::Save)
        .unwrap()
        .0;
    for state in [Interaction::Pressed, Interaction::Hovered] {
        *app.world_mut().get_mut::<Interaction>(button).unwrap() = state;
        let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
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
    while app.world().resource::<Form>().pending.is_some()
        || app.world().resource::<Form>().listing.is_some()
    {
        advance(&mut app);
    }
    assert_eq!(
        app.world().resource::<StatsFlow>().save_status,
        "Повтор сохранён"
    );
    assert_eq!(tick(&app), frozen);
    let file = client_dir.join("На паузе.replay");
    let bytes = fs::read(&file).unwrap();
    let replay = sim::Replay::decode(&bytes).unwrap();
    assert_eq!(replay.ticks, frozen);
    assert_eq!(replay.final_hash(), replay.expected_hash);
    host.stop().unwrap();
    crate::replay_writer::shutdown().unwrap();
    assert_eq!(bytes, fs::read(&host_file).unwrap());
    println!("UDP save tick={frozen} hash={:016x}", replay.expected_hash);
    drop(app);
    fs::remove_file(host_file).unwrap();
    fs::remove_dir(profile.join("host")).unwrap();
    fs::remove_file(file).unwrap();
    fs::remove_dir(client_dir).unwrap();
    fs::remove_dir(profile.join("cossacks-remake")).unwrap();
    fs::remove_dir(profile).unwrap();
}
