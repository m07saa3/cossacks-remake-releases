//! M4, шаг 3. События виртуального окна → штатные системы → очередь до транспорта.
use crate::{
    camera::CamRig,
    fow::FowRes,
    game::{Game, NetRes},
    input::{self, FiredShortcuts, OrderModes, RectOverlay, SelRes},
    marker::MarkerRes,
    order_feedback::OrderBrush,
    pause::PauseRes,
    resbar::UiHover,
    settings::{GameOptions, SettingsStore},
    simthread::Shared,
    sound::UiSoundQueue,
    ui::{FieldId, TextField},
    unitpanel::{self, PanelRes},
};
use bevy::{
    camera::{CameraProjection, ComputedCameraValues, RenderTargetInfo},
    input::{
        keyboard::{Key, KeyboardInput, NativeKey},
        mouse::MouseButtonInput,
        ButtonState::{self, Pressed, Released},
        InputPlugin,
    },
    prelude::*,
    window::{PrimaryWindow, WindowFocused},
};
use sim::{
    building::{BuildingClass, Footprint},
    BuildingId, Command, Map, OrderRequest, UnitId,
};
use std::time::Duration;
use KeyCode::*;

mod udp_ownership;

struct Scene {
    app: App,
    window: Entity,
    overlay: Entity,
    a: UnitId,
    b: UnitId,
    buildings: [BuildingId; 2],
}

impl Scene {
    fn new() -> Self {
        let mut world = sim::World::new(1, Map::open(64, 64), sim::scenario::m1_classes())
            .with_building_classes(vec![BuildingClass::simple(
                "house",
                100,
                Footprint::rect(3, 4),
            )]);
        let [a, b] = [27, 34].map(|x| world.spawn(0, 0, Map::tile_center(x, 30)));
        world.spawn(1, 0, Map::tile_center(31, 30));
        // Свой мушкетёр в кадре, но за пределами проверяемой рамки пикинёров.
        world.spawn(0, 1, Map::tile_center(40, 30));
        let [first, second, _enemy] = [(0, 22), (0, 36), (1, 42)].map(|(owner, x)| {
            world
                .place_building_forced(owner, 0, Map::tile_center(x, 39))
                .unwrap()
        });
        let mut game = Game::new();
        game.side = Some(0);
        game.stage = sim::MatchStage::Running;
        game.units = client::logic::view_units(&world);
        game.buildings = client::logic::view_buildings(&world);
        let mut app = App::new();
        app.add_plugins(InputPlugin)
            .add_message::<WindowFocused>()
            .insert_resource(game)
            .insert_resource(NetRes {
                name: "controls".into(),
                sim: Shared::new(),
                join: None,
                world: Some(world.into()),
                mirror: default(),
            })
            .init_resource::<Time>()
            .init_resource::<SelRes>()
            .init_resource::<FiredShortcuts>()
            .init_resource::<SettingsStore>()
            .init_resource::<GameOptions>()
            .init_resource::<CamRig>()
            .init_resource::<OrderModes>()
            .init_resource::<OrderBrush>()
            .init_resource::<PanelRes>()
            .init_resource::<PauseRes>()
            .init_resource::<UiHover>()
            .init_resource::<FowRes>()
            .init_resource::<MarkerRes>()
            .init_resource::<UiSoundQueue>()
            .add_systems(PreUpdate, input::shortcuts.after(bevy::input::InputSystems))
            .add_systems(
                PreUpdate,
                input::cancel_pointer_on_blur
                    .after(bevy::input::InputSystems)
                    .before(bevy::ui::UiSystems::Focus),
            )
            .add_systems(
                Update,
                (
                    unitpanel::place,
                    unitpanel::wall_input,
                    input::select_system,
                    input::orders_system,
                    input::overlay_system,
                )
                    .chain(),
            );
        let w = app.world_mut();
        let window = w
            .spawn((
                Window {
                    resolution: (1280, 720).into(),
                    ..default()
                },
                PrimaryWindow,
            ))
            .id();
        let overlay = w
            .spawn((RectOverlay, Node::default(), Visibility::Hidden))
            .id();
        let mut projection = PerspectiveProjection::default();
        projection.update(1280., 720.);
        let camera = Camera {
            computed: ComputedCameraValues {
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(1280, 720),
                    scale_factor: 1.,
                }),
                clip_from_view: projection.get_clip_from_view(),
                ..default()
            },
            ..default()
        };
        let tf =
            Transform::from_xyz(32., 40., 32.).looking_at(Vec3::new(32., 0., 32.), Vec3::NEG_Z);
        w.spawn((Camera3d::default(), camera, GlobalTransform::from(tf)));
        app.update();
        Self {
            app,
            window,
            overlay,
            a,
            b,
            buildings: [first, second],
        }
    }

    fn with_camera() -> Self {
        let mut scene = Self::new();
        scene
            .app
            .init_resource::<crate::camera::ScrollProfile>()
            .add_systems(Update, crate::camera::rig.after(input::orders_system));
        {
            let mut game = scene.app.world_mut().resource_mut::<Game>();
            game.map_w = 256.;
            game.map_h = 256.;
        }
        scene.frame();
        scene
    }
    fn frame(&mut self) {
        self.app
            .world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        self.app.update();
    }
    fn focus(&mut self, focused: bool) {
        let world = self.app.world_mut();
        world.get_mut::<Window>(self.window).unwrap().focused = focused;
        world.write_message(WindowFocused {
            window: self.window,
            focused,
        });
    }
    fn key(&mut self, codes: &[KeyCode], state: ButtonState) {
        self.queue_keys(codes, state);
        self.frame();
    }
    fn queue_keys(&mut self, codes: &[KeyCode], state: ButtonState) {
        for &key_code in codes {
            self.app.world_mut().write_message(KeyboardInput {
                key_code,
                logical_key: Key::Unidentified(NativeKey::Unidentified),
                state,
                text: None,
                repeat: false,
                window: self.window,
            });
        }
    }
    fn tap(&mut self, codes: &[KeyCode]) {
        self.key(codes, Pressed);
        self.key(codes, Released);
    }
    fn cursor(&mut self, x: f32, z: f32) {
        let w = self.app.world_mut();
        let (cam, tf) = w.query::<(&Camera, &GlobalTransform)>().single(w).unwrap();
        let p = cam.world_to_viewport(tf, Vec3::new(x, 0., z)).unwrap();
        w.get_mut::<Window>(self.window)
            .unwrap()
            .set_cursor_position(Some(p));
        self.frame();
    }
    fn mouse(&mut self, button: MouseButton, state: ButtonState) {
        self.app.world_mut().write_message(MouseButtonInput {
            window: self.window,
            button,
            state,
        });
        self.frame();
    }
    fn click(&mut self, x: f32, z: f32) {
        self.cursor(x, z);
        self.mouse(MouseButton::Left, Pressed);
        self.mouse(MouseButton::Left, Released);
    }
    fn sel(&self) -> &SelRes {
        self.app.world().resource()
    }
    fn commands(&self) -> Vec<Command> {
        self.app
            .world()
            .resource::<NetRes>()
            .sim
            .take_test_commands()
    }
}

#[test]
fn idle_peasants_count_and_selection_follow_move_stop_and_work() {
    use crate::resbar::{self, IdleKind, IdleRes};
    use sim::{Order, World, V2};

    let (classes, buildings) = synthetic_store_classes("tursto");
    let mut world = World::new(1, Map::open(64, 64), classes).with_building_classes(buildings);
    let free = world.spawn(0, 0, Map::tile_center(10, 10));
    let worker = world.spawn(0, 0, Map::tile_center(27, 30));
    world.spawn(1, 0, Map::tile_center(50, 50));
    let store = world
        .place_foundation(0, 0, Map::tile_center(31, 30))
        .unwrap();
    let mut scene = Scene::new();
    let (button, label) = resbar::test_idle_peasant_button(scene.app.world_mut());
    scene
        .app
        .init_resource::<IdleRes>()
        .init_resource::<crate::hudatlas::HudAtlasRes>()
        .add_systems(
            Update,
            (resbar::idle_scan, resbar::update, resbar::idle_buttons)
                .chain()
                .before(input::select_system),
        );
    let mut check = |world: &World, expected: &[UnitId]| {
        show_store_world(&mut scene, world);
        scene.frame();
        scene.frame();
        let idle = scene.app.world().resource::<IdleRes>();
        assert_eq!(idle.count(IdleKind::Peasants), expected.len());
        let text = scene
            .app
            .world()
            .get::<crate::bitfont::BitText>(label)
            .unwrap();
        assert_eq!(text.text, expected.len().to_string());
        for keys in [&[ControlLeft, KeyP][..], &[Backquote], &[]] {
            scene.tap(&[ControlLeft, Backquote]);
            assert_eq!(scene.sel().current, [free, worker]);
            scene
                .app
                .world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs(1));
            if keys.is_empty() {
                *scene
                    .app
                    .world_mut()
                    .get_mut::<Interaction>(button)
                    .unwrap() = Interaction::Pressed;
                scene.frame();
                *scene
                    .app
                    .world_mut()
                    .get_mut::<Interaction>(button)
                    .unwrap() = Interaction::None;
            } else {
                scene.tap(keys);
            }
            assert_eq!(scene.sel().current, expected);
        }
        assert!(scene.commands().is_empty());
    };
    check(&world, &[free, worker]);
    let movement = Command::Move {
        units: vec![worker],
        goal: Map::tile_center(23, 30),
        attack: false,
        dir: V2::ZERO,
    };
    world.step(std::slice::from_ref(&movement));
    assert!(world.unit(worker).unwrap().walking);
    check(&world, &[free]);
    let mut waiting = world.clone();
    waiting.units[worker.index as usize].walking = false;
    check(&waiting, &[free]);
    for _ in 0..300 {
        world.step(&[]);
        if matches!(
            world.unit(worker).unwrap().order,
            Order::Move { arrived: true, .. }
        ) {
            break;
        }
    }
    let arrived = world.unit(worker).unwrap();
    assert!(matches!(arrived.order, Order::Move { arrived: true, .. }));
    assert!(!arrived.walking);
    check(&world, &[free, worker]);
    let mut queued = world.clone();
    queued.units[worker.index as usize]
        .queue
        .push(arrived.order);
    check(&queued, &[free]);
    let mut turning = world.clone();
    turning.units[worker.index as usize].facing = V2::ZERO - arrived.facing;
    check(&turning, &[free]);
    let mut attacking = world.clone();
    if let Order::Move { attack, .. } = &mut attacking.units[worker.index as usize].order {
        *attack = true;
    }
    check(&attacking, &[free]);
    attacking.step(&[]);
    check(&attacking, &[free, worker]);

    world.step(&[Command::Move {
        units: vec![worker],
        goal: Map::tile_center(30, 30),
        attack: false,
        dir: V2::ZERO,
    }]);
    assert!(world.unit(worker).unwrap().walking);
    world.step(&[Command::Stop {
        units: vec![worker],
    }]);
    assert_eq!(world.unit(worker).unwrap().order, Order::Idle);
    check(&world, &[free, worker]);
    world.step(&[Command::Build {
        units: vec![worker],
        target: store,
    }]);
    assert!(matches!(
        world.unit(worker).unwrap().order,
        Order::Build { .. }
    ));
    check(&world, &[free]);
    for _ in 0..300 {
        world.step(&[]);
        if matches!(
            world.unit(worker).unwrap().order,
            Order::Build { working: true, .. }
        ) {
            break;
        }
    }
    assert!(matches!(
        world.unit(worker).unwrap().order,
        Order::Build { working: true, .. }
    ));
    check(&world, &[free]);
}

#[test]
fn same_type_hotkeys_distinguish_viewport_and_map_for_units_and_buildings() {
    let mut s = Scene::new();
    {
        let mut game = s.app.world_mut().resource_mut::<Game>();
        game.units[s.b.index as usize].y = 61.;
        let far = &mut game.buildings[s.buildings[1].index as usize];
        far.min_y = 60.;
        far.max_y = 62.;
        far.y = 61.;
    }
    s.click(27.5, 30.5);
    s.tap(&[KeyZ]);
    assert_eq!(s.sel().current, [s.a]);
    s.key(&[ControlLeft, KeyZ], Pressed);
    assert_eq!(s.sel().current, [s.a, s.b]);
    s.key(&[ControlLeft], Released);
    s.key(&[KeyZ], Released);
    assert_eq!(s.sel().current, [s.a, s.b]);
    assert!(s.sel().buildings.is_empty());

    s.click(22.5, 39.5);
    s.tap(&[KeyZ]);
    assert_eq!(s.sel().buildings, [s.buildings[0]]);
    s.tap(&[ControlRight, KeyZ]);
    assert_eq!(s.sel().buildings, s.buildings);
    assert!(s.sel().current.is_empty());
    s.tap(&[ShiftLeft, KeyZ]);
    assert_eq!(s.sel().buildings, s.buildings);
    s.tap(&[KeyZ]);
    assert_eq!(s.sel().buildings, [s.buildings[0]]);
    s.key(&[ControlLeft, ShiftLeft, KeyZ], Pressed);
    s.key(&[ControlLeft], Released);
    s.key(&[ShiftLeft], Released);
    s.key(&[KeyZ], Released);
    assert_eq!(s.sel().buildings, s.buildings);
    assert!(s.commands().is_empty());
}

#[test]
fn delete_obeys_modal_modifiers_and_typing() {
    let mut s = Scene::new();
    s.click(27.5, 30.5);
    assert_eq!(s.sel().current, [s.a]);
    s.app.world_mut().resource_mut::<UiHover>().modal = true;
    s.key(&[Delete], Pressed);
    s.app.world_mut().resource_mut::<UiHover>().modal = false;
    s.frame();
    s.key(&[Delete], Released);
    for chord in [
        [ShiftLeft, Delete],
        [AltRight, Delete],
        [ControlRight, Delete],
    ] {
        s.tap(&chord);
    }
    let chat = s
        .app
        .world_mut()
        .spawn(TextField {
            id: FieldId::Chat,
            value: String::new(),
            focused: true,
            max_len: 100,
            numeric: false,
        })
        .id();
    s.tap(&[Delete]);
    s.tap(&[ControlLeft, KeyB]);
    s.app.world_mut().despawn(chat);
    assert_eq!(s.sel().current, [s.a]);
    assert!(s.commands().is_empty());
    s.tap(&[Delete]);
    assert!(
        matches!(s.commands().as_slice(),[Command::Demolish{owner:0,units,buildings}] if units==&[s.a] && buildings.is_empty())
    );
}

/// Real match input gates, using the same ordering relative to orders as main.
/// No transport runs: Scene::commands drains precisely the outgoing queue.
fn delete_scene() -> Scene {
    let mut s = Scene::new();
    s.app
        .init_resource::<crate::settings::SettingsScreen>()
        .init_resource::<crate::pause::trade::Dialog>()
        .init_resource::<crate::stats_flow::StatsFlow>()
        .init_resource::<crate::hud::BannerRes>()
        .init_resource::<crate::minimap::MinimapRes>()
        .add_systems(
            Update,
            (
                crate::game_input_gate(),
                crate::pause::toggle
                    .run_if(crate::settings::is_closed)
                    .after(crate::settings::keys),
                crate::game_modal_input_gate(),
                input::prune_selection,
            )
                .chain()
                .before(unitpanel::place),
        )
        .add_systems(Update, crate::settings::keys);
    s
}

#[test]
fn hud_menu_click_captures_delete_on_open_and_close() {
    let mut s = delete_scene();
    s.click(27.5, 30.5);
    let button = s
        .app
        .world_mut()
        .spawn((crate::resbar::GameMenuBtn, Interaction::None))
        .id();
    s.frame();
    *s.app.world_mut().get_mut::<Interaction>(button).unwrap() = Interaction::Pressed;
    s.queue_keys(&[Delete], Pressed);
    s.mouse(MouseButton::Left, Pressed);
    assert!(s.app.world().resource::<PauseRes>().open);
    assert!(s.commands().is_empty(), "opening leaked Delete");
    s.key(&[Delete], Released);
    s.queue_keys(&[F10], Pressed);
    s.frame();
    s.queue_keys(&[F10], Released);
    s.key(&[Delete], Pressed);
    assert!(!s.app.world().resource::<PauseRes>().open);
    assert!(s.commands().is_empty(), "closing leaked Delete");
    assert!(s.app.world().resource::<UiHover>().modal_mouse);
    s.key(&[Delete], Released);
    *s.app.world_mut().get_mut::<Interaction>(button).unwrap() = Interaction::None;
    s.mouse(MouseButton::Left, Released);
    s.frame();
    assert!(!s.app.world().resource::<UiHover>().modal_mouse);
    s.key(&[Delete], Pressed);
    assert!(
        matches!(s.commands().as_slice(), [Command::Demolish { units, .. }] if units == &[s.a])
    );
}

