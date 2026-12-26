use super::*;
use crate::pause::{self, PauseButton, PauseRes};
use sim::{ally_trade::DELAY_TICKS, Map};

#[test]
fn trade_input_gate_from_menu_to_game() {
    use crate::resbar::{hover, UiHover};
    use crate::AppState;

    #[derive(Resource, Default)]
    struct InputRuns(u32);

    let mut app = App::new();
    app.add_plugins(bevy::state::app::StatesPlugin)
        .init_state::<AppState>()
        .init_resource::<InputRuns>()
        .init_resource::<PauseRes>()
        .init_resource::<crate::settings::SettingsScreen>()
        .init_resource::<UiHover>()
        .add_systems(OnEnter(AppState::Game), |mut commands: Commands| {
            commands.insert_resource(Dialog::default());
        })
        .add_systems(
            Update,
            (
                hover,
                (|mut runs: ResMut<InputRuns>| runs.0 += 1, || {})
                    .chain()
                    .run_if(closed),
            )
                .chain()
                .run_if(in_state(AppState::Game)),
        );

    app.update();
    assert_eq!(
        app.world().resource::<State<AppState>>().get(),
        &AppState::Menu
    );
    assert!(!app.world().contains_resource::<Dialog>());
    assert_eq!(app.world().resource::<InputRuns>().0, 0);
    app.world_mut()
        .resource_mut::<NextState<AppState>>()
        .set(AppState::Game);
    app.update();
    assert_eq!(app.world().resource::<InputRuns>().0, 1);
    assert!(!app.world().resource::<UiHover>().modal);
    app.world_mut().resource_mut::<Dialog>().open = true;
    app.update();
    assert_eq!(app.world().resource::<InputRuns>().0, 1);
    assert!(app.world().resource::<UiHover>().modal);
    app.world_mut().resource_mut::<Dialog>().open = false;
    app.update();
    assert_eq!(app.world().resource::<InputRuns>().0, 2);
    assert!(!app.world().resource::<UiHover>().modal);
}

fn setup() -> sim::World {
    let mut world = sim::World::new(7, Map::open(32, 32), Vec::new());
    world.set_teams(&[1, 2, 1, 1, 0, 1]);
    world.start_match(&[0, 1, 3, 4, 5]);
    world.set_bot(3, true);
    world.tick = DELAY_TICKS + 1;
    world
}

fn dialog() -> Dialog {
    let mut d = Dialog {
        open: true,
        ..default()
    };
    d.refresh(allies(&setup(), 0));
    d
}

