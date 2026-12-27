//! Повторяемая пара ракурсов одного и того же кадра VAT с теневым проходом.

use super::*;
use bevy::camera::{RenderTarget, ScalingMode};
use bevy::light::CascadeShadowConfigBuilder;
use bevy::mesh::MeshTag;
use bevy::render::view::screenshot::{save_to_disk, Screenshot};

fn spawn_views(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut materials: ResMut<Assets<VatMaterial>>,
    wrecks: Option<Res<WreckViews>>,
) {
    let dir = importer::find_game_dir(None).unwrap();
    let mut make =
        |part: BakedPart| part.into_batch(&mut meshes, &mut images, &mut buffers, &mut materials);
    if wrecks.is_some() {
        let model = bake_class(&dir, "cannon", 0, &load_shared(&dir, VAT_TEXTURE_LIMIT));
        // Четыре квадрата 512² по 2,5 тайла. Одинаковая проекция для сравнения фаз.
        let live = Transform::from_xyz(-3.75, 0., 0.).with_rotation(Quat::from_rotation_y(1.));
        for part in model.parts.unwrap() {
            let batch = make(part);
            let tf = batch
                .wheel
                .map_or(live, |w| live * w.attach(live.translation, live.rotation).0);
            commands.spawn((
                Mesh3d(batch.mesh),
                MeshMaterial3d(batch.material),
                MeshTag(0),
                batch.aabb,
                tf,
            ));
        }
        let (wreck, clip) = model.wreck.unwrap();
        let mut batch = make(wreck);
        let clip = clip.unwrap();
        for (x, age) in [(-1.25, 0.), (1.25, 0.4), (3.75, 2.)] {
            let slot = batch.alloc();
            let pose = clip.pose(123, age);
            batch.write(slot, crate::scene::vat_instance(Some(pose), 0.));
            commands.spawn((
                Mesh3d(batch.mesh.clone()),
                MeshMaterial3d(batch.material.clone()),
                MeshTag(slot),
                batch.aabb,
                Transform::from_xyz(x, 0., 0.).with_rotation(live.rotation),
            ));
        }
        buffers.get_mut(&batch.buffer).unwrap().set_data(batch.data);
    } else {
        let model = importer::load_unit(&dir, "pikeman").unwrap();
        let batch = make(bake_part(&model, "pikeman", VAT_TEXTURE_LIMIT).unwrap());
        for (x, yaw) in [(-0.8, 0.35), (0.8, 0.35 + std::f32::consts::PI)] {
            commands.spawn((
                Mesh3d(batch.mesh.clone()),
                MeshMaterial3d(batch.material.clone()),
                MeshTag(0),
                batch.aabb,
                Transform::from_xyz(x, 0., 0.).with_rotation(Quat::from_rotation_y(yaw)),
            ));
        }
    }
}

fn spawn_floor_and_light(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut floor: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(100., 100.))),
        MeshMaterial3d(floor.add(StandardMaterial {
            base_color: Color::srgb(0.38, 0.48, 0.35),
            ..default()
        })),
    ));
    commands.spawn((
        DirectionalLight {
            shadow_maps_enabled: true,
            illuminance: 8000.,
            ..default()
        },
        CascadeShadowConfigBuilder {
            num_cascades: 1,
            maximum_distance: 8.,
            ..default()
        }
        .build(),
        Transform::from_translation(crate::scene::SUN_DIR).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

/// Одинаковая модель в трёх временах N-C72. Камера и свет общие.
pub(crate) fn particle_models(
    mut game: ResMut<crate::game::Game>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut materials: ResMut<Assets<VatMaterial>>,
) {
    let dir = importer::find_game_dir(None).unwrap();
    let shared = load_shared(&dir, VAT_TEXTURE_LIMIT);
    for (sid, offset) in [("musketeer", -1.25), ("mortar", 0.6)] {
        let model = bake_class(&dir, sid, 0, &shared);
        let cycles = model.cycles.unwrap();
        let attack = cycles.attack;
        if sid == "musketeer" {
            let a = attack.unwrap();
            let track = cycles.muzzle_track.unwrap();
            let local = Vec3::from_array(track[a.start as usize])
                .lerp(Vec3::from_array(track[a.start as usize + 1]), 0.35);
            game.particles
                .attach_probe_muzzle(Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2) * local);
        }
        for part in model.parts.unwrap() {
            let mut batch = part.into_batch(&mut meshes, &mut images, &mut buffers, &mut materials);
            let slot = batch.alloc();
            if let Some(a) = attack {
                batch.write(slot, [[a.start as f32, a.len as f32, 0.35, 0.], [0.; 4]]);
                buffers.get_mut(&batch.buffer).unwrap().set_data(batch.data);
            }
            for x in [-4., 0., 4.] {
                let pose = Transform::from_xyz(x + offset, 0., 0.)
                    .with_rotation(Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2));
                let tf = batch
                    .wheel
                    .map_or(pose, |w| pose * w.attach(pose.translation, pose.rotation).0);
                commands.spawn((
                    Mesh3d(batch.mesh.clone()),
                    MeshMaterial3d(batch.material.clone()),
                    MeshTag(slot),
                    batch.aabb,
                    tf,
                ));
            }
        }
    }
}