#[test]
fn hud_menu_picking_captures_delete_on_open_and_close() {
    let mut s = delete_scene();
    s.click(27.5, 30.5);
    assert_eq!(s.sel().current, [s.a]);
    assert!(s.commands().is_empty());
    s.app
        .add_plugins((
            TransformPlugin,
            WindowPlugin {
                primary_window: None,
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
        .init_resource::<Time<bevy::time::Real>>()
        .init_resource::<Assets<TextureAtlasLayout>>()
        .init_resource::<crate::hudatlas::HudAtlasRes>()
        .insert_resource(crate::ui::UiFont(default()))
        .insert_resource(crate::ui::UiSerif(None))
        .add_systems(Update, crate::resbar::layout);
    let w = s.app.world_mut();
    w.spawn((
        Camera2d,
        bevy::ui::IsDefaultUiCamera,
        Camera {
            computed: ComputedCameraValues {
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(1280, 720),
                    scale_factor: 1.,
                }),
                ..default()
            },
            ..default()
        },
    ));
    w.run_system_cached(crate::resbar::setup).unwrap();
    w.run_system_cached(crate::pause::setup).unwrap();
    s.frame();
    s.frame();
    let w = s.app.world_mut();
    let (button, node, tf, visible) = w
        .query_filtered::<(
            Entity,
            &ComputedNode,
            &UiGlobalTransform,
            &InheritedVisibility,
        ), With<crate::resbar::GameMenuBtn>>()
        .single(w)
        .unwrap();
    assert!(visible.get() && node.size().min_element() > 0.);
    let pos = tf.translation;
    w.get_mut::<Window>(s.window)
        .unwrap()
        .set_physical_cursor_position(Some(pos.as_dvec2()));
    s.frame();
    assert_eq!(
        s.app.world().get::<Interaction>(button),
        Some(&Interaction::Hovered)
    );

    // Physical mouse hit and keyboard edge enter the same UI/input frame.
    s.queue_keys(&[Delete], Pressed);
    s.mouse(MouseButton::Left, Pressed);
    assert_eq!(
        s.app.world().get::<Interaction>(button),
        Some(&Interaction::Pressed)
    );
    assert!(s.app.world().resource::<PauseRes>().open);
    assert!(s.commands().is_empty(), "opening leaked Delete");
    s.key(&[Delete], Released);
    s.key(&[F10], Pressed);
    s.queue_keys(&[F10], Released);
    s.key(&[Delete], Pressed);
    assert!(!s.app.world().resource::<PauseRes>().open);
    assert!(s.commands().is_empty(), "closing leaked Delete");
    assert!(s.app.world().resource::<UiHover>().modal_mouse);
    s.key(&[Delete], Released);
    s.mouse(MouseButton::Left, Released);
    s.frame();
    assert!(!s.app.world().resource::<UiHover>().modal_mouse);
    assert_eq!(s.sel().current, [s.a]);
    s.key(&[Delete], Pressed);
    assert!(
        matches!(s.commands().as_slice(), [Command::Demolish { owner: 0, units, buildings }] if units == &[s.a] && buildings.is_empty())
    );
}

#[test]
fn delete_dispatch_frame_and_modifier_edges() {
    let mut s = delete_scene();
    s.click(27.5, 30.5);
    s.key(&[ShiftLeft], Pressed);
    s.click(34.5, 30.5);
    s.key(&[ShiftLeft], Released);
    assert_eq!(s.sel().current, [s.a, s.b]);

    for modifier in [ControlLeft, ShiftRight, AltLeft] {
        s.key(&[modifier], Pressed);
        assert!(s.commands().is_empty());
        s.key(&[Delete], Pressed);
        assert!(s.commands().is_empty());
        s.frame();
        assert!(s.commands().is_empty());
        s.key(&[Delete], Released);
        assert!(s.commands().is_empty());
        s.key(&[modifier], Released);
        assert!(s.commands().is_empty());
    }

    // spiDown uses the rising edge of the complete chord, not of the base key.
    // Releasing a forbidden modifier while Del is held completes plain Del.
    s.key(&[ControlRight, Delete], Pressed);
    assert!(s.commands().is_empty());
    s.key(&[ControlRight], Released);
    assert!(matches!(s.commands().as_slice(),
        [Command::Demolish { owner: 0, units, buildings }]
        if units == &[s.a, s.b] && buildings.is_empty()));
    s.frame();
    assert!(s.commands().is_empty());
    s.key(&[ShiftLeft], Pressed);
    assert!(s.commands().is_empty());
    s.key(&[Delete], Released);
    assert!(s.commands().is_empty());
    s.key(&[ShiftLeft], Released);
    assert!(s.commands().is_empty());

    s.click(22.5, 39.5);
    s.tap(&[ControlLeft, KeyB]);
    assert_eq!(s.sel().buildings, s.buildings);
    assert!(s.sel().current.is_empty());
    assert!(s.commands().is_empty());
    s.key(&[Delete], Pressed);
    assert!(matches!(s.commands().as_slice(),
        [Command::Demolish { owner: 0, units, buildings }]
        if units.is_empty() && buildings == &s.buildings));
    for _ in 0..3 {
        s.frame();
        assert!(s.commands().is_empty());
    }
    s.key(&[Delete], Released);
    assert!(s.commands().is_empty());
}

#[test]
fn delete_dispatch_match_menu_and_overlapping_settings() {
    let mut s = delete_scene();
    s.click(27.5, 30.5);
    // F10 opens on release; Del on that very frame must already be blocked.
    s.key(&[F10], Pressed);
    s.queue_keys(&[F10], Released);
    s.key(&[Delete], Pressed);
    assert!(s.app.world().resource::<PauseRes>().open);
    assert!(s.commands().is_empty());
    s.key(&[Delete], Released);
    assert!(s.commands().is_empty());

    s.app
        .world_mut()
        .resource_mut::<crate::settings::SettingsScreen>()
        .open = true;
    s.key(&[Delete], Pressed);
    assert!(s.commands().is_empty());
    s.key(&[Escape], Pressed);
    assert!(
        !s.app
            .world()
            .resource::<crate::settings::SettingsScreen>()
            .open
    );
    assert!(s.app.world().resource::<PauseRes>().open);
    assert!(s.commands().is_empty());
    s.key(&[Escape], Released);
    assert!(s.app.world().resource::<PauseRes>().open);
    assert!(s.commands().is_empty());

    // Del held across both closing transitions must not leak into the world.
    s.key(&[F10], Pressed);
    assert!(s.commands().is_empty());
    s.key(&[F10], Released);
    assert!(!s.app.world().resource::<PauseRes>().open);
    assert!(s.commands().is_empty());
    s.frame();
    assert!(s.commands().is_empty());
    s.key(&[Delete], Released);
    assert!(s.commands().is_empty());
    // Fresh plain Del is dispatched on press, once, with the exact selection.
    assert_eq!(s.sel().current, [s.a]);
    s.key(&[Delete], Pressed);
    assert!(matches!(s.commands().as_slice(),
        [Command::Demolish { owner: 0, units, buildings }]
        if units == &[s.a] && buildings.is_empty()));
    s.key(&[Delete], Released);
    assert!(s.commands().is_empty());
}

#[derive(Resource, Default)]
struct ModalKeys([bool; 2]);

fn collect_modal_keys(
    mut clicks: crate::modal::Clicks,
    keys: Res<ButtonInput<KeyCode>>,
    mut observed: ResMut<ModalKeys>,
) {
    observed.0 = clicks.released_keys(&keys);
}

#[test]
fn chat_keys_are_consumed_until_release_and_rebinding_resumes() {
    let mut s = Scene::new();
    s.app
        .init_resource::<crate::lobby::LobbyState>()
        .init_resource::<ModalKeys>()
        .add_systems(
            Update,
            (
                crate::ui::field_click,
                crate::lobby::room_chat,
                collect_modal_keys,
            )
                .chain()
                .before(input::select_system),
        );
    s.click(27.5, 30.5);
    client::logic::hotkeys::apply_assign(
        &mut s.app.world_mut().resource_mut::<SettingsStore>().hotkeys,
        "unit|stop",
        false,
        "Q".into(),
    );
    s.tap(&[ControlLeft, KeyS]);
    assert!(!s
        .commands()
        .iter()
        .any(|c| matches!(c, Command::Stop { .. })));
    s.tap(&[KeyQ]);
    assert!(matches!(s.commands().as_slice(), [Command::Stop { units }] if units == &[s.a]));

    for (close, logical) in [
        (Enter, Key::Enter),
        (NumpadEnter, Key::Enter),
        (Escape, Key::Escape),
        (Tab, Key::Tab),
    ] {
        let chat = s
            .app
            .world_mut()
            .spawn((
                TextField {
                    id: FieldId::Chat,
                    value: String::new(),
                    focused: false,
                    max_len: 100,
                    numeric: false,
                },
                Interaction::Pressed,
            ))
            .id();
        // Нажатие буквы и получение фокуса в одном кадре.
        s.app.world_mut().write_message(KeyboardInput {
            key_code: KeyQ,
            logical_key: Key::Character("q".into()),
            state: Pressed,
            text: Some("q".into()),
            repeat: false,
            window: s.window,
        });
        s.frame();
        assert_eq!(s.app.world().get::<TextField>(chat).unwrap().value, "q");
        assert!(s.commands().is_empty());

        let modifiers = [ControlLeft, ShiftRight, AltLeft];
        s.key(&modifiers, Pressed);
        s.app.world_mut().write_message(KeyboardInput {
            key_code: close,
            logical_key: logical,
            state: Pressed,
            text: None,
            repeat: false,
            window: s.window,
        });
        s.frame();
        assert!(!s.app.world().get::<TextField>(chat).unwrap().focused);
        s.frame(); // буква и клавиша закрытия всё ещё удерживаются
        assert!(s.commands().is_empty());

        // Новая физическая клавиша Enter работает при удержании другой
        // Enter из чата и всех чатовых модификаторов.
        let other_enter = if close == Enter { NumpadEnter } else { Enter };
        s.tap(&[other_enter]);
        assert_eq!(s.app.world().resource::<ModalKeys>().0, [true, false]);

        // Bevy сохраняет уровень pressed и оба фронта в одном кадре.
        // Отпущенная и вновь нажатая Q уже является игровым шорткатом.
        s.queue_keys(&[KeyQ], Released);
        s.queue_keys(&[KeyQ], Pressed);
        s.frame();
        let keys = s.app.world().resource::<ButtonInput<KeyCode>>();
        assert!(keys.pressed(KeyQ) && keys.just_released(KeyQ) && keys.just_pressed(KeyQ));
        assert!(matches!(s.commands().as_slice(), [Command::Stop { units }] if units == &[s.a]));
        s.key(&[close], Released);
        assert_eq!(s.app.world().resource::<ModalKeys>().0, [false; 2]);
        s.key(&[KeyQ], Released);
        assert!(s.commands().is_empty());
        s.key(&modifiers, Released);

        s.tap(&[KeyQ]);
        assert!(matches!(s.commands().as_slice(), [Command::Stop { units }] if units == &[s.a]));
        s.app.world_mut().despawn(chat);
    }
    s.tap(&[Enter]);
    assert_eq!(s.app.world().resource::<ModalKeys>().0, [true, false]);
    s.tap(&[Escape]);
    assert_eq!(s.app.world().resource::<ModalKeys>().0, [false, true]);
}

#[test]
fn ordinary_text_field_preserves_modal_release_and_blocks_new_press() {
    let mut s = Scene::new();
    s.app
        .init_resource::<ModalKeys>()
        .add_systems(Update, collect_modal_keys);
    s.key(&[Enter], Pressed);
    let field = s
        .app
        .world_mut()
        .spawn(TextField {
            id: FieldId::Name,
            value: String::new(),
            focused: true,
            max_len: 100,
            numeric: false,
        })
        .id();
    s.key(&[Enter], Released);
    assert_eq!(s.app.world().resource::<ModalKeys>().0, [true, false]);
    s.tap(&[Escape]);
    assert_eq!(s.app.world().resource::<ModalKeys>().0, [false; 2]);
    s.app.world_mut().despawn(field);
    s.tap(&[Escape]);
    assert_eq!(s.app.world().resource::<ModalKeys>().0, [false, true]);
}

#[test]
fn append_group_twice_preserves_selection_and_recall_has_no_duplicates() {
    let mut s = Scene::new();
    s.click(27.5, 30.5);
    s.tap(&[ControlLeft, Digit1]);
    s.app
        .world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs(1));
    s.click(34.5, 30.5);
    for _ in 0..2 {
        s.tap(&[ShiftRight, Digit1]);
        assert_eq!(s.sel().current, [s.b]);
    }
    s.click(30., 23.);
    assert!(s.sel().current.is_empty());
    s.tap(&[Digit1]);
    assert_eq!(s.sel().current, [s.a, s.b]);
    assert!(s.commands().is_empty());
}

#[test]
fn group_exact_independent_ids_and_double_recall() {
    let mut s = Scene::new();
    s.click(27.5, 30.5);
    assert_eq!(s.sel().current, [s.a]);
    s.tap(&[ControlLeft, Digit1]);
    s.app
        .world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs(1));
    s.click(34.5, 30.5);
    assert_eq!(s.sel().current, [s.b]);
    s.tap(&[ControlRight, Digit2]);
    s.tap(&[Digit9]);
    assert!(s.sel().current.is_empty());
    s.tap(&[Digit1]);
    assert_eq!(s.sel().current, [s.a]);
    s.tap(&[Digit2]);
    assert_eq!(s.sel().current, [s.b]);
    assert_eq!(s.app.world().resource::<CamRig>().focus, Vec2::ZERO);
    s.tap(&[Digit2]);
    assert_eq!(s.sel().current, [s.b]);
    assert_eq!(
        s.app.world().resource::<CamRig>().focus,
        Vec2::new(34.5, 30.5)
    );

    // Через секунду повторный вызов снова только выделяет.
    let w = s.app.world_mut();
    w.resource_mut::<Time>().advance_by(Duration::from_secs(1));
    w.resource_mut::<CamRig>().focus = Vec2::ONE;
    s.tap(&[Digit2]);
    assert_eq!(s.sel().current, [s.b]);
    assert_eq!(s.app.world().resource::<CamRig>().focus, Vec2::ONE);
    s.tap(&[Digit2]);
    assert_eq!(
        s.app.world().resource::<CamRig>().focus,
        Vec2::new(34.5, 30.5)
    );

    s.tap(&[ShiftRight, Digit1]);
    assert_eq!(s.sel().current, [s.b]);
    s.tap(&[Digit1]);
    assert_eq!(s.sel().current, [s.a, s.b]);
    s.tap(&[Digit1]);
    assert_eq!(
        s.app.world().resource::<CamRig>().focus,
        Vec2::new(31., 30.5)
    );
    s.tap(&[Digit2]);
    assert_eq!(s.sel().current, [s.b]);
    assert!(s.sel().buildings.is_empty());
    assert!(s.commands().is_empty());
}

#[test]
fn group_exact_building_selection_centers_rebinds_and_recalls() {
    let mut s = Scene::new();
    s.tap(&[ControlLeft, KeyB]);
    let ids = s.sel().buildings.clone();
    assert_eq!(ids, s.buildings);
    // Маски 3×4 полуклетки: геометрический центр смещён на -0.25 по Z
    // от якорей (22.75,39.75) и (36.75,39.75).
    let center = Vec2::new(29.75, 39.5);
    let anchor_center = Vec2::new(29.75, 39.75);
    s.tap(&[Space]);
    assert_eq!(s.app.world().resource::<CamRig>().focus, center);
    s.tap(&[ControlRight, Digit2]);
    s.click(27.5, 30.5);
    assert_eq!(s.sel().current, [s.a]);
    assert!(s.sel().buildings.is_empty());
    s.tap(&[Digit2]);
    assert_eq!(s.sel().buildings, ids);
    assert!(s.sel().current.is_empty());
    assert_eq!(s.app.world().resource::<CamRig>().focus, center);
    s.tap(&[Digit2]);
    assert_eq!(s.sel().buildings, ids);
    assert_eq!(s.app.world().resource::<CamRig>().focus, anchor_center);
    s.tap(&[Space]);
    assert_eq!(s.app.world().resource::<CamRig>().focus, center);
    s.click(30., 23.);
    client::logic::hotkeys::apply_assign(
        &mut s.app.world_mut().resource_mut::<SettingsStore>().hotkeys,
        "select|allbuildings",
        false,
        "Ctrl+Shift+Alt+B".into(),
    );
    s.tap(&[ControlLeft, KeyB]);
    assert!(s.sel().buildings.is_empty());
    s.tap(&[ControlLeft, AltLeft, ShiftLeft, KeyB]);
    assert_eq!(s.sel().buildings, ids);
    assert!(s.commands().is_empty());
}

#[test]
fn drag_shows_rectangle_and_double_click_selects_own_class() {
    let mut s = Scene::new();
    s.cursor(24., 27.);
    s.mouse(MouseButton::Left, Pressed);
    s.frame();
    s.cursor(29., 33.);
    assert_eq!(s.sel().current, [s.a]);
    s.cursor(37., 33.);
    assert_eq!(
        s.app.world().get::<Visibility>(s.overlay),
        Some(&Visibility::Visible)
    );
    assert_eq!(s.sel().current, [s.a, s.b]);
    // Сужение уже открытой рамки также пересчитывает выделение до отпускания.
    s.cursor(29., 33.);
    assert_eq!(s.sel().current, [s.a]);
    s.cursor(37., 33.);
    assert_eq!(s.sel().current, [s.a, s.b]);
    s.mouse(MouseButton::Left, Released);
    assert_eq!(
        s.app.world().get::<Visibility>(s.overlay),
        Some(&Visibility::Hidden)
    );
    assert_eq!(s.sel().current, [s.a, s.b]);
    assert!(s.sel().sound_request);
    s.app
        .world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs(1));
    s.click(27.5, 30.5);
    assert_eq!(s.sel().current, [s.a]);
    s.mouse(MouseButton::Left, Pressed);
    assert_eq!(s.sel().current, [s.a, s.b]);
    s.mouse(MouseButton::Left, Released);
    assert_eq!(s.sel().current, [s.a, s.b]);
    assert!(!s.sel().sound_request);
    assert!(s.commands().is_empty());
}

#[test]
fn shift_drag_preserves_previously_selected_units() {
    let mut s = Scene::new();
    s.click(27.5, 30.5);
    s.app
        .world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs(1));
    s.key(&[ShiftRight], Pressed);
    s.cursor(33., 28.);
    s.mouse(MouseButton::Left, Pressed);
    assert_eq!(s.sel().current, [s.a]);
    s.frame();
    s.cursor(36., 33.);
    assert_eq!(s.sel().current, [s.a, s.b]);
    s.mouse(MouseButton::Left, Released);
    s.key(&[ShiftRight], Released);
    assert_eq!(s.sel().current, [s.a, s.b]);
    assert!(s.commands().is_empty());
}

#[test]
#[ignore = "N-P12: release, --test-threads=1 --nocapture"]
fn np12_frame_cost() {
    use crate::minimap::{alarm_watch, AlarmWatch, MinimapRes};
    use client::logic::{pick, select};
    use std::hint::black_box;

    let mut world = sim::World::new(1, Map::open(256, 256), sim::scenario::m1_classes());
    let ids: Vec<_> = (0..20_000)
        .map(|i| {
            let pos = if i == 10_000 || i == 10_001 {
                Map::tile_center(27, 30)
            } else {
                Map::tile_center(i % 200 + 20, i / 200 + 80)
            };
            world.spawn(u8::from(i > 10_000), 0, pos)
        })
        .collect();
    world.ensure_counts_for_test();
    let units = client::logic::view_units(&world);
    let ray = pick::Ray {
        eye: (32., 40., 32.),
        ground: (27.5, 0., 30.5),
    };
    assert_eq!(select::click_pick_own(&units, 0, ray), Some(ids[10_000]));
    super::np12_time("pick", || {
        black_box(select::click_pick_own(&units, 0, black_box(ray)));
    });
    let view = world.view_clone();
    assert_eq!(view.alive_count(), 20_000);
    super::np12_time("count loop", || {
        black_box(black_box(&view).units.iter().filter(|u| u.alive).count());
    });
    super::np12_time("alive_count", || {
        black_box(black_box(&view).alive_count());
    });
    for n in [0, 1, 1000, 1001, 10_000] {
        let mut s = Scene::new();
        let w = s.app.world_mut();
        w.resource_mut::<Game>().units.clone_from(&units);
        w.resource_mut::<NetRes>().world = Some(world.view_clone().into());
        w.resource_mut::<SelRes>().current = ids[..n].to_vec();
        s.key(&[ShiftLeft], Pressed);
        s.cursor(24., 27.);
        s.mouse(MouseButton::Left, Pressed);
        s.frame();
        s.cursor(29., 33.);
        let mut expected = ids[..n].to_vec();
        expected.push(ids[10_000]);
        assert_eq!(s.sel().current, expected);
        super::np12_time(&format!("Shift + frame {n}"), || s.frame());
        s.mouse(MouseButton::Left, Released);
        assert_eq!(s.sel().current, expected);
        assert!(s.commands().is_empty());
    }

    let mut game = Game::new();
    game.side = Some(0);
    game.stage = sim::MatchStage::Running;
    game.units = units;
    let mut app = App::new();
    app.insert_resource(game)
        .init_resource::<Time>()
        .init_resource::<AlarmWatch>()
        .init_resource::<MinimapRes>()
        .init_resource::<UiSoundQueue>()
        .add_systems(Update, alarm_watch);
    app.update();
    super::np12_time("alarm repeated view", || app.update());
}

#[test]
fn keyboard_focus_loss_does_not_trigger_release_shortcuts() {
    use bevy::input::keyboard::KeyboardFocusLost;
    use client::logic::hotkeys::{Action, MenuItem};
    for (key, action) in [
        (KeyX, Action::MainMenu(MenuItem::Exit)),
        (Escape, Action::Escape),
        (F10, Action::F10),
        (Space, Action::ReleaseSpace),
    ] {
        let mut s = Scene::new();
        let fired = |s: &Scene| {
            s.app
                .world()
                .resource::<FiredShortcuts>()
                .iter()
                .any(|a| a == action)
        };
        s.key(&[key], Pressed);
        assert!(!fired(&s));
        s.focus(false);
        s.app.world_mut().write_message(KeyboardFocusLost);
        s.frame();
        assert!(!fired(&s), "focus loss fired {action:?}");
        s.focus(true);
        s.key(&[key], Released);
        assert!(!fired(&s), "late release fired {action:?}");
        s.key(&[key], Pressed);
        s.key(&[key], Released);
        assert!(fired(&s), "new key press did not fire {action:?}");
    }
}

#[test]
fn focus_loss_releases_ui_without_clicking_or_clearing_selection() {
    let mut s = Scene::new();
    s.click(27.5, 30.5);
    let button = s.app.world_mut().spawn((Button, Interaction::Pressed)).id();
    s.app
        .world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    s.focus(false);
    s.frame();
    let w = s.app.world();
    assert_ne!(w.get::<Interaction>(button), Some(&Interaction::Pressed));
    assert!(!w
        .resource::<ButtonInput<MouseButton>>()
        .just_released(MouseButton::Left));
    assert_eq!(s.sel().current, [s.a]);
    s.focus(true);
    s.click(27.5, 30.5);
    assert_eq!(s.sel().current, [s.a], "клик после возврата не двойной");
    assert!(s.commands().is_empty());
}

#[test]
fn other_window_focus_loss_does_not_cancel_primary_order() {
    let mut s = Scene::new();
    s.click(27.5, 30.5);
    s.cursor(32., 27.);
    s.mouse(MouseButton::Right, Pressed);
    s.app.world_mut().write_message(WindowFocused {
        window: Entity::PLACEHOLDER,
        focused: false,
    });
    s.mouse(MouseButton::Right, Released);
    assert_eq!(s.commands().len(), 1);
}

#[test]
fn focus_loss_discards_order_even_if_focus_returns_in_the_same_frame() {
    let mut s = Scene::new();
    s.click(27.5, 30.5);
    s.cursor(32., 27.);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.app.world().resource::<OrderBrush>().is_active());
    s.focus(false);
    s.focus(true);
    s.mouse(MouseButton::Right, Released);
    assert!(s.commands().is_empty());
    assert!(!s.app.world().resource::<OrderBrush>().is_active());
    assert_eq!(s.sel().current, [s.a]);
    s.mouse(MouseButton::Right, Pressed);
    s.mouse(MouseButton::Right, Released);
    assert_eq!(s.commands().len(), 1);
}

#[test]
fn pointer_occlusion_visible_part_allows_selection_drag_and_orders() {
    use crate::pointer::PointerAvailability;

    let mut s = Scene::new();
    s.app
        .insert_resource(PointerAvailability::fake_visibility(true, false));
    s.click(27.5, 30.5);
    assert_eq!(s.sel().current, [s.a]);

    s.cursor(24., 27.);
    s.mouse(MouseButton::Left, Pressed);
    s.frame();
    s.cursor(37., 33.);
    assert_eq!(s.sel().current, [s.a, s.b]);
    assert!(s.sel().drag.is_some());
    s.mouse(MouseButton::Left, Released);
    assert!(s.sel().drag.is_none());

    s.cursor(32., 27.);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.app.world().resource::<OrderBrush>().is_active());
    s.app
        .insert_resource(PointerAvailability::fake_visibility(false, false));
    s.frame();
    s.mouse(MouseButton::Right, Released);
    assert!(s.commands().is_empty());
    assert!(!s.app.world().resource::<OrderBrush>().is_active());
    assert!(s
        .app
        .world()
        .get::<Window>(s.window)
        .unwrap()
        .cursor_position()
        .is_none());

    s.app
        .insert_resource(PointerAvailability::fake_visibility(true, false));
    s.cursor(32., 27.);
    s.mouse(MouseButton::Right, Pressed);
    s.focus(false);
    s.mouse(MouseButton::Right, Released);
    assert!(s.commands().is_empty());
    s.focus(true);
    s.app.insert_resource(PointerAvailability::fake(true));
    s.cursor(32., 27.);
    s.mouse(MouseButton::Right, Pressed);
    s.mouse(MouseButton::Right, Released);
    assert!(!s.commands().is_empty());
}

#[test]
fn top_edge_scrolls_over_resources_and_free_zoom_tracks_video_settings() {
    use crate::camera;
    let mut s = Scene::with_camera();
    let w = s.app.world_mut();
    w.insert_resource(crate::pointer::PointerAvailability::fake(true));
    w.resource_mut::<UiHover>().over = true;
    w.resource_mut::<CamRig>().focus = Vec2::splat(128.);
    w.get_mut::<Window>(s.window)
        .unwrap()
        .set_cursor_position(Some(Vec2::new(640., 1.)));
    s.frame();
    let focus = s.app.world().resource::<CamRig>().focus;
    assert!(focus.y < 128.);
    s.app.world_mut().resource_mut::<UiHover>().modal = true;
    s.frame();
    assert_eq!(s.app.world().resource::<CamRig>().focus, focus);

    let w = s.app.world_mut();
    w.insert_resource(UiHover::default());
    w.get_mut::<Window>(s.window)
        .unwrap()
        .set_cursor_position(Some(Vec2::new(640., 360.)));
    w.resource_mut::<SettingsStore>().video.free_zoom = true;
    w.resource_mut::<CamRig>().height = camera::ZOOM_MAX_HEIGHT;
    w.write_message(bevy::input::mouse::MouseWheel {
        window: s.window,
        unit: bevy::input::mouse::MouseScrollUnit::Line,
        phase: bevy::input::touch::TouchPhase::Moved,
        x: 0.,
        y: -50.,
    });
    s.frame();
    assert_eq!(s.app.world().resource::<CamRig>().height, 140.);
    s.app
        .world_mut()
        .resource_mut::<SettingsStore>()
        .video
        .free_zoom = false;
    s.frame();
    assert_eq!(
        s.app.world().resource::<CamRig>().height,
        camera::ZOOM_MAX_HEIGHT
    );
}

