use super::*;
use crate::{camera::Terrain, render::water::HeightField, scene::ReliefRes};
use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
use client::logic::{view_buildings, NodeView};
use sim::{
    building::{BuildingClass, Footprint},
    Map,
};
use std::sync::Arc;

fn hill() -> Arc<HeightField> {
    let mut map = Map::open(64, 64);
    for z in 0..=64 {
        for x in 0..=64 {
            map.set_height(x, z, sim::Fx::from_num((3 - (z - 32_i32).abs()).max(0)));
        }
    }
    Arc::new(HeightField::from_map(&map))
}

fn setup(app: &mut App) {
    let cls = BuildingClass::simple("denhou", 1000, Footprint::rect(4, 4));
    let mut world =
        sim::World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![cls]);
    world
        .place_building(0, 0, Map::tile_center(32, 32))
        .unwrap();
    let mut game = Game::new();
    game.buildings = view_buildings(&world);
    let b = &mut game.buildings[0];
    b.hp = 145;
    b.built = true;
    b.x = 32.;
    b.y = 32.;
    game.nodes.push(NodeView {
        id: sim::NodeId {
            index: 0,
            generation: 1,
        },
        alive: true,
        kind: sim::economy::RES_GOLD,
        art: 0,
        x: 37.,
        y: 32.,
        deposit: true,
        raised: false,
        field: None,
        hits: 100,
        stump: false,
        blocked: false,
    });
    let mut hud = WorldHudRes::default();
    hud.shapes.insert(
        0,
        (
            Aabb {
                min: [-1.5, 0., -0.5],
                max: [1.5, 1., 0.5],
            },
            0.,
        ),
    );
    let mut fow = FowRes::default();
    fow.fow.set_enabled(false);
    app.insert_resource(fow)
        .insert_resource(game)
        .insert_resource(hud)
        .insert_resource(GameDirRes(None))
        .init_resource::<Time>()
        .init_resource::<Assets<Image>>()
        .init_resource::<HudAtlasRes>()
        .add_systems(Update, (sync_hp_bars, sync_deposit_icons).chain());
}

fn eye() -> Transform {
    Transform::from_xyz(32., 16., 56.).looking_at(Vec3::new(32., 0., 32.), Vec3::Y)
}

fn positions(w: &World) -> [Vec2; 2] {
    let hud = w.resource::<WorldHudRes>();
    let bar = w.get::<Node>(hud.bars[0].ents[0]).unwrap();
    let icon = w.get::<Node>(hud.icons[&0].ent).unwrap();
    let px = |v| if let Val::Px(p) = v { p } else { panic!() };
    [
        Vec2::new(px(bar.left), px(bar.top)),
        Vec2::new(px(icon.left), px(icon.top)) + Vec2::splat(px(icon.width) * 0.5),
    ]
}

#[test]
fn bar_and_deposit_follow_same_height_as_building_on_reused_nodes() {
    let mut app = App::new();
    setup(&mut app);
    let camera = Camera {
        computed: ComputedCameraValues {
            target_info: Some(RenderTargetInfo {
                physical_size: UVec2::new(1280, 720),
                scale_factor: 1.,
            }),
            clip_from_view: Mat4::perspective_infinite_reverse_rh(0.5, 1280. / 720., 0.1),
            ..default()
        },
        ..default()
    };
    let tf = GlobalTransform::from(eye());
    app.world_mut()
        .spawn((Camera3d::default(), camera.clone(), tf));
    let hill = hill();
    for field in [None, Some(hill.clone()), Some(hill), None] {
        let relief = ReliefRes(field.clone());
        app.world_mut().resource_mut::<Game>().terrain = field
            .map(|hf| Terrain::new(hf.clone(), hf.range()))
            .unwrap_or_default();
        app.update();
        let [bar, icon] = positions(app.world());
        let project = |x, h| {
            camera
                .world_to_viewport(&tf, Vec3::new(x, relief.y(x, 32.) + h, 32.))
                .unwrap()
        };
        let p = project(32., 0.);
        let hud = app.world().resource::<WorldHudRes>();
        let metrics = hud::bar_metrics(
            &hud.shapes[&0].0,
            0.,
            px_per_tile(&camera, &tf, 1280., p.y).unwrap(),
        );
        assert_eq!(bar, Vec2::from(hud::bar_origin(p.into(), &metrics)));
        assert!(icon.abs_diff_eq(project(37., 2.), 1e-4));
    }
}

