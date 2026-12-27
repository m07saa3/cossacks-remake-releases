//! Два окна без рендера. Все клики адресованы кнопкам штатных экранов.
use super::*;
use crate::{
    game::{self, Game, NetRes},
    hostctl::HostGuard,
    hud, input,
    menu::MenuButton,
    pause::{self, PauseButton},
    save_replay, statistics,
    stats_flow::{self, StatsAction, StatsFlow},
    AppState,
};
use bevy::input::{
    keyboard::{Key, KeyboardInput},
    mouse::MouseWheel,
};
use std::{env, fs, process, time::SystemTime};

mod picking;

pub(super) fn client() -> App {
    let mut app = client_builder();
    app.update();
    app
}

fn client_builder() -> App {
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
        .insert_resource(Game::new())
        .init_resource::<input::FiredShortcuts>()
        .init_resource::<input::OrderModes>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<crate::settings::SettingsStore>()
        .init_resource::<crate::settings::SettingsScreen>()
        .init_resource::<crate::minimap::MinimapRes>()
        .init_resource::<crate::resbar::UiHover>()
        .add_message::<AppExit>()
        .add_systems(
            First,
            crate::hostctl::poll_stop.run_if(resource_exists::<crate::hostctl::PendingStop>),
        )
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
                room_poll,
                menu::sync_screen,
                sync,
                menu::buttons,
                buttons,
                menu::host_poll,
            )
                .chain()
                .run_if(in_state(AppState::Menu)),
        )
        .add_systems(
            Update,
            (
                crate::game_input_gate(),
                game::pump,
                crate::settings::sync,
                crate::settings::keys,
                pause::toggle.run_if(crate::settings::is_closed),
                pause::mask_under_settings,
                pause::surrender_visibility,
                pause::buttons,
                crate::modal::build,
                hud::outcome_pause,
                stats_flow::input,
                pause::sim_pause,
                save_replay::update,
                statistics::draw,
            )
                .chain()
                .run_if(in_state(AppState::Game)),
        );
    app
}

fn click<T: Component + PartialEq>(app: &mut App, target: T) {
    click_while_held(app, target, |_| {});
}