#[test]
fn pointer_occlusion_visible_part_blocks_edge_but_allows_wheel() {
    use crate::pointer::PointerAvailability;
    use bevy::input::mouse::{MouseScrollUnit, MouseWheel};

    let mut s = Scene::with_camera();
    let center = Vec2::splat(128.);
    {
        let mut rig = s.app.world_mut().resource_mut::<CamRig>();
        rig.focus = center;
        rig.height = 40.;
    }
    s.app
        .insert_resource(PointerAvailability::fake_visibility(true, false));
    s.app
        .world_mut()
        .get_mut::<Window>(s.window)
        .unwrap()
        .set_cursor_position(Some(Vec2::new(1279., 360.)));
    s.frame();
    assert_eq!(s.app.world().resource::<CamRig>().focus, center);

    s.app
        .world_mut()
        .get_mut::<Window>(s.window)
        .unwrap()
        .set_cursor_position(Some(Vec2::new(640., 360.)));
    s.app.world_mut().write_message(MouseWheel {
        window: s.window,
        unit: MouseScrollUnit::Line,
        phase: bevy::input::touch::TouchPhase::Moved,
        x: 0.,
        y: 1.,
    });
    s.frame();
    assert_ne!(s.app.world().resource::<CamRig>().height, 40.);

    s.app.insert_resource(PointerAvailability::fake(true));
    s.app
        .world_mut()
        .get_mut::<Window>(s.window)
        .unwrap()
        .set_cursor_position(Some(Vec2::new(1279., 360.)));
    s.frame();
    assert!(s.app.world().resource::<CamRig>().focus.x > center.x);
}

#[test]
fn edge_scroll_borderless_uses_live_width_and_keeps_clip_strict() {
    use crate::{pointer::PointerAvailability, settings};
    use bevy::window::{CursorGrabMode, CursorOptions};

    let mut s = Scene::with_camera();
    let center = Vec2::splat(128.);
    let w = s.app.world_mut();
    w.resource_mut::<SettingsStore>().video.resolution = Some((2560, 1440));
    let mode = w
        .resource::<SettingsStore>()
        .video
        .display_mode
        .window_mode();
    let mut window = w.get_mut::<Window>(s.window).unwrap();
    window.mode = mode;
    window.resolution.set_physical_resolution(5120, 1440);
    window.resolution.set_scale_factor_override(Some(1.5));
    window.set_physical_cursor_position(Some(Vec2::new(2559., 720.).as_dvec2()));
    w.resource_mut::<CamRig>().focus = center;
    w.insert_resource(PointerAvailability::fake_visibility(true, false));
    s.app
        .init_resource::<settings::SettingsScreen>()
        .add_systems(Update, settings::apply_video.before(crate::camera::rig));
    s.frame();
    let focus = |s: &Scene| s.app.world().resource::<CamRig>().focus;
    let grab = |s: &Scene| {
        s.app
            .world()
            .get::<CursorOptions>(s.window)
            .unwrap()
            .grab_mode
    };
    assert_eq!(focus(&s), center);
    assert_eq!(grab(&s), CursorGrabMode::None);
    let point = |s: &mut Scene, x, y| {
        s.app
            .world_mut()
            .get_mut::<Window>(s.window)
            .unwrap()
            .set_physical_cursor_position(Some(Vec2::new(x, y).as_dvec2()));
    };
    point(&mut s, 5119., 720.);
    s.frame();
    assert!(focus(&s).x > center.x);
    assert_eq!(grab(&s), CursorGrabMode::None);
    s.app.insert_resource(PointerAvailability::fake(true));
    s.frame();
    assert_eq!(grab(&s), CursorGrabMode::Confined);
    s.app
        .world_mut()
        .resource_mut::<SettingsStore>()
        .video
        .clip_mouse = false;
    let before = focus(&s);
    s.frame();
    assert!(focus(&s).x > before.x);
    assert_eq!(grab(&s), CursorGrabMode::None);
    point(&mut s, 5111., 720.);
    let before = focus(&s);
    s.frame();
    assert_eq!(focus(&s), before);

    // Потеря и возврат фокуса в одном кадре отменяют даже видимый край.
    point(&mut s, 5119., 720.);
    s.focus(false);
    s.focus(true);
    s.frame();
    assert_eq!(focus(&s), before);
    assert_eq!(grab(&s), CursorGrabMode::None);
    s.app.insert_resource(PointerAvailability::fake(true));
    s.frame();
    assert_eq!(focus(&s), before);
    point(&mut s, 5119., 720.);
    s.frame();
    assert!(focus(&s).x > before.x);
}

#[test]
fn edge_scroll_borderless_respects_hud_and_gesture_ownership() {
    use crate::pointer::PointerAvailability;
    let mut s = Scene::with_camera();
    let w = s.app.world_mut();
    w.insert_resource(PointerAvailability::fake_visibility(true, false));
    let mut window = w.get_mut::<Window>(s.window).unwrap();
    window.mode = crate::settings::DisplayMode::WindowedFullscreen.window_mode();
    window.set_cursor_position(Some(Vec2::new(23., 23.)));
    w.resource_mut::<UiHover>().over = true;
    let center = Vec2::splat(128.);
    w.resource_mut::<CamRig>().focus = center;
    let focus = |s: &Scene| s.app.world().resource::<CamRig>().focus;
    s.frame();
    assert!(focus(&s).x < center.x && focus(&s).y < center.y);
    s.app
        .world_mut()
        .get_mut::<Window>(s.window)
        .unwrap()
        .set_cursor_position(Some(Vec2::new(1256., 23.)));
    let before = focus(&s);
    s.frame();
    assert!(focus(&s).x > before.x && focus(&s).y < before.y);
    let before = focus(&s);
    for block in ["modal", "gesture", "pause", "middle", "hud"] {
        let w = s.app.world_mut();
        w.resource_mut::<UiHover>().modal = block == "modal";
        w.resource_mut::<UiHover>().modal_mouse = block == "gesture";
        w.resource_mut::<PauseRes>().open = block == "pause";
        if block == "middle" {
            w.resource_mut::<ButtonInput<MouseButton>>()
                .press(MouseButton::Middle);
        } else {
            w.resource_mut::<ButtonInput<MouseButton>>().reset_all();
        }
        if block == "hud" {
            w.get_mut::<Window>(s.window)
                .unwrap()
                .set_cursor_position(Some(Vec2::new(1279., 360.)));
        }
        s.frame();
        assert_eq!(focus(&s), before, "{block}");
    }
}

#[test]
fn pointer_occlusion_discards_order_and_late_release() {
    let mut s = Scene::new();
    s.app
        .insert_resource(crate::pointer::PointerAvailability::fake(true));
    s.click(27.5, 30.5);
    s.cursor(32., 27.);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.app.world().resource::<OrderBrush>().is_active());
    s.app
        .insert_resource(crate::pointer::PointerAvailability::fake(false));
    s.frame();
    assert!(!s.app.world().resource::<OrderBrush>().is_active());
    assert!(s
        .app
        .world()
        .get::<Window>(s.window)
        .unwrap()
        .cursor_position()
        .is_none());
    s.mouse(MouseButton::Right, Released);
    s.mouse(MouseButton::Right, Pressed);
    s.mouse(MouseButton::Right, Released);
    assert!(s.commands().is_empty());
    s.app
        .insert_resource(crate::pointer::PointerAvailability::fake(true));
    s.cursor(32., 27.);
    s.mouse(MouseButton::Right, Pressed);
    s.mouse(MouseButton::Right, Released);
    assert_eq!(s.commands().len(), 1);
}

#[test]
fn pointer_occlusion_clears_cursor_across_zero_size_resize() {
    let mut s = Scene::new();
    s.app
        .insert_resource(crate::pointer::PointerAvailability::fake(true));
    s.cursor(32., 27.);
    {
        let mut window = s.app.world_mut().get_mut::<Window>(s.window).unwrap();
        assert!(window.cursor_position().is_some());
        window.resolution.set_physical_resolution(0, 0);
        assert!(window.cursor_position().is_none());
    }
    s.app
        .insert_resource(crate::pointer::PointerAvailability::fake(false));
    s.frame();
    s.app
        .world_mut()
        .get_mut::<Window>(s.window)
        .unwrap()
        .resolution
        .set_physical_resolution(1280, 720);
    s.app
        .insert_resource(crate::pointer::PointerAvailability::fake(true));
    s.frame();
    assert!(s
        .app
        .world()
        .get::<Window>(s.window)
        .unwrap()
        .cursor_position()
        .is_none());
    s.cursor(32., 27.);
    assert!(s
        .app
        .world()
        .get::<Window>(s.window)
        .unwrap()
        .cursor_position()
        .is_some());
}

#[test]
fn pointer_occlusion_blocks_camera_mouse_and_restores_wheel() {
    use bevy::input::mouse::{MouseMotion, MouseScrollUnit, MouseWheel};

    let mut s = Scene::with_camera();
    {
        let mut rig = s.app.world_mut().resource_mut::<CamRig>();
        rig.focus = Vec2::splat(128.);
        rig.height = 40.;
    }
    s.app
        .insert_resource(crate::pointer::PointerAvailability::fake(false));
    s.app
        .world_mut()
        .get_mut::<Window>(s.window)
        .unwrap()
        .set_cursor_position(Some(Vec2::new(1279., 360.)));
    let wheel = MouseWheel {
        window: s.window,
        unit: MouseScrollUnit::Line,
        phase: bevy::input::touch::TouchPhase::Moved,
        x: 0.,
        y: 1.,
    };
    s.app.world_mut().write_message(wheel);
    s.app.world_mut().write_message(MouseMotion {
        delta: Vec2::new(60., 20.),
    });
    s.mouse(MouseButton::Middle, Pressed);
    let rig = s.app.world().resource::<CamRig>();
    assert_eq!(rig.focus, Vec2::splat(128.));
    assert_eq!(rig.height, 40.);
    s.mouse(MouseButton::Middle, Released);
    s.app
        .insert_resource(crate::pointer::PointerAvailability::fake(true));
    s.app
        .world_mut()
        .get_mut::<Window>(s.window)
        .unwrap()
        .set_cursor_position(Some(Vec2::new(640., 360.)));
    s.app.world_mut().write_message(wheel);
    s.frame();
    assert_ne!(s.app.world().resource::<CamRig>().height, 40.);
}

#[test]
fn focus_loss_clears_selection_drag_without_a_release() {
    let mut s = Scene::new();
    s.cursor(24., 27.);
    s.mouse(MouseButton::Left, Pressed);
    s.frame();
    s.cursor(37., 33.);
    assert_eq!(s.sel().current, [s.a, s.b]);
    assert!(s.sel().drag.is_some());
    s.focus(false);
    s.frame();
    assert!(s.sel().drag.is_none());
    assert_eq!(
        s.app.world().get::<Visibility>(s.overlay),
        Some(&Visibility::Hidden)
    );
    s.focus(true);
    s.cursor(25., 27.);
    assert_eq!(s.sel().current, [s.a, s.b]);
}

#[test]
fn focus_loss_stops_middle_drag_until_new_press() {
    use bevy::input::mouse::MouseMotion;
    let mut s = Scene::with_camera();
    s.mouse(MouseButton::Middle, Pressed);
    let center = Vec2::splat(128.);
    s.app.world_mut().resource_mut::<CamRig>().focus = center;
    let motion = MouseMotion {
        delta: Vec2::new(60., 20.),
    };
    for focused in [false, true] {
        s.focus(focused);
        s.app.world_mut().write_message(motion);
        s.frame();
        assert_eq!(s.app.world().resource::<CamRig>().focus, center);
    }
    s.mouse(MouseButton::Middle, Pressed);
    s.app.world_mut().write_message(motion);
    s.frame();
    assert_ne!(s.app.world().resource::<CamRig>().focus, center);
}

#[test]
fn middle_drag_obeys_match_menu() {
    use crate::{pause, resbar, settings};
    use bevy::input::mouse::MouseMotion;

    let mut s = Scene::with_camera();
    s.app
        .init_resource::<pause::trade::Dialog>()
        .init_resource::<settings::SettingsScreen>()
        .add_systems(
            Update,
            (resbar::hover, pause::toggle)
                .chain()
                .before(crate::camera::rig),
        );
    let focus = |s: &Scene| s.app.world().resource::<CamRig>().focus;
    let drag = |s: &mut Scene| {
        s.app.world_mut().write_message(MouseMotion {
            delta: Vec2::new(60., 20.),
        });
        s.frame();
    };
    s.app.world_mut().resource_mut::<CamRig>().focus = Vec2::splat(128.);
    let start = focus(&s);
    s.mouse(MouseButton::Middle, Pressed);
    drag(&mut s);
    let stopped = focus(&s);
    assert!(stopped.x < start.x && stopped.y < start.y);

    s.tap(&[F10]);
    assert!(s.app.world().resource::<PauseRes>().open);
    for _ in 0..3 {
        drag(&mut s);
        assert_eq!(focus(&s), stopped, "held MMB while menu is open");
    }
    s.tap(&[Escape]);
    assert!(!s.app.world().resource::<PauseRes>().open);
    assert_eq!(focus(&s), stopped, "no stored motion on menu close");
    drag(&mut s);
    let resumed = focus(&s);
    assert!((resumed - stopped - (stopped - start)).length() < 0.001);

    s.tap(&[F10]);
    assert!(s.app.world().resource::<PauseRes>().open);
    drag(&mut s);
    s.mouse(MouseButton::Middle, Released);
    drag(&mut s);
    assert_eq!(focus(&s), resumed, "MMB released in menu");
    s.tap(&[Escape]);
    assert!(!s.app.world().resource::<PauseRes>().open);
    drag(&mut s);
    assert_eq!(focus(&s), resumed, "release persists after menu close");
    s.mouse(MouseButton::Middle, Pressed);
    drag(&mut s);
    assert!((focus(&s) - resumed - (stopped - start)).length() < 0.001);
}

#[test]
fn camera_glide_ignores_input_in_match_menu() {
    use crate::{pause, resbar, settings};
    use bevy::input::mouse::{MouseMotion, MouseScrollUnit, MouseWheel};

    let run = |timed: bool, input: &str| {
        let mut s = Scene::with_camera();
        s.app
            .init_resource::<pause::trade::Dialog>()
            .init_resource::<settings::SettingsScreen>()
            .add_systems(
                Update,
                (resbar::hover, pause::toggle)
                    .chain()
                    .before(crate::camera::rig),
            );
        let target = Vec2::new(170., 150.);
        let mut rig = s.app.world_mut().resource_mut::<CamRig>();
        rig.focus = Vec2::splat(128.);
        rig.height = 40.;
        if timed {
            rig.glide_to_timed(target, 1.5);
        } else {
            rig.glide_to(target);
        }
        s.frame();
        s.key(&[F10], Pressed);
        let snapshot = |s: &Scene| {
            let r = s.app.world().resource::<CamRig>();
            (r.focus, r.height, r.glide, r.glide_left)
        };
        let started = snapshot(&s);
        assert!(started.0.x > 128. && started.0.x < target.x);
        assert_eq!(started.2, Some(target));
        // Hover still reflects the previous menu state when toggle opens it.
        let send = |s: &mut Scene| match input {
            "wheel" => {
                s.app.world_mut().write_message(MouseWheel {
                    window: s.window,
                    unit: MouseScrollUnit::Line,
                    phase: bevy::input::touch::TouchPhase::Moved,
                    x: 0.,
                    y: 1.,
                });
            }
            "home" => s.queue_keys(&[Home], Pressed),
            "page" => s.queue_keys(&[PageUp], Pressed),
            "arrow" => s.queue_keys(&[ArrowRight], Pressed),
            "edge" => {
                s.app
                    .world_mut()
                    .get_mut::<Window>(s.window)
                    .unwrap()
                    .set_cursor_position(Some(Vec2::new(1279., 360.)));
            }
            "middle" => {
                s.app.world_mut().write_message(MouseButtonInput {
                    window: s.window,
                    button: MouseButton::Middle,
                    state: Pressed,
                });
                s.app.world_mut().write_message(MouseMotion {
                    delta: Vec2::new(60., 20.),
                });
            }
            _ => {}
        };
        send(&mut s);
        s.key(&[F10], Released);
        assert!(s.app.world().resource::<PauseRes>().open);
        let opening = snapshot(&s);
        send(&mut s);
        s.frame();
        let open = snapshot(&s);
        s.queue_keys(&[Home, PageUp, ArrowRight], Released);
        s.app
            .world_mut()
            .get_mut::<Window>(s.window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(640., 360.)));
        s.mouse(MouseButton::Middle, Released);
        s.tap(&[Escape]);
        assert!(!s.app.world().resource::<PauseRes>().open);
        let closed = snapshot(&s);
        for _ in 0..180 {
            s.frame();
        }
        assert_eq!(
            snapshot(&s),
            (target, 40., None, None),
            "timed={timed}, input={input}"
        );
        (opening, open, closed)
    };
    // Whatever the policy for autonomous flight under the menu, manual input
    // captured by its mask must have no effect on that flight or camera height.
    for timed in [false, true] {
        let baseline = run(timed, "none");
        for input in ["wheel", "home", "page", "arrow", "edge", "middle"] {
            assert_eq!(run(timed, input), baseline, "timed={timed}, input={input}");
        }
    }
}

#[test]
fn camera_ignores_wheel_outside_focused_primary_window() {
    use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
    let mut s = Scene::with_camera();
    let scroll = |window| MouseWheel {
        window,
        unit: MouseScrollUnit::Line,
        phase: bevy::input::touch::TouchPhase::Moved,
        x: 0.,
        y: 1.,
    };
    let height = |s: &Scene| s.app.world().resource::<CamRig>().height;
    let initial = height(&s);
    s.focus(false);
    s.app.world_mut().write_message(scroll(s.window));
    s.frame();
    assert_eq!(height(&s), initial);
    s.focus(true);
    s.frame();
    assert_eq!(height(&s), initial);
    let other = s.app.world_mut().spawn(Window::default()).id();
    s.app.world_mut().write_message(scroll(other));
    s.frame();
    assert_eq!(height(&s), initial);
    s.app.world_mut().write_message(scroll(s.window));
    s.frame();
    assert!(height(&s) < initial);
}

#[test]
fn extended_zoom_events_preserve_enemy_los() {
    use crate::{camera, fow, render::FogVeilRes, scene};
    use bevy::input::mouse::{MouseScrollUnit, MouseWheel};

    let mut s = Scene::with_camera();
    let mut world = sim::World::new(17, Map::open(256, 256), sim::scenario::m1_classes());
    let ours = world.spawn(0, 0, Map::tile_center(20, 30));
    let visible = world.spawn(1, 0, Map::tile_center(22, 30));
    let hidden = world.spawn(1, 0, Map::tile_center(47, 30));
    let hash = sim::snapshot::state_hash(&world);
    let mut game = Game::new();
    game.side = Some(0);
    game.stage = sim::MatchStage::Running;
    game.map_w = 256.;
    game.map_h = 256.;
    game.class_sids = vec!["zoom-test-scout".into()];
    game.units = client::logic::view_units(&world);
    game.interp.resync(game.units.clone());
    s.app
        .insert_resource(game)
        .insert_resource(NetRes::for_test_world(world));
    s.app
        .add_plugins(bevy::transform::TransformPlugin)
        .init_resource::<scene::SceneRes>()
        .init_resource::<scene::ReliefRes>()
        .init_resource::<FogVeilRes>()
        .init_resource::<crate::render::VatRes>()
        .init_resource::<crate::brushes::BrushRes>()
        .init_resource::<crate::brushes::BrushSettings>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .add_systems(PostUpdate, (fow::update, scene::sync_units).chain());
    let w = s.app.world_mut();
    let old_camera = w
        .query_filtered::<Entity, With<Camera3d>>()
        .single(w)
        .unwrap();
    w.despawn(old_camera);
    w.run_system_cached(camera::setup).unwrap();
    let hud_camera = w
        .query_filtered::<Entity, With<Camera2d>>()
        .single(w)
        .unwrap();
    w.despawn(hud_camera);
    let (mut camera, mut projection) = w
        .query_filtered::<(&mut Camera, &mut Projection), With<Camera3d>>()
        .single_mut(w)
        .unwrap();
    projection.update(1280., 720.);
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(1280, 720),
        scale_factor: 1.,
    });
    camera.computed.clip_from_view = projection.get_clip_from_view();
    w.resource_mut::<CamRig>().focus = Vec2::new(34., 30.5);
    w.get_mut::<Window>(s.window)
        .unwrap()
        .set_cursor_position(Some(Vec2::new(640., 360.)));
    s.focus(true);
    s.frame();
    let fog = s.app.world().resource::<FowRes>();
    let los = fog.fow.cells().to_vec();
    let mask = fog.mask.shown().to_vec();
    let check = |s: &mut Scene, expected_height| {
        let w = s.app.world_mut();
        assert_eq!(w.resource::<CamRig>().height, expected_height);
        let tf = w
            .query_filtered::<&Transform, With<Camera3d>>()
            .single(w)
            .unwrap();
        assert_eq!(tf.translation.y, expected_height);
        assert!(w.resource::<FogVeilRes>().enabled);
        let roots: Vec<_> = w
            .query_filtered::<(&Transform, &Visibility), With<scene::UnitRoot>>()
            .iter(w)
            .map(|(tf, vis)| (tf.translation.x, *vis))
            .collect();
        assert_eq!(roots.len(), 3);
        let game = w.resource::<Game>();
        let fog = w.resource::<FowRes>();
        assert_eq!(fog.fow.cells(), los);
        assert_eq!(fog.mask.shown(), mask);
        let (width, _) = fog.mask.size();
        let subdiv = fog.mask.subdiv() as f32;
        for (id, shown) in [(ours, true), (visible, true), (hidden, false)] {
            let unit = game.units.iter().find(|unit| unit.id == id).unwrap();
            assert_eq!(fog.shows(unit.owner, unit.x, unit.y), shown);
            let pixel = (unit.y * subdiv) as usize * width as usize + (unit.x * subdiv) as usize;
            assert_eq!(fog.mask.shown()[pixel], if shown { 0 } else { 255 });
            assert!(roots.iter().any(
                |(x, vis)| (*x - unit.x).abs() < 0.001 && (*vis != Visibility::Hidden) == shown
            ));
        }
        assert_eq!(
            sim::snapshot::state_hash(w.resource::<NetRes>().world().unwrap()),
            hash
        );
        assert!(s.commands().is_empty());
    };
    let wheel = |s: &mut Scene, y| {
        s.app.world_mut().write_message(MouseWheel {
            window: s.window,
            unit: MouseScrollUnit::Line,
            phase: bevy::input::touch::TouchPhase::Moved,
            x: 0.,
            y,
        });
        s.frame();
    };
    check(&mut s, camera::HEIGHT_MAX);
    wheel(&mut s, -1.);
    check(&mut s, 60.);
    wheel(&mut s, 1.);
    check(&mut s, camera::HEIGHT_MAX);
    s.app.world_mut().resource_mut::<UiHover>().over = true;
    wheel(&mut s, -1.);
    check(&mut s, camera::HEIGHT_MAX);
    s.app.world_mut().resource_mut::<UiHover>().over = false;
    s.frame();
    check(&mut s, camera::HEIGHT_MAX);
    for height in (60..=116).step_by(2) {
        wheel(&mut s, -1.);
        check(&mut s, height as f32);
    }
    let focus = s.app.world().resource::<CamRig>().focus;
    wheel(&mut s, -1.);
    check(&mut s, camera::ZOOM_MAX_HEIGHT);
    assert_eq!(s.app.world().resource::<CamRig>().focus, focus);
    wheel(&mut s, 1.);
    check(&mut s, 114.);
    s.tap(&[PageUp]);
    check(&mut s, camera::ZOOM_MAX_HEIGHT);
    s.tap(&[PageDown]);
    check(&mut s, camera::ZOOM_MAX_HEIGHT - 5.);
    s.tap(&[PageUp]);
    check(&mut s, camera::ZOOM_MAX_HEIGHT);
    s.tap(&[ControlLeft, Home]);
    check(&mut s, camera::HEIGHT_MAX);
    s.tap(&[PageUp]);
    check(&mut s, camera::HEIGHT_MAX + 5.);
    wheel(&mut s, 100.);
    check(&mut s, 20.);
    wheel(&mut s, -100.);
    check(&mut s, camera::ZOOM_MAX_HEIGHT);

    s.click(20.5, 30.5);
    assert_eq!(s.sel().current, [ours]);
    s.cursor(30.5, 36.5);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.commands().is_empty());
    s.mouse(MouseButton::Right, Released);
    assert!(matches!(
        s.commands().as_slice(),
        [Command::Move { units, goal, attack: false, .. }]
            if units == &[ours]
                && (goal.x.to_num::<f32>() - 30.5).abs() < 0.001
                && (goal.y.to_num::<f32>() - 36.5).abs() < 0.001
    ));
}