#[test]
fn enemy_bar_tracks_scout_sight_and_hidden_damage() {
    use std::time::Duration;
    let mut app = App::new();
    setup(&mut app);
    let mut world = sim::World::new(1, Map::open(64, 64), sim::scenario::m1_classes());
    world.spawn(0, 0, Map::tile_center(30, 32));
    {
        let mut game = app.world_mut().resource_mut::<Game>();
        game.side = Some(0);
        game.map_w = 64.;
        game.map_h = 64.;
        game.class_sids = vec!["test_scout".into()];
        game.units = client::logic::view_units(&world);
        game.buildings[0].owner = 1;
    }
    app.insert_resource(FowRes::default())
        .init_resource::<crate::scene::SceneRes>()
        .init_resource::<ReliefRes>()
        .init_resource::<crate::render::FogVeilRes>()
        .init_resource::<crate::input::FiredShortcuts>()
        .init_resource::<crate::resbar::UiHover>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .add_systems(
            Update,
            crate::fow::update
                .before(sync_hp_bars)
                .before(sync_deposit_icons),
        );
    let camera = Camera {
        computed: ComputedCameraValues {
            target_info: Some(RenderTargetInfo {
                physical_size: UVec2::new(1280, 720),
                scale_factor: 1.,
            }),
            clip_from_view: Mat4::perspective_infinite_reverse_rh(0.5, 1280. / 720., 0.1),
            ..default()
        },
        ..default()
    };
    app.world_mut()
        .spawn((Camera3d::default(), camera, GlobalTransform::from(eye())));

    let step = |app: &mut App, scout_x: f32, hp: i32, expected_visible: bool| {
        {
            let mut game = app.world_mut().resource_mut::<Game>();
            game.units[0].x = scout_x;
            game.buildings[0].hp = hp;
        }
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(100));
        app.update();
        assert_eq!(
            app.world().resource::<FowRes>().shows_world(32., 32.),
            expected_visible,
        );
    };
    step(&mut app, 1., 145, false);
    assert!(app.world().resource::<WorldHudRes>().bars.is_empty());
    step(&mut app, 30., 145, true);
    let bar = app.world().resource::<WorldHudRes>().bars[0].ents;
    let read = |app: &App| {
        let world = app.world();
        let visibility = *world.get::<Visibility>(bar[0]).unwrap();
        let sizes = bar.map(|e| world.get::<Node>(e).unwrap().width);
        (visibility, sizes)
    };
    let visible = read(&app);
    assert_eq!(visible.0, Visibility::Inherited);
    step(&mut app, 1., 145, false);
    assert_eq!(read(&app).0, Visibility::Hidden);
    step(&mut app, 1., 75, false);
    assert_eq!(read(&app), (Visibility::Hidden, visible.1));
    step(&mut app, 30., 75, true);
    assert_eq!(app.world().resource::<WorldHudRes>().bars[0].ents, bar);
    assert_eq!(read(&app).0, Visibility::Inherited);
    assert_ne!(read(&app).1, visible.1);
    step(&mut app, 1., 0, false);
    assert_eq!(read(&app).0, Visibility::Hidden);
}

#[test]
#[ignore = "requires Vulkan, use --exact"]
fn render_raised_bar() {
    use bevy::{
        camera::RenderTarget,
        render::{
            render_resource::{TextureFormat, TextureUsages},
            view::screenshot::{save_to_disk, Screenshot, ScreenshotCaptured},
        },
    };
    use std::time::{Duration, Instant};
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
    setup(&mut app);
    let w = app.world_mut();
    let mut image = Image::new_target_texture(1280, 720, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = w.resource_mut::<Assets<Image>>().add(image);
    w.spawn((
        Camera3d::default(),
        IsDefaultUiCamera,
        RenderTarget::Image(target.clone().into()),
        bevy::core_pipeline::tonemapping::Tonemapping::None,
        Msaa::Off,
        eye(),
    ));
    // Один и тот же силуэт и камера. Меняется лишь высота для HUD.
    for (y, h, xspan, color) in [(2.5, 1., 9., 0.21), (3.5, 1., 3., 0.55)] {
        let mesh = w
            .resource_mut::<Assets<Mesh>>()
            .add(Cuboid::new(xspan, h, 1.));
        let material = w
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                base_color: Color::srgb(color, color, color),
                unlit: true,
                ..default()
            });
        w.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(material),
            Transform::from_xyz(32., y, 32.),
        ));
    }
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
    std::fs::create_dir_all(&dir).unwrap();
    let hf = hill();
    for label in ["before", "after"] {
        if label == "after" {
            app.world_mut().resource_mut::<Game>().terrain = Terrain::new(hf.clone(), hf.range());
        }
        for _ in 0..40 {
            app.update();
            std::thread::sleep(Duration::from_millis(10));
        }
        let start = Instant::now();
        for _ in 0..300 {
            app.update();
        }
        println!(
            "{label}: {:?} in {:?} / 300 frames",
            positions(app.world()),
            start.elapsed()
        );
        let (tx, rx) = std::sync::mpsc::channel();
        app.world_mut()
            .spawn(Screenshot::image(target.clone()))
            .observe(save_to_disk(dir.join(format!("_nc131.{label}.png"))))
            .observe(move |_: On<ScreenshotCaptured>| {
                tx.send(()).unwrap();
            });
        while rx.try_recv().is_err() {
            app.update();
            assert!(start.elapsed() < Duration::from_secs(60));
        }
    }
}