fn click_while_held<T: Component + PartialEq>(
    app: &mut App,
    target: T,
    mut held: impl FnMut(&mut App),
) {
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
        if state == Interaction::Pressed {
            held(app);
        }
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

fn drive(host: &mut App, guest: &mut App, stage: &str, done: impl Fn(&World, &World) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(host.world(), guest.world()) {
        if Instant::now() > deadline {
            for app in [&*host, &*guest] {
                let game = app.world().resource::<Game>();
                eprintln!(
                    "{stage}: {:?} {:?} {:?} {:?} {:?}",
                    game.state,
                    game.side,
                    game.tick,
                    app.world().resource::<MenuState>().error,
                    game.log
                );
            }
            panic!("таймаут: {stage}");
        }
        host.update();
        guest.update();
        std::thread::sleep(Duration::from_millis(3));
    }
}

pub(super) fn create(host: &mut App, port: u16, seed: u64) -> SocketAddr {
    click(host, MenuButton::OpenNetwork);
    click(host, MenuButton::OpenHost);
    assert_eq!(host.world().resource::<MenuState>().screen, Screen::Host);
    // CreateRoom задаёт 7777. Вызываем тот же обработчик с портом стенда.
    let addr = {
        let mut lobby = host.world_mut().resource_mut::<LobbyState>();
        lobby.create_room(port, "host".into(), seed).unwrap();
        let Endpoint::Host(room, _) = &lobby.room.as_ref().unwrap().endpoint else {
            unreachable!()
        };
        room.local_addr()
    };
    assert!(addr.ip().is_loopback());
    host.world_mut().resource_mut::<MenuState>().screen = Screen::Custom;
    host.update();
    addr
}

fn start(app: &mut App) {
    let w = app.world_mut();
    let mut query = w.query::<(&LobbyClick, &mut Interaction)>();
    let (_, mut it) = query
        .iter_mut(w)
        .find(|(b, _)| matches!(b, LobbyClick::Start))
        .unwrap();
    *it = Interaction::Pressed;
    app.update();
}

fn join_and_play(host: &mut App, guest: &mut App, addr: SocketAddr, name: &str) {
    join(host, guest, addr, name);
    play(host, guest, addr, name);
}

pub(super) fn join(host: &mut App, guest: &mut App, addr: SocketAddr, name: &str) {
    click(guest, MenuButton::OpenNetwork);
    click(guest, MenuButton::OpenJoin);
    let w = guest.world_mut();
    for mut field in w.query::<&mut ui::TextField>().iter_mut(w) {
        match field.id {
            ui::FieldId::Name => field.value = name.into(),
            ui::FieldId::Addr => field.value = addr.to_string(),
            _ => {}
        }
    }
    click(guest, MenuButton::Connect);
    advance(host, guest, |h, g| g.online && h.slots == g.slots);
    assert!(!host.world().resource::<LobbyState>().can_start());
    assert_eq!(host.world().resource::<LobbyState>().slots[1].name, name);
    assert_eq!(guest.world().resource::<LobbyState>().local_row(), 1);
}

pub(super) fn play(host: &mut App, guest: &mut App, addr: SocketAddr, name: &str) {
    start(guest);
    advance(host, guest, |h, g| h.can_start() && !g.can_start());
    start(host);
    drive(
        host,
        guest,
        "передача транспорта",
        |_, g| g.contains_resource::<RoomLink>(),
    );
    assert!(guest.world().resource::<RoomLink>().0.is_some());
    drive(host, guest, "общий тик", |h, g| {
        let (a, b) = (h.resource::<Game>(), g.resource::<Game>());
        a.state == net::ClientState::Live
            && b.state == net::ClientState::Live
            && a.tick >= Some(3)
            && a.tick == b.tick
    });
    for (app, side) in [(&*host, 0), (&*guest, 1)] {
        let w = app.world();
        assert_eq!(*w.resource::<State<AppState>>().get(), AppState::Game);
        assert_eq!(w.resource::<menu::PendingSession>().addr, addr);
        assert_eq!(w.contains_resource::<HostGuard>(), side == 0);
        assert!(!w.contains_resource::<RoomLink>());
        assert!(w.resource::<LobbyState>().room.is_none());
        let game = w.resource::<Game>();
        assert_eq!(game.play_side(), Some(side));
        assert_eq!(game.player_name(1), Some(name));
        assert_eq!(game.victory, sim::Victory::None);
        assert!(!game.match_over && !game.host_closed);
        assert!(!w.resource::<NetRes>().closed());
        assert_eq!(hud::host_closed_notice(game), None);
        assert!(w.resource::<hud::BannerRes>().dismissed.is_none());
        assert!(!w.resource::<crate::resbar::UiHover>().modal);
        assert!(!w.resource::<pause::PauseRes>().open);
        let stats = w.resource::<StatsFlow>();
        assert!(!stats.open && !stats.save_open && stats.save_status.is_empty());
        assert_eq!((stats.page, stats.player), (0, 0));
    }
    let h = host.world().resource::<NetRes>().world().unwrap();
    let g = guest.world().resource::<NetRes>().world().unwrap();
    assert_eq!(sim::snapshot::state_hash(h), sim::snapshot::state_hash(g));
    for side in [0, 1] {
        assert_eq!(h.player(side).stat(), g.player(side).stat());
    }
}

fn confirm(app: &mut App, action: PauseButton) {
    key(app, KeyCode::F10);
    assert!(app.world().resource::<pause::PauseRes>().open);
    click(app, action);
    key(app, KeyCode::Enter);
    app.update();
}

fn statistics_pages(app: &mut App, side: u8, entry: KeyCode) {
    key(app, entry);
    assert_eq!(
        app.world().resource::<StatsFlow>().player,
        usize::from(side)
    );
    for page in 0..=2 {
        if page > 0 {
            click(app, StatsAction::Next);
        }
        let stats = app.world().resource::<StatsFlow>();
        assert!(stats.open);
        assert_eq!(stats.page, page);
    }
    click(app, StatsAction::Player(usize::from(1 - side)));
    assert_eq!(
        app.world().resource::<StatsFlow>().player,
        usize::from(1 - side)
    );
    assert!(app.world().resource::<crate::resbar::UiHover>().modal);
}

fn check_menu(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while *app.world().resource::<State<AppState>>().get() != AppState::Menu {
        assert!(Instant::now() < deadline, "таймаут выхода в меню");
        app.update();
        std::thread::sleep(Duration::from_millis(3));
    }
    let w = app.world_mut();
    assert_eq!(*w.resource::<State<AppState>>().get(), AppState::Menu);
    assert_eq!(w.resource::<MenuState>().screen, Screen::Main);
    assert!(!w.contains_resource::<HostGuard>());
    assert!(!w.contains_resource::<NetRes>());
    assert!(!w.contains_resource::<RoomLink>());
    assert!(!w.contains_resource::<menu::PendingSession>());
    assert!(!w.contains_resource::<StatsFlow>());
    assert!(!w.contains_resource::<save_replay::Form>());
    assert!(w.query::<&crate::GameEnt>().iter(w).next().is_none());
    assert!(w.resource::<Game>().tick.is_none());
    assert!(w.resource::<Game>().side.is_none());
    assert!(w.resource::<Game>().log.is_empty());
    assert!(!w.resource::<Game>().host_closed);
    assert!(!w.resource::<crate::resbar::UiHover>().modal);
    let sel = w.resource::<input::SelRes>();
    assert!(sel.drag.is_none() && sel.current.is_empty() && sel.buildings.is_empty());
}

fn replay(path: &Path, seed: u64, outcome: [sim::Victory; 2]) -> (u64, u64) {
    let replay = sim::Replay::decode(&fs::read(path).unwrap()).unwrap();
    assert_eq!(replay.seed, seed);
    assert!(replay.start.is_some());
    let world = replay.run_with(|_, _| {});
    assert_eq!([world.victory(0), world.victory(1)], outcome);
    assert_eq!(sim::snapshot::state_hash(&world), replay.expected_hash);
    (world.tick, replay.expected_hash)
}

fn request_save(app: &mut App, name: &str) {
    click(app, StatsAction::SaveReplay);
    app.world_mut()
        .write_message(save_replay::tests::text(name));
    app.update();
    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::Enter,
        logical_key: Key::Enter,
        ..save_replay::tests::text("")
    });
}

