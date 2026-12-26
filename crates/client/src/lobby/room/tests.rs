use super::*;
use std::time::{Duration, Instant};

mod battle_ui;
mod rematch;

fn peer(lobby: LobbyState, screen: Screen) -> App {
    let mut app = App::new();
    let mut menu = MenuState::new(false);
    menu.screen = screen;
    app.insert_resource(menu)
        .insert_resource(lobby)
        .init_resource::<NextState<crate::AppState>>()
        .add_systems(Update, room_poll);
    app
}

fn advance(host: &mut App, guest: &mut App, pred: impl Fn(&LobbyState, &LobbyState) -> bool) {
    let start = Instant::now();
    loop {
        host.update();
        guest.update();
        if pred(host.world().resource(), guest.world().resource()) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timeout: {:?}",
            guest.world().resource::<MenuState>().error
        );
        std::thread::sleep(Duration::from_millis(3));
    }
}

fn peers() -> (App, App) {
    let mut owner = LobbyState {
        dlcs: data::nation::dlc::NONE,
        ..default()
    };
    owner.open_solo();
    owner.add.gamespeed = 2;
    let mut server =
        RoomHost::bind_loopback(0, "Орёл".into(), encode(owner.gen, owner.add, owner.dlcs))
            .unwrap();
    server.set_exp1(false);
    let addr = server.local_addr();
    owner.room = Some(Box::new(Connection {
        endpoint: Endpoint::Host(server, 42),
        view: None,
        dlcs: owner.dlcs,
    }));
    assert!(owner.refresh());
    owner.pick(Combo::Ai(1), CLOSED);
    owner.pick(Combo::Ai(3), 2);
    let mut host = peer(owner, Screen::Custom);
    let mut other = LobbyState {
        dlcs: data::nation::dlc::NONE,
        ..default()
    };
    other.join_room(addr, "Друг".into()).unwrap();
    let mut guest = peer(other, Screen::Join);
    advance(&mut host, &mut guest, |h, g| g.online && h.slots == g.slots);
    assert_eq!(guest.world().resource::<MenuState>().screen, Screen::Custom);
    (host, guest)
}

#[test]
fn century18_lan_reaches_guest_and_match_setup() {
    use sim::start::Century18;

    let (mut host, mut guest) = peers();
    for (tag, expected) in [
        (1, Century18::No),
        (2, Century18::With),
        (0, Century18::Default),
    ] {
        let mut lobby = host.world_mut().resource_mut::<LobbyState>();
        lobby.pick(Combo::AddSelector, 4);
        lobby.pick(Combo::AddValue, tag);
        assert_eq!(add_value_tag(&lobby.add, 4), tag);
        let args = to_host_args(&lobby, 7777, 42);
        assert_eq!(args.lobby.century18, expected);
        let setup = args.lobby.to_setup(args.seed, args.ticks, args.set);
        assert_eq!(setup.century18, expected);
        advance(&mut host, &mut guest, |_, g| {
            add_value_tag(&g.add, 4) == tag
        });
    }
}

