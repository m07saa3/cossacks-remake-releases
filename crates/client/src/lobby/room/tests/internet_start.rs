//! Фазы старта комнаты без запуска матча.
use super::*;
use crate::hostctl::{self, HostEvent, HostGuard, HostMode};
use crate::widgets::WidgetButton;
use crate::AppState;
use bevy::color::Alpha;

fn setup(app: &mut App, internet: bool) {
    let mut lobby = app.world_mut().resource_mut::<LobbyState>();
    lobby.room.as_mut().unwrap().simulate_internet = internet;
    lobby.touch();
    let dir = importer::find_game_dir(None).ok();
    app.insert_resource(UiFont(default()))
        .insert_resource(GameDirRes(None))
        .insert_resource(HudAtlasRes::load(dir.as_deref()))
        .init_resource::<BitFonts>()
        .init_resource::<Assets<Image>>()
        .init_resource::<crate::settings::SettingsStore>()
        .init_resource::<crate::settings::SettingsScreen>()
        .init_resource::<crate::input::FiredShortcuts>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_systems(
            Update,
            (
                menu::sync_screen,
                sync,
                menu::buttons,
                buttons,
                menu::host_poll,
                menu::status_text,
            )
                .chain()
                .after(room_poll),
        );
    app.update();
}

fn start_button(app: &mut App, enabled: bool, active: bool) -> Entity {
    let world = app.world_mut();
    let caption = screen::labels(world.resource(), world.resource(), world.resource()).btn_start;
    let button = world
        .query::<(Entity, &WidgetButton, &Children)>()
        .iter(world)
        .find(|(_, button, children)| {
            button.base == "btn.medium"
                && children.iter().any(|child| {
                    world
                        .get::<crate::bitfont::BitText>(child)
                        .is_some_and(|label| label.text == caption)
                })
        })
        .unwrap()
        .0;
    assert_eq!(world.get::<WidgetButton>(button).unwrap().enabled, enabled);
    assert_eq!(
        matches!(world.get::<LobbyClick>(button), Some(LobbyClick::Start)),
        active
    );
    let blend = if active { 1.0 } else { BTN_DIM_BLEND };
    let label = world
        .get::<Children>(button)
        .unwrap()
        .iter()
        .find_map(|child| world.get::<crate::bitfont::BitText>(child))
        .unwrap();
    assert_eq!(
        label.color.alpha(),
        widgets::BTN_LABEL_COLOR.alpha() * blend
    );
    if world.resource::<HudAtlasRes>().is_ready() {
        let state = if enabled { ".normal" } else { ".disabled" };
        let expected = world.resource_scope(|w, mut atlas: Mut<HudAtlasRes>| {
            assert_eq!(
                atlas.button_material("btn.medium", state).unwrap(),
                format!("btn.medium{state}")
            );
            atlas
                .button_image("btn.medium", state, &mut w.resource_mut())
                .unwrap()
        });
        let image = world.get::<ImageNode>(button).unwrap();
        assert_eq!(image.image, expected);
        assert_eq!(image.color.alpha(), blend);
        assert_eq!(world.get::<ui::UiButton>(button).is_some(), enabled);
    }
    button
}

fn interact(app: &mut App, button: Entity, state: Interaction) {
    *app.world_mut().get_mut::<Interaction>(button).unwrap() = state;
    app.update();
}

fn ready(host: &mut App, guest: &mut App) {
    let button = start_button(guest, true, true);
    interact(guest, button, Interaction::Pressed);
    advance(host, guest, |h, g| h.can_start() && !g.can_start());
    start_button(guest, true, false);
    assert!(!guest.world().contains_resource::<HostGuard>());
}

#[test]
fn internet_start_readiness_and_idle_frames() {
    let (mut host, mut guest) = peers();
    setup(&mut host, true);
    setup(&mut guest, true);
    let button = start_button(&mut host, false, false);
    let root = host
        .world_mut()
        .query_filtered::<Entity, With<LobbyRoot>>()
        .single(host.world())
        .unwrap();
    host.add_systems(Update, widgets::update_buttons);
    for state in [Interaction::Hovered, Interaction::Pressed] {
        interact(&mut host, button, state);
        assert_eq!(start_button(&mut host, false, false), button);
        assert!(!host.world().contains_resource::<HostGuard>());
    }
    let rev = host.world().resource::<LobbyState>().rev;
    for _ in 0..120 {
        host.update();
        assert!(host.world().get::<LobbyRoot>(root).is_some());
        assert!(host.world().get::<WidgetButton>(button).is_some());
        assert_eq!(host.world().resource::<LobbyState>().rev, rev);
    }
    ready(&mut host, &mut guest);
    start_button(&mut host, true, true);
    for key in [KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Escape] {
        host.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        host.update();
        host.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(key);
        host.update();
        assert_eq!(host.world().resource::<MenuState>().screen, Screen::Custom);
        assert!(!host.world().contains_resource::<HostGuard>());
    }
    host.world_mut()
        .resource_mut::<LobbyState>()
        .pick(Combo::ResourceMines, 2);
    advance(&mut host, &mut guest, |h, g| {
        !h.can_start() && g.can_start()
    });
    start_button(&mut host, false, false);
    ready(&mut host, &mut guest);
    let mut lobby = guest.world_mut().resource_mut::<LobbyState>();
    color_step(&mut lobby, 2, true);
    lobby.publish_slot(2);
    advance(&mut host, &mut guest, |h, g| {
        !h.can_start() && g.can_start()
    });
    ready(&mut host, &mut guest);
    guest
        .world_mut()
        .resource_mut::<LobbyState>()
        .pick(Combo::Nation(2), i32::from(SPECTATOR));
    advance(&mut host, &mut guest, |h, g| {
        !h.can_start() && g.can_start() && h.slots[2].cid == SPECTATOR
    });
    start_button(&mut host, false, false);
    ready(&mut host, &mut guest);
    guest.world_mut().resource_mut::<LobbyState>().leave_room();
    advance(&mut host, &mut guest, |h, _| !h.slots[2].exists);
    start_button(&mut host, true, true);
}