fn save(guest: &mut App) {
    request_save(guest, "Итог");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        guest.update();
        let status = guest.world().resource::<StatsFlow>().save_status.as_str();
        if status == "Повтор сохранён" {
            break;
        }
        assert!(
            status.ends_with('…') && Instant::now() < deadline,
            "{status}"
        );
        std::thread::sleep(Duration::from_millis(3));
    }
    // В пустом профиле первая строка появляется только после перечитывания
    // каталога. Отпускаем ту же кнопку, которую нажали до обновления.
    let has_row = |app: &mut App| {
        let w = app.world_mut();
        w.query::<&save_replay::Action>()
            .iter(w)
            .any(|a| *a == save_replay::Action::Select(0))
    };
    assert!(!has_row(guest));
    click_while_held(guest, save_replay::Action::Close, |app| {
        while !has_row(app) {
            assert!(Instant::now() < deadline, "пропущено обновление списка");
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .clear();
            app.update();
            std::thread::sleep(Duration::from_millis(3));
        }
        assert!(app.world().resource::<StatsFlow>().save_open);
    });
    let stats = guest.world().resource::<StatsFlow>();
    assert!(stats.open && !stats.save_open);
    assert_eq!((stats.page, stats.player), (2, 0));
}

fn closed(guest: &App, expected: (u64, u64), outcome: sim::Victory, notice: Option<&str>) {
    let game = guest.world().resource::<Game>();
    let net = guest.world().resource::<NetRes>();
    assert_eq!(game.play_side(), Some(1), "{:?}", game.log);
    assert_eq!(net.side(), Some(1));
    assert!(game.host_closed && net.closed());
    assert_eq!(game.state, net::ClientState::Live);
    assert_eq!(game.victory, outcome);
    assert_eq!(hud::host_closed_notice(game), notice);
    let world = net.world().unwrap();
    assert_eq!(game.tick, Some(world.tick));
    assert_eq!((world.tick, sim::snapshot::state_hash(world)), expected);
}