#[test]
fn room_loopback_authority_and_delivery() {
    let (mut host, mut guest) = peers();
    {
        let mut h = host.world_mut().resource_mut::<LobbyState>();
        assert_eq!(h.rows(), 11);
        assert_eq!(h.add_option_count(), 10);
        assert!(h.slots[1].closed);
        assert!(h.can_change(Combo::Nation(0)));
        assert!(h.can_change(Combo::Nation(3)));
        assert!(!h.can_change(Combo::Nation(2)));
        assert!(!h.can_start());
        h.pick(Combo::Nation(3), 4);
        h.pick(Combo::AddSelector, 5);
        h.pick(Combo::AddValue, 2);
        assert_eq!(h.add.capture, 2);
    }
    advance(&mut host, &mut guest, |h, g| {
        g.add.capture == 2 && h.slots == g.slots
    });
    {
        let mut g = guest.world_mut().resource_mut::<LobbyState>();
        assert_eq!(g.local_row(), 2);
        assert_eq!(g.rows(), 11);
        assert_eq!(g.add_option_count(), 11);
        for combo in [
            Combo::Team(0),
            Combo::Nation(3),
            Combo::Ai(1),
            Combo::Season,
            Combo::AddValue,
        ] {
            assert!(!g.can_change(combo));
        }
        assert!(g.can_change(Combo::Team(2)));
        assert!(g.can_start());
        g.pick(Combo::Team(2), 3);
    }
    advance(&mut host, &mut guest, |h, g| {
        g.slots[2].team == 3 && h.slots == g.slots
    });
    {
        let mut g = guest.world_mut().resource_mut::<LobbyState>();
        assert_eq!(g.slots[2].color, 2);
        color_step(&mut g, 2, true);
        g.publish_slot(2);
    }
    advance(&mut host, &mut guest, |h, g| {
        g.slots[2].color == 4 && h.slots == g.slots
    });
    guest
        .world_mut()
        .resource_scope(|w, mut g: Mut<LobbyState>| {
            g.start_lan(
                &mut w.commands(),
                &mut MenuState::new(false),
                &GameDirRes(None),
            );
        });
    advance(&mut host, &mut guest, |h, g| {
        h.can_start() && !g.can_start()
    });
    {
        let mut h = host.world_mut().resource_mut::<LobbyState>();
        let args = to_host_args(&h, 7777, 42);
        assert!(args.lan);
        assert_eq!(args.lobby.capture, 2);
        assert_eq!(
            args.lobby.slots.iter().map(|s| s.owner).collect::<Vec<_>>(),
            vec![0, 2, 3]
        );
        assert_eq!(args.lobby.slots[1].team, 3);
        assert_eq!(args.lobby.slots[1].color, 4);
        assert_eq!(args.lobby.slots[2].cid, 4);
        assert_eq!(args.lobby.slots[2].bot, Some(1));
        h.pick(Combo::ResourceMines, 2);
        assert!(!h.can_start());
    }
    advance(&mut host, &mut guest, |_, g| {
        g.can_start() && g.gen.resource_mines == 2
    });
    guest
        .world_mut()
        .resource_mut::<LobbyState>()
        .pick(Combo::Nation(2), i32::from(SPECTATOR));
    advance(&mut host, &mut guest, |h, g| {
        g.slots[2].cid == SPECTATOR && h.slots == g.slots
    });
    let mut h = host.world_mut().resource_mut::<LobbyState>();
    assert_eq!(to_host_args(&h, 7777, 42).lobby.slots.len(), 2);
    h.pick(Combo::Ai(2), KICK);
    assert!(!h.slots[2].exists);
    h.leave_room();
    assert!(!h.online && h.room.is_none());
}

#[test]
fn host_can_spectate_without_taking_a_playing_slot() {
    let (mut host, mut guest) = peers();
    {
        let mut h = host.world_mut().resource_mut::<LobbyState>();
        assert_eq!(row_nations(&h, 0, &[])[0].0, i32::from(SPECTATOR));
        assert!(row_nations(&h, 3, &[]).is_empty());
        h.pick(Combo::Nation(0), i32::from(SPECTATOR));
        assert_eq!(h.slots[0].cid, SPECTATOR);
        assert_eq!(
            to_host_args(&h, 7777, 42)
                .lobby
                .slots
                .iter()
                .map(|s| s.owner)
                .collect::<Vec<_>>(),
            [2, 3]
        );
    }
    advance(&mut host, &mut guest, |h, g| h.slots == g.slots);
    let mut h = host.world_mut().resource_mut::<LobbyState>();
    h.pick(Combo::Nation(0), 1);
    assert_eq!(h.slots[0].cid, 1);
}

