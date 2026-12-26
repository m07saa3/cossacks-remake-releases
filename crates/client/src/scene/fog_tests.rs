use super::*;
use crate::{
    envnodes::deposit_pits,
    fow::{self, relief_mesh},
    render::{water::HeightField, FogVeilRes},
};

fn hill(size: u32) -> HeightField {
    let mut map = sim::map::Map::open(size, size);
    for z in 0..=16 {
        for x in 0..=16 {
            let h = (4 - i32::max((x - 8_i32).abs(), (z - 8_i32).abs())).max(0);
            map.set_height(x, z, sim::Fx::from_num(h));
        }
    }
    map.set_height(1, 1, sim::Fx::from_num(-2));
    map.set_height(8, 8, sim::Fx::ZERO);
    map.set_height(9, 9, sim::Fx::ZERO);
    map.set_height(size as i32, size as i32, sim::Fx::from_num(2));
    HeightField::from_map(&map)
}

/// Контроль глубины: один и тот же холм, старая плоскость, новая поверхность,
/// выключенный туман. На каждый вариант приходится реальный проход Bevy.
#[test]
#[ignore = "нужен GPU, запуск отдельно с --exact"]
fn render_fog_over_hill() {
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
    install(&mut app, 320.);
    let field = hill(320);
    let mut image = Image::new_target_texture(1280, 720, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let w = app.world_mut();
    let target = w.resource_mut::<Assets<Image>>().add(image);
    w.spawn((
        Camera3d::default(),
        RenderTarget::Image(target.clone().into()),
        bevy::core_pipeline::tonemapping::Tonemapping::None,
        Msaa::Off,
        Transform::from_xyz(8., 13., 21.).looking_at(Vec3::new(8., 1., 8.), Vec3::Y),
    ));
    let grass = w
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color: Color::srgb(0.32, 0.52, 0.18),
            unlit: true,
            ..default()
        });
    let pits = deposit_pits(
        [(sim::economy::RES_GOLD, 0, 8.5, 8.5)].into_iter(),
        &[],
        None,
    );
    for chunk in ground_meshes(&field, &pits, &[], None, &GroundAtlases::default()) {
        if !chunk.masked {
            let mesh = w.resource_mut::<Assets<Mesh>>().add(chunk.mesh);
            w.spawn((Mesh3d(mesh), MeshMaterial3d(grass.clone())));
        }
    }
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
    std::fs::create_dir_all(&dir).unwrap();
    for label in ["before", "after", "slope", "off"] {
        if label == "after" {
            let start = Instant::now();
            let mesh = relief_mesh(&field, &pits).unwrap();
            println!(
                "fog mesh: {} vertices in {:?}",
                mesh.count_vertices(),
                start.elapsed()
            );
            let m = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
            app.world_mut().resource_mut::<SceneRes>().fog_surface = Some(m);
        } else if label == "slope" {
            // Неизвестный класс использует штатный обзор 20 тайлов.
            // Левая граница круга проходит по восточному склону x≈10.
            let mut sim = sim::World::new(1, sim::Map::open(320, 320), sim::scenario::m1_classes());
            sim.spawn(0, 0, sim::Map::tile_center(30, 8));
            let mut game = app.world_mut().resource_mut::<Game>();
            game.class_sids.push("fog_test_default".into());
            game.units = client::logic::view_units(&sim);
        } else if label == "off" {
            app.world_mut().resource_mut::<FowRes>().switch = Some(false);
        }
        for _ in 0..40 {
            app.update();
            std::thread::sleep(Duration::from_millis(10));
        }
        let t = Instant::now();
        for _ in 0..300 {
            app.update();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        app.world_mut()
            .spawn(Screenshot::image(target.clone()))
            .observe(save_to_disk(dir.join(format!("_nc130.{label}.png"))))
            .observe(move |ev: On<ScreenshotCaptured>| {
                let data = ev.image.data.as_ref().unwrap();
                let bright: usize = (220..500)
                    .map(|y| {
                        data[4 * (y * 1280 + 440)..4 * (y * 1280 + 840)]
                            .chunks_exact(4)
                            .filter(|p| p[..3] != [0; 3])
                            .count()
                    })
                    .sum();
                let row = (640..900)
                    .map(|x| data[4 * (330 * 1280 + x) + 1])
                    .collect::<Vec<_>>();
                tx.send((bright, row)).unwrap();
            });
        let (bright, row) = loop {
            app.update();
            if let Ok(n) = rx.try_recv() {
                break n;
            }
            assert!(t.elapsed() < Duration::from_secs(60));
        };
        println!(
            "{label}: {bright} non-black /112000, 300 frames + readback {:?}",
            t.elapsed()
        );
        if label == "after" {
            assert_eq!(bright, 0);
        } else if label == "slope" {
            let fow = app.world().resource::<FowRes>();
            assert!(!fow.shows_world(8., 8.));
            assert!(fow.shows_world(13., 8.));
            let ramp = row
                .iter()
                .copied()
                .filter(|&g| g > 1 && g < 131)
                .collect::<std::collections::BTreeSet<_>>();
            println!(
                "slope: G at x=640..899 by 20 px {:?}, levels {}",
                row.iter().step_by(20).collect::<Vec<_>>(),
                ramp.len()
            );
            assert!(row[..20].iter().all(|&g| g == 0));
            assert!(row[240..].iter().all(|&g| g >= 131));
            assert!(ramp.len() >= 4);
        } else {
            assert!(bright > 60_000);
        }
    }
}