#[test]
#[ignore = "N-C17a-10: GPU и установленные данные, снимок в asset-cache/reference"]
fn vat_two_views() {
    capture_views(768, "_vat_views", |app| {
        app.add_systems(Startup, spawn_views);
    });
}

#[derive(Resource)]
struct WreckViews;

#[test]
#[ignore = "N-C70b: GPU и установленные данные. Слева направо живая модель и три возраста обломка"]
fn vat_wreck_views() {
    capture_views(2048, "_nc70b", |app| {
        app.insert_resource(WreckViews)
            .add_systems(Startup, spawn_views);
    });
}

pub(crate) fn capture_views(width: u32, prefix: &str, setup: impl FnOnce(&mut App)) {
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
    )
    .add_plugins(VatRenderPlugin)
    .add_systems(Startup, spawn_floor_and_light);
    setup(&mut app);
    let mut image = Image::new_target_texture(width, 512, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let naval = prefix.starts_with("_naval");
    let focus = if prefix == "_naval_live" {
        Vec3::new(32., 1., 32.)
    } else {
        Vec3::Y * if naval { 1.0 } else { 0.55 }
    };
    app.world_mut().spawn((
        Camera3d::default(),
        Transform::from_translation(
            focus
                + if naval {
                    Vec3::new(0., 12., 16.)
                } else {
                    Vec3::new(0., 2.5, 4.)
                },
        )
        .looking_at(focus, Vec3::Y),
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::FixedVertical {
                viewport_height: if naval { 11. } else { 2.5 },
            },
            ..OrthographicProjection::default_3d()
        }),
        RenderTarget::Image(target.clone().into()),
    ));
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
    let file = dir.join(format!("{prefix}.{stamp}.png"));
    for i in 0..180 {
        app.update();
        if i == 60 {
            app.world_mut()
                .spawn(Screenshot::image(target.clone()))
                .observe(save_to_disk(file.clone()));
        }
        if i > 60 && file.is_file() {
            println!("{}", file.display());
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("Не получен снимок {prefix}");
}

#[test]
#[ignore = "GPU и локальные игровые модели"]
fn naval_views() {
    capture_views(2048, "_naval", |app| {
        app.add_systems(Startup, spawn_naval);
    });
}

fn spawn_naval(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut materials: ResMut<Assets<VatMaterial>>,
) {
    use client::logic::naval::Naval;
    let dir = importer::find_game_dir(None).unwrap();
    let shared = load_shared(&dir, VAT_TEXTURE_LIMIT);
    for (i, sid) in ["fishboat", "ferry", "ferry", "frigate"]
        .into_iter()
        .enumerate()
    {
        let model = bake_class(&dir, sid, 0, &shared);
        let mut parts = ClassParts {
            parts: model
                .parts
                .unwrap()
                .into_iter()
                .map(|part| part.into_batch(&mut meshes, &mut images, &mut buffers, &mut materials))
                .collect(),
        };
        let mut world = sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes());
        world.spawn(0, 0, sim::Map::tile_center(10, 10));
        let mut unit = client::logic::view_units(&world)[0];
        unit.naval = if sid == "ferry" {
            Naval::Ferry {
                surface: 0.,
                open: i == 2,
                opening: 0,
                loaded: false,
                boardable: i == 2,
            }
        } else {
            Naval::Ship {
                surface: 0.,
                fishing: sid == "fishboat",
            }
        };
        unit.walking = i == 0;
        let slot = parts.alloc();
        parts.write_ship(slot, crate::scene::vat_instance(None, 0.), unit, 1.4, None);
        let tf = Transform::from_xyz((i as f32 - 1.5) * 11., 0., 0.)
            .with_rotation(Quat::from_rotation_y(0.9));
        for batch in parts.parts {
            buffers.get_mut(&batch.buffer).unwrap().set_data(batch.data);
            commands.spawn((
                Mesh3d(batch.mesh),
                MeshMaterial3d(batch.material),
                MeshTag(slot),
                batch.aabb,
                tf,
            ));
        }
    }
}