#[test]
fn shift_right_click_queues_move_on_release() {
    let mut s = Scene::new();
    s.click(27.5, 30.5);
    s.key(&[ShiftLeft], Pressed);
    for (x, z) in [(32., 27.), (36., 26.)] {
        s.cursor(x, z);
        s.mouse(MouseButton::Right, Pressed);
        assert!(s.app.world().resource::<OrderBrush>().is_active());
        assert!(s.commands().is_empty());
        s.mouse(MouseButton::Right, Released);
        assert!(!s.app.world().resource::<OrderBrush>().is_active());
        assert!(
            matches!(s.commands().as_slice(),[Command::Enqueue{units,order:OrderRequest::Move{goal,attack:false,..}}]
                if units==&[s.a] && (goal.x.to_num::<f32>()-x).abs()<0.001 && (goal.y.to_num::<f32>()-z).abs()<0.001)
        );
        assert_eq!(s.sel().current, [s.a]);
    }
    s.key(&[ShiftLeft], Released);
    s.cursor(30., 24.);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.commands().is_empty());
    s.mouse(MouseButton::Right, Released);
    assert!(
        matches!(s.commands().as_slice(), [Command::Move{units,goal,attack:false,..}]
            if units==&[s.a] && (goal.x.to_num::<f32>()-30.).abs()<0.001 && (goal.y.to_num::<f32>()-24.).abs()<0.001)
    );
}

// Control LOS sources between mouse events while running the real input and
// cursor systems. No rendering, asset files or operating-system window.
fn los_scene() -> Scene {
    let mut s = Scene::new();
    s.app
        .insert_resource(crate::cursors::CursorSet::for_input_test())
        .init_resource::<crate::loading::LoadingRes>()
        .add_systems(Update, crate::cursors::update.after(input::orders_system));
    s.click(27.5, 30.5);
    assert_eq!(s.sel().current, [s.a]);
    s.app.insert_resource(FowRes::for_input_test(0, 64., 64.));
    s
}

fn los_at(s: &mut Scene, x: f32, y: f32, visible: bool) {
    use client::logic::fow::Source;
    let source = Source { x, y, dov: 4 };
    s.app
        .world_mut()
        .resource_mut::<FowRes>()
        .fow
        .recompute(visible.then_some(source));
    s.frame();
    assert_eq!(
        s.app.world().resource::<FowRes>().shows_world(x, y),
        visible
    );
}

fn assert_cursor(s: &Scene, expected: bevy::window::SystemCursorIcon) {
    use bevy::window::CursorIcon;
    let actual = s.app.world().get::<CursorIcon>(s.window);
    assert!(
        matches!(actual, Some(CursorIcon::System(icon)) if *icon == expected),
        "cursor: expected {expected:?}, got {actual:?}"
    );
}

fn assert_los_move(s: &Scene, x: f32, y: f32) {
    assert!(
        matches!(s.commands().as_slice(), [Command::Move { units, goal, attack: false, .. }]
        if units == &[s.a] && (goal.x.to_num::<f32>()-x).abs()<0.001 && (goal.y.to_num::<f32>()-y).abs()<0.001)
    );
}

#[test]
fn target_los_attack_on_press_move_on_release() {
    use bevy::window::SystemCursorIcon as Icon;
    let mut s = los_scene();
    let enemy = s.app.world().resource::<Game>().units[2].id;
    let (x, y) = (31.5, 30.5);
    s.cursor(x, y);
    los_at(&mut s, x, y, true);
    assert_cursor(&s, Icon::Crosshair);
    s.mouse(MouseButton::Right, Pressed);
    assert!(
        matches!(s.commands().as_slice(), [Command::Attack { units, target: sim::Target::Unit(id) }]
        if units == &[s.a] && *id == enemy)
    );
    assert!(!s.app.world().resource::<OrderBrush>().is_active());
    los_at(&mut s, x, y, false);
    assert_cursor(&s, Icon::Default);
    s.mouse(MouseButton::Right, Released);
    assert!(s.commands().is_empty());

    // Hidden on press: revealing the target does not replace the ground brush.
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.commands().is_empty());
    assert!(s.app.world().resource::<OrderBrush>().is_active());
    los_at(&mut s, x, y, true);
    assert_cursor(&s, Icon::Crosshair);
    s.mouse(MouseButton::Right, Released);
    assert_los_move(&s, x, y);
    assert!(!s.app.world().resource::<OrderBrush>().is_active());
}

#[test]
fn target_los_gather_rechecks_on_release() {
    use bevy::window::SystemCursorIcon as Icon;
    let mut s = los_scene();
    let (x, y) = (30.5, 24.5);
    let node = sim::NodeId {
        index: 0,
        generation: 0,
    };
    {
        let mut game = s.app.world_mut().resource_mut::<Game>();
        game.peasants = vec![true];
        game.class_sids = vec!["pea-test".into()];
        game.nodes.push(client::logic::NodeView {
            id: node,
            alive: true,
            kind: 1,
            art: 0,
            x,
            y,
            deposit: false,
            raised: true,
            field: None,
            hits: 10,
            stump: false,
            blocked: false,
        });
    }
    s.cursor(x, y);
    los_at(&mut s, x, y, true);
    assert_cursor(&s, Icon::Grab);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.commands().is_empty());
    los_at(&mut s, x, y, false);
    assert_cursor(&s, Icon::Default);
    s.mouse(MouseButton::Right, Released);
    assert!(s.commands().is_empty());

    los_at(&mut s, x, y, true);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.commands().is_empty());
    s.mouse(MouseButton::Right, Released);
    assert!(
        matches!(s.commands().as_slice(), [Command::Gather { units, node: id }]
        if units == &[s.a] && *id == node)
    );
    los_at(&mut s, x, y, false);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.commands().is_empty());
    los_at(&mut s, x, y, true);
    assert_cursor(&s, Icon::Grab);
    s.mouse(MouseButton::Right, Released);
    assert_los_move(&s, x, y);
}

#[test]
fn target_los_guard_rechecks_on_release() {
    use bevy::window::SystemCursorIcon as Icon;
    let mut s = los_scene();
    let (x, y) = (34.5, 30.5);
    s.cursor(x, y);
    los_at(&mut s, x, y, true);
    s.app.world_mut().resource_mut::<OrderModes>().guard = true;
    s.frame();
    assert_cursor(&s, Icon::Pointer);
    s.mouse(MouseButton::Left, Pressed);
    assert!(s.commands().is_empty());
    los_at(&mut s, x, y, false);
    assert!(s.app.world().resource::<FowRes>().shows(0, x, y));
    assert_cursor(&s, Icon::NotAllowed);
    s.mouse(MouseButton::Left, Released);
    assert!(s.commands().is_empty());
    assert!(!s.app.world().resource::<OrderModes>().guard);

    s.app.world_mut().resource_mut::<OrderModes>().guard = true;
    s.frame();
    assert_cursor(&s, Icon::NotAllowed);
    s.mouse(MouseButton::Left, Pressed);
    los_at(&mut s, x, y, true);
    assert_cursor(&s, Icon::Pointer);
    s.mouse(MouseButton::Left, Released);
    assert!(
        matches!(s.commands().as_slice(), [Command::Guard { units, target: sim::Target::Unit(id) }]
        if units == &[s.a] && *id == s.b)
    );
}

#[test]
fn right_drag_sets_selected_buildings_rally_at_release() {
    let mut s = Scene::new();
    s.tap(&[ControlLeft, KeyB]);
    let ids = s.buildings;
    assert_eq!(s.sel().buildings, ids);
    s.cursor(25., 24.);
    s.mouse(MouseButton::Right, Pressed);
    assert!(!s.app.world().resource::<OrderBrush>().is_active());
    assert!(s.commands().is_empty());
    s.cursor(34., 25.);
    assert!(s.commands().is_empty());
    s.mouse(MouseButton::Right, Released);
    assert!(
        matches!(s.commands().as_slice(), [Command::SetRally{buildings,pos}]
        if buildings==&ids && (pos.x.to_num::<f32>()-34.).abs()<0.001 && (pos.y.to_num::<f32>()-25.).abs()<0.001)
    );
    assert_eq!(s.sel().buildings, ids);
}

#[test]
fn hud_press_cannot_release_world_orders() {
    for mode in ["guard", "attack_point", "rally"] {
        let mut s = Scene::new();
        let button = if mode == "rally" {
            s.tap(&[ControlLeft, KeyB]);
            MouseButton::Right
        } else {
            s.click(27.5, 30.5);
            let mut modes = s.app.world_mut().resource_mut::<OrderModes>();
            modes.guard = mode == "guard";
            modes.attack_point = mode == "attack_point";
            MouseButton::Left
        };
        s.cursor(34.5, 30.5);
        // Геометрический HUD-гейт, без модального окна.
        s.app.world_mut().resource_mut::<UiHover>().over = true;
        s.mouse(button, Pressed);
        s.app.world_mut().resource_mut::<UiHover>().over = false;
        s.cursor(34.5, 30.5);
        s.mouse(button, Released);
        assert!(s.commands().is_empty(), "HUD release: {mode}");
        let modes = s.app.world().resource::<OrderModes>();
        assert_eq!(modes.guard, mode == "guard");
        assert_eq!(modes.attack_point, mode == "attack_point");

        // Следующий самостоятельный мировой жест должен пройти.
        s.mouse(button, Pressed);
        s.mouse(button, Released);
        let modes = s.app.world().resource::<OrderModes>();
        assert!(!modes.guard && !modes.attack_point);
        let commands = s.commands();
        if mode == "rally" {
            assert!(matches!(commands.as_slice(), [Command::SetRally { .. }]));
        } else if mode == "guard" {
            assert!(matches!(commands.as_slice(), [Command::Guard { .. }]));
        } else {
            assert!(matches!(commands.as_slice(), [Command::AttackPoint { .. }]));
        }
    }
}

#[test]
fn interrupted_target_gestures_require_a_new_world_press() {
    for interruption in ["blur", "same_frame_blur", "trade"] {
        for mode in ["guard", "attack_point", "rally"] {
            let mut s = delete_scene();
            let button = if mode == "rally" {
                s.tap(&[ControlLeft, KeyB]);
                MouseButton::Right
            } else {
                s.click(27.5, 30.5);
                let mut modes = s.app.world_mut().resource_mut::<OrderModes>();
                modes.guard = mode == "guard";
                modes.attack_point = mode == "attack_point";
                MouseButton::Left
            };
            s.cursor(34.5, 30.5);
            s.mouse(button, Pressed);
            assert!(s.commands().is_empty());

            if interruption == "trade" {
                s.app
                    .world_mut()
                    .resource_mut::<crate::pause::trade::Dialog>()
                    .set_open_for_test(true);
                s.frame();
                assert!(s.app.world().resource::<UiHover>().modal_mouse);
                s.app
                    .world_mut()
                    .resource_mut::<crate::pause::trade::Dialog>()
                    .set_open_for_test(false);
                s.frame();
                assert!(s.app.world().resource::<UiHover>().modal_mouse);
            } else {
                s.focus(false);
                if interruption == "blur" {
                    s.frame();
                }
                s.focus(true);
            }
            s.mouse(button, Released);
            assert!(s.commands().is_empty(), "{mode}: {interruption}");
            let modes = s.app.world().resource::<OrderModes>();
            assert_eq!(modes.guard, mode == "guard");
            assert_eq!(modes.attack_point, mode == "attack_point");

            // A fresh gesture must work immediately, including after the
            // modal capture was held through the old release frame.
            s.mouse(button, Pressed);
            s.mouse(button, Released);
            let commands = s.commands();
            match mode {
                "guard" => assert!(matches!(commands.as_slice(), [Command::Guard { .. }])),
                "attack_point" => {
                    assert!(matches!(commands.as_slice(), [Command::AttackPoint { .. }]))
                }
                _ => assert!(matches!(commands.as_slice(), [Command::SetRally { .. }])),
            }
        }
    }
}

#[test]
fn cancellation_consumes_right_click_before_world_orders() {
    let mut s = Scene::new();
    s.click(27.5, 30.5);
    s.cursor(32., 27.);
    for wall in [false, true] {
        let mut panel = s.app.world_mut().resource_mut::<PanelRes>();
        if wall {
            panel.wall = Some(client::logic::walls::WallDraft::new(0));
        } else {
            panel.placing = Some(0);
        }
        s.mouse(MouseButton::Right, Pressed);
        let panel = s.app.world().resource::<PanelRes>();
        assert_eq!(panel.wall.is_some(), wall);
        assert_eq!(panel.placing.is_some(), !wall);
        assert!(!s.app.world().resource::<OrderBrush>().is_active());
        s.cursor(31., 25.);
        let panel = s.app.world().resource::<PanelRes>();
        assert_eq!(panel.wall.is_some(), wall);
        assert_eq!(panel.placing.is_some(), !wall);
        assert!(!s.app.world().resource::<OrderBrush>().is_active());
        assert!(s.commands().is_empty());
        s.mouse(MouseButton::Right, Released);
        let panel = s.app.world().resource::<PanelRes>();
        assert!(panel.placing.is_none() && panel.wall.is_none());
        let commands = s.commands();
        assert!(commands.is_empty(), "{commands:?}");
        assert_eq!(s.sel().current, [s.a]);
        s.cursor(32., 27.);
    }
    // Отмена не съедает следующий самостоятельный жест.
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.app.world().resource::<OrderBrush>().is_active());
    s.mouse(MouseButton::Right, Released);
    assert!(
        matches!(s.commands().as_slice(), [Command::Move { units, goal, attack:false, .. }]
        if units == &[s.a] && (goal.x.to_num::<f32>()-32.).abs()<0.001 &&
        (goal.y.to_num::<f32>()-27.).abs()<0.001)
    );
}

#[test]
fn shift_double_click_adds_all_visible_same_class_buildings() {
    let mut s = Scene::new();
    s.key(&[ShiftLeft], Pressed);
    s.click(22.75, 39.5);
    assert_eq!(s.sel().buildings, [s.buildings[0]]);
    s.click(22.75, 39.5);
    assert_eq!(s.sel().buildings, s.buildings);
    s.key(&[ShiftLeft], Released);
    assert!(s.commands().is_empty());
}

#[test]
fn stable_placement_press_sends_one_construct_after_valid_preview() {
    let mut s = Scene::new();
    let class = {
        let mut net = s.app.world_mut().resource_mut::<NetRes>();
        let w = std::sync::Arc::make_mut(net.world.as_mut().unwrap());
        w.classes[0].usage = sim::class::USAGE_PEASANT;
        w.units[s.a.index as usize].carry = sim::Carry {
            kind: Some(sim::economy::RES_WOOD),
            amount: 3,
        };
        w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
        let class = w.building_classes.len() as u16;
        w.building_classes.push(BuildingClass::simple(
            "algsta",
            55_000,
            Footprint::rect(14, 13),
        ));
        class
    };
    s.app.world_mut().resource_mut::<SelRes>().current = vec![s.a, s.b];
    s.app.world_mut().resource_mut::<PanelRes>().placing = Some(class);
    // HUD click cannot place the picked building.
    s.app.world_mut().resource_mut::<UiHover>().over = true;
    s.click(32.5, 18.5);
    assert!(s.commands().is_empty());
    assert_eq!(s.app.world().resource::<PanelRes>().placing, Some(class));
    s.app.world_mut().resource_mut::<UiHover>().over = false;
    // A right-button press/release cancels and must not leak a world order.
    s.mouse(MouseButton::Right, Pressed);
    s.mouse(MouseButton::Right, Released);
    assert!(s.commands().is_empty());
    assert!(s.app.world().resource::<PanelRes>().placing.is_none());
    s.app.world_mut().resource_mut::<PanelRes>().placing = Some(class);
    s.cursor(32.5, 18.5);
    let plan = {
        let world = s.app.world_mut();
        let (camera, transform) = world
            .query::<(&Camera, &GlobalTransform)>()
            .single(world)
            .unwrap();
        let cursor = world
            .get::<Window>(s.window)
            .unwrap()
            .cursor_position()
            .unwrap();
        crate::buildings::preview_plan(
            class,
            world.resource::<Game>(),
            world.resource::<NetRes>().world().unwrap(),
            (camera, transform),
            cursor,
        )
        .unwrap()
    };
    assert!(plan.ok);
    // Устаревший ID не должен аннулировать приказ всех живых строителей на хосте.
    s.app
        .world_mut()
        .resource_mut::<SelRes>()
        .current
        .push(UnitId {
            index: s.a.index,
            generation: s.a.generation.wrapping_add(1),
        });
    s.mouse(MouseButton::Left, Pressed);
    let commands = s.commands();
    assert!(
        matches!(commands.as_slice(), [Command::Construct { owner: 0, class: c, pos, builders }] if *c == class && *pos == plan.pos && builders == &[s.a, s.b])
    );
    assert_eq!(s.sel().current, [s.a, s.b]);
    s.mouse(MouseButton::Left, Released);
    assert_eq!(s.sel().current, [s.a, s.b]);
    assert!(!s.sel().sound_request);
    {
        let mut net = s.app.world_mut().resource_mut::<NetRes>();
        let world = std::sync::Arc::make_mut(net.world.as_mut().unwrap());
        world.step(&commands);
        assert!(world.buildings.iter().any(|b| b.alive && b.class == class));
    }
    assert!(s.commands().is_empty());
    assert!(s.app.world().resource::<PanelRes>().placing.is_none());
    s.app.world_mut().resource_mut::<PanelRes>().placing = Some(class);
    s.click(45.5, 19.5);
    assert!(
        matches!(s.commands().as_slice(), [Command::Construct { builders, .. }] if builders == &[s.a, s.b])
    );
    assert_eq!(s.sel().current, [s.a, s.b]);
}

#[test]
fn both_right_edges_in_one_frame_undo_only_one_wall_segment() {
    let mut s = Scene::new();
    s.click(27.5, 30.5);
    s.cursor(32., 27.);
    let mut draft = client::logic::walls::WallDraft::new(0);
    draft.push((30, 30));
    draft.push((31, 30));
    s.app.world_mut().resource_mut::<PanelRes>().wall = Some(draft);
    for remaining in [1, 0] {
        for state in [Pressed, Released] {
            s.app.world_mut().write_message(MouseButtonInput {
                button: MouseButton::Right,
                state,
                window: s.window,
            });
        }
        s.frame();
        let panel = s.app.world().resource::<PanelRes>();
        assert_eq!(
            panel.wall.as_ref().map_or(0, |d| d.vertices.len()),
            remaining
        );
        assert_eq!(panel.wall.is_none(), remaining == 0);
        assert!(!s.app.world().resource::<OrderBrush>().is_active());
        assert!(s.commands().is_empty());
    }
}

#[test]
fn captured_selection_between_press_and_release_cannot_issue_orders() {
    let mut s = Scene::new();
    s.cursor(27.5, 30.5);
    s.mouse(MouseButton::Left, Pressed);
    assert_eq!(s.sel().current, [s.a]);
    s.app.world_mut().resource_mut::<Game>().units[s.a.index as usize].owner = 1;
    s.mouse(MouseButton::Left, Released);
    assert!(s.sel().current.is_empty());
    assert!(s.sel().highlighted_units().any(|id| id == s.a));
    s.tap(&[Delete]);
    assert!(s.commands().is_empty());

    s.click(30., 23.);
    s.tap(&[ControlLeft, KeyB]);
    assert_eq!(s.sel().buildings, s.buildings);
    let captured = s.buildings[0];
    s.cursor(30., 23.);
    s.mouse(MouseButton::Right, Pressed);
    s.app.world_mut().resource_mut::<Game>().buildings[captured.index as usize].owner = 1;
    s.mouse(MouseButton::Right, Released);
    assert_eq!(s.sel().buildings, [s.buildings[1]]);
    assert!(s.sel().has_building(captured));
    assert!(
        matches!(s.commands().as_slice(), [Command::SetRally { buildings, .. }] if buildings == &[s.buildings[1]])
    );
    s.tap(&[Delete]);
    assert!(
        matches!(s.commands().as_slice(), [Command::Demolish { owner: 0, units, buildings }] if units.is_empty() && buildings == &[s.buildings[1]])
    );
}

