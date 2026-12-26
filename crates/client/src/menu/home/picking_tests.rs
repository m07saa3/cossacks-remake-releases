//! Real UI layout and focus in a virtual window, without Winit, GPU or assets.
use super::*;
use crate::{hudatlas::HudAtlasRes, lobby, settings};
use bevy::{
    camera::{ComputedCameraValues, RenderTargetInfo},
    input::{
        keyboard::{Key, KeyboardInput},
        mouse::MouseButtonInput,
        ButtonState, InputPlugin,
    },
    window::PrimaryWindow,
};

fn app(width: u32, height: u32, dpi: f32) -> (App, Entity) {
    let mut app = App::new();
    let mut resolution = bevy::window::WindowResolution::new(width, height);
    resolution.set_scale_factor_override(Some(dpi));
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        InputPlugin,
        WindowPlugin {
            primary_window: Some(Window {
                resolution,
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
    .insert_resource(MenuState::new(false))
    .insert_resource(GameDirRes(None))
    .insert_resource(UiFont(default()))
    .init_resource::<BitFonts>()
    .init_resource::<HudAtlasRes>()
    .init_resource::<NextState<AppState>>()
    .init_resource::<settings::SettingsStore>()
    .init_resource::<settings::SettingsScreen>()
    .init_resource::<lobby::LobbyState>()
    .init_resource::<crate::input::FiredShortcuts>()
    .add_systems(
        PreUpdate,
        crate::input::shortcuts
            .after(bevy::input::InputSystems)
            .after(bevy::ui::UiSystems::Focus),
    )
    .add_systems(
        Update,
        (sync_screen, lobby::sync, buttons, lobby::buttons).chain(),
    );
    let world = app.world_mut();
    let window = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap();
    // Without the renderer, supply the physical target dimensions that its camera system sets.
    world.spawn((
        Camera2d,
        Camera {
            computed: ComputedCameraValues {
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(width, height),
                    scale_factor: dpi,
                }),
                ..default()
            },
            ..default()
        },
    ));
    app.update();
    app.update();
    (app, window)
}

fn cursor(app: &mut App, window: Entity, pos: Vec2) {
    app.world_mut()
        .get_mut::<Window>(window)
        .unwrap()
        .set_physical_cursor_position(Some(pos.as_dvec2()));
    app.update();
}

fn button(app: &mut App, window: Entity, state: ButtonState) {
    app.world_mut().write_message(MouseButtonInput {
        window,
        state,
        button: MouseButton::Left,
    });
    app.update();
}

fn hover(app: &mut App, window: Entity, target: MenuButton, offset: f32) -> Entity {
    let world = app.world_mut();
    let (entity, pos) = world
        .query::<(Entity, &MenuButton, &ComputedNode, &UiGlobalTransform)>()
        .iter(world)
        .find_map(|(e, &b, node, transform)| {
            (b == target).then(|| {
                (
                    e,
                    transform.transform_point2(Vec2::new(node.size().x * offset, 0.)),
                )
            })
        })
        .unwrap();
    cursor(app, window, pos);
    let world = app.world_mut();
    let hovered: Vec<_> = world
        .query::<(&MenuButton, &Interaction)>()
        .iter(world)
        .filter_map(|(&b, &state)| (state == Interaction::Hovered).then_some(b))
        .collect();
    assert_eq!(hovered, [target], "cursor {pos:?}");
    entity
}

fn key(app: &mut App, window: Entity, key_code: KeyCode, logical_key: Key, state: ButtonState) {
    app.world_mut().write_message(KeyboardInput {
        window,
        key_code,
        logical_key,
        state,
        text: None,
        repeat: false,
    });
    app.update();
}

#[test]
fn ui_picking_home_all_actions_by_mouse_and_keyboard() {
    // The editor host writes its replay on shutdown. Scope the server's
    // recording override to this test, even when other tests run in parallel.
    const CHILD: &str = "CR_HOME_PICKING_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let record = std::path::absolute(std::env::temp_dir())
            .unwrap()
            .join(format!("home-picking-{}", std::process::id()));
        std::fs::create_dir(&record).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .env(CHILD, "1")
            .env("CR_LOOPBACK_ONLY", "1")
            .env("CR_RECORD_DIR", &record)
            .args([
                "--exact",
                "menu::home::picking_tests::ui_picking_home_all_actions_by_mouse_and_keyboard",
                "--nocapture",
            ])
            .output();
        std::fs::remove_dir_all(record).unwrap();
        let output = output.unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("test result: ok. 1 passed;"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    use MenuButton::*;
    for (target, code, letter, expected) in [
        (OpenNetwork, KeyCode::KeyM, "m", Screen::Network),
        (OpenCustom, KeyCode::KeyR, "r", Screen::Custom),
        (OpenGame, KeyCode::KeyL, "l", Screen::LoadGame),
        (OpenReplay, KeyCode::KeyP, "P", Screen::Replay),
        (OpenSettings, KeyCode::KeyS, "s", Screen::Main),
        (OpenEditor, KeyCode::KeyE, "e", Screen::Main),
        (Quit, KeyCode::KeyX, "x", Screen::Main),
    ] {
        for keyboard in [false, true] {
            let (mut app, window) = app(1920, 1080, 1.);
            if keyboard {
                if target == OpenReplay {
                    key(
                        &mut app,
                        window,
                        KeyCode::ShiftLeft,
                        Key::Shift,
                        ButtonState::Pressed,
                    );
                }
                key(
                    &mut app,
                    window,
                    code,
                    Key::Character(letter.into()),
                    ButtonState::Pressed,
                );
            } else {
                hover(&mut app, window, target, 0.);
                button(&mut app, window, ButtonState::Pressed);
            }
            let world = app.world();
            let menu = world.resource::<MenuState>();
            assert_eq!(menu.screen, Screen::Main);
            assert!(!menu.starting && !world.resource::<settings::SettingsScreen>().open);
            assert!(app.should_exit().is_none());
            if keyboard {
                key(
                    &mut app,
                    window,
                    code,
                    Key::Character(letter.into()),
                    ButtonState::Released,
                );
            } else {
                button(&mut app, window, ButtonState::Released);
            }
            let world = app.world();
            let menu = world.resource::<MenuState>();
            assert_eq!(menu.screen, expected, "{target:?}, keyboard={keyboard}");
            assert_eq!(
                world.resource::<settings::SettingsScreen>().open,
                target == OpenSettings
            );
            assert_eq!(menu.starting, target == OpenEditor);
            assert_eq!(menu.pending_editor, target == OpenEditor);
            assert_eq!(world.contains_resource::<HostGuard>(), target == OpenEditor);
            assert_eq!(
                app.should_exit(),
                (target == Quit).then_some(AppExit::Success)
            );
        }
    }
}

#[test]
fn ui_picking_home_navigation_at_window_and_interface_scales() {
    for (w, h, dpi) in [
        (1280, 720, 1.),
        (1920, 1080, 1.),
        (2560, 2160, 1.),
        (3840, 2160, 2.),
    ] {
        let (mut app, window) = app(w, h, dpi);
        let world = app.world_mut();
        let mut rows: Vec<_> = world
            .query::<(
                &MenuButton,
                &UiGlobalTransform,
                &ComputedNode,
                Option<&bevy::ui::CalculatedClip>,
            )>()
            .iter(world)
            .map(|(&button, transform, node, clip)| {
                let half = node.size() / 2.;
                for corner in [-half, half] {
                    let point = transform.transform_point2(corner);
                    assert!(
                        point.cmpge(Vec2::ZERO).all()
                            && point.cmple(Vec2::new(w as f32, h as f32)).all()
                    );
                    assert!(clip.is_none_or(|clip| clip.clip.contains(point)));
                }
                (transform.translation.y, button)
            })
            .collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(
            rows.iter().map(|&(_, button)| button).collect::<Vec<_>>(),
            [
                MenuButton::OpenNetwork,
                MenuButton::OpenCustom,
                MenuButton::OpenGame,
                MenuButton::OpenReplay,
                MenuButton::OpenSettings,
                MenuButton::OpenEditor,
                MenuButton::Quit,
            ]
        );
        assert_eq!(world.query::<&ui::UiDisabled>().iter(world).count(), 0);
        let custom = hover(&mut app, window, MenuButton::OpenCustom, 0.4);
        button(&mut app, window, ButtonState::Pressed);
        assert_eq!(
            app.world().get::<Interaction>(custom),
            Some(&Interaction::Pressed)
        );
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Main);
        cursor(&mut app, window, Vec2::new(5., 5.));
        button(&mut app, window, ButtonState::Released);
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Main);
        hover(&mut app, window, MenuButton::OpenCustom, 0.);
        button(&mut app, window, ButtonState::Pressed);
        button(&mut app, window, ButtonState::Released);
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Custom);
        app.update();
        let world = app.world_mut();
        assert_eq!(
            world
                .query_filtered::<Entity, With<lobby::LobbyRoot>>()
                .iter(world)
                .count(),
            1
        );
        let back = world
            .query::<(&lobby::LobbyClick, &UiGlobalTransform)>()
            .iter(world)
            .find_map(|(b, t)| matches!(b, lobby::LobbyClick::Back).then_some(t.translation))
            .unwrap();
        cursor(&mut app, window, back);
        button(&mut app, window, ButtonState::Pressed);
        button(&mut app, window, ButtonState::Released);
        app.update();
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Main);

        hover(&mut app, window, MenuButton::OpenReplay, 0.);
        button(&mut app, window, ButtonState::Pressed);
        button(&mut app, window, ButtonState::Released);
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Replay);
        app.update();
        let world = app.world_mut();
        // Browser input is omitted because it enumerates files in the real profile.
        assert_eq!(world.query::<&MenuButton>().iter(world).count(), 0);
        assert_eq!(
            world
                .query_filtered::<Entity, With<lobby::LobbyRoot>>()
                .iter(world)
                .count(),
            0
        );
    }
}