#[test]
fn spectator_cannot_take_a_ninth_playing_slot() {
    let (mut host, mut guest) = peers();
    let base = [(1, "Нация".to_string())];
    guest
        .world_mut()
        .resource_mut::<LobbyState>()
        .pick(Combo::Nation(2), i32::from(SPECTATOR));
    advance(&mut host, &mut guest, |h, g| {
        h.slots[2].cid == SPECTATOR && h.slots == g.slots
    });
    {
        let mut h = host.world_mut().resource_mut::<LobbyState>();
        for i in 4..10 {
            h.pick(Combo::Ai(i), 1);
        }
        assert_eq!(h.playing(), 8);
    }
    advance(&mut host, &mut guest, |h, g| h.slots == g.slots);
    {
        let mut g = guest.world_mut().resource_mut::<LobbyState>();
        let choices = row_nations(&g, 2, &base);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].0, i32::from(SPECTATOR));
        let rev = g.rev;
        g.pick(Combo::Nation(2), 1);
        assert_eq!(g.rev, rev);
        apply_pick(&mut g, Combo::Nation(2), 1);
        assert_eq!(g.slots[2].cid, SPECTATOR);
    }
    host.world_mut()
        .resource_mut::<LobbyState>()
        .pick(Combo::Ai(4), 0);
    advance(&mut host, &mut guest, |h, g| {
        h.playing() == 7 && h.slots == g.slots
    });
    assert_eq!(row_nations(guest.world().resource(), 2, &base).len(), 2);
    guest
        .world_mut()
        .resource_mut::<LobbyState>()
        .pick(Combo::Nation(2), 1);
    advance(&mut host, &mut guest, |h, g| {
        h.slots[2].cid == 1 && h.slots == g.slots
    });
}

fn type_key(app: &mut App, text: Option<&str>) {
    use bevy::input::keyboard::{Key, KeyboardInput};
    app.world_mut().write_message(KeyboardInput {
        key_code: if text.is_some() {
            KeyCode::KeyA
        } else {
            KeyCode::Enter
        },
        logical_key: text.map_or(Key::Enter, |s| Key::Character(s.into())),
        state: bevy::input::ButtonState::Pressed,
        text: text.map(Into::into),
        repeat: false,
        window: Entity::PLACEHOLDER,
    });
}

#[test]
fn guest_chat_and_leave() {
    let (mut host, mut guest) = peers();
    guest
        .insert_resource(UiFont(default()))
        .init_resource::<BitFonts>()
        .init_resource::<HudAtlasRes>()
        .init_resource::<Assets<Image>>()
        .add_message::<bevy::input::keyboard::KeyboardInput>()
        .add_systems(
            Update,
            (sync, ui::field_click, room_chat, ui::field_input)
                .chain()
                .after(room_poll),
        );
    guest.world_mut().resource_mut::<LobbyState>().chat_draft.1 = true;
    type_key(&mut guest, Some("Готов нач"));
    type_key(&mut guest, Some("а"));
    guest.update();
    let chat_field = |w: &mut World| {
        w.query::<(Entity, &ui::TextField)>()
            .iter(w)
            .find(|(_, f)| f.id == ui::FieldId::Chat)
            .unwrap()
            .0
    };
    let field = chat_field(guest.world_mut());
    let draft = guest.world().resource::<LobbyState>().chat_draft.clone();
    assert_eq!(draft, ("Готов нача".into(), true));
    // Изменившийся снимок комнаты приводит к перестройке поля из черновика.
    host.world_mut()
        .resource_mut::<LobbyState>()
        .pick(Combo::Team(0), 2);
    advance(&mut host, &mut guest, |h, g| h.slots == g.slots);
    assert_ne!(chat_field(guest.world_mut()), field);
    type_key(&mut guest, Some("т"));
    type_key(&mut guest, Some("ь"));
    type_key(&mut guest, None);
    type_key(&mut guest, Some("!"));
    advance(&mut host, &mut guest, |h, g| {
        h.view().unwrap().chat.len() == 1 && g.view().unwrap().chat == h.view().unwrap().chat
    });
    let mut g = guest.world_mut().resource_mut::<LobbyState>();
    assert_eq!(g.chat_draft, (String::new(), false));
    assert_eq!(
        g.view().unwrap().chat,
        [("Друг".to_string(), "Готов начать".to_string())]
    );
    g.leave_room();
    advance(&mut host, &mut guest, |h, g| {
        !h.slots[2].exists && !g.online
    });
}

