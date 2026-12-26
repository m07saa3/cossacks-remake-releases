//! Real Bevy UI focus through a virtual window; no renderer, Winit or audio.
use super::*;
use crate::{loading, resbar, settings};
use bevy::{
    camera::{ComputedCameraValues, RenderTargetInfo},
    input::{mouse::MouseButtonInput, ButtonState, InputPlugin},
    window::PrimaryWindow,
};

fn picking_client(width: u32, height: u32, dpi: f32) -> (App, Entity) {
    let mut app = client_builder();
    let mut resolution = bevy::window::WindowResolution::new(width, height);
    resolution.set_scale_factor_override(Some(dpi));
    app.add_plugins((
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
    .init_resource::<loading::LoadingRes>()
    .init_resource::<crate::order_feedback::OrderBrush>()
    .add_systems(
        OnEnter(AppState::Game),
        (resbar::setup, loading::show).chain().after(pause::setup),
    )
    .add_systems(
        Update,
        color_clicks.after(buttons).run_if(in_state(AppState::Menu)),
    )
    .add_systems(
        Update,
        (
            resbar::layout,
            crate::game_modal_input_gate().before(pause::sim_pause),
            settings::buttons
                .after(settings::sync)
                .before(pause::toggle),
            loading::progress,
            loading::hide.after(loading::progress),
        )
            .run_if(in_state(AppState::Game)),
    );
    let w = app.world_mut();
    let window = w
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(w)
        .unwrap();
    w.spawn((
        Camera2d,
        // menu::enter also creates a camera, but only this headless camera
        // has the synthetic render-target dimensions and survives menu::exit.
        bevy::ui::IsDefaultUiCamera,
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

fn pointer_click<T: Component>(
    app: &mut App,
    window: Entity,
    target: impl Fn(&T) -> bool,
    mouse_button: MouseButton,
) {
    let w = app.world_mut();
    let (entity, pos) = w
        .query::<(
            Entity,
            &T,
            &ComputedNode,
            &UiGlobalTransform,
            &InheritedVisibility,
        )>()
        .iter(w)
        .find_map(|(e, tag, node, transform, vis)| {
            (target(tag) && vis.get() && node.size().min_element() > 0.)
                .then_some((e, transform.translation))
        })
        .unwrap_or_else(|| panic!("no laid-out visible {}", std::any::type_name::<T>()));
    app.world_mut()
        .get_mut::<Window>(window)
        .unwrap()
        .set_physical_cursor_position(Some(pos.as_dvec2()));
    app.update();
    if let Some(interaction) = app.world().get::<Interaction>(entity) {
        assert_eq!(
            *interaction,
            Interaction::Hovered,
            "{} at {pos:?}",
            std::any::type_name::<T>()
        );
    }
    for state in [ButtonState::Pressed, ButtonState::Released] {
        app.world_mut().write_message(MouseButtonInput {
            window,
            state,
            button: mouse_button,
        });
        app.update();
    }
    // Rebuilt dropdowns/settings need a new layout pass after the release.
    app.update();
}

fn left<T: Component>(app: &mut App, window: Entity, target: impl Fn(&T) -> bool) {
    pointer_click(app, window, target, MouseButton::Left);
}

fn select(app: &mut App, window: Entity, combo: Combo, tag: i32) {
    left(
        app,
        window,
        |b: &LobbyClick| matches!(b, LobbyClick::Open(c) if *c == combo),
    );
    assert_eq!(app.world().resource::<LobbyState>().open, Some(combo));
    left(
        app,
        window,
        |b: &LobbyClick| matches!(b, LobbyClick::Pick(c, t) if *c == combo && *t == tag),
    );
    assert_eq!(app.world().resource::<LobbyState>().open, None);
}

#[test]
fn solo_lobby_dropdown_picking() {
    for (width, height, dpi) in [(1920, 1080, 1.), (3840, 2160, 2.)] {
        let (mut app, window) = picking_client(width, height, dpi);
        left(&mut app, window, |b: &MenuButton| {
            *b == MenuButton::OpenCustom
        });
        select(&mut app, window, Combo::Ai(1), 4);
        let nation = playable_nations(app.world().resource::<LobbyState>().dlcs)[0];
        select(&mut app, window, Combo::Nation(0), i32::from(nation));
        assert_eq!(app.world().resource::<LobbyState>().slots[0].cid, nation);
        select(&mut app, window, Combo::Nation(0), i32::from(RANDOM_CID));
        select(&mut app, window, Combo::Team(0), 2);
        select(&mut app, window, Combo::Season, SEASON_WINTER);
        select(&mut app, window, Combo::Terrain, 7);
        select(&mut app, window, Combo::Relief, 1);
        select(&mut app, window, Combo::ResourceStart, 0);
        select(&mut app, window, Combo::ResourceMines, 2);
        select(&mut app, window, Combo::MapSize, 3);
        select(&mut app, window, Combo::AddSelector, 1);
        select(&mut app, window, Combo::AddValue, 2);
        let lobby = app.world().resource::<LobbyState>();
        assert_eq!(lobby.slots[1].ai_difficulty, 3);
        assert_eq!(lobby.slots[0].cid, RANDOM_CID);
        assert_eq!(lobby.slots[0].team, 2);
        assert_eq!(
            lobby.gen,
            GenSettings {
                season: SEASON_WINTER,
                terrain_type: 7,
                relief_type: 1,
                resource_start: 0,
                resource_mines: 2,
                map_size: 3
            }
        );
        assert_eq!(lobby.add.active_option, 1);
        assert_eq!(lobby.add.balloon, 2);
        let color = lobby.slots[0].color;
        left(&mut app, window, |flag: &ColorFlag| flag.0 == 0);
        assert_ne!(app.world().resource::<LobbyState>().slots[0].color, color);
        pointer_click(
            &mut app,
            window,
            |flag: &ColorFlag| flag.0 == 0,
            MouseButton::Right,
        );
        assert_eq!(app.world().resource::<LobbyState>().slots[0].color, color);
    }
}

#[test]
#[ignore = "M4: cached class data and free Solo UDP port 7777"]
fn solo_start_and_pause_picking() {
    let Some(_profile) = crate::replay_menu::cycle::isolated_profile(
        "lobby::room::tests::rematch::picking::solo_start_and_pause_picking",
    ) else {
        return;
    };
    data::SpecDb::load(Path::new("extracted/units.ron")).unwrap();
    data::BuildingDb::load(Path::new("extracted/buildings.ron")).unwrap();
    let (mut app, window) = picking_client(1920, 1080, 1.);
    left(&mut app, window, |b: &MenuButton| {
        *b == MenuButton::OpenCustom
    });
    left(&mut app, window, |b: &LobbyClick| {
        matches!(b, LobbyClick::Start)
    });

    let advance = |app: &mut App, done: &dyn Fn(&World) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done(app.world()) {
            assert!(Instant::now() < deadline, "Solo transition timeout");
            app.update();
            std::thread::sleep(Duration::from_millis(3));
        }
    };
    advance(&mut app, &|w| {
        *w.resource::<State<AppState>>().get() == AppState::Game
    });
    let w = app.world_mut();
    let (node, visible) = w
        .query_filtered::<(&ComputedNode, &InheritedVisibility), With<loading::LoadingRoot>>()
        .single(w)
        .unwrap();
    assert!(visible.get() && node.size().min_element() > 0.);
    assert_eq!(
        w.query_filtered::<Entity, With<LobbyRoot>>()
            .iter(w)
            .count(),
        0
    );
    advance(&mut app, &|w| {
        let game = w.resource::<Game>();
        game.state == net::ClientState::Live
            && game.stage == sim::MatchStage::Running
            && game.tick.unwrap_or(0) >= 5
    });
    assert_eq!(app.world().resource::<Game>().play_side(), Some(0));
    // No scene renderer: verify the loading mask remains until scene readiness,
    // then explicitly clear it through the production cleanup system.
    let w = app.world_mut();
    assert_eq!(
        w.query_filtered::<Entity, With<loading::LoadingRoot>>()
            .iter(w)
            .count(),
        1
    );
    w.run_system_cached(loading::clear).unwrap();
    app.update();
    let w = app.world_mut();
    assert_eq!(
        w.query_filtered::<Entity, With<loading::LoadingRoot>>()
            .iter(w)
            .count(),
        0
    );
    left(&mut app, window, |_: &resbar::GameMenuBtn| true);
    assert!(app.world().resource::<pause::PauseRes>().open);
    left(&mut app, window, |b: &PauseButton| {
        *b == PauseButton::Settings
    });
    assert!(app.world().resource::<settings::SettingsScreen>().open);
    left(&mut app, window, |b: &settings::SettingsClick| {
        *b == settings::SettingsClick::Tab(settings::Tab::Control)
    });
    assert_eq!(
        app.world().resource::<settings::SettingsScreen>().tab,
        settings::Tab::Control
    );
    left(&mut app, window, |b: &settings::SettingsClick| {
        *b == settings::SettingsClick::Cancel
    });
    assert!(!app.world().resource::<settings::SettingsScreen>().open);
    assert!(app.world().resource::<pause::PauseRes>().open);
    left(&mut app, window, |b: &PauseButton| {
        *b == PauseButton::Resume
    });
    assert!(!app.world().resource::<pause::PauseRes>().open);
    let tick = app.world().resource::<Game>().tick.unwrap();
    advance(&mut app, &|w| {
        w.resource::<Game>().tick.unwrap_or(0) >= tick + 5
    });
    assert_eq!(app.world().resource::<Game>().state, net::ClientState::Live);
    let mut host = app.world_mut().remove_resource::<HostGuard>().unwrap();
    host.0.stop().unwrap();
}