#[test]
fn captured_shift_drag_base_cannot_restore_foreign_unit() {
    let mut s = Scene::new();
    s.click(27.5, 30.5);
    s.key(&[ShiftLeft], Pressed);
    s.cursor(32., 27.);
    s.mouse(MouseButton::Left, Pressed);
    s.frame();
    s.cursor(37., 33.);
    assert_eq!(s.sel().current, [s.a, s.b]);
    s.app.world_mut().resource_mut::<Game>().units[s.a.index as usize].owner = 1;
    s.frame();
    assert_eq!(s.sel().current, [s.b]);
    s.mouse(MouseButton::Left, Released);
    s.key(&[ShiftLeft], Released);
    s.tap(&[Delete]);
    assert!(
        matches!(s.commands().as_slice(), [Command::Demolish { units, buildings, .. }] if units == &[s.b] && buildings.is_empty())
    );
}

/// Два обычных клиентских потока и UDP-хост, без окна ОС и импортированных ассетов.
#[test]
fn mouse_move_through_udp_updates_both_clients_and_fog() {
    use crate::{fow, game::pump, perfprobe::FrameProbe, render::FogVeilRes, scene};
    use net::{
        ClientMsg, ClientState, HostMsg, HostSession, Info, Transport, TransportEvent,
        UdpServerTransport, HASH_PERIOD,
    };
    use std::time::Instant;

    let mut classes = sim::scenario::m1_classes();
    // Изолируем маршрут от боя и внешних таблиц обзора.
    classes[0].sid = "network-test-scout".into();
    classes[0].usage = sim::class::USAGE_PEASANT;
    classes[0].weapon = None;
    classes[0].speed = sim::Fx::from_num(8);
    let mut world = sim::World::new(17, Map::open(64, 64), classes);
    let scout = world.spawn(0, 0, Map::tile_center(27, 30));
    let enemy = world.spawn(1, 0, Map::tile_center(55, 30));
    world.start_match(&[0, 1]);
    let mut host = HostSession::new(world, vec![], default());
    let mut transport = UdpServerTransport::bind(0, false).unwrap();
    let addr = transport.local_addr();
    let mut clients = [delete_scene(), delete_scene(), delete_scene()];
    let sides = [0, 1, net::SIDE_OBSERVER];
    for client in &mut clients {
        client.app.insert_resource(Game::new());
        client
            .app
            .insert_resource(crate::GameDirRes(None))
            .init_resource::<FrameProbe>()
            .init_resource::<scene::SceneRes>()
            .init_resource::<scene::ReliefRes>()
            .init_resource::<FogVeilRes>()
            .init_resource::<crate::render::VatRes>()
            .init_resource::<crate::brushes::BrushRes>()
            .init_resource::<crate::brushes::BrushSettings>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(PostUpdate, (pump, fow::update, scene::sync_units).chain());
    }

    let start = Instant::now();
    let mut now_ms = 0;
    let mut reports = std::collections::BTreeMap::new();
    let mut connected = std::collections::BTreeSet::new();
    let mut player_zero = None;
    let allowed_moves = std::cell::Cell::new(0);
    let received_moves = std::cell::Cell::new(0);
    let mut exchange = |clients: &mut [Scene], host: &mut HostSession, advance: bool| {
        for event in transport.poll() {
            match event {
                TransportEvent::Connected(peer) => {
                    assert!(
                        connected.insert(peer),
                        "duplicate connection for peer {peer}"
                    );
                    host.on_connect(peer);
                }
                TransportEvent::Disconnected(peer) => {
                    panic!("unexpected disconnect of peer {peer}")
                }
                TransportEvent::Message(peer, bytes) => {
                    let msg = ClientMsg::decode(&bytes).unwrap();
                    if let ClientMsg::HashReport { tick, .. } = &msg {
                        assert!(tick.is_multiple_of(HASH_PERIOD));
                        reports.insert(peer, *tick);
                    }
                    if let ClientMsg::Hello { name, .. } = &msg {
                        if name == "player-0" {
                            assert!(player_zero.is_none() || player_zero == Some(peer));
                            player_zero = Some(peer);
                        }
                    }
                    if let ClientMsg::Commands { cmds } = &msg {
                        // Validate the wire message before the host filters by side.
                        let index = received_moves.get();
                        assert!(index < allowed_moves.get(), "unexpected commands: {cmds:?}");
                        assert_eq!(Some(peer), player_zero);
                        let goal = [40.5, 27.5][index];
                        assert!(
                            matches!(cmds.as_slice(),
                                [Command::Move { units, goal: p, attack: false, dir }]
                                if units == &[scout]
                                    && (p.x.to_num::<f32>() - goal).abs() < 0.001
                                    && (p.y.to_num::<f32>() - 30.5).abs() < 0.001
                                    && dir.x.to_num::<f32>() * [1.0, -1.0][index] > 0.99
                                    && dir.y.to_num::<f32>().abs() < 0.15),
                            "unexpected wire Move: {cmds:?}"
                        );
                        received_moves.set(index + 1);
                    }
                    host.on_msg(peer, msg);
                }
            }
        }
        if advance {
            now_ms += 16;
        }
        host.advance_with_network_time(now_ms, start.elapsed().as_millis() as u64);
        for (peer, msg) in host.drain_outbox() {
            assert!(
                !matches!(&msg, HostMsg::Info(Info::Desync { .. } | Info::Healing)),
                "unexpected healing notification for peer {peer}: {msg:?}"
            );
            transport.send(peer, msg.encode().unwrap());
        }
        transport.flush();
        for client in clients {
            client.frame();
        }
        std::thread::sleep(Duration::from_millis(3));
        let boundary = host.world().tick / HASH_PERIOD * HASH_PERIOD;
        boundary >= HASH_PERIOD
            && connected.len() == 3
            && connected
                .iter()
                .all(|peer| reports.get(peer) == Some(&boundary))
    };
    let ready = |client: &Scene, side: u8, tick: u64| {
        let game = client.app.world().resource::<Game>();
        game.side == Some(side)
            && game.state == ClientState::Live
            && game.tick == Some(tick)
            && game.units.len() == 2
            && game.interp.curr.len() == 2
    };
    fn diagnostics(clients: &[Scene], host: &HostSession) -> String {
        let states: Vec<_> = clients
            .iter()
            .map(|client| {
                let game = client.app.world().resource::<Game>();
                let net = client.app.world().resource::<NetRes>();
                (
                    game.side,
                    game.state.clone(),
                    net.state(),
                    game.tick,
                    game.units.len(),
                    game.interp.curr.len(),
                    net.lag_ticks(),
                    &game.log,
                )
            })
            .collect();
        format!(
            "host tick={}, guests={:?}; clients (side, game state, net state, tick, units, interp, lag, log): {states:?}",
            host.world().tick,
            host.guests().collect::<Vec<_>>()
        )
    }

    // Admit clients in order. UDP client IDs are derived from wall-clock time;
    // concurrent socket creation can collide. Wait for the full handshake and
    // initial frame before launching the next thread. Keep the simulation clock
    // stationary during admission so startup scheduling cannot grow the backlog.
    let deadline = Instant::now() + Duration::from_secs(10);
    for side in 0..clients.len() {
        clients[side].app.insert_resource(NetRes::new(
            addr,
            addr.to_string(),
            format!("player-{side}"),
            (side < 2).then_some(side as u8),
            None,
            None,
        ));
        let active = &mut clients[..=side];
        while !active
            .iter()
            .enumerate()
            .all(|(i, client)| ready(client, sides[i], host.world().tick))
        {
            assert!(
                Instant::now() < deadline,
                "client {side} admission timed out; {}",
                diagnostics(active, &host)
            );
            exchange(active, &mut host, false);
            assert!(
                active.iter().all(|client| !client
                    .app
                    .world()
                    .resource::<Game>()
                    .state
                    .is_terminal()),
                "client {side} admission failed; {}",
                diagnostics(active, &host)
            );
        }
        assert_eq!(
            host.guests().count(),
            side + 1,
            "{}",
            diagnostics(active, &host)
        );
    }

    for client in &clients {
        let net = client.app.world().resource::<NetRes>();
        assert_eq!(
            sim::snapshot::state_hash(net.world().unwrap()),
            sim::snapshot::state_hash(host.world()),
            "initial snapshot must match the host before input"
        );
    }

    fn visible(client: &Scene, id: UnitId) -> bool {
        let world = client.app.world();
        let unit = world
            .resource::<Game>()
            .units
            .iter()
            .find(|u| u.id == id)
            .unwrap();
        world.resource::<FowRes>().shows(unit.owner, unit.x, unit.y)
    }
    assert!(!visible(&clients[0], enemy));
    assert!(!visible(&clients[1], scout));
    assert!(visible(&clients[0], scout));
    assert!(visible(&clients[1], enemy));

    fn check_roots(clients: &mut [Scene; 3], goal: f32, revealed: bool) {
        for (side, client) in clients.iter_mut().enumerate() {
            let world = client.app.world_mut();
            let roots: Vec<_> = world
                .query_filtered::<(&Transform, &Visibility), With<scene::UnitRoot>>()
                .iter(world)
                .map(|(tf, vis)| (tf.translation, *vis))
                .collect();
            assert_eq!(roots.len(), 2);
            for (x, shown) in [(goal, side != 1 || revealed), (55.5, side != 0 || revealed)] {
                assert!(
                    roots.iter().any(|(actual, vis)| (actual.x - x).abs() < 0.5
                        && (actual.z - 30.5).abs() < 0.5
                        && (*vis != Visibility::Hidden) == shown),
                    "roots: {roots:?}"
                );
            }
        }
    }
    check_roots(&mut clients, 27.5, false);

    // The real keyboard matcher fires Ctrl+F, but the LAN role gate must
    // leave all three clients' vision and the host command log unchanged.
    for (side, client) in clients.iter_mut().enumerate() {
        let switch = client.app.world().resource::<FowRes>().switch;
        let veil = client.app.world().resource::<FogVeilRes>().enabled;
        let check = |client: &Scene, pause: bool, settings: bool| {
            let world = client.app.world();
            assert_eq!(world.resource::<FowRes>().switch, switch);
            assert_eq!(world.resource::<FogVeilRes>().enabled, veil);
            assert_eq!(world.resource::<PauseRes>().open, pause);
            assert_eq!(
                world.resource::<crate::settings::SettingsScreen>().open,
                settings
            );
            assert_eq!(visible(client, scout), side != 1);
            assert_eq!(visible(client, enemy), side != 0);
        };
        let check_fog_keys = |client: &mut Scene, keys: &[KeyCode], pause, settings, matched| {
            client.key(keys, Pressed);
            assert_eq!(
                client
                    .app
                    .world()
                    .resource::<FiredShortcuts>()
                    .iter()
                    .any(|a| a == client::logic::hotkeys::Action::FogOfWar),
                matched
            );
            check(client, pause, settings);
            client.frame();
            check(client, pause, settings);
            client.key(keys, Released);
            check(client, pause, settings);
        };
        check_fog_keys(client, &[ControlLeft, KeyF], false, false, true);
        for modifier in [ShiftLeft, AltLeft] {
            check_fog_keys(client, &[ControlLeft, modifier, KeyF], false, false, false);
        }
        client.key(&[F10], Pressed);
        check(client, false, false);
        client.frame();
        check(client, false, false);
        client.key(&[F10], Released);
        check(client, true, false);
        check_fog_keys(client, &[ControlLeft, KeyF], true, false, true);
        client
            .app
            .world_mut()
            .resource_mut::<crate::settings::SettingsScreen>()
            .open = true;
        check_fog_keys(client, &[ControlLeft, KeyF], true, true, true);
        client.key(&[Escape], Pressed);
        check(client, true, false);
        client.frame();
        check(client, true, false);
        client.key(&[Escape], Released);
        check(client, true, false);
        client.key(&[F10], Pressed);
        check(client, true, false);
        client.frame();
        check(client, true, false);
        client.key(&[F10], Released);
        check(client, false, false);
    }
    clients[0].click(55.5, 30.5);
    assert!(clients[0].sel().current.is_empty());
    clients[2].click(55.5, 30.5);
    assert!(clients[2].sel().current.is_empty());
    clients[2].tap(&[Delete]);
    clients[2].mouse(MouseButton::Right, Pressed);
    clients[2].mouse(MouseButton::Right, Released);
    exchange(&mut clients, &mut host, false);
    assert!(host.replay().commands.is_empty());
    assert_eq!(received_moves.get(), 0);
    check_roots(&mut clients, 27.5, false);

    clients[0].click(27.5, 30.5);
    assert_eq!(clients[0].sel().current, [scout]);
    for (goal, revealed) in [(40.5, true), (27.5, false)] {
        clients[0].cursor(goal, 30.5);
        clients[0].mouse(MouseButton::Right, Pressed);
        allowed_moves.set(allowed_moves.get() + 1);
        clients[0].mouse(MouseButton::Right, Released);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            exchange(&mut clients, &mut host, true);
            let arrived = clients.iter().all(|client| {
                let game = client.app.world().resource::<Game>();
                let unit = game.units.iter().find(|u| u.id == scout).unwrap();
                let rendered = game.interp.pos(scout.index as usize, game.alpha).unwrap();
                (unit.x - goal).abs() < 0.5
                    && (unit.y - 30.5).abs() < 0.5
                    && (rendered.0 - goal).abs() < 0.5
                    && (rendered.1 - 30.5).abs() < 0.5
            });
            if arrived
                && visible(&clients[0], enemy) == revealed
                && visible(&clients[1], scout) == revealed
            {
                check_roots(&mut clients, goal, revealed);
                break;
            }
            assert!(
                Instant::now() < deadline,
                "move to {goal} and visibility {revealed}; host {:?}; selection {:?}; visible {:?}",
                host.replay().commands,
                clients[0].sel().current,
                [visible(&clients[0], enemy), visible(&clients[1], scout)]
            );
        }
    }

    // Stop advancing the host and compare the exact final tick on all peers.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let both_reported = exchange(&mut clients, &mut host, false);
        if both_reported
            && clients
                .iter()
                .all(|client| client.app.world().resource::<Game>().tick == Some(host.world().tick))
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "clients must catch up to host and report hashes; {}",
            diagnostics(&clients, &host)
        );
    }
    for client in &clients {
        let net = client.app.world().resource::<NetRes>();
        assert_eq!(
            sim::snapshot::state_hash(net.world().unwrap()),
            sim::snapshot::state_hash(host.world())
        );
    }
    assert_eq!(received_moves.get(), 2);
    let replay = host.replay();
    assert_eq!(replay.commands.len(), 2);
    for ((_, command), goal) in replay.commands.iter().zip([40.5, 27.5]) {
        assert!(
            matches!(command, Command::Move { units, goal: p, attack: false, .. }
            if units == &[scout] && (p.x.to_num::<f32>() - goal).abs() < 0.001
                && (p.y.to_num::<f32>() - 30.5).abs() < 0.001)
        );
    }
}

#[test]
fn mouse_attack_through_udp_reaches_damage_and_audio_once() {
    use crate::{fow, game::pump, perfprobe::FrameProbe, render::FogVeilRes, scene, sound};
    use client::logic::soundgrid::Cue;
    use net::{
        ClientMsg, ClientState, HostConfig, HostMsg, HostSession, Info, Transport, TransportEvent,
        UdpServerTransport, HASH_PERIOD,
    };
    use std::time::Instant;

    let mut classes = sim::scenario::m1_classes();
    classes[0].price = [0; sim::NUM_RESOURCES];
    let weapon = classes[0].weapon.as_mut().unwrap();
    weapon.detect = sim::Fx::ZERO;
    weapon.detect_max = sim::Fx::ZERO;
    weapon.pause_ticks = 1000;
    classes[1].price = [0; sim::NUM_RESOURCES];
    classes[1].weapon = None;
    let initial_hp = classes[1].maxhp;
    let world = sim::World::new(17, Map::open(128, 128), classes);
    let spawns = vec![
        (
            0,
            Command::Spawn {
                owner: 0,
                class: 0,
                pos: Map::tile_center(27, 30),
            },
        ),
        (
            0,
            Command::Spawn {
                owner: 1,
                class: 1,
                pos: Map::tile_center(31, 30),
            },
        ),
    ];
    let mut host = HostSession::new(
        world,
        spawns,
        HostConfig {
            seed: 17,
            ..default()
        },
    );
    let mut transport = UdpServerTransport::bind(0, false).unwrap();
    let addr = transport.local_addr();
    let mut clients = [delete_scene(), delete_scene(), delete_scene()];
    let sides = [0, 1, net::SIDE_OBSERVER];
    for (i, client) in clients.iter_mut().enumerate() {
        client
            .app
            .insert_resource(Game::new())
            .insert_resource(crate::GameDirRes(None))
            .insert_resource(sound::headless_world_bank())
            .init_resource::<sound::SoundSettings>()
            .init_resource::<FrameProbe>()
            .init_resource::<scene::SceneRes>()
            .init_resource::<scene::ReliefRes>()
            .init_resource::<FogVeilRes>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(PostUpdate, (pump, fow::update, sound::play).chain());
        // The renderer normally installs attack cycles when the model loads.
        // Supply a minimal synthetic cycle table so the real animator can
        // schedule its strike event without VAT, ACL or game asset files.
        let cycles = ["idle", "walk", "attack0"].map(|name| importer::AnimCycle {
            name: name.into(),
            start: 0,
            end: 0,
            kind: "morph".into(),
        });
        let (cycles, _) = client::logic::anim::resolve_cycles("test", &cycles, 1, 30);
        assert!(cycles.attack.is_some());
        client
            .app
            .world_mut()
            .resource_mut::<Game>()
            .anim
            .install_class(0, cycles);
        client.app.world_mut().resource_mut::<CamRig>().focus = if i == 2 {
            Vec2::new(120., 120.)
        } else {
            Vec2::new(30., 30.)
        };
    }

    let attacker = UnitId {
        index: 0,
        generation: 0,
    };
    let target = UnitId {
        index: 1,
        generation: 0,
    };
    let attack = Command::Attack {
        units: vec![attacker],
        target: sim::Target::Unit(target),
    };
    let start = Instant::now();
    let mut now_ms = 0;
    let mut player_zero = None;
    let mut reports = std::collections::BTreeMap::new();
    let mut connected = std::collections::BTreeSet::new();
    let mut wire_count = 0;
    let mut cue_counts = [0; 3];
    let mut voice_counts = [0; 3];
    let mut exchange = |clients: &mut [Scene], host: &mut HostSession, advance: bool| {
        for event in transport.poll() {
            match event {
                TransportEvent::Connected(peer) => {
                    assert!(connected.insert(peer));
                    host.on_connect(peer);
                }
                TransportEvent::Disconnected(peer) => panic!("disconnect {peer}"),
                TransportEvent::Message(peer, bytes) => {
                    let msg = ClientMsg::decode(&bytes).unwrap();
                    match &msg {
                        ClientMsg::Hello { name, .. } if name == "attacker" => {
                            assert!(player_zero.is_none() || player_zero == Some(peer));
                            player_zero = Some(peer);
                        }
                        ClientMsg::Commands { cmds } => {
                            assert_eq!(Some(peer), player_zero);
                            assert_eq!(cmds, std::slice::from_ref(&attack));
                            wire_count += 1;
                            assert_eq!(wire_count, 1);
                        }
                        ClientMsg::HashReport { tick, .. } => {
                            assert!(tick.is_multiple_of(HASH_PERIOD));
                            reports.insert(peer, *tick);
                        }
                        _ => {}
                    }
                    host.on_msg(peer, msg);
                }
            }
        }
        if advance {
            now_ms += 16;
        }
        host.advance_with_network_time(now_ms, start.elapsed().as_millis() as u64);
        for (peer, msg) in host.drain_outbox() {
            assert!(!matches!(
                &msg,
                HostMsg::Info(Info::Desync { .. } | Info::Healing)
            ));
            transport.send(peer, msg.encode().unwrap());
        }
        transport.flush();
        for (i, client) in clients.iter_mut().enumerate() {
            client.frame();
            let w = client.app.world_mut();
            for cue in &w.resource::<Game>().cues {
                assert_eq!(cue.cue, Cue::Pike);
                assert!((27.0..=32.0).contains(&cue.x));
                assert!((cue.y - 30.5).abs() < 0.5);
                cue_counts[i] += 1;
                assert_eq!(cue_counts[i], 1, "duplicate cue on client {i}");
            }
            if w.resource::<Game>()
                .units
                .iter()
                .any(|u| u.id == attacker && u.strike_seq == 1)
            {
                assert_eq!(
                    cue_counts[i], 1,
                    "cue must accompany the first displayed strike"
                );
            }
            let voices: Vec<_> = w
                .query_filtered::<Entity, With<sound::SfxVoice>>()
                .iter(w)
                .collect();
            voice_counts[i] += voices.len();
            for entity in voices {
                w.despawn(entity);
            }
        }
        std::thread::sleep(Duration::from_millis(3));
        let boundary = host.world().tick;
        boundary >= HASH_PERIOD
            && boundary.is_multiple_of(HASH_PERIOD)
            && reports.len() == 3
            && reports.values().all(|tick| *tick == boundary)
    };

    let deadline = Instant::now() + Duration::from_secs(15);
    for i in 0..clients.len() {
        clients[i].app.insert_resource(NetRes::new(
            addr,
            addr.to_string(),
            if i == 0 {
                "attacker".into()
            } else {
                format!("player-{i}")
            },
            (i < 2).then_some(i as u8),
            None,
            None,
        ));
        loop {
            exchange(&mut clients[..=i], &mut host, false);
            let game = clients[i].app.world().resource::<Game>();
            if game.side == Some(sides[i])
                && game.state == ClientState::Live
                && game.tick == Some(host.world().tick)
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "admission of client {i}: {:?}",
                game.log
            );
        }
    }
    // Scripted setup is also in the replay. Stop at the first shared snapshot
    // with both units, before the explicit attack.
    loop {
        exchange(&mut clients, &mut host, true);
        if clients
            .iter()
            .all(|c| c.app.world().resource::<Game>().units.len() == 2)
        {
            break;
        }
        assert!(Instant::now() < deadline, "spawn snapshot");
    }
    assert_eq!(host.world().unit(target).unwrap().hp, initial_hp);
    assert_eq!(host.world().unit(attacker).unwrap().strike_seq, 0);
    clients[0].click(27.5, 30.5);
    assert_eq!(clients[0].sel().current, [attacker]);
    clients[0].cursor(31.5, 30.5);
    assert!(clients[0]
        .app
        .world()
        .resource::<FowRes>()
        .shows_world(31.5, 30.5));
    clients[0].mouse(MouseButton::Right, Pressed);
    clients[0].mouse(MouseButton::Right, Released);
    loop {
        exchange(&mut clients, &mut host, true);
        if host.world().unit(target).unwrap().hp < initial_hp
            && host.world().tick.is_multiple_of(HASH_PERIOD)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "attack did not reach target; {:?}",
            host.replay().commands
        );
    }
    // Drain all frames on a stationary hash boundary, including the audio
    // request grid's periodic flush, to catch duplicate playback on stale frames.
    loop {
        let reported = exchange(&mut clients, &mut host, false);
        if reported
            && clients
                .iter()
                .all(|c| c.app.world().resource::<Game>().tick == Some(host.world().tick))
        {
            break;
        }
        assert!(Instant::now() < deadline, "hash boundary");
    }
    for _ in 0..60 {
        exchange(&mut clients, &mut host, false);
    }
    assert_eq!(wire_count, 1);
    assert_eq!(cue_counts, [1, 1, 1]);
    assert_eq!(voice_counts, [1, 1, 0]);
    assert_eq!(host.world().unit(attacker).unwrap().strike_seq, 1);
    let hash = sim::snapshot::state_hash(host.world());
    let hp = host.world().unit(target).unwrap().hp;
    assert!(hp > 0 && hp < initial_hp);
    for client in &clients {
        let net = client.app.world().resource::<NetRes>();
        let world = net.world().unwrap();
        assert_eq!(world.tick, host.world().tick);
        assert_eq!(world.unit(target).unwrap().hp, hp);
        assert_eq!(sim::snapshot::state_hash(world), hash);
        let game = client.app.world().resource::<Game>();
        let shown = game.interp.curr.iter().find(|u| u.id == target).unwrap();
        assert_eq!(shown.hp_frac, hp as f32 / initial_hp as f32);
    }
    let replay = host.replay();
    assert_eq!(replay.commands.len(), 3);
    assert_eq!(replay.commands[2].1, attack);
    assert_eq!(replay.expected_hash, hash);
    let decoded = sim::Replay::decode(&replay.encode().unwrap()).unwrap();
    assert_eq!(decoded.final_hash(), hash);
    println!(
        "attack: hp {initial_hp}->{hp}, tick {}, hash {hash:016x}, cues {cue_counts:?}, voices {voice_counts:?}",
        host.world().tick
    );
}