#[test]
#[ignore = "нужны GPU и каталог игры"]
fn render_lan_room() {
    use bevy::camera::RenderTarget;
    use bevy::render::render_resource::TextureFormat;
    use bevy::render::view::screenshot::{save_to_disk, Screenshot};
    use bevy::ui::IsDefaultUiCamera;
    use std::time::Duration;

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::audio::AudioPlugin>(),
    );
    app.add_plugins(crate::render::tone::TonePlugin);
    ui::insert_font(&mut app);
    let mut image = Image::new_target_texture(1280, 800, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    app.world_mut().spawn((
        Camera2d,
        CompositingSpace::Srgb,
        IsDefaultUiCamera,
        RenderTarget::Image(target.clone().into()),
    ));

    let game_dir = importer::find_game_dir(None).unwrap();
    app.insert_resource(HudAtlasRes::load(Some(&game_dir)));
    crate::bitfont::insert_fonts(&mut app, Some(&game_dir));
    let (mut host, mut guest) = peers();
    let mut menu = MenuState::new(false);
    menu.screen = Screen::Custom;
    app.insert_resource(menu);
    let mut window = Window::default();
    window.resolution.set(1280.0, 800.0);
    app.world_mut().spawn(window);
    app.add_systems(
        Update,
        (sync, ui::field_render, crate::bitfont::rebuild).chain(),
    );
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
    for (label, peer) in [("host", &mut host), ("guest", &mut guest)] {
        app.insert_resource(peer.world_mut().remove_resource::<LobbyState>().unwrap());
        let file = dir.join(format!("_nc16b.{label}.png"));
        let start = std::time::SystemTime::now();
        for i in 0..85 {
            app.update();
            if i == 60 {
                app.world_mut()
                    .spawn(Screenshot::image(target.clone()))
                    .observe(save_to_disk(file.clone()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(file.metadata().unwrap().modified().unwrap() >= start);
    }
}

#[test]
fn lan_menu_uses_room_and_restores_solo_on_exit() {
    let mut app = App::new();
    let mut menu = MenuState::new(false);
    menu.screen = Screen::Custom;
    let mut lobby = LobbyState::default();
    lobby.create_room(0, "test".into(), 42).unwrap();
    app.insert_resource(menu)
        .insert_resource(GameDirRes(None))
        .insert_resource(UiFont(default()))
        .init_resource::<BitFonts>()
        .init_resource::<NextState<crate::AppState>>()
        .init_resource::<crate::settings::SettingsStore>()
        .insert_resource(lobby)
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_systems(Update, (room_poll, menu::sync_screen, buttons).chain());
    app.update();
    assert_eq!(app.world().resource::<LobbyState>().rows(), 11);
    for key in [KeyCode::Escape, KeyCode::Enter] {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(key);
        app.update();
    }
    assert_eq!(app.world().resource::<MenuState>().screen, Screen::Custom);
    app.world_mut()
        .spawn((LobbyClick::Leave, Interaction::Pressed));
    app.update();
    assert_eq!(app.world().resource::<MenuState>().screen, Screen::Network);
    assert!(app.world().resource::<LobbyState>().room.is_none());
    app.update();
    app.world_mut().resource_mut::<MenuState>().screen = Screen::Custom;
    app.update();
    let solo = app.world().resource::<LobbyState>();
    assert_eq!(solo.rows(), 8);
    assert_eq!(solo.slots[0].name, "Игрок");
}
