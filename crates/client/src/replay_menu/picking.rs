//! Browser and playback controls through Bevy's virtual window and UI focus.
use super::*;
use bevy::{
    camera::{ComputedCameraValues, RenderTargetInfo},
    input::{keyboard::Key, mouse::MouseButtonInput, ButtonState, InputPlugin, InputSystems},
    window::PrimaryWindow,
};

fn camera_target(mut cameras: Query<&mut Camera>, window: Single<&Window, With<PrimaryWindow>>) {
    for mut camera in &mut cameras {
        camera.computed = ComputedCameraValues {
            target_info: Some(RenderTargetInfo {
                physical_size: UVec2::new(window.physical_width(), window.physical_height()),
                scale_factor: window.scale_factor(),
            }),
            ..default()
        };
    }
}

fn app() -> (App, Entity) {
    let mut app = client_with(|app| {
        app.add_plugins((
            TransformPlugin,
            InputPlugin,
            WindowPlugin {
                primary_window: Some(Window {
                    resolution: bevy::window::WindowResolution::new(1280, 720),
                    ..default()
                }),
                ..default()
            },
            AssetPlugin::default(),
            ImagePlugin::default(),
            bevy::mesh::MeshPlugin,
            bevy::camera::CameraPlugin,
            bevy::text::TextPlugin,
            bevy::ui::UiPlugin,
            DefaultPickingPlugins,
        ))
        .init_resource::<Assets<TextureAtlasLayout>>()
        .configure_sets(PreUpdate, InputSystems.before(input::shortcuts))
        .add_systems(OnEnter(AppState::Game), |mut commands: Commands| {
            commands.spawn((Camera2d, crate::GameEnt));
        })
        .add_systems(
            PostUpdate,
            camera_target.before(bevy::ui::UiSystems::Layout),
        );
    });
    app.update();
    let world = app.world_mut();
    let window = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap();
    (app, window)
}

fn click<T: Component + PartialEq>(app: &mut App, window: Entity, target: T) {
    app.update();
    let world = app.world_mut();
    let (entity, position) = world
        .query::<(Entity, &T, &ComputedNode, &UiGlobalTransform)>()
        .iter(world)
        .find_map(|(e, b, node, transform)| {
            (*b == target).then(|| {
                assert!(node.size().min_element() > 0.);
                (e, transform.translation)
            })
        })
        .unwrap_or_else(|| panic!("нет кнопки {}", std::any::type_name::<T>()));
    world
        .get_mut::<Window>(window)
        .unwrap()
        .set_physical_cursor_position(Some(position.as_dvec2()));
    app.update();
    assert_eq!(
        app.world().get::<Interaction>(entity),
        Some(&Interaction::Hovered)
    );
    for state in [ButtonState::Pressed, ButtonState::Released] {
        app.world_mut().write_message(MouseButtonInput {
            window,
            state,
            button: MouseButton::Left,
        });
        app.update();
        if state == ButtonState::Pressed {
            assert_eq!(
                app.world().get::<Interaction>(entity),
                Some(&Interaction::Pressed)
            );
        }
    }
    app.update();
}

#[test]
fn replay_browser_picking() {
    let Some(dir) = isolated_profile("replay_menu::cycle::picking::replay_browser_picking") else {
        return;
    };
    let bad = dir.join("bad.replay");
    let good = dir.join("good.replay");
    let mut replay = sim::scenario::battle(4, 12, 123);
    replay.expected_hash = replay.final_hash();
    let bytes = replay.encode().unwrap();
    fs::write(&good, &bytes).unwrap();
    fs::write(&bad, []).unwrap();
    // Make ordering deterministic even on filesystems with coarse timestamps.
    fs::OpenOptions::new()
        .write(true)
        .open(&good)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    let (mut app, window) = app();
    click(&mut app, window, MenuButton::OpenReplay);
    drive(&mut app, "список", |w| {
        w.query::<&Action>()
            .iter(w)
            .any(|a| *a == Action::Select(1))
    });
    click(&mut app, window, Action::Select(0));
    click(&mut app, window, Action::Load);
    drive(&mut app, "отказ", |w| {
        w.query::<&Text>()
            .iter(w)
            .any(|t| t.0.contains("Повреждён заголовок повтора"))
    });
    assert_eq!(
        app.world().resource::<State<AppState>>().get(),
        &AppState::Menu
    );
    assert!(!app
        .world()
        .contains_resource::<super::super::PendingReplay>());
    assert!(!app.world().contains_resource::<NetRes>());
    click(&mut app, window, Action::Select(1));
    click(&mut app, window, Action::Load);
    drive(&mut app, "старт", |w| {
        w.contains_resource::<Watching>()
    });
    assert_eq!(
        app.world().resource::<State<AppState>>().get(),
        &AppState::Game
    );
    assert!(!app.world().contains_resource::<crate::hostctl::HostGuard>());
    assert!(!app.world().contains_resource::<menu::PendingSession>());
    drive(&mut app, "итог", |w| {
        w.resource::<NetRes>()
            .playback()
            .unwrap()
            .actual_hash
            .is_some()
    });
    let end = progress(&app);
    assert_eq!(end.tick, replay.ticks);
    assert_eq!(end.actual_hash, Some(replay.expected_hash));
    assert!(end.error.is_none());
    for state in [ButtonState::Pressed, ButtonState::Released] {
        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::F10,
            logical_key: Key::F10,
            state,
            text: None,
            repeat: false,
            window,
        });
        app.update();
    }
    assert!(app.world().resource::<pause::PauseRes>().open);
    click(&mut app, window, PauseButton::Leave);
    click(&mut app, window, crate::modal::Tag::MainMenu);
    drive(&mut app, "выход", |w| {
        *w.resource::<State<AppState>>().get() == AppState::Menu
    });
    assert_eq!(app.world().resource::<MenuState>().screen, Screen::Main);
    assert!(!app.world().contains_resource::<Watching>());
    assert!(!app.world().contains_resource::<NetRes>());
    assert_eq!(fs::read(&good).unwrap(), bytes);
    assert!(fs::read(&bad).unwrap().is_empty());
}