fn run(dir: &Path) {
    use sim::Victory::{Lose, None, Win};
    let record = dir.join("host");
    let exported = dir.join("guest/cossacks-remake/replays/Итог.replay");
    assert_eq!(env::var("CR_LOOPBACK_ONLY").as_deref(), Ok("1"));
    assert_eq!(env::var_os("CR_RECORD_DIR").unwrap(), record.as_os_str());
    assert_eq!(
        crate::settings::settings_path().parent(),
        exported.parent().unwrap().parent()
    );
    data::SpecDb::load(Path::new("extracted/units.ron")).unwrap();
    crate::replay_writer::test_start();
    let (mut host, mut guest) = (client(), client());
    let addr = create(&mut host, 0, 77);
    join_and_play(&mut host, &mut guest, addr, "guest");
    confirm(&mut guest, PauseButton::Surrender);
    drive(&mut host, &mut guest, "итог", |h, g| {
        [h, g]
            .iter()
            .all(|w| w.resource::<hud::BannerRes>().sim_paused())
    });
    assert_eq!(host.world().resource::<Game>().victory, Win);
    assert_eq!(guest.world().resource::<Game>().victory, Lose);
    statistics_pages(&mut host, 0, KeyCode::Backspace);
    statistics_pages(&mut guest, 1, KeyCode::Backspace);
    let exit = Instant::now();
    click(&mut host, StatsAction::Exit);
    check_menu(&mut host);
    let elapsed = exit.elapsed();
    assert_eq!(create(&mut host, addr.port(), 77), addr);
    crate::replay_writer::wait_for_record(&record.join("match-77.replay"));
    println!(
        "104 хозяина за {:?}, повтор {} байт",
        elapsed,
        record.join("match-77.replay").metadata().unwrap().len()
    );
    let first = replay(&record.join("match-77.replay"), 77, [Win, Lose]);
    let occupied = record.join("match-77-1.replay");
    fs::write(&occupied, b"existing archive").unwrap();
    // Оставляем новую комнату на старом адресе дольше RECONNECT_EVERY.
    let until = Instant::now() + Duration::from_millis(2300);
    drive(
        &mut host,
        &mut guest,
        "реванш до согласия",
        |h, g| {
            assert!(!h.resource::<LobbyState>().slots[1].exists);
            assert!(g.resource::<StatsFlow>().open);
            let game = g.resource::<Game>();
            assert_eq!(game.play_side(), Some(1), "{:?}", game.log);
            assert!(!game
                .log
                .iter()
                .any(|line| line.starts_with("connecting to ")));
            Instant::now() >= until
        },
    );
    closed(&guest, first, Lose, Option::None);
    save(&mut guest);
    let saved = replay(&exported, 77, [Win, Lose]);
    assert_eq!(saved, first);
    click(&mut guest, StatsAction::Exit);
    check_menu(&mut guest);
    join_and_play(&mut host, &mut guest, addr, "rematch");
    confirm(&mut host, PauseButton::Leave);
    check_menu(&mut host);
    crate::replay_writer::shutdown().unwrap();
    let second = replay(&record.join("match-77-2.replay"), 77, [None, None]);
    assert_eq!(fs::read(occupied).unwrap(), b"existing archive");
    assert_eq!(
        replay(&record.join("match-77.replay"), 77, [Win, Lose]),
        first
    );
    guest.update();
    closed(&guest, second, None, Some("Хост вышел из игры. F10 — меню"));
    assert!(!guest.world().resource::<hud::BannerRes>().sim_paused());
    confirm(&mut guest, PauseButton::Leave);
    check_menu(&mut guest);
    let port = addr.port();
    let _released = std::net::UdpSocket::bind(addr).unwrap();
    println!("M4_REMATCH_OK first_tick={} first_hash={:016x} guest_hash={:016x} second_tick={} second_hash={:016x} port={port}",first.0,first.1,saved.1,second.0,second.1);
}

