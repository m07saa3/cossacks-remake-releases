//! Real UI layout and focus in a virtual window, without Winit, GPU or assets.
use super::*;
use crate::{hudatlas::HudAtlasRes, lobby, settings};
use bevy::{
    camera::{ComputedCameraValues, RenderTargetInfo},
    input::{mouse::MouseButtonInput, ButtonState, InputPlugin},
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

#[test]
fn ui_picking_home_navigation_at_window_and_interface_scales() {
    for (w, h, dpi) in [
        (1280, 720, 1.),
        (1920, 1080, 1.),
        (2560, 2160, 1.),
        (3840, 2160, 2.),
    ] {
        let (mut app, window) = app(w, h, dpi);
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