#[test]
fn mouse_move_through_udp_captures_and_transfers_control() {
    use crate::{fow, game::pump, perfprobe::FrameProbe, render::FogVeilRes, scene};
    use net::{
        ClientMsg, ClientState, HostConfig, HostMsg, HostSession, Info, Transport, TransportEvent,
        UdpServerTransport, HASH_PERIOD,
    };
    use std::time::Instant;

    // Synthetic world: an unarmed capturer approaches an unarmed capturable unit.
    // A distant second unit on side 1 keeps that side alive after capture.
    let mut classes = sim::scenario::m1_classes();
    for class in &mut classes[..2] {
        class.price = [0; sim::NUM_RESOURCES];
        class.weapon = None;
        class.speed = sim::Fx::from_num(8);
    }
    classes[1].bcapture = true;
    let world = sim::World::new(17, Map::open(128, 128), classes);
    let spawns = [(0, 0, 23, 30), (1, 1, 33, 30), (1, 0, 65, 65)]
        .map(|(owner, class, x, y)| {
            (
                0,
                Command::Spawn {
                    owner,
                    class,
                    pos: Map::tile_center(x, y),
                },
            )
        })
        .to_vec();
    let mut host = HostSession::new(
        world,
        spawns,
        HostConfig {
            seed: 17,
            ..default()
        },
    );
    let mut transport = UdpServerTransport::bind(0, false).unwrap();
    let addr = transport.local_addr();
    let mut clients = [delete_scene(), delete_scene(), delete_scene()];
    let sides = [0, 1, net::SIDE_OBSERVER];
    for client in &mut clients {
        client
            .app
            .insert_resource(Game::new())
            .insert_resource(crate::GameDirRes(None))
            .init_resource::<FrameProbe>()
            .init_resource::<scene::SceneRes>()
            .init_resource::<scene::ReliefRes>()
            .init_resource::<FogVeilRes>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(
                PostUpdate,
                (pump, input::prune_selection, fow::update).chain(),
            );
    }
    let scout = UnitId {
        index: 0,
        generation: 0,
    };
    let target = UnitId {
        index: 1,
        generation: 0,
    };
    let start = Instant::now();
    let mut now_ms = 0;
    let mut player_zero = None;
    let mut reports = std::collections::BTreeMap::new();
    let mut connected = std::collections::BTreeSet::new();
    let mut wire_moves = Vec::new();
    let mut exchange = |clients: &mut [Scene], host: &mut HostSession, advance: bool| {
        for event in transport.poll() {
            match event {
                TransportEvent::Connected(peer) => {
                    assert!(connected.insert(peer));
                    host.on_connect(peer);
                }
                TransportEvent::Disconnected(peer) => panic!("disconnect {peer}"),
                TransportEvent::Message(peer, bytes) => {
                    let msg = ClientMsg::decode(&bytes).unwrap();
                    match &msg {
                        ClientMsg::Hello { name, .. } if name == "player-0" => {
                            assert!(player_zero.is_none() || player_zero == Some(peer));
                            player_zero = Some(peer);
                        }
                        ClientMsg::Commands { cmds } => {
                            assert_eq!(Some(peer), player_zero);
                            let (unit, goal) = [(scout, 31.5), (target, 39.5)][wire_moves.len()];
                            assert!(
                                matches!(cmds.as_slice(),
                                [Command::Move { units, goal: p, attack: false, .. }]
                                if units == &[unit]
                                    && (p.x.to_num::<f32>() - goal).abs() < 0.001
                                    && (p.y.to_num::<f32>() - 30.5).abs() < 0.001),
                                "unexpected wire order: {cmds:?}"
                            );
                            wire_moves.push(cmds[0].clone());
                        }
                        ClientMsg::HashReport { tick, .. } => {
                            assert!(tick.is_multiple_of(HASH_PERIOD));
                            reports.insert(peer, *tick);
                        }
                        _ => {}
                    }
                    host.on_msg(peer, msg);
                }
            }
        }
        if advance {
            now_ms += 16;
        }
        host.advance_with_network_time(now_ms, start.elapsed().as_millis() as u64);
        for (peer, msg) in host.drain_outbox() {
            assert!(!matches!(
                &msg,
                HostMsg::Info(Info::Desync { .. } | Info::Healing)
            ));
            transport.send(peer, msg.encode().unwrap());
        }
        transport.flush();
        for client in clients {
            client.frame();
        }
        std::thread::sleep(Duration::from_millis(3));
        let boundary = host.world().tick;
        boundary >= HASH_PERIOD
            && boundary.is_multiple_of(HASH_PERIOD)
            && reports.len() == 3
            && reports.values().all(|tick| *tick == boundary)
    };

    let deadline = Instant::now() + Duration::from_secs(15);
    for i in 0..clients.len() {
        clients[i].app.insert_resource(NetRes::new(
            addr,
            addr.to_string(),
            format!("player-{i}"),
            (i < 2).then_some(i as u8),
            None,
            None,
        ));
        loop {
            exchange(&mut clients[..=i], &mut host, false);
            let game = clients[i].app.world().resource::<Game>();
            if game.side == Some(sides[i])
                && game.state == ClientState::Live
                && game.tick == Some(host.world().tick)
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "admission of client {i}: {:?}",
                game.log
            );
        }
    }
    loop {
        exchange(&mut clients, &mut host, true);
        if clients
            .iter()
            .all(|c| c.app.world().resource::<Game>().units.len() == 3)
        {
            break;
        }
        assert!(Instant::now() < deadline, "spawn snapshot");
    }
    assert_eq!(host.world().unit(target).unwrap().owner, 1);
    clients[1].click(33.5, 30.5);
    assert_eq!(clients[1].sel().current, [target]);
    // Leave a right-button gesture open across the ownership change.
    clients[1].cursor(36.5, 30.5);
    clients[1].mouse(MouseButton::Right, Pressed);
    clients[0].click(23.5, 30.5);
    assert_eq!(clients[0].sel().current, [scout]);
    clients[0].cursor(31.5, 30.5);
    clients[0].mouse(MouseButton::Right, Pressed);
    clients[0].mouse(MouseButton::Right, Released);
    loop {
        exchange(&mut clients, &mut host, true);
        if host.world().unit(target).unwrap().owner == 0
            && clients
                .iter()
                .all(|c| c.app.world().resource::<Game>().units[target.index as usize].owner == 0)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "capture: {:?}; scout {:?}; target {:?}",
            host.replay().commands,
            host.world().unit(scout).unwrap().pos,
            host.world().unit(target).unwrap().pos
        );
    }
    let capture_tick = host.world().tick;
    assert!(clients[1].sel().current.is_empty());
    clients[1].mouse(MouseButton::Right, Released);
    clients[1].tap(&[Delete]);
    // New owner can select the same generation of the captured unit and order it.
    clients[0].click(33.5, 30.5);
    assert_eq!(clients[0].sel().current, [target]);
    clients[0].cursor(39.5, 30.5);
    clients[0].mouse(MouseButton::Right, Pressed);
    clients[0].mouse(MouseButton::Right, Released);
    loop {
        exchange(&mut clients, &mut host, true);
        let unit = host.world().unit(target).unwrap();
        if (unit.pos.x.to_num::<f32>() - 39.5).abs() < 0.5
            && host.world().tick.is_multiple_of(HASH_PERIOD)
        {
            break;
        }
        assert!(Instant::now() < deadline, "captured unit did not move");
    }
    loop {
        let reported = exchange(&mut clients, &mut host, false);
        if reported
            && clients
                .iter()
                .all(|c| c.app.world().resource::<Game>().tick == Some(host.world().tick))
        {
            break;
        }
        assert!(Instant::now() < deadline, "hash boundary");
    }
    for _ in 0..20 {
        exchange(&mut clients, &mut host, false);
    }
    let hash = sim::snapshot::state_hash(host.world());
    for client in &clients {
        let net = client.app.world().resource::<NetRes>();
        let world = net.world().unwrap();
        assert_eq!(world.tick, host.world().tick);
        assert_eq!(world.unit(target).unwrap().owner, 0);
        assert_eq!(sim::snapshot::state_hash(world), hash);
        let game = client.app.world().resource::<Game>();
        let shown = &game.units[target.index as usize];
        assert_eq!(shown.id, target);
        assert_eq!(shown.owner, 0);
        assert!((shown.x - 39.5).abs() < 0.5 && (shown.y - 30.5).abs() < 0.5);
    }
    assert!(clients[1].sel().current.is_empty());
    assert_eq!(wire_moves.len(), 2);
    let replay = host.replay();
    assert_eq!(replay.commands.len(), 5);
    assert_eq!(replay.commands[3].1, wire_moves[0]);
    assert_eq!(replay.commands[4].1, wire_moves[1]);
    assert!(replay.commands[3].0 < capture_tick);
    assert!(replay.commands[4].0 >= capture_tick);
    assert_eq!(replay.expected_hash, hash);
    let decoded = sim::Replay::decode(&replay.encode().unwrap()).unwrap();
    assert_eq!(decoded.final_hash(), hash);
    println!(
        "capture by tick {capture_tick}, final tick {}, hash {hash:016x}",
        host.world().tick
    );
}

#[test]
fn mouse_economy_through_udp_gathers_and_repairs() {
    use crate::{fow, game::pump, perfprobe::FrameProbe, render::FogVeilRes, scene};
    use net::{
        ClientMsg, ClientState, HostConfig, HostMsg, HostSession, Info, Transport, TransportEvent,
        UdpServerTransport, HASH_PERIOD,
    };
    use sim::economy::{HITS_NEEDED, PORTION, RES_WOOD};
    use std::time::Instant;

    let mut classes = sim::scenario::m1_classes();
    classes[0].price = [0; sim::NUM_RESOURCES];
    classes[0].usage = sim::class::USAGE_PEASANT;
    classes[0].sid = "pea-test".into();
    classes[0].weapon = None;
    classes[0].speed = sim::Fx::from_num(8);
    classes[1] = sim::scenario::m1_classes().remove(0);
    classes[1].price = [0; sim::NUM_RESOURCES];
    let weapon = classes[1].weapon.as_mut().unwrap();
    weapon.damage = 40;
    weapon.range_max = sim::Fx::from_num(5);
    weapon.detect = sim::Fx::ZERO;
    weapon.detect_max = sim::Fx::ZERO;
    weapon.pause_ticks = 1000;

    let mut store = BuildingClass::simple("store", 5000, Footprint::rect(4, 4));
    store.resource_base[RES_WOOD as usize] = true;
    store.material = sim::class::MATERIAL_WOODWALL;
    let mut world =
        sim::World::new(17, Map::open(64, 64), classes).with_building_classes(vec![store]);
    let node = world.spawn_resource_node(RES_WOOD, Map::tile_center(34, 30), 1000);
    let worker = UnitId {
        index: 0,
        generation: 0,
    };
    let attacker = UnitId {
        index: 1,
        generation: 0,
    };
    let target = BuildingId {
        index: 0,
        generation: 0,
    };
    // Initial damage is itself replayable: a single scripted enemy strike.
    let scripted = vec![
        (
            0,
            Command::PlaceBuilding {
                owner: 0,
                class: 0,
                pos: Map::tile_center(30, 30),
            },
        ),
        (
            0,
            Command::Spawn {
                owner: 0,
                class: 0,
                pos: Map::tile_center(33, 30),
            },
        ),
        (
            0,
            Command::Spawn {
                owner: 1,
                class: 1,
                pos: Map::tile_center(27, 30),
            },
        ),
        (
            0,
            Command::Attack {
                units: vec![attacker],
                target: sim::Target::Building(target),
            },
        ),
    ];
    let gather = Command::Gather {
        units: vec![worker],
        node,
    };
    let repair = Command::Repair {
        units: vec![worker],
        target,
    };
    let mut host = HostSession::new(
        world,
        scripted,
        HostConfig {
            seed: 17,
            ..default()
        },
    );
    let mut transport = UdpServerTransport::bind(0, false).unwrap();
    let addr = transport.local_addr();
    let mut clients = [delete_scene(), delete_scene()];
    for client in &mut clients {
        client
            .app
            .insert_resource(Game::new())
            .insert_resource(crate::GameDirRes(None))
            .init_resource::<FrameProbe>()
            .init_resource::<scene::SceneRes>()
            .init_resource::<scene::ReliefRes>()
            .init_resource::<FogVeilRes>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(
                PostUpdate,
                (pump, input::prune_selection, fow::update).chain(),
            );
    }
    let start = Instant::now();
    let deadline = start + Duration::from_secs(20);
    let mut now_ms = 0;
    let mut player_zero = None;
    let mut reports = std::collections::BTreeMap::new();
    let mut wire = Vec::new();
    let mut exchange = |clients: &mut [Scene], host: &mut HostSession, advance: bool| {
        for event in transport.poll() {
            match event {
                TransportEvent::Connected(peer) => host.on_connect(peer),
                TransportEvent::Disconnected(peer) => panic!("disconnect {peer}"),
                TransportEvent::Message(peer, bytes) => {
                    let msg = ClientMsg::decode(&bytes).unwrap();
                    match &msg {
                        ClientMsg::Hello { name, .. } if name == "player-0" => {
                            assert!(player_zero.is_none() || player_zero == Some(peer));
                            player_zero = Some(peer);
                        }
                        ClientMsg::Commands { cmds } => {
                            assert_eq!(Some(peer), player_zero);
                            let expected = [&gather, &repair][wire.len()];
                            assert_eq!(cmds, std::slice::from_ref(expected));
                            wire.push(cmds[0].clone());
                        }
                        ClientMsg::HashReport { tick, .. } => {
                            assert!(tick.is_multiple_of(HASH_PERIOD));
                            reports.insert(peer, *tick);
                        }
                        _ => {}
                    }
                    host.on_msg(peer, msg);
                }
            }
        }
        // После первой сдачи ждём, пока клиент увидит древесину и его
        // приказ ремонта дойдёт до хоста. Иначе планировщик ОС определяет,
        // успеет ли рабочий ещё раз ударить дерево до получения команды.
        // Сетевые часы и обмен пакетами продолжают идти.
        let waiting_for_repair =
            wire.len() == 1 && host.world().resources(0)[RES_WOOD as usize] > 0;
        if advance && !waiting_for_repair {
            now_ms += 16;
        }
        host.advance_with_network_time(now_ms, start.elapsed().as_millis() as u64);
        for (peer, msg) in host.drain_outbox() {
            assert!(!matches!(
                &msg,
                HostMsg::Info(Info::Desync { .. } | Info::Healing)
            ));
            transport.send(peer, msg.encode().unwrap());
        }
        transport.flush();
        for client in clients {
            client.frame();
        }
        std::thread::sleep(Duration::from_millis(3));
        let boundary = host.world().tick;
        boundary >= HASH_PERIOD
            && boundary.is_multiple_of(HASH_PERIOD)
            && reports.len() == 2
            && reports.values().all(|tick| *tick == boundary)
    };
    for i in 0..clients.len() {
        clients[i].app.insert_resource(NetRes::new(
            addr,
            addr.to_string(),
            format!("player-{i}"),
            Some(i as u8),
            None,
            None,
        ));
        loop {
            exchange(&mut clients[..=i], &mut host, false);
            let game = clients[i].app.world().resource::<Game>();
            if game.side == Some(i as u8)
                && game.state == ClientState::Live
                && game.tick == Some(host.world().tick)
            {
                break;
            }
            assert!(Instant::now() < deadline, "admission {i}: {:?}", game.log);
        }
    }
    loop {
        exchange(&mut clients, &mut host, true);
        if clients.iter().all(|c| {
            let g = c.app.world().resource::<Game>();
            g.units.len() == 2 && g.buildings.first().is_some_and(|b| b.hp < b.maxhp)
        }) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "initial damage: {:?}",
            host.replay().commands
        );
    }
    let damaged_hp = host.world().building(target).unwrap().hp;
    assert_eq!(damaged_hp, 4960);
    assert_eq!(host.world().resources(0)[RES_WOOD as usize], 0);
    clients[0].click(33.5, 30.5);
    assert_eq!(clients[0].sel().current, [worker]);
    clients[0].cursor(34.5, 30.5);
    clients[0].mouse(MouseButton::Right, Pressed);
    clients[0].mouse(MouseButton::Right, Released);
    let portion = PORTION[RES_WOOD as usize];
    loop {
        exchange(&mut clients, &mut host, true);
        if host.world().resources(0)[RES_WOOD as usize] == portion
            && clients[0].app.world().resource::<Game>().resources[RES_WOOD as usize] == portion
            && clients
                .iter()
                .all(|c| c.app.world().resource::<Game>().nodes[0].hits < 1000)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "gather: {:?}",
            host.replay().commands
        );
    }
    let gather_tick = host.world().tick;
    let expected_hits = 1000 - i64::from(HITS_NEEDED[RES_WOOD as usize]);
    assert_eq!(host.world().node(node).unwrap().hits, expected_hits);
    assert_eq!(host.world().building(target).unwrap().hp, damaged_hp);
    clients[0].cursor(30.5, 30.5);
    clients[0].mouse(MouseButton::Right, Pressed);
    clients[0].mouse(MouseButton::Right, Released);
    loop {
        exchange(&mut clients, &mut host, true);
        if host.world().building(target).unwrap().hp == 5000
            && host.world().tick.is_multiple_of(HASH_PERIOD)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "repair: {:?}",
            host.replay().commands
        );
    }
    loop {
        let reported = exchange(&mut clients, &mut host, false);
        if reported
            && clients
                .iter()
                .all(|c| c.app.world().resource::<Game>().tick == Some(host.world().tick))
        {
            break;
        }
        assert!(Instant::now() < deadline, "hash boundary");
    }
    for _ in 0..20 {
        exchange(&mut clients, &mut host, false);
    }
    let hash = sim::snapshot::state_hash(host.world());
    let remaining = host.world().node(node).unwrap().hits;
    assert_eq!(remaining, expected_hits);
    for client in &clients {
        let net = client.app.world().resource::<NetRes>();
        let world = net.world().unwrap();
        assert_eq!(world.tick, host.world().tick);
        assert_eq!(sim::snapshot::state_hash(world), hash);
        assert_eq!(world.resources(0)[RES_WOOD as usize], portion);
        assert_eq!(world.building(target).unwrap().hp, 5000);
        let game = client.app.world().resource::<Game>();
        assert_eq!(game.nodes[0].id, node);
        assert_eq!(game.nodes[0].hits, remaining);
        assert_eq!(game.buildings[0].id, target);
        assert_eq!(game.buildings[0].hp, 5000);
    }
    assert_eq!(
        clients[0].app.world().resource::<Game>().resources[RES_WOOD as usize],
        portion
    );
    assert_eq!(wire, [gather.clone(), repair.clone()]);
    let replay = host.replay();
    assert_eq!(replay.commands.len(), 6);
    assert_eq!(replay.commands[4].1, gather);
    assert_eq!(replay.commands[5].1, repair);
    assert!(replay.commands[4].0 < gather_tick && replay.commands[5].0 >= gather_tick);
    assert_eq!(replay.expected_hash, hash);
    let decoded = sim::Replay::decode(&replay.encode().unwrap()).unwrap();
    let replay_world = decoded.run_with(|_, _| {});
    assert_eq!(sim::snapshot::state_hash(&replay_world), hash);
    assert_eq!(replay_world.resources(0)[RES_WOOD as usize], portion);
    assert_eq!(replay_world.building(target).unwrap().hp, 5000);
    assert_eq!(replay_world.node(node).unwrap().hits, expected_hits);
    println!(
        "gather tick {gather_tick}, wood {portion}, node hits {remaining}, repair {damaged_hp}->5000, final tick {}, hash {hash:016x}",
        host.world().tick
    );
}