#[test]
#[ignore = "M4-D3: импортированные данные, два приложения и UDP loopback"]
fn lan_stats_rematch() {
    if let Some(dir) = env::var_os("CR_REMATCH_TEST") {
        run(Path::new(&dir));
        return;
    }
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = env::temp_dir().join(format!("cr-rematch-{}-{stamp}", process::id()));
    fs::create_dir(&dir).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let result = process::Command::new(env::current_exe().unwrap())
        .current_dir(root)
        .env("CR_REMATCH_TEST", &dir)
        .env("CR_LOOPBACK_ONLY", "1")
        .env("CR_RECORD_DIR", dir.join("host"))
        .env("APPDATA", dir.join("guest"))
        .args([
            "--exact",
            "lobby::room::tests::rematch::lan_stats_rematch",
            "--ignored",
            "--nocapture",
        ])
        .status();
    fs::remove_dir_all(dir).unwrap();
    assert!(result.unwrap().success());
}

/// M4-S4: штатная «Своя игра» с ИИ, меню Esc и часы хоста без Winit/GPU.
#[test]
#[ignore = "M4: импорт классов, штатное лобби и свободный порт UDP 7777"]
fn solo_lobby_escape_pause() {
    use crate::hostctl::HostMode;
    let Some(_profile) = crate::replay_menu::cycle::isolated_profile(
        "lobby::room::tests::rematch::solo_lobby_escape_pause",
    ) else {
        return;
    };
    data::SpecDb::load(Path::new("extracted/units.ron")).unwrap();
    data::BuildingDb::load(Path::new("extracted/buildings.ron")).unwrap();
    let mut app = client();
    click(&mut app, MenuButton::OpenCustom);
    {
        let w = app.world();
        assert_eq!(w.resource::<MenuState>().screen, Screen::Custom);
        let lobby = w.resource::<LobbyState>();
        assert!(!lobby.online && lobby.slots[1].ai);
    }
    start(&mut app);
    let advance = |app: &mut App, stage: &str, done: &dyn Fn(&World) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done(app.world()) {
            assert!(Instant::now() < deadline, "таймаут: {stage}");
            app.update();
            std::thread::sleep(Duration::from_millis(3));
        }
    };
    let tick = |w: &World| w.resource::<Game>().tick.unwrap_or(0);
    advance(&mut app, "старт Solo", &|w| {
        let game = w.resource::<Game>();
        game.state == net::ClientState::Live
            && game.stage == sim::MatchStage::Running
            && tick(w) >= 5
    });
    assert_eq!(
        *app.world().resource::<State<AppState>>().get(),
        AppState::Game
    );
    assert_eq!(app.world().resource::<HostGuard>().0.mode(), HostMode::Solo);
    assert_eq!(app.world().resource::<Game>().play_side(), Some(0));
    let before = tick(app.world());
    advance(&mut app, "ход до меню", &|w| tick(w) >= before + 5);

    let menu_open = |app: &mut App, open: bool| {
        let w = app.world_mut();
        assert_eq!(w.resource::<pause::PauseRes>().open, open);
        let mut panels = w.query_filtered::<&Visibility, With<pause::PausePanel>>();
        assert_eq!(
            *panels.single(w).unwrap(),
            if open {
                Visibility::Visible
            } else {
                Visibility::Hidden
            }
        );
    };
    menu_open(&mut app, false);
    key(&mut app, KeyCode::Escape);
    menu_open(&mut app, true);
    // Доснимаем тики, уже отправленные до открытия меню.
    let settling = Instant::now();
    advance(
        &mut app,
        "получение последних батчей",
        &|_| settling.elapsed() >= Duration::from_millis(500),
    );
    let state = |w: &World| {
        let world = w.resource::<NetRes>().world().unwrap();
        (world.tick, sim::snapshot::state_hash(world))
    };
    let frozen = state(app.world());
    let holding = Instant::now();
    advance(&mut app, "удержание меню", &|w| {
        assert!(w.resource::<pause::PauseRes>().open);
        assert_eq!(state(w), frozen);
        holding.elapsed() >= Duration::from_secs(1)
    });

    click(&mut app, PauseButton::Settings);
    let settings_open = |app: &mut App, open: bool| {
        let w = app.world_mut();
        let screen = w.resource::<crate::settings::SettingsScreen>();
        assert_eq!(screen.open, open);
        assert!(screen.in_match);
        let mut roots = w.query_filtered::<Entity, With<crate::settings::SettingsRoot>>();
        assert_eq!(roots.iter(w).count(), usize::from(open));
        let mut masks = w.query_filtered::<&BackgroundColor, With<pause::PausePanel>>();
        assert_eq!(
            masks.single(w).unwrap().0,
            Color::srgba(0.0, 0.0, 0.0, pause::menu_mask_alpha(open))
        );
    };
    settings_open(&mut app, true);
    menu_open(&mut app, true);
    let holding = Instant::now();
    advance(&mut app, "удержание настроек", &|w| {
        assert!(w.resource::<crate::settings::SettingsScreen>().open);
        assert!(w.resource::<pause::PauseRes>().open);
        assert_eq!(state(w), frozen);
        holding.elapsed() >= Duration::from_secs(1)
    });
    key(&mut app, KeyCode::Escape);
    settings_open(&mut app, false);
    menu_open(&mut app, true);
    let holding = Instant::now();
    advance(&mut app, "возврат в меню", &|w| {
        assert!(w.resource::<pause::PauseRes>().open);
        assert_eq!(state(w), frozen);
        holding.elapsed() >= Duration::from_secs(1)
    });
    println!(
        "M4_SOLO_SETTINGS_FROZEN tick={} hash={:016x}",
        frozen.0, frozen.1
    );
    key(&mut app, KeyCode::Escape);
    menu_open(&mut app, false);
    advance(&mut app, "возобновление", &|w| {
        tick(w) >= frozen.0 + 5
    });
    assert_eq!(app.world().resource::<Game>().state, net::ClientState::Live);
    assert!(!app.world().resource::<NetRes>().closed());
    println!(
        "M4_SOLO_LOBBY_ESCAPE_OK before={before} frozen={} hash={:016x} resumed={}",
        frozen.0,
        frozen.1,
        tick(app.world())
    );
    // Повторно остановим матч и завершим штатный хост: сохранённый им
    // реплей подтверждает заморозку авторитетного мира и хэша.
    key(&mut app, KeyCode::Escape);
    menu_open(&mut app, true);
    let settling = Instant::now();
    advance(&mut app, "вторая пауза", &|_| {
        settling.elapsed() >= Duration::from_millis(500)
    });
    let frozen_again = state(app.world());
    let holding = Instant::now();
    advance(&mut app, "второе удержание", &|w| {
        assert!(w.resource::<pause::PauseRes>().open);
        assert_eq!(state(w), frozen_again);
        holding.elapsed() >= Duration::from_secs(1)
    });
    let mut host = app.world_mut().remove_resource::<HostGuard>().unwrap();
    let file = server::record_path(host.0.restart_args().unwrap());
    host.0.stop().unwrap();
    let replay = sim::Replay::decode(&fs::read(file).unwrap()).unwrap();
    assert_eq!((replay.ticks, replay.expected_hash), frozen_again);
    println!(
        "M4_SOLO_HOST_FROZEN tick={} hash={:016x}",
        replay.ticks, replay.expected_hash
    );
    drop(app);
}