fn take_start(app: &mut App) -> Option<(server::HostArgs, server::room::RoomStart)> {
    app.world_mut()
        .resource_scope(|w, mut lobby: Mut<LobbyState>| {
            lobby.take_start(&mut w.resource_mut::<MenuState>())
        })
}

#[test]
fn internet_start_rechecks_revision_before_handoff() {
    let (mut host, mut guest) = peers();
    setup(&mut host, true);
    setup(&mut guest, true);
    ready(&mut host, &mut guest);
    guest
        .world_mut()
        .resource_mut::<LobbyState>()
        .pick(Combo::Team(2), 3);
    guest.update();
    assert!(take_start(&mut host).is_none());
    let menu = host.world().resource::<MenuState>();
    assert_eq!(menu.screen, Screen::Custom);
    assert!(!menu.starting);
    assert_eq!(
        menu.error.as_deref(),
        Some("Состав комнаты изменился. Проверьте готовность.")
    );
    assert!(!host.world().contains_resource::<HostGuard>());
    host.update();
    start_button(&mut host, false, false);
}

#[test]
fn internet_start_waits_for_listening_or_returns_to_network() {
    for success in [false, true] {
        let (mut host, mut guest) = peers();
        setup(&mut host, true);
        setup(&mut guest, true);
        ready(&mut host, &mut guest);
        let colors = match_colors(host.world().resource());
        let (args, room) = take_start(&mut host).unwrap();
        assert!(args.lan);
        assert_eq!(args.seed, 42);
        assert!(room.state().can_start());
        let (_, tx) = hostctl::tests::install_events(&mut host, HostMode::Multiplayer);
        let world = host.world_mut();
        world.spawn((LobbyClick::Start, Interaction::Pressed));
        for _ in 0..3 {
            host.update();
            let world = host.world_mut();
            let menu = world.resource::<MenuState>();
            assert_eq!(menu.screen, Screen::InternetStarting);
            assert!(menu.starting);
            assert!(world.contains_resource::<HostGuard>());
            assert!(!world.contains_resource::<menu::PendingSession>());
            assert!(world.query::<&ui::TextField>().iter(world).next().is_none());
            assert!(world
                .query::<&menu::MenuButton>()
                .iter(world)
                .next()
                .is_none());
            assert!(world
                .query::<&crate::modal::Dialog>()
                .iter(world)
                .next()
                .is_none());
            assert!(world.query::<&LobbyRoot>().iter(world).next().is_none());
            let status = world
                .query_filtered::<&Text, With<menu::StatusText>>()
                .single(world)
                .unwrap();
            assert_eq!(status.0, "Запускаю хост...");
        }
        let event = if success {
            HostEvent::Listening(([0, 0, 0, 0], args.port).into())
        } else {
            HostEvent::Finished(Err("Участник отключился".into()))
        };
        tx.send(event).unwrap();
        host.update();
        let world = host.world_mut();
        assert!(!world.resource::<MenuState>().starting);
        if success {
            assert!(matches!(
                world.resource::<NextState<AppState>>(),
                NextState::Pending(AppState::Game)
            ));
            let pending = world.resource::<menu::PendingSession>();
            assert_eq!(pending.addr, ([127, 0, 0, 1], args.port).into());
            assert_eq!(pending.side, Some(0));
            assert_eq!(pending.name, "Орёл");
            assert_eq!(pending.colors, colors);
            assert!(!pending.editor);
            assert!(world.contains_resource::<HostGuard>());
        } else {
            assert!(!world.contains_resource::<HostGuard>());
            assert_eq!(world.resource::<MenuState>().screen, Screen::Network);
            host.update();
            let world = host.world_mut();
            let (status, color) = world
                .query_filtered::<(&Text, &TextColor), With<menu::StatusText>>()
                .single(world)
                .unwrap();
            assert_eq!(status.0, "Хост не запустился: Участник отключился");
            assert_eq!(color.0, ui::TEXT_ERROR);
            assert!(world
                .query::<&menu::MenuButton>()
                .iter(world)
                .any(|b| *b == menu::MenuButton::Back));
            world
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::Escape);
            host.update();
            host.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(KeyCode::Escape);
            host.update();
            assert_eq!(host.world().resource::<MenuState>().screen, Screen::Main);
        }
    }
}

#[test]
fn internet_start_solo_host_and_lan_paths() {
    for internet in [false, true] {
        let mut lobby = LobbyState::default();
        lobby.create_room(0, "Хозяин".into(), 42).unwrap();
        let mut host = peer(lobby, Screen::Custom);
        setup(&mut host, internet);
        start_button(&mut host, true, true);
        host.world_mut()
            .resource_mut::<LobbyState>()
            .pick(Combo::Nation(0), i32::from(SPECTATOR));
        host.update();
        start_button(&mut host, !internet, false);
        assert!(take_start(&mut host).is_none());
        host.world_mut()
            .resource_mut::<LobbyState>()
            .pick(Combo::Ai(1), 2);
        host.update();
        start_button(&mut host, true, true);
        assert!(take_start(&mut host).is_some());
        assert_eq!(
            host.world().resource::<MenuState>().screen,
            if internet {
                Screen::InternetStarting
            } else {
                Screen::Host
            }
        );
    }
}