#[test]
fn fog_shortcut_in_paused_replay_follows_view_side() {
    let mut s = delete_scene();
    let mut replay = sim::scenario::battle(1, 100, 81);
    replay.commands.truncate(2); // only the two distant starting units
    s.app.insert_resource(Game::new());
    s.app
        .insert_resource(NetRes::from_replay(replay).unwrap())
        .insert_resource(crate::GameDirRes(None))
        .init_resource::<crate::perfprobe::FrameProbe>()
        .init_resource::<crate::scene::SceneRes>()
        .init_resource::<crate::scene::ReliefRes>()
        .init_resource::<crate::render::FogVeilRes>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<StandardMaterial>>()
        .add_systems(PostUpdate, (crate::game::pump, crate::fow::update).chain());

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while s.app.world().resource::<Game>().units.len() != 2 {
        s.frame();
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    s.app.world().resource::<NetRes>().set_playback_paused(true);
    let tick = s.app.world().resource::<Game>().tick.unwrap();
    for side in [0, 1, 0] {
        s.app
            .world_mut()
            .resource_mut::<NetRes>()
            .set_playback_side(side);
        s.frame();
        let check = |s: &Scene| {
            let game = s.app.world().resource::<Game>();
            let fog = s.app.world().resource::<FowRes>();
            let playback = s.app.world().resource::<NetRes>().playback().unwrap();
            assert!(playback.paused);
            assert_eq!(playback.tick, tick);
            assert_eq!(game.tick, Some(tick));
            assert_eq!(game.play_side(), Some(side));
            assert_eq!(fog.switch, Some(true));
            assert!(
                s.app
                    .world()
                    .resource::<crate::render::FogVeilRes>()
                    .enabled
            );
            for unit in &game.units {
                assert_eq!(fog.shows(unit.owner, unit.x, unit.y), unit.owner == side);
            }
        };
        check(&s);
        s.key(&[ControlRight, KeyF], Pressed);
        check(&s);
        assert!(s.commands().is_empty());
        s.frame();
        check(&s);
        assert!(s.commands().is_empty());
        s.key(&[ControlRight, KeyF], Released);
        check(&s);
        assert!(s.commands().is_empty());
    }
}

#[test]
fn camera_motion_menu_and_minimap() {
    use crate::{hud, hudatlas::HudAtlasRes, minimap, pause, resbar, settings};
    use bevy::transform::TransformPlugin;

    let mut s = Scene::new();
    s.app
        .add_plugins(TransformPlugin)
        .init_resource::<crate::camera::ScrollProfile>()
        .init_resource::<pause::trade::Dialog>()
        .init_resource::<settings::SettingsScreen>()
        .init_resource::<HudAtlasRes>()
        .init_resource::<minimap::MinimapRes>()
        .init_resource::<minimap::AlarmWatch>()
        .init_resource::<Assets<Image>>()
        .init_resource::<crate::render::VatRes>()
        .init_resource::<bevy::diagnostic::DiagnosticsStore>()
        .add_systems(
            Update,
            (resbar::hover, pause::toggle, crate::camera::rig)
                .chain()
                .before(minimap::update),
        )
        .add_systems(Update, (minimap::update, hud::update).chain());

    let world = s.app.world_mut();
    let panel = world.spawn((pause::PausePanel, Visibility::Hidden)).id();
    let status = world.spawn((hud::HudText, Text::default())).id();
    world.run_system_cached(minimap::setup).unwrap();
    world.resource_mut::<Game>().map_w = 256.;
    world.resource_mut::<Game>().map_h = 256.;
    world.resource_mut::<Game>().state = net::ClientState::Live;
    world.resource_mut::<Game>().tick = Some(51);
    world
        .get_mut::<Window>(s.window)
        .unwrap()
        .set_cursor_position(Some(Vec2::new(640., 360.)));
    let snapshot = |s: &mut Scene| {
        let w = s.app.world_mut();
        let focus = w.resource::<CamRig>().focus;
        let tf = w
            .query_filtered::<&Transform, With<Camera3d>>()
            .single(w)
            .unwrap()
            .translation;
        let image = w
            .query_filtered::<&ImageNode, With<minimap::MinimapBody>>()
            .single(w)
            .unwrap()
            .image
            .clone();
        let pixels = w
            .resource::<Assets<Image>>()
            .get(&image)
            .unwrap()
            .data
            .clone()
            .unwrap();
        (focus, tf, pixels)
    };
    s.frame();
    s.frame();
    s.app.world_mut().resource_mut::<CamRig>().focus = Vec2::splat(128.);
    s.frame();
    s.frame();
    let start = snapshot(&mut s);
    s.key(&[ArrowRight], Pressed);
    for _ in 0..10 {
        s.frame();
    }
    s.tap(&[F10]);
    // Transform propagation runs in PostUpdate, so drain the minimap's one-frame lag.
    s.frame();
    let stopped = snapshot(&mut s);
    assert!(stopped.0.x > start.0.x);
    assert!(stopped.1.x > start.1.x);
    assert_ne!(stopped.2, start.2);
    assert!(s.app.world().resource::<PauseRes>().open);
    assert_eq!(
        *s.app.world().get::<Visibility>(panel).unwrap(),
        Visibility::Visible
    );
    assert!(s
        .app
        .world()
        .get::<Text>(status)
        .unwrap()
        .0
        .contains("tick 51"));
    for _ in 0..10 {
        s.frame();
    }
    assert_eq!(snapshot(&mut s), stopped);
    s.tap(&[Escape]);
    for _ in 0..10 {
        s.frame();
    }
    let resumed = snapshot(&mut s);
    assert!(resumed.0.x > stopped.0.x);
    assert!(resumed.1.x > stopped.1.x);
    assert_ne!(resumed.2, stopped.2);
    assert!(!s.app.world().resource::<PauseRes>().open);
    assert_eq!(
        *s.app.world().get::<Visibility>(panel).unwrap(),
        Visibility::Hidden
    );
    s.key(&[ArrowRight], Released);
    s.app.world_mut().resource_mut::<Game>().tick = Some(52);
    s.frame();
    assert!(s
        .app
        .world()
        .get::<Text>(status)
        .unwrap()
        .0
        .contains("tick 52"));
    println!(
        "M4_CAMERA_MOTION start={:?} stopped={:?} resumed={:?}",
        start.0, stopped.0, resumed.0
    );
}

#[test]
fn delete_tick_menu_close_to_host_replay() {
    use net::{
        mem::{MemNet, HOST_PEER},
        ClientMsg, ClientSession, ClientState, HostConfig, HostMsg, HostSession, Transport,
        TransportEvent, MS_PER_TICK,
    };

    let mut classes = sim::scenario::m1_classes();
    classes[0].weapon = None;
    classes[0].price = [0; sim::NUM_RESOURCES];
    let world = sim::World::new(7, Map::open(96, 96), classes);
    let spawns = [(0, 27, 30), (0, 34, 30), (1, 75, 75)].map(|(owner, x, y)| {
        (
            0,
            Command::Spawn {
                owner,
                class: 0,
                pos: Map::tile_center(x, y),
            },
        )
    });
    let mut host = HostSession::new(
        world,
        spawns.to_vec(),
        HostConfig {
            seed: 7,
            ..default()
        },
    );
    let mut network = MemNet::new(2);
    network.connect(1);
    let mut host_ep = network.host_endpoint();
    let mut client_ep = network.endpoint(1);
    let mut session = ClientSession::new("delete-tick", Some(0));
    let mut scene = delete_scene();
    let mut now = 0;
    let mut sent = Vec::new();
    let mut received = Vec::new();

    // Manual simthread transport loop: the actual Bevy outbox is drained into
    // ClientSession, encoded and delivered after two MemNet steps.
    let mut exchange = |scene: &mut Scene, advance, expected: Option<&Command>| {
        let commands = scene.commands();
        match expected {
            Some(command) => assert_eq!(commands.as_slice(), std::slice::from_ref(command)),
            None => assert!(commands.is_empty(), "unexpected commands: {commands:?}"),
        }
        if !commands.is_empty() {
            let tick = session.world().unwrap().tick;
            assert_eq!(scene.app.world().resource::<Game>().tick, Some(tick));
            sent.push((tick, host.world().tick, commands.clone()));
            session.send_commands(commands);
        }
        for msg in session.drain_outbox() {
            client_ep.send(HOST_PEER, msg.encode().unwrap());
        }
        network.step();
        for event in host_ep.poll() {
            match event {
                TransportEvent::Connected(peer) => host.on_connect(peer),
                TransportEvent::Message(peer, bytes) => {
                    assert_eq!(peer, 1);
                    let msg = ClientMsg::decode(&bytes).unwrap();
                    if let ClientMsg::Commands { cmds } = &msg {
                        received.push((host.world().tick, cmds.clone()));
                    }
                    host.on_msg(peer, msg);
                }
                TransportEvent::Disconnected(_) => panic!("host disconnected"),
            }
        }
        if advance {
            now += MS_PER_TICK;
        }
        host.advance(now);
        for (peer, msg) in host.drain_outbox() {
            host_ep.send(peer, msg.encode().unwrap());
        }
        for event in client_ep.poll() {
            match event {
                TransportEvent::Connected(_) => session.on_connected(),
                TransportEvent::Message(_, bytes) => {
                    session.on_msg(HostMsg::decode(&bytes).unwrap())
                }
                TransportEvent::Disconnected(_) => panic!("client disconnected"),
            }
        }
        session.poll(now);
        let side = session.side();
        if let Some(world) = session.world_mut() {
            let w = scene.app.world_mut();
            w.resource_mut::<NetRes>().world = Some(world.view_clone().into());
            let mut game = w.resource_mut::<Game>();
            game.side = side;
            game.tick = Some(world.tick);
            game.stage = world.stage();
            game.units = client::logic::view_units(world);
            game.buildings = client::logic::view_buildings(world);
        }
        (
            session.state(),
            session.world().map(|w| w.tick),
            host.world().tick,
        )
    };

    for _ in 0..20 {
        exchange(&mut scene, false, None);
    }
    assert_eq!(
        exchange(&mut scene, false, None),
        (ClientState::Live, Some(1), 1)
    );
    let chosen = scene.a;
    let survivor = scene.b;
    let (x, y) = {
        let game = scene.app.world().resource::<Game>();
        assert_eq!(game.side, Some(0));
        assert_eq!(game.units.len(), 3);
        let unit = &game.units[chosen.index as usize];
        assert_eq!(unit.id, chosen);
        assert!(unit.alive && unit.owner == 0);
        (unit.x, unit.y)
    };
    scene.click(x, y);
    assert_eq!(scene.sel().current, [chosen]);
    scene.tap(&[F10]);
    assert!(scene.app.world().resource::<PauseRes>().open);
    exchange(&mut scene, true, None);
    scene.key(&[F10], Pressed);
    exchange(&mut scene, true, None);
    // A fresh Delete press in the very frame the open menu closes is consumed.
    scene.queue_keys(&[F10], Released);
    scene.key(&[Delete], Pressed);
    assert!(!scene.app.world().resource::<PauseRes>().open);
    exchange(&mut scene, true, None);
    scene.frame();
    exchange(&mut scene, true, None);
    scene.key(&[Delete], Released);
    exchange(&mut scene, true, None);
    assert_eq!(scene.sel().current, [chosen]);

    let command = Command::Demolish {
        owner: 0,
        units: vec![chosen],
        buildings: vec![],
    };
    scene.key(&[Delete], Pressed);
    exchange(&mut scene, true, Some(&command));
    scene.key(&[Delete], Released);
    exchange(&mut scene, true, None);
    for _ in 0..4 {
        exchange(&mut scene, true, None);
    }
    for _ in 0..4 {
        exchange(&mut scene, false, None);
    }
    assert_eq!(sent, [(4, 6, vec![command.clone()])]);
    assert_eq!(received, [(7, vec![command.clone()])]);
    let replay = host.replay();
    let mut expected = spawns.to_vec();
    expected.push((received[0].0, command));
    assert_eq!(replay.commands, expected);
    assert!(host.world().unit(chosen).is_none());
    assert!(host.world().unit(survivor).is_some());
    assert!(host
        .world()
        .unit(UnitId {
            index: 2,
            generation: 0
        })
        .is_some());
    let hash = sim::snapshot::state_hash(host.world());
    assert_eq!(host.world().tick, 12);
    assert_eq!(session.world().unwrap().tick, host.world().tick);
    assert_eq!(sim::snapshot::state_hash(session.world().unwrap()), hash);
    assert_eq!(replay.expected_hash, hash);
    assert_eq!(
        sim::Replay::decode(&replay.encode().unwrap())
            .unwrap()
            .final_hash(),
        hash
    );
    println!(
        "Del: client send tick {}, host at send {}, receive and apply {}, final {} hash {hash:016x}",
        sent[0].0,
        sent[0].1,
        received[0].0,
        host.world().tick
    );
}

// naval.md §6.7, §13.13. ПКМ проходит через виртуальное окно. Карта и
// транспорт задаются локально, без зависимости от импортированных ассетов.
fn ferry_scene(owner: u8) -> (Scene, sim::World, UnitId) {
    let mut s = los_scene();
    let mut world = s.app.world().resource::<NetRes>().world().unwrap().clone();
    let mut class = world.classes[0].clone();
    class.media = sim::class::MEDIA_WATER;
    class.material = sim::class::MATERIAL_WOOD;
    class.transport = 1;
    class.exit_points = vec![
        sim::V2::ZERO,
        sim::V2::new(sim::Fx::from_num(5.5), sim::Fx::ZERO),
    ];
    world.classes[0].kmask |= sim::class::mmask(class.material);
    let index = world.classes.len() as u16;
    world.classes.push(class);
    for z in 44..54 {
        for x in 60..76 {
            world.map.set_tag_both(x, z, sim::map::TAG_WATER);
        }
    }
    let ship = world.spawn(owner, index, Map::tile_center(32, 24));
    for unit in &mut world.units {
        unit.search_enemy = false;
    }
    world.step(&[Command::Move {
        units: vec![s.a],
        goal: Map::tile_center(23, 30),
        attack: false,
        dir: sim::V2::ZERO,
    }]);
    world.step(&[Command::Move {
        units: vec![ship],
        goal: Map::tile_center(36, 24),
        attack: false,
        dir: sim::V2::ZERO,
    }]);
    assert!(matches!(
        world.unit(ship).unwrap().order,
        sim::Order::Move { arrived: false, .. }
    ));
    assert!(world.unit(ship).unwrap().rally.is_none());
    s.app.world_mut().resource_mut::<Game>().kill = client::logic::kill_table(&world);
    update_ferry(&mut s, &world);
    let pos = world.unit(ship).unwrap().pos;
    let (x, z) = (pos.x.to_num(), pos.y.to_num());
    s.cursor(x, z);
    los_at(&mut s, x, z, true);
    (s, world, ship)
}

fn update_ferry(s: &mut Scene, world: &sim::World) {
    s.app.world_mut().resource_mut::<Game>().units = client::logic::view_units(world);
    s.app.insert_resource(NetRes::for_test_world(world.clone()));
    s.frame();
}

#[test]
fn ferry_moving_move_arrow_and_shift_queue() {
    use bevy::window::SystemCursorIcon as Icon;
    for shift in [false, true] {
        let (mut s, mut world, ship) = ferry_scene(0);
        let pos = world.unit(ship).unwrap().pos;
        let (x, z) = (pos.x.to_num(), pos.y.to_num());
        let ecs = s.app.world();
        let game = ecs.resource::<Game>();
        let ray = client::logic::pick::Ray::vertical((x, z));
        let fow = ecs.resource::<FowRes>();
        assert_eq!(
            client::logic::select::click_pick_any(&game.units, ray, fow),
            Some(ship)
        );
        assert_cursor(&s, Icon::Default);
        if shift {
            s.key(&[ShiftLeft], Pressed);
        }
        s.mouse(MouseButton::Right, Pressed);
        assert!(s.commands().is_empty());
        assert!(s.app.world().resource::<OrderBrush>().is_active());
        s.mouse(MouseButton::Right, Released);
        let arrows = s.app.world().resource::<MarkerRes>().pending_arrows();
        let commands = s.commands();
        let old = world.unit(s.a).unwrap().order;
        assert!(matches!(old, sim::Order::Move { .. }));
        if shift {
            assert!(matches!(
                commands.as_slice(),
                [Command::Enqueue { units, order: OrderRequest::Move { goal, attack: false, .. } }]
                if units == &[s.a] && (goal.x.to_num::<f32>() - x).abs() < 0.001
                    && (goal.y.to_num::<f32>() - z).abs() < 0.001
            ));
            assert!(arrows.is_empty());
        } else {
            assert!(matches!(
                commands.as_slice(),
                [Command::Move { units, goal, attack: false, .. }]
                if units == &[s.a] && (goal.x.to_num::<f32>() - x).abs() < 0.001
                    && (goal.y.to_num::<f32>() - z).abs() < 0.001
            ));
            assert_eq!(arrows.len(), 1);
            assert!(Vec2::from(arrows[0]).distance(Vec2::new(x, z)) < 0.001);
        }
        world.step(&commands);
        let unit = world.unit(s.a).unwrap();
        assert_eq!(sim::orders::len(unit), if shift { 2 } else { 1 });
        if shift {
            assert!(matches!(
                sim::orders::slot(unit, 1),
                sim::Order::Move { .. }
            ));
        } else {
            assert_ne!(unit.order, old);
        }
        assert_eq!(sim::transport::reserved(&world, ship), 0);
    }
}

#[test]
fn ferry_opening_between_events_keeps_move() {
    use bevy::window::SystemCursorIcon as Icon;
    let (mut s, mut world, ship) = ferry_scene(0);
    let pos = world.unit(ship).unwrap().pos;
    s.mouse(MouseButton::Right, Pressed);
    let ferry = &mut world.units[ship.index as usize];
    ferry.order = sim::Order::Idle;
    ferry.rally = Some(Map::tile_center(32, 27));
    update_ferry(&mut s, &world);
    assert_cursor(&s, Icon::Pointer);
    s.mouse(MouseButton::Right, Released);
    assert_los_move(&s, pos.x.to_num(), pos.y.to_num());
    assert_eq!(
        s.app.world().resource::<MarkerRes>().pending_arrows().len(),
        1
    );
}

#[test]
fn ferry_closing_between_events_keeps_old_order() {
    use bevy::window::SystemCursorIcon as Icon;
    for leave_ray in [false, true] {
        let (mut s, mut world, ship) = ferry_scene(0);
        let ferry = &mut world.units[ship.index as usize];
        ferry.order = sim::Order::Idle;
        ferry.rally = Some(Map::tile_center(32, 27));
        update_ferry(&mut s, &world);
        assert_cursor(&s, Icon::Pointer);
        s.app.world_mut().resource_mut::<OrderModes>().attack = true;
        s.mouse(MouseButton::Right, Pressed);
        assert!(!s.app.world().resource::<OrderModes>().attack);
        assert!(s.commands().is_empty());
        let ferry = &mut world.units[ship.index as usize];
        ferry.rally = None;
        if leave_ray {
            ferry.pos = Map::tile_center(36, 24);
        }
        update_ferry(&mut s, &world);
        assert_cursor(&s, Icon::Default);
        s.mouse(MouseButton::Right, Released);
        assert!(s.commands().is_empty());
        assert!(s
            .app
            .world()
            .resource::<MarkerRes>()
            .pending_arrows()
            .is_empty());
        assert_eq!(sim::transport::reserved(&world, ship), 0);
        assert!(matches!(
            world.unit(s.a).unwrap().order,
            sim::Order::Move { .. }
        ));
    }
}

#[test]
fn ferry_board_capacity_and_rally_cell() {
    use bevy::window::SystemCursorIcon as Icon;
    let (mut s, mut world, ship) = ferry_scene(0);
    let ferry = &mut world.units[ship.index as usize];
    ferry.order = sim::Order::Idle;
    ferry.rally = Some(Map::tile_center(32, 27));
    update_ferry(&mut s, &world);
    assert_cursor(&s, Icon::Pointer);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.commands().is_empty());
    s.mouse(MouseButton::Right, Released);
    let commands = s.commands();
    assert!(matches!(
        commands.as_slice(),
        [Command::Board { units, target }] if units == &[s.a] && *target == ship
    ));
    assert!(s
        .app
        .world()
        .resource::<MarkerRes>()
        .pending_arrows()
        .is_empty());
    world.step(&commands);
    assert_eq!(sim::transport::reserved(&world, ship), 1);

    // Бронь не меняет курсор. Приказ второму юниту отсекается в ядре.
    update_ferry(&mut s, &world);
    assert_cursor(&s, Icon::Pointer);
    world.step(&[Command::Board {
        units: vec![s.b],
        target: ship,
    }]);
    assert_eq!(sim::transport::reserved(&world, ship), 1);
    assert!(matches!(world.unit(s.b).unwrap().order, sim::Order::Idle));

    let ferry = &mut world.units[ship.index as usize];
    ferry.passengers.push(s.b);
    world.units[s.b.index as usize].aboard = Some(ship);
    update_ferry(&mut s, &world);
    assert_cursor(&s, Icon::Default);
    s.mouse(MouseButton::Right, Pressed);
    s.mouse(MouseButton::Right, Released);
    assert!(matches!(s.commands().as_slice(), [Command::Move { .. }]));
    assert_eq!(
        s.app.world().resource::<MarkerRes>().pending_arrows().len(),
        1
    );
    world.units[ship.index as usize].add_transport = 1;
    update_ferry(&mut s, &world);
    assert_cursor(&s, Icon::Pointer);
    world.map.set_tag_both(65, 55, sim::map::TAG_BUILDING);
    update_ferry(&mut s, &world);
    assert_cursor(&s, Icon::Default);
}

#[test]
fn ferry_overlap_uses_attack_priority_and_rechecks_on_release() {
    use bevy::window::SystemCursorIcon as Icon;
    let (mut s, mut world, ship) = ferry_scene(0);
    let pos = world.unit(ship).unwrap().pos;
    let class = world.unit(ship).unwrap().class;
    let other = world.spawn(
        0,
        class,
        pos + sim::V2::new(sim::Fx::from_num(0.1), sim::Fx::ZERO),
    );
    world.units[other.index as usize].rally = Some(Map::tile_center(32, 27));
    update_ferry(&mut s, &world);
    // Ближний закрытый паром выигрывает выбор у доступного для входа.
    assert_cursor(&s, Icon::Default);
    s.mouse(MouseButton::Right, Pressed);
    s.mouse(MouseButton::Right, Released);
    assert_los_move(&s, pos.x.to_num(), pos.y.to_num());
    assert_eq!(
        s.app.world().resource::<MarkerRes>().pending_arrows().len(),
        1
    );
    s.app.insert_resource(MarkerRes::default());

    let ferry = &mut world.units[ship.index as usize];
    ferry.order = sim::Order::Idle;
    ferry.rally = Some(Map::tile_center(32, 27));
    update_ferry(&mut s, &world);
    assert_cursor(&s, Icon::Pointer);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.commands().is_empty());

    let enemy = world.spawn(1, class, pos);
    update_ferry(&mut s, &world);
    assert_cursor(&s, Icon::Crosshair);
    s.mouse(MouseButton::Right, Released);
    assert!(matches!(
        s.commands().as_slice(),
        [Command::Attack { units, target: sim::Target::Unit(id) }]
        if units == &[s.a] && *id == enemy
    ));
    assert!(s
        .app
        .world()
        .resource::<MarkerRes>()
        .pending_arrows()
        .is_empty());
    s.mouse(MouseButton::Right, Pressed);
    assert!(matches!(
        s.commands().as_slice(),
        [Command::Attack { target: sim::Target::Unit(id), .. }] if *id == enemy
    ));
    s.mouse(MouseButton::Right, Released);
    assert!(s.commands().is_empty());
}