#[test]
#[ignore = "GPU и локальные игровые модели"]
fn naval_live_views() {
    let dir = importer::find_game_dir(None).unwrap();
    let db = sim::classgen::SpecDb::load(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron"),
    )
    .unwrap();
    let classes = sim::classgen::build(&db);
    let classes = ["frigate", "ferry", "fishboat"]
        .map(|sid| classes.iter().find(|cl| cl.sid == sid).unwrap().clone());
    let mut map = sim::Map::open(64, 64);
    for x in 0..128 {
        for z in 0..128 {
            map.set_tag_both(x, z, sim::map::TAG_WATER);
        }
    }
    let mut world = sim::World::new(1, map, classes.into());
    world.set_resources(0, [100_000; sim::NUM_RESOURCES]);
    let attacker = world.spawn(0, 0, sim::Map::tile_center(28, 32));
    let target = world.spawn(1, 0, sim::Map::tile_center(36, 32));
    let ferry = world.spawn(0, 1, sim::Map::tile_center(18, 30));
    let wreck = world.spawn(0, 0, sim::Map::tile_center(47, 32));
    let mut game = Game::new();
    game.side = Some(0);
    game.class_sids = world.classes.iter().map(|cl| cl.sid.clone()).collect();
    game.interp.resync(client::logic::view_units(&world));
    world.units[wreck.index as usize].alive = false;
    world.step(&[
        sim::Command::Attack {
            units: vec![attacker],
            target: sim::Target::Unit(target),
        },
        sim::Command::Move {
            units: vec![ferry],
            goal: sim::Map::tile_center(24, 30),
            dir: sim::V2::ZERO,
            attack: false,
        },
    ]);
    for _ in 0..700 {
        game.interp
            .push_with_world(client::logic::view_units(&world), Some(&world));
        if world.unit(attacker).unwrap().strike_seq != 0 {
            break;
        }
        world.step(&[]);
    }
    assert!(world.unit(attacker).unwrap().strike_seq > 0);
    game.interp.cannon_facing(&world, 1.);
    game.interp.corpses.first_mut().unwrap().age = 27.;
    game.world_time = std::time::Duration::from_secs_f32(3.2);
    game.units = client::logic::view_units(&world);
    game.particles.emit_all(crate::particles::snapshot(&world));
    game.particles.advance(0.06);
    capture_views(2048, "_naval_live", |app| {
        app.insert_resource(crate::GameDirRes(Some(dir)))
            .insert_resource(NetRes::for_test_world(world))
            .insert_resource(game)
            .init_resource::<crate::input::SelRes>()
            .init_resource::<crate::fow::FowRes>()
            .init_resource::<crate::brushes::BrushSettings>()
            .init_resource::<crate::brushes::BrushRes>()
            .init_resource::<crate::scene::ReliefRes>()
            .init_resource::<crate::scene::SceneRes>()
            .init_resource::<crate::projectiles::ProjRes>()
            .init_resource::<crate::perfprobe::FrameProbe>()
            .add_systems(
                Update,
                (
                    setup_vat,
                    crate::scene::sync_units,
                    crate::scene::sync_corpses,
                    crate::scene::sync_shipyards,
                    crate::particles::sync,
                    upload_instances,
                )
                    .chain(),
            );
    });
}