fn map_veil(app: &mut App, hf: HeightField) {
    let mesh =
        relief_mesh(&hf, &default()).map(|m| app.world_mut().resource_mut::<Assets<Mesh>>().add(m));
    app.world_mut().resource_mut::<SceneRes>().fog_surface = mesh;
    app.insert_resource(ReliefRes(Some(Arc::new(hf))));
}

fn install(app: &mut App, size: f32) {
    let mut game = Game::new();
    game.map_w = size;
    game.map_h = size;
    game.side = Some(0);
    app.insert_resource(game)
        .init_resource::<SceneRes>()
        .init_resource::<ReliefRes>()
        .init_resource::<FowRes>()
        .init_resource::<FogVeilRes>()
        .init_resource::<crate::input::FiredShortcuts>()
        .init_resource::<crate::resbar::UiHover>()
        .add_systems(Update, fow::update);
}

#[test]
fn canvas_matches_terrain_edges_uv_and_saddle() {
    let flat = HeightField::from_map(&sim::map::Map::open(16, 16));
    assert!(relief_mesh(&flat, &default()).is_none());
    let mesh = relief_mesh(&hill(16), &default()).unwrap();
    let v = mesh
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .unwrap()
        .as_float3()
        .unwrap();
    assert_eq!(v.len(), 17 * 17);
    assert_eq!(v[0], [-8., 0., -8.]);
    assert_eq!(v[18], [-7., 0., -7.]); // под водой
    assert_eq!(v[17 * 17 - 1], [8., 2., 8.]);
    let bevy::mesh::VertexAttributeValues::Float32x2(uv) =
        mesh.attribute(Mesh::ATTRIBUTE_UV_0).unwrap()
    else {
        panic!()
    };
    for (p, uv) in v.iter().zip(uv) {
        assert_eq!(*uv, [(p[0] + 8.) / 16., (p[2] + 8.) / 16.]);
    }
    let i = 8 * 17 + 8;
    assert_eq!(
        mesh.indices()
            .unwrap()
            .iter()
            .skip((8 * 16 + 8) * 6)
            .take(6)
            .collect::<Vec<_>>(),
        [i, i + 17, i + 18, i, i + 18, i + 1]
    );
    let pits = deposit_pits(
        [(sim::economy::RES_GOLD, 0, 8.5, 8.5)].into_iter(),
        &[],
        None,
    );
    let mesh = relief_mesh(&hill(16), &pits).unwrap();
    let v = mesh
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .unwrap()
        .as_float3()
        .unwrap();
    assert!(
        v.contains(&[0.5, 1.5, 0.5]),
        "седловина над дроблёной чашей"
    );
}

#[test]
fn map_replacement_switch_and_observer_keep_mask_and_mesh_in_sync() {
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>();
    install(&mut app, 16.);
    fn state(app: &mut App) -> (AssetId<Mesh>, AssetId<Image>, Visibility) {
        app.update();
        let w = app.world_mut();
        let (m, v) = w.query::<(&Mesh3d, &Visibility)>().single(w).unwrap();
        let veil = w.resource::<FogVeilRes>();
        assert_eq!(veil.enabled, *v != Visibility::Hidden);
        (m.id(), veil.mask.as_ref().unwrap().id(), *v)
    }
    app.world_mut().resource_mut::<FowRes>().switch = Some(false);
    let plain = state(&mut app);
    assert_eq!(plain.2, Visibility::Hidden);
    assert_eq!(plain, state(&mut app));
    app.world_mut().resource_mut::<FowRes>().switch = Some(true);
    let start = state(&mut app);
    assert_eq!(start.2, Visibility::Inherited);
    let m = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(relief_mesh(&hill(16), &default()).unwrap());
    app.world_mut().resource_mut::<SceneRes>().fog_surface = Some(m);
    let raised = state(&mut app);
    assert_ne!(raised.0, start.0);
    assert_eq!(raised.1, start.1);
    assert_eq!(raised, state(&mut app));
    map_veil(&mut app, hill(16));
    let next = state(&mut app);
    assert_ne!(raised.0, next.0);
    assert_ne!(raised.1, next.1);
    app.world_mut().resource_mut::<Game>().side = Some(1);
    let opponent = state(&mut app);
    assert_eq!(next.0, opponent.0);
    assert_ne!(next.1, opponent.1);
    assert!(!app.world().resource::<FowRes>().ours(0));
    app.world_mut().resource_mut::<Game>().side = None;
    assert_eq!(state(&mut app).2, Visibility::Hidden);
}