#[test]
fn ferry_enemy_attack_on_press_and_hidden_target() {
    use bevy::window::SystemCursorIcon as Icon;
    let (mut s, world, ship) = ferry_scene(1);
    let pos = world.unit(ship).unwrap().pos;
    let (x, z) = (pos.x.to_num(), pos.y.to_num());
    assert_cursor(&s, Icon::Crosshair);
    s.mouse(MouseButton::Right, Pressed);
    assert!(matches!(
        s.commands().as_slice(),
        [Command::Attack { units, target: sim::Target::Unit(id) }]
        if units == &[s.a] && *id == ship
    ));
    s.mouse(MouseButton::Right, Released);
    assert!(s.commands().is_empty());
    assert!(s
        .app
        .world()
        .resource::<MarkerRes>()
        .pending_arrows()
        .is_empty());
    los_at(&mut s, x, z, false);
    assert_cursor(&s, Icon::Default);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.commands().is_empty());
    s.mouse(MouseButton::Right, Released);
    assert_los_move(&s, x, z);
}

#[test]
fn naval_mouse_and_hotkeys_route_to_real_commands() {
    let mut s = Scene::new();
    let mut world = s.app.world().resource::<NetRes>().world().unwrap().clone();
    for hz in 0..128 {
        for hx in 0..64 {
            world.map.set_tag_both(hx, hz, sim::map::TAG_WATER);
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
    let Ok(db) = sim::classgen::SpecDb::load(&root) else {
        return;
    };
    let classes = sim::classgen::build(&db);
    let mut add = |sid: &str| {
        let cl = classes.iter().find(|c| c.sid == sid).unwrap();
        let idx = world.classes.len() as u16;
        world.classes.push(cl.clone());
        idx
    };
    let ferry_class = add("ferry");
    let frigate_class = add("frigate");
    let ferry = world.spawn(0, ferry_class, Map::tile_center(27, 24));
    let frigate = world.spawn(0, frigate_class, Map::tile_center(20, 32));
    for u in &mut world.units {
        u.search_enemy = false;
        u.stand_ground = true;
    }
    let update = |s: &mut Scene, world: &sim::World| {
        let mut game = s.app.world_mut().resource_mut::<Game>();
        game.units = client::logic::view_units(world);
        game.kill = client::logic::kill_table(world);
        s.app
            .world_mut()
            .insert_resource(NetRes::for_test_world(world.clone()));
    };
    update(&mut s, &world);
    s.tap(&[ControlLeft, KeyQ]);
    assert_eq!(s.sel().current, [ferry, frigate]);
    s.click(27.5, 24.5);
    assert_eq!(s.sel().current, [ferry]);
    s.cursor(29.5, 23.5);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.commands().is_empty());
    s.mouse(MouseButton::Right, Released);
    assert!(matches!(s.commands().as_slice(), [Command::Move { units, .. }] if units == &[ferry]));
    s.cursor(34.5, 24.5);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.commands().is_empty());
    s.mouse(MouseButton::Right, Released);
    let cmd = s.commands();
    assert!(
        matches!(cmd.as_slice(), [Command::Landing {units,goal,dir}] if units == &[ferry] && goal.x < sim::Fx::from_num(32) && dir.x > sim::Fx::ZERO)
    );
    world.step(&cmd);
    for _ in 0..1600 {
        if world.unit(ferry).unwrap().rally.is_some() {
            break;
        }
        world.step(&[]);
    }
    let ship = world.unit(ferry).unwrap();
    assert!(
        ship.rally.is_some(),
        "pos {:?} facing {:?} order {:?}",
        ship.pos,
        ship.facing,
        ship.order
    );
    update(&mut s, &world);
    s.tap(&[KeyU]);
    assert!(s.commands().is_empty());
    let passenger = world.unit(s.b).unwrap();
    s.click(passenger.pos.x.to_num(), passenger.pos.y.to_num());
    assert_eq!(s.sel().current, [s.b]);
    s.cursor(ship.pos.x.to_num(), ship.pos.y.to_num());
    s.mouse(MouseButton::Right, Pressed);
    s.mouse(MouseButton::Right, Released);
    let cmd = s.commands();
    assert!(
        matches!(cmd.as_slice(), [Command::Board {units,target}] if units == &[s.b] && *target == ferry),
        "{cmd:?}"
    );
    world.step(&cmd);
    for _ in 0..1200 {
        if world.unit(s.b).unwrap().aboard.is_some() {
            break;
        }
        world.step(&[]);
    }
    assert_eq!(world.unit(s.b).unwrap().aboard, Some(ferry));
    update(&mut s, &world);
    let ship = world.unit(ferry).unwrap();
    s.click(ship.pos.x.to_num(), ship.pos.y.to_num());
    assert_eq!(s.sel().current, [ferry]);
    s.tap(&[KeyU]);
    let cmd = s.commands();
    assert!(matches!(cmd.as_slice(), [Command::UnloadAll {units}] if units == &[ferry]));
    world.step(&cmd);
    for _ in 0..600 {
        if !world.unit(s.b).unwrap().is_inside() {
            break;
        }
        world.step(&[]);
    }
    assert!(!world.unit(s.b).unwrap().is_inside());
    world.set_resources(0, [100_000; sim::NUM_RESOURCES]);
    let enemy = world.spawn(1, frigate_class, Map::tile_center(25, 32));
    update(&mut s, &world);
    s.click(20.5, 32.5);
    s.cursor(25.5, 32.5);
    s.mouse(MouseButton::Right, Pressed);
    let cmd = s.commands();
    assert!(
        matches!(cmd.as_slice(), [Command::Attack {units,target:sim::Target::Unit(id)}] if units == &[frigate] && *id == enemy)
    );
    world.step(&cmd);
    for _ in 0..900 {
        if world.unit(frigate).unwrap().strike_seq != 0 {
            break;
        }
        world.step(&[]);
    }
    let ship = world.unit(frigate).unwrap();
    assert_ne!(
        ship.strike_seq, 0,
        "order {:?}, facing {:?}",
        ship.order, ship.facing
    );
}

// В чистом checkout проверяем те же события на разреженной маске без
// центральной клетки. Коробку выбора клиент определяет по sid склада.
fn synthetic_store_classes(sid: &str) -> (Vec<sim::UnitClass>, Vec<BuildingClass>) {
    use sim::class::{MATERIAL_IRON, USAGE_PEASANT};

    let mut units = sim::scenario::m1_classes();
    let worker = &mut units[sim::scenario::CLASS_PIKEMAN as usize];
    worker.sid = "peatur".into();
    worker.usage = USAGE_PEASANT;
    let mut cannon = worker.clone();
    cannon.sid = "cannon".into();
    cannon.material = MATERIAL_IRON;
    units.push(cannon);

    let rows = match sid {
        "eursto" | "russto" => ["0100", "1010", "0100", "0001"],
        "tursto" => ["0110", "1001", "1001", "0110"],
        "spasto" => ["1110", "1001", "1101", "0111"],
        _ => panic!("Неизвестный склад: {sid}"),
    };
    let footprint = Footprint::from_mask(&rows.map(String::from));
    let mut store = BuildingClass::simple(sid, 10_000, footprint);
    store.buildtime = 1000;
    (units, vec![store])
}

fn store_world(sid: &str) -> (Scene, sim::World, BuildingId) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted");
    let units = dir.join("units.ron");
    let buildings = dir.join("buildings.ron");
    let (units, buildings) = if units.is_file() && buildings.is_file() {
        let units = sim::classgen::SpecDb::load(&units).unwrap();
        let buildings = sim::classgen::BuildingDb::load(&buildings).unwrap();
        (
            sim::classgen::build(&units),
            sim::classgen::build_buildings(&buildings),
        )
    } else {
        synthetic_store_classes(sid)
    };
    let mut world = sim::World::new(1, Map::open(64, 64), units).with_building_classes(buildings);
    let class = sim::classgen::building_index(&world.building_classes, sid).unwrap();
    let peasant = world
        .classes
        .iter()
        .position(|c| c.sid == "peatur")
        .unwrap() as u16;
    let worker = world.spawn(0, peasant, Map::tile_center(27, 30));
    let store = world
        .place_foundation(0, class, Map::tile_center(31, 30))
        .unwrap();
    let mut s = los_scene();
    assert_eq!(worker, s.a);
    los_at(&mut s, 31.25, 30.75, true);
    show_store_world(&mut s, &world);
    (s, world, store)
}

fn show_store_world(s: &mut Scene, world: &sim::World) {
    let game = &mut *s.app.world_mut().resource_mut::<Game>();
    game.units = client::logic::view_units(world);
    game.buildings = client::logic::view_buildings(world);
    game.nodes = client::logic::view_nodes(world);
    game.kill = client::logic::kill_table(world);
    game.peasants = world.classes.iter().map(|c| c.is_peasant()).collect();
    game.class_sids = world.classes.iter().map(|c| c.sid.clone()).collect();
    game.building_usages = world.building_classes.iter().map(|c| c.usage).collect();
    game.teams = vec![0, 1];
    game.terrain.raise_building_pick_boxes(&mut game.buildings);
    game.terrain.raise_boxes(&mut game.units);
    s.app
        .world_mut()
        .insert_resource(NetRes::for_test_world(world.clone()));
}

#[test]
fn store_scene_picks_all_stages_and_repair() {
    use bevy::window::SystemCursorIcon as Icon;
    for (sid, cells, angle, edge) in [
        ("eursto", 5, 45_f32, 0.15),
        ("russto", 5, 45., 0.15),
        ("tursto", 8, 225., 0.85),
        ("spasto", 11, 135., 1.50),
    ] {
        let (mut s, mut world, store) = store_world(sid);
        let b = &world.buildings[store.index as usize];
        let class = &world.building_classes[b.class as usize];
        let anchor = b.anchor;
        let occupied = class.footprint.cells_at(anchor).collect::<Vec<_>>();
        assert_eq!(occupied.len(), cells, "{sid}");
        assert!(!occupied.contains(&anchor));
        let x = b.pos().x.to_num::<f32>();
        let z = b.pos().y.to_num::<f32>();
        let (sin, cos) = angle.to_radians().sin_cos();
        // На перспективном луче верх корпуса смещается относительно
        // точки на земле. За край выходим с запасом на эту проекцию.
        for delta in [-0.02, 0.12] {
            let at = (x + cos * (edge + delta), z - sin * (edge + delta));
            s.cursor(at.0, at.1);
            assert_cursor(
                &s,
                if delta < 0. {
                    Icon::Cell
                } else {
                    Icon::Default
                },
            );
            s.mouse(MouseButton::Right, Pressed);
            s.mouse(MouseButton::Right, Released);
            if delta < 0. {
                assert!(
                    matches!(s.commands().as_slice(), [Command::Build { target, .. }] if *target == store)
                );
            } else {
                assert_los_move(&s, at.0, at.1);
            }
        }
        for stage in 0..=4 {
            let b = &mut world.buildings[store.index as usize];
            b.built = stage == 4;
            b.hp = match stage {
                0 => 10,
                4 => 9999,
                _ => stage * 2500 + 1,
            };
            b.build_progress = if b.built {
                sim::Fx::ONE
            } else {
                sim::Fx::from_num(b.hp) / sim::Fx::from_num(10000)
            };
            if !b.built {
                assert_eq!(b.build_stage(), stage as u8);
            }
            show_store_world(&mut s, &world);
            for hz in anchor.1 - 4..=anchor.1 + 4 {
                for hx in anchor.0 - 4..=anchor.0 + 4 {
                    let tag = world.map.tag(hx, hz, sim::map::Layer::Buildings);
                    assert_eq!(
                        tag != sim::map::TAG_NONE,
                        occupied.contains(&(hx, hz)),
                        "{sid} {stage} {hx} {hz}"
                    );
                }
            }
            s.cursor(x, z);
            assert_cursor(&s, Icon::Cell);
            s.mouse(MouseButton::Right, Pressed);
            assert!(s.commands().is_empty());
            s.mouse(MouseButton::Right, Released);
            let cmds = s.commands();
            if stage == 4 {
                assert!(
                    matches!(cmds.as_slice(), [Command::Repair { units, target }] if units == &[s.a] && *target == store)
                );
            } else {
                assert!(
                    matches!(cmds.as_slice(), [Command::Build { units, target }] if units == &[s.a] && *target == store)
                );
            }
        }
        world.buildings[store.index as usize].hp = 10000;
        show_store_world(&mut s, &world);
        s.frame();
        assert_cursor(&s, Icon::Default);
        s.mouse(MouseButton::Right, Pressed);
        s.mouse(MouseButton::Right, Released);
        assert_los_move(&s, x, z);
    }
}

#[test]
fn store_scene_picks_overlap_and_retarget_on_release() {
    use bevy::window::SystemCursorIcon as Icon;
    let (mut s, mut world, store) = store_world("tursto");
    let x = 30.85;
    let z = 30.75;
    let worker = world.units[s.a.index as usize].class;
    let pos = sim::V2::new(sim::Fx::from_num(x), sim::Fx::from_num(z));
    let other = world.spawn(0, worker, pos);
    let tree = world.spawn_resource_node(sim::economy::RES_WOOD, pos, 10);
    s.app.world_mut().spawn((
        crate::envnodes::EnvNodeRef(tree),
        GlobalTransform::from_xyz(x, 0., z),
        crate::envnodes::EnvPickBox(client::logic::pick::HitBox::ENV),
        InheritedVisibility::VISIBLE,
    ));
    show_store_world(&mut s, &world);
    s.cursor(x, z);
    s.tap(&[KeyA]);
    assert_cursor(&s, Icon::Crosshair);
    s.mouse(MouseButton::Right, Pressed);
    assert_cursor(&s, Icon::Cell);
    assert!(s.commands().is_empty());
    assert!(!s.app.world().resource::<OrderModes>().attack);
    s.key(&[ShiftLeft], Pressed);
    s.mouse(MouseButton::Right, Released);
    assert!(
        matches!(s.commands().as_slice(), [Command::Enqueue { units, order: OrderRequest::Build { target } }] if units == &[s.a] && *target == store)
    );
    s.mouse(MouseButton::Right, Pressed);
    s.key(&[ShiftLeft], Released);
    s.mouse(MouseButton::Right, Released);
    assert!(matches!(s.commands().as_slice(), [Command::Build { target, .. }] if *target == store));

    s.mouse(MouseButton::Right, Pressed);
    world.units[other.index as usize].owner = 1;
    show_store_world(&mut s, &world);
    s.mouse(MouseButton::Right, Released);
    assert!(
        matches!(s.commands().as_slice(), [Command::Attack { target: sim::Target::Unit(id), .. }] if *id == other)
    );
    s.tap(&[KeyA]);
    s.key(&[ShiftLeft], Pressed);
    s.mouse(MouseButton::Right, Pressed);
    assert!(
        matches!(s.commands().as_slice(), [Command::Enqueue { order: OrderRequest::Attack { target: sim::Target::Unit(id) }, .. }] if *id == other)
    );
    assert!(!s.app.world().resource::<OrderModes>().attack);
    world.units[other.index as usize].owner = 0;
    show_store_world(&mut s, &world);
    s.mouse(MouseButton::Right, Released);
    assert!(s.commands().is_empty());
    s.key(&[ShiftLeft], Released);

    world.nodes[tree.index as usize].alive = false;
    let b = &mut world.buildings[store.index as usize];
    b.built = true;
    b.hp = 9500;
    b.build_progress = sim::Fx::ONE;
    show_store_world(&mut s, &world);
    s.frame();
    assert_cursor(&s, Icon::Default);
    s.mouse(MouseButton::Right, Pressed);
    s.mouse(MouseButton::Right, Released);
    assert_los_move(&s, x, z);
}

#[test]
fn store_scene_picks_rechecks_generation_and_resources() {
    use bevy::window::SystemCursorIcon as Icon;
    let (mut s, mut world, store) = store_world("tursto");
    let pos = world.buildings[store.index as usize].pos();
    let class = world.buildings[store.index as usize].class;
    s.cursor(pos.x.to_num(), pos.y.to_num());
    s.mouse(MouseButton::Right, Pressed);
    world.demolish_building(store);
    show_store_world(&mut s, &world);
    s.mouse(MouseButton::Right, Released);
    assert!(s.commands().is_empty());

    // Недострой оставляет руины с занятыми клетками на 30 секунд.
    for _ in 0..601 {
        world.step(&[]);
    }
    let second = world.place_foundation(0, class, pos).unwrap();
    show_store_world(&mut s, &world);
    s.mouse(MouseButton::Right, Pressed);
    world.demolish_building(second);
    for _ in 0..601 {
        world.step(&[]);
    }
    let third = world.place_foundation(0, class, pos).unwrap();
    assert_eq!(third.index, second.index);
    assert_ne!(third.generation, second.generation);
    show_store_world(&mut s, &world);
    s.mouse(MouseButton::Right, Released);
    assert!(matches!(s.commands().as_slice(), [Command::Build { target, .. }] if *target == third));

    s.mouse(MouseButton::Right, Pressed);
    world.demolish_building(third);
    let node = world.spawn_resource_node(sim::economy::RES_WOOD, pos, 10);
    show_store_world(&mut s, &world);
    s.mouse(MouseButton::Right, Released);
    assert_cursor(&s, Icon::Grab);
    assert!(matches!(s.commands().as_slice(), [Command::Gather { node: id, .. }] if *id == node));
    s.mouse(MouseButton::Right, Pressed);
    s.app
        .world_mut()
        .resource_mut::<Game>()
        .peasants
        .fill(false);
    s.mouse(MouseButton::Right, Released);
    assert_cursor(&s, Icon::Default);
    assert!(s.commands().is_empty());
}

#[test]
fn store_scene_picks_resume_build_in_world_without_second_payment() {
    let (mut s, mut world, store) = store_world("tursto");
    let pos = world.building(store).unwrap().pos();
    let click = |s: &mut Scene, world: &mut sim::World| {
        show_store_world(s, world);
        s.cursor(pos.x.to_num(), pos.y.to_num());
        s.mouse(MouseButton::Right, Pressed);
        assert!(s.commands().is_empty());
        s.mouse(MouseButton::Right, Released);
        let commands = s.commands();
        assert!(matches!(commands.as_slice(), [Command::Build { target, .. }] if *target == store));
        world.step(&commands);
    };
    let resources = world.resources(0);
    let count = world.buildings.len();
    click(&mut s, &mut world);
    let point = match world.unit(s.a).unwrap().order {
        sim::Order::Build { target, point, .. } if target == store => point,
        ref order => panic!("строитель не получил точку: {order:?}"),
    };
    click(&mut s, &mut world);
    assert!(
        matches!(world.unit(s.a).unwrap().order, sim::Order::Build { point: p, .. } if p == point)
    );
    for _ in 0..2 {
        let hp = world.building(store).unwrap().hp;
        world.step(&[Command::Stop { units: vec![s.a] }]);
        click(&mut s, &mut world);
        for _ in 0..300 {
            if world.building(store).unwrap().hp > hp {
                break;
            }
            world.step(&[]);
        }
        assert!(world.building(store).unwrap().hp > hp);
    }
    assert_eq!(world.resources(0), resources);
    assert_eq!(world.buildings.len(), count);
}

#[test]
fn attack_input_musketeer_ignores_range_on_press_and_shift_a() {
    use bevy::window::SystemCursorIcon as Icon;
    let (mut s, mut world, _) = store_world("tursto");
    let musketeer = world
        .classes
        .iter()
        .position(|c| c.sid == "musketeer")
        .unwrap() as u16;
    world.units[s.a.index as usize].class = musketeer;
    let pos = world.unit(s.a).unwrap().pos;
    let enemy = world.spawn(1, musketeer, Map::tile_center(35, 30));
    let x = pos.x.to_num::<f32>() + 7.5;
    let z = pos.y.to_num::<f32>();
    los_at(&mut s, x, z, true);
    s.tap(&[ShiftLeft, KeyA]);
    assert!(!s.app.world().resource::<OrderModes>().attack);
    for distance in [7.49, 7.5, 7.51] {
        world.units[enemy.index as usize].pos.x = pos.x + sim::Fx::from_num(distance);
        show_store_world(&mut s, &world);
        s.cursor(pos.x.to_num::<f32>() + distance, z);
        assert_cursor(&s, Icon::Crosshair);
        s.tap(&[KeyA]);
        s.mouse(MouseButton::Right, Pressed);
        assert!(
            matches!(s.commands().as_slice(), [Command::Attack { units, target: sim::Target::Unit(id) }] if units == &[s.a] && *id == enemy)
        );
        assert!(!s.app.world().resource::<OrderModes>().attack);
        assert!(!s.app.world().resource::<OrderBrush>().is_active());
        s.mouse(MouseButton::Right, Released);
        assert!(s.commands().is_empty());
    }
}

#[test]
fn attack_input_unhittable_overlap_keeps_attack_move_and_shift_latch() {
    use bevy::window::SystemCursorIcon as Icon;
    let (mut s, mut world, _) = store_world("tursto");
    let cannon = world
        .classes
        .iter()
        .position(|c| c.sid == "cannon")
        .unwrap() as u16;
    let own = world.units[s.a.index as usize].class;
    let x = 35.;
    let z = 30.;
    let position = |dx, dz| sim::V2::new(sim::Fx::from_num(x + dx), sim::Fx::from_num(z + dz));
    let friendly = world.spawn(0, own, position(0.05, 0.8));
    world.spawn(1, cannon, position(0.2, 0.1));
    show_store_world(&mut s, &world);
    s.app.world_mut().resource_mut::<Game>().units[friendly.index as usize]
        .pick_box
        .min
        .2 = -1.;
    los_at(&mut s, x, z, true);
    s.cursor(x, z);
    assert_cursor(&s, Icon::Default);
    s.tap(&[KeyA]);
    s.key(&[ShiftLeft], Pressed);
    s.mouse(MouseButton::Right, Pressed);
    assert!(s.commands().is_empty());
    s.mouse(MouseButton::Right, Released);
    assert!(matches!(
        s.commands().as_slice(),
        [Command::Enqueue {
            order: OrderRequest::Move { attack: true, .. },
            ..
        }]
    ));
    assert!(s.app.world().resource::<OrderModes>().attack);
}