/// Solo restart uses the statistics button and archives the completed match.
#[test]
#[ignore = "M4: imported classes, solo host and isolated profile"]
fn solo_statistics_restart() {
    let Some(dir) = crate::replay_menu::cycle::isolated_profile(
        "lobby::room::tests::rematch::solo_statistics_restart",
    ) else {
        return;
    };
    crate::replay_writer::test_start();
    let mut app = client();
    click(&mut app, MenuButton::OpenCustom);
    start(&mut app);
    let advance = |app: &mut App, stage: &str, done: &dyn Fn(&World) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done(app.world()) {
            assert!(Instant::now() < deadline, "timeout: {stage}");
            app.update();
            std::thread::sleep(Duration::from_millis(3));
        }
    };
    let running = |w: &World| {
        let game = w.resource::<Game>();
        game.stage == sim::MatchStage::Running
            && game.state == net::ClientState::Live
            && game.tick.unwrap_or(0) >= 5
    };
    advance(&mut app, "first match", &running);
    let args = app
        .world()
        .resource::<HostGuard>()
        .0
        .restart_args()
        .unwrap()
        .clone();
    let path = server::record_path(&args);
    confirm(&mut app, PauseButton::Surrender);
    advance(&mut app, "outcome", &|w| {
        w.resource::<hud::BannerRes>().sim_paused()
    });
    assert_eq!(app.world().resource::<Game>().victory, sim::Victory::Lose);
    statistics_pages(&mut app, 0, KeyCode::Escape);
    let world = app.world().resource::<NetRes>().world().unwrap();
    let result = (world.tick, sim::snapshot::state_hash(world));
    // Только тестовый процесс поддерживает остановку посреди ручной записи.
    let blocked = env::var_os("CR_REPLAY_EXE").is_none();
    if blocked {
        request_save(&mut app, "barrier");
        advance(&mut app, "manual writer started", &|_| {
            dir.join("barrier.started").exists()
        });
        click(&mut app, save_replay::Action::Close);
        assert!(!app.world().resource::<StatsFlow>().save_open);
    }
    click(&mut app, StatsAction::Restart);
    advance(&mut app, "restarted match", &running);
    let w = app.world_mut();
    assert_eq!(w.resource::<Game>().victory, sim::Victory::None);
    assert!(!w.resource::<Game>().match_over);
    assert!(!w.resource::<StatsFlow>().open);
    assert!(!w.resource::<hud::BannerRes>().sim_paused());
    assert!(!w.resource::<pause::PauseRes>().open);
    assert!(!w.resource::<crate::resbar::UiHover>().modal);
    assert!(w.query::<&statistics::Screen>().iter(w).next().is_none());
    assert_eq!(
        w.resource::<HostGuard>().0.restart_args().unwrap().seed,
        args.seed
    );
    advance(&mut app, "second match advances beyond first", &|w| {
        w.resource::<Game>().tick.unwrap_or(0) > result.0
    });
    confirm(&mut app, PauseButton::Surrender);
    advance(&mut app, "second outcome", &|w| {
        w.resource::<hud::BannerRes>().sim_paused()
    });
    statistics_pages(&mut app, 0, KeyCode::Escape);
    let world = app.world().resource::<NetRes>().world().unwrap();
    let second_result = (world.tick, sim::snapshot::state_hash(world));
    assert!(second_result.0 > result.0);
    if blocked {
        request_save(&mut app, "second");
        advance(&mut app, "second manual save queued", &|w| {
            w.resource::<StatsFlow>().save_status == "Проверка и запись файла…"
        });
        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::Escape,
            logical_key: Key::Escape,
            ..save_replay::tests::text("")
        });
        app.update();
        assert!(!app.world().resource::<StatsFlow>().save_open);
    }
    click(&mut app, StatsAction::Exit);
    check_menu(&mut app);
    if blocked {
        assert!(!dir.join("barrier.replay").exists());
        assert!(!dir.join("second.replay").exists());
        assert!(!path.exists());
        fs::write(dir.join("barrier.release"), b"").unwrap();
    }
    crate::replay_writer::shutdown().unwrap();
    if blocked {
        for (name, expected) in [("barrier", result), ("second", second_result)] {
            let saved = sim::Replay::decode(&fs::read(dir.join(format!("{name}.replay"))).unwrap())
                .unwrap();
            assert_eq!((saved.ticks, saved.final_hash()), expected);
        }
    }
    let first = sim::Replay::decode(&fs::read(&path).unwrap()).unwrap();
    let first_world = first.run_with(|_, _| {});
    assert_eq!(first_world.victory(0), sim::Victory::Lose);
    assert_eq!(
        (first_world.tick, sim::snapshot::state_hash(&first_world)),
        result
    );
    assert_eq!(first.expected_hash, result.1);
    let continued = path.with_file_name(format!("match-{}-1.replay", args.seed));
    let second = sim::Replay::decode(&fs::read(&continued).unwrap()).unwrap();
    let second_world = second.run_with(|_, _| {});
    assert_eq!(second_world.victory(0), sim::Victory::Lose);
    assert_eq!(
        (second_world.tick, sim::snapshot::state_hash(&second_world)),
        second_result
    );
    assert_eq!(second.expected_hash, second_result.1);
    println!(
        "M4_SOLO_STATS_RESTART_OK seed={} tick={} hash={:016x} second_tick={} second_hash={:016x}",
        args.seed, result.0, result.1, second_result.0, second_result.1
    );
}