/// Снимок самой формы на GPU, в том числе без активного рабочего стола.
#[test]
#[ignore = "N-R2-c: нужен GPU, снимок в asset-cache/reference"]
fn render_trade_dialog() {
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
    ui::insert_font(&mut app);
    let mut image = Image::new_target_texture(1280, 720, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    app.world_mut().spawn((
        Camera2d,
        IsDefaultUiCamera,
        RenderTarget::Image(target.clone().into()),
    ));
    app.add_systems(Startup, |mut commands: Commands, font: Res<UiFont>| {
        let mut d = dialog();
        d.press(Action::Resource(RES_WOOD), false, 0);
        d.press(Action::Adjust(10000), true, 0);
        let view = View {
            font: &font,
            game: &Game::new(),
            world: &setup(),
            lobby: &LobbyState::default(),
            atlas: &HudAtlasRes::default(),
        };
        view.draw(&mut commands, &d);
    });
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
    std::fs::create_dir_all(&dir).unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let file = dir.join(format!("_nr2c.{stamp}.png"));
    for i in 0..180 {
        app.update();
        if i == 60 {
            app.world_mut()
                .spawn(Screenshot::image(target.clone()))
                .observe(save_to_disk(file.clone()));
        }
        if i > 60 && file.is_file() {
            println!("Кадр {}", file.display());
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("Снимок формы не получен");
}

#[test]
fn only_present_allies_including_bots_after_900_seconds() {
    let mut w = setup();
    assert_eq!(allies(&w, 0), (1 << 3) | (1 << 5));
    assert_eq!(allies(&w, 3), (1 << 0) | (1 << 5));
    assert_eq!(allies(&w, 1), 0);
    assert_eq!(allies(&w, 2), 0);
    assert_eq!(allies(&w, 4), 0);
    assert_eq!(allies(&w, net::SIDE_OBSERVER), 0);
    w.tick = DELAY_TICKS;
    assert_eq!(allies(&w, 0), 0);
}

#[test]
fn amount_persists_across_resources_exit_and_accept() {
    let mut d = dialog();
    assert_eq!(d.to, Some(3));
    assert_eq!(d.resource, RES_FOOD);
    d.press(Action::Adjust(10_000), true, 0);
    assert_eq!(d.amount, 1_000_000);
    d.press(Action::Select(5), false, 0);
    d.press(Action::Exit, false, 0);
    assert!(d.press(Action::Accept, false, 0).is_none());
    d.open = true;
    d.refresh(allies(&setup(), 0));
    assert_eq!(
        RESOURCES.map(|row| row.map(|r| r.0)),
        [[0, 4], [1, 5], [2, 3]]
    );
    for (res, _) in RESOURCES.into_iter().flatten() {
        d.press(Action::Resource(res), false, 0);
        for _ in 0..2 {
            assert!(matches!(d.press(Action::Accept, false, 0),
                Some(Command::TransferResources { from: 0, to: 5, res: r, amount: 1_000_000 }) if r == res));
        }
    }
}

#[test]
fn signed_steps_never_send_negative_or_reverse_on_overflow() {
    let mut d = dialog();
    for n in [10, 100, 1000, 10000] {
        d.press(Action::Adjust(n), false, 0);
        assert_eq!(d.amount, n);
        d.press(Action::Adjust(-n), true, 0);
        assert_eq!(d.amount, 0);
    }
    d.amount = i64::MAX - 1;
    d.press(Action::Adjust(10000), true, 0);
    assert_eq!(d.amount, i64::MAX);
    d.press(Action::Clear, false, 0);
    assert!(matches!(
        d.press(Action::Accept, false, 0),
        Some(Command::TransferResources { amount: 0, .. })
    ));
}

#[test]
fn lost_recipient_does_not_redirect_pending_payment() {
    let mut d = dialog();
    d.root = Some(Entity::PLACEHOLDER);
    d.refresh(1 << 5);
    assert!(d.open);
    assert_eq!(d.to, None);
    d.press(Action::Select(3), false, 0);
    assert!(d.press(Action::Accept, false, 0).is_none());
    d.refresh(1 << 5);
    assert_eq!(d.to, None);
    d.press(Action::Select(5), false, 0);
    assert!(d.press(Action::Accept, false, 0).is_some());
    d.refresh(0);
    assert!(!d.open);
    assert!(d.press(Action::Accept, false, 0).is_none());
}

#[test]
fn dialog_blocks_world_and_raw_clicks_after_resume() {
    use crate::resbar::{hover, UiHover};
    let mut app = App::new();
    app.insert_resource(dialog())
        .init_resource::<PauseRes>()
        .init_resource::<crate::settings::SettingsScreen>()
        .init_resource::<UiHover>()
        .init_resource::<ButtonInput<MouseButton>>()
        .add_systems(
            Update,
            (
                hover,
                (|mut mouse: ResMut<ButtonInput<MouseButton>>| {
                    mouse.clear_just_pressed(MouseButton::Left);
                })
                .run_if(closed),
            ),
        );
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();
    let state = app.world().resource::<UiHover>();
    assert!(state.over && state.modal);
    assert!(app
        .world()
        .resource::<ButtonInput<MouseButton>>()
        .just_pressed(MouseButton::Left));
    app.world_mut()
        .resource_mut::<Dialog>()
        .press(Action::Exit, false, 0);
    app.update();
    let state = app.world().resource::<UiHover>();
    assert!(!state.over && !state.modal);
    assert!(!app
        .world()
        .resource::<ButtonInput<MouseButton>>()
        .just_pressed(MouseButton::Left));
}

#[test]
fn buttons_offer_the_actual_slot_ids_and_all_amount_steps() {
    let mut w = setup();
    w.set_player_difficulty(3, 1);
    let mut lobby = LobbyState::default();
    lobby.slots[5].name = "Союзник".into();
    lobby.slots[5].exists = true;
    let view = View {
        font: &UiFont(default()),
        game: &Game::new(),
        world: &w,
        lobby: &lobby,
        atlas: &HudAtlasRes::default(),
    };
    assert!(view.recipient(3).contains("Бот"));
    assert!(view.recipient(5).contains("Союзник"));
    let mut d = dialog();
    let rendered = |d: &Dialog| {
        let mut ecs = World::new();
        view.draw(&mut ecs.commands(), d);
        ecs.flush();
        let (focus, node) = ecs
            .query_filtered::<(&FocusPolicy, &Node), With<HudUi>>()
            .single(&ecs)
            .unwrap();
        assert!(matches!(focus, FocusPolicy::Block));
        assert_eq!((node.width, node.height), (percent(100), percent(100)));
        ecs.query_filtered::<&Action, With<Button>>()
            .iter(&ecs)
            .copied()
            .collect::<Vec<_>>()
    };
    let buttons = rendered(&d);
    for step in [10, 100, 1000, 10000] {
        assert!(buttons.contains(&Action::Adjust(step)));
        assert!(buttons.contains(&Action::Adjust(-step)));
    }
    for res in 0..6 {
        assert!(buttons.contains(&Action::Resource(res)));
    }
    for act in [
        Action::Exit,
        Action::Clear,
        Action::Accept,
        Action::Recipients,
    ] {
        assert!(buttons.contains(&act));
    }
    d.press(Action::Recipients, false, 0);
    let rows = rendered(&d);
    assert_eq!(
        rows,
        [
            Action::Recipients,
            Action::Select(3),
            Action::Select(5),
            Action::Exit
        ]
    );
}

// Настоящий NetRes + локальный UDP. Тики до входа ускорены, во время
// работы с формой часы хоста заморожены, как в Solo. Баланс меняет хост.
#[test]
#[ignore = "N-R2-c: UDP loopback и 18001 тик до появления клиента"]
fn paused_session_queues_one_transfer_until_resume() {
    transfer_through_menu(false);
}

#[test]
#[ignore = "N-R2-c: UDP loopback и 18001 тик до появления клиента"]
fn trade_after_escape_stays_open_until_exit() {
    transfer_through_menu(true);
}

fn transfer_through_menu(escape: bool) {
    use net::{ClientMsg, HostConfig, HostSession, Transport, TransportEvent, UdpServerTransport};
    use std::time::{Duration, Instant};

    let mut classes = sim::scenario::m1_classes();
    classes[0].usage = sim::class::USAGE_PEASANT;
    let mut w = sim::World::new(7, Map::open(48, 48), classes);
    for (owner, x) in [(0, 3), (1, 44), (3, 6)] {
        w.spawn(owner, 0, Map::tile_center(x, 5));
        w.set_resources(owner, [10_000; 6]);
    }
    w.set_teams(&[1, 2, 0, 1]);
    w.start_match(&[0, 1, 3]);
    let mut host = HostSession::new(
        w,
        vec![],
        HostConfig {
            seed: 7,
            ..default()
        },
    );
    for tick in 0..=DELAY_TICKS {
        host.advance(tick * net::MS_PER_TICK);
    }
    assert_eq!(allies(host.world(), 0), 1 << 3);
    let mut transport = UdpServerTransport::bind(0, false).unwrap();
    let addr = transport.local_addr();
    let mut app = App::new();
    app.insert_resource(NetRes::new(
        addr,
        addr.to_string(),
        "local".into(),
        Some(0),
        None,
        None,
    ))
    .insert_resource(Game::new())
    .insert_resource(PauseRes { open: true })
    .insert_resource(UiFont(default()))
    .insert_resource(crate::GameDirRes(None))
    .init_resource::<Time>()
    .init_resource::<crate::perfprobe::FrameProbe>()
    .init_resource::<Dialog>()
    .init_resource::<LobbyState>()
    .init_resource::<HudAtlasRes>()
    .init_resource::<ButtonInput<KeyCode>>()
    .init_resource::<NextState<crate::AppState>>()
    .init_resource::<crate::settings::SettingsScreen>()
    .init_resource::<crate::settings::SettingsStore>()
    .add_message::<AppExit>()
    .init_resource::<crate::input::FiredShortcuts>()
    .init_resource::<crate::input::OrderModes>()
    .init_resource::<crate::unitpanel::PanelRes>()
    .add_systems(PreUpdate, crate::input::shortcuts)
    .add_systems(
        Update,
        (crate::game::pump, pause::toggle, pause::buttons, update).chain(),
    );
    let mut submissions = 0;
    let mut pump = |app: &mut App, goal| {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            for event in transport.poll() {
                match event {
                    TransportEvent::Connected(peer) => host.on_connect(peer),
                    TransportEvent::Disconnected(peer) => host.on_disconnect(peer),
                    TransportEvent::Message(peer, bytes) => {
                        let msg = ClientMsg::decode(&bytes).unwrap();
                        if let ClientMsg::Commands { cmds } = &msg {
                            assert!(matches!(
                                cmds.as_slice(),
                                [Command::TransferResources {
                                    from: 0,
                                    to: 3,
                                    amount: 1_000_000,
                                    res: RES_GOLD
                                }]
                            ));
                            submissions += 1;
                        }
                        host.on_msg(peer, msg);
                    }
                }
            }
            for (peer, msg) in host.drain_outbox() {
                transport.send(peer, msg.encode().unwrap());
            }
            transport.flush();
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(50));
            app.update();
            let net = app.world().resource::<NetRes>();
            if net.state() == net::ClientState::Live
                && net.world().is_some_and(|w| w.tick == DELAY_TICKS + 1)
                && submissions == goal
            {
                break;
            }
            assert!(Instant::now() < deadline, "UDP timeout {:?}", net.state());
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    pump(&mut app, 0);
    app.world_mut()
        .spawn((PauseButton::TradeResources, Interaction::Pressed));
    app.update();
    let press = |app: &mut App, act| {
        let ecs = app.world_mut();
        let (_, mut interaction) = ecs
            .query::<(&Action, &mut Interaction)>()
            .iter_mut(ecs)
            .find(|(action, _)| **action == act)
            .unwrap();
        *interaction = Interaction::Pressed;
        app.update();
    };
    press(&mut app, Action::Resource(RES_GOLD));
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::ShiftRight);
    press(&mut app, Action::Adjust(10_000));
    if escape {
        let root = app.world().resource::<Dialog>().root.unwrap();
        for _ in 0..2 {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .reset_all();
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::Escape);
            app.update();
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .reset_all();
            app.update();
            assert!(!app.world().resource::<PauseRes>().open);
            assert_eq!(app.world().resource::<Dialog>().root, Some(root));
        }
    }
    press(&mut app, Action::Accept);
    pump(&mut app, 1);
    assert!(app.world().resource::<Dialog>().open);
    assert_eq!(app.world().resource::<Dialog>().amount, 1_000_000);
    press(&mut app, Action::Exit);
    assert!(!app.world().resource::<Dialog>().open);
    assert_eq!(app.world().resource::<PauseRes>().open, !escape);
    let gold = |owner| host.world().resources(owner)[RES_GOLD as usize];
    assert_eq!((gold(0), gold(3)), (10_000, 10_000));
    if !escape {
        app.world_mut()
            .spawn((PauseButton::Resume, Interaction::Pressed));
        app.update();
    }
    assert!(!app.world().resource::<PauseRes>().open);
    host.advance((DELAY_TICKS + 2) * net::MS_PER_TICK);
    assert_eq!(host.world().resources(0)[RES_GOLD as usize], 0);
    assert_eq!(host.world().resources(3)[RES_GOLD as usize], 20_000);

    // Замер вместе с расходами ECS на вызов отдельной системы, без GPU.
    let system = app.world_mut().register_system(update);
    if escape {
        // Доставка состояния непосредственно перед обработкой Accept. Изменения
        // Game нельзя затереть очередным pump, поэтому вызываем только update.
        for ended in [false, true] {
            let ecs = app.world_mut();
            *ecs.resource_mut::<Dialog>() = dialog();
            ecs.run_system(system).unwrap();
            let root = ecs.resource::<Dialog>().root.unwrap();
            let (_, mut click) = ecs
                .query::<(&Action, &mut Interaction)>()
                .iter_mut(ecs)
                .find(|(a, _)| **a == Action::Accept)
                .unwrap();
            *click = Interaction::Pressed;
            if ended {
                ecs.resource_mut::<Game>().victory = sim::Victory::Lose;
            } else {
                ecs.resource_mut::<Game>().side = Some(net::SIDE_OBSERVER);
            }
            ecs.run_system(system).unwrap();
            assert!(!ecs.resource::<Dialog>().open);
            assert!(ecs.get_entity(root).is_err());
            ecs.resource_mut::<Game>().side = Some(0);
        }
    }
    app.world_mut().run_system(system).unwrap();
    let start = Instant::now();
    for _ in 0..20_000 {
        app.world_mut().run_system(system).unwrap();
    }
    println!("закрытое окно, 20000 вызовов: {:?}", start.elapsed());
}
