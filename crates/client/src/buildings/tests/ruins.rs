use super::*;

#[test]
#[ignore = "N-R1-d3: замер CPU в release на прогретых ассетах"]
fn ruin_decal_cost() {
    let mut w = world_with_roll(45);
    w.set_nation(0, 0);
    for x in 0..8 {
        for y in 0..8 {
            let id = w
                .place_building(0, 0, Map::tile_center(4 + 8 * x, 4 + 8 * y))
                .unwrap();
            w.damage_building(id, 1_000_000);
        }
    }
    assert_eq!(w.ruins().len(), 64);
    let empty = world_with_roll(45);
    let mut ecs = World::new();
    let game = Game::new();
    let assets = GameDirRes(Some(importer::find_game_dir(None).unwrap()));
    let mut meshes = Assets::default();
    let mut materials = Assets::default();
    let mut standard = Assets::default();
    let mut images = Assets::default();
    let mut res = BuildingRes::default();
    let mut update = |world: &sim::World, res: &mut BuildingRes| {
        sync_ruins(
            &mut ecs.commands(),
            res,
            world,
            &game,
            &assets,
            &crate::scene::ReliefRes(None),
            &mut meshes,
            &mut materials,
            &mut standard,
            &mut images,
        );
        ecs.flush();
    };
    update(&w, &mut res);
    update(&empty, &mut res);
    let decal = res.decals[&0].clone().unwrap();
    for enabled in [false, true, true, false] {
        res.decals.insert(0, enabled.then(|| decal.clone()));
        let start = std::time::Instant::now();
        for _ in 0..1000 {
            update(&w, &mut res);
            update(&empty, &mut res);
        }
        println!(
            "decal={enabled} 64 spawn+remove avg {:.4} ms",
            start.elapsed().as_secs_f64()
        );
    }
}

// Две стадии и удаление проходят тем же путём, что и при получении нового
// среза мира. Содержимое кэша подменено, чтобы тест работал без установки.
#[test]
fn ruin_decal_survives_stages_and_leaves_with_the_root() {
    let mut w = world_with_roll(30);
    w.set_nation(0, 0);
    let id = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    w.damage_building(id, 1_000_000);
    let mut res = BuildingRes::default();
    let mut meshes = Assets::<Mesh>::default();
    let mut materials = Assets::<TintedMaterial>::default();
    let mut images = Assets::<Image>::default();
    let mut std_materials = Assets::<StandardMaterial>::default();
    let decal = std_materials.add(StandardMaterial::default());
    res.decals.insert(
        0,
        Some(DecalAssets {
            mesh: meshes.add(decal_mesh(3.0)),
            material: decal.clone(),
            offset: Vec2::new(0.25, -0.5),
            angle: 0.9,
        }),
    );
    let surface = BuildingSurface {
        team_mask: true,
        light: None,
    };
    for stage in [sim::ruins::STAGE_RUBBLE_0, sim::ruins::STAGE_RUBBLE_1] {
        res.stage_models.insert(
            (0, 0, importer::BuildStage::Ruin(stage)),
            Some(StageAssets {
                body: BuildingAssets {
                    mesh: meshes.add(Cuboid::default()),
                    scale: 1.,
                    texture: None,
                    surface,
                },
                child: Some(ChildAssets {
                    mesh: meshes.add(Cuboid::default()),
                    texture: None,
                    surface,
                }),
            }),
        );
    }
    let game = Game::new();
    let mut ecs = World::new();
    let mut update = |ecs: &mut World, w: &sim::World, cache: &mut BuildingRes| {
        sync_ruins(
            &mut ecs.commands(),
            cache,
            w,
            &game,
            &GameDirRes(None),
            &crate::scene::ReliefRes(None),
            &mut meshes,
            &mut materials,
            &mut std_materials,
            &mut images,
        );
        ecs.flush();
    };
    update(&mut ecs, &w, &mut res);
    let (mark, parent, mat) = ecs
        .query_filtered::<(Entity, &ChildOf, &MeshMaterial3d<StandardMaterial>), With<BuildingDecalEnt>>()
        .single(&ecs)
        .expect("руине положена декаль с первой стадии");
    let root = parent.parent();
    assert_eq!(mat.0, decal);
    assert_eq!(
        ecs.get::<Transform>(mark).unwrap().translation,
        Vec3::new(0.25, 0., -0.5)
    );
    assert_eq!(
        ecs.get::<Transform>(root).unwrap().rotation,
        building_rotation(&w, 0, 0)
    );
    assert!(ecs.get::<BuildingRef>(root).is_none());
    let mesh = ecs.get::<Mesh3d>(root).unwrap().0.clone();
    for _ in 0..=sim::ruins::STAGE_0_TICKS {
        w.step(&[]);
    }
    update(&mut ecs, &w, &mut res);
    update(&mut ecs, &w, &mut res);
    assert_ne!(ecs.get::<Mesh3d>(root).unwrap().0, mesh);
    assert_eq!(ecs.get::<ChildOf>(mark).unwrap().parent(), root);
    assert_eq!(
        ecs.query_filtered::<Entity, With<BuildingDecalEnt>>()
            .single(&ecs)
            .unwrap(),
        mark
    );
    assert_eq!(
        ecs.query::<&MeshMaterial3d<TintedMaterial>>()
            .iter(&ecs)
            .count(),
        2
    );
    // Поздний вход на вторую стадию без доступного меша обломков.
    let mut joined = World::new();
    let mut late = BuildingRes {
        decals: res.decals.clone(),
        ..default()
    };
    update(&mut joined, &w, &mut late);
    let anchor = late.ruins[0].entity;
    assert!(joined.get::<Mesh3d>(anchor).is_none());
    assert_eq!(
        joined
            .query_filtered::<&ChildOf, With<BuildingDecalEnt>>()
            .single(&joined)
            .unwrap()
            .parent(),
        anchor
    );
    for _ in 0..=sim::ruins::STAGE_1_TICKS {
        w.step(&[]);
    }
    update(&mut ecs, &w, &mut res);
    update(&mut joined, &w, &mut late);
    for scene in [&mut ecs, &mut joined] {
        assert_eq!(
            scene
                .query_filtered::<Entity, With<GameEnt>>()
                .iter(scene)
                .count(),
            0
        );
    }
}

#[test]
#[ignore = "Внеэкранный Vulkan и данные локальной установки. Слева руина, справа контроль без декали"]
fn ruin_decal_pair() {
    capture_ruin_stage("_nr1d3.decal", sim::ruins::STAGE_RUBBLE_0, 14, None);
}

#[test]
#[ignore = "Вторая стадия при масштабе архивного кадра _nc9.q4.png"]
fn ruin_decal_second_pair() {
    capture_ruin_stage("_nr1d3.death2", sim::ruins::STAGE_RUBBLE_1, 12, None);
}

#[test]
#[ignore = "N-R1-h: вспышка поверх настоящих руин на Vulkan"]
fn ruin_flash_capture() {
    for ms in [20, 105, 200] {
        capture_ruin_stage(
            &format!("_nr1h.hall{ms}"),
            sim::ruins::STAGE_RUBBLE_0,
            14,
            Some(ms),
        );
    }
}

fn capture_ruin_stage(prefix: &str, stage: u8, spacing: i32, flash_ms: Option<u64>) {
    crate::render::vat_views::capture_views(1024, prefix, |app| {
        if let Some(ms) = flash_ms {
            app.insert_resource(Game::new())
                .init_resource::<crate::projectiles::ProjRes>()
                .init_resource::<crate::fow::FowRes>()
                .init_resource::<crate::scene::ReliefRes>()
                .add_systems(
                    Update,
                    (
                        move |mut t: ResMut<Time>| {
                            *t = Time::default();
                            t.advance_to(std::time::Duration::from_millis(ms));
                        },
                        crate::particles::sync,
                    )
                        .chain(),
                );
        }
        app.add_systems(
            Startup,
            move |mut commands: Commands,
                  mut camera: Single<(&mut Transform, &mut Projection), With<Camera3d>>,
                  mut meshes: ResMut<Assets<Mesh>>,
                  mut materials: ResMut<Assets<TintedMaterial>>,
                  mut standard: ResMut<Assets<StandardMaterial>>,
                  mut images: ResMut<Assets<Image>>| {
                let mut hall = BuildingClass::simple("polcen", 1000, Footprint::rect(3, 3));
                hall.roll_deg = 135;
                let mut w = sim::World::new(1, Map::open(64, 64), vec![])
                    .with_building_classes(vec![hall.clone(), hall]);
                w.set_nation(0, 0);
                for class in 0..2 {
                    let id = w
                        .place_building(0, class, Map::tile_center(10 + class as i32 * spacing, 10))
                        .unwrap();
                    w.damage_building(id, 1_000_000);
                }
                if stage == sim::ruins::STAGE_RUBBLE_1 {
                    for _ in 0..=sim::ruins::STAGE_0_TICKS {
                        w.step(&[]);
                    }
                }
                assert!(w.ruins().iter().all(|r| r.stage == stage));
                let pos = w.ruins()[0].pos();
                if flash_ms.is_some() {
                    commands.spawn(crate::particles::DeathFlash::new(
                        (pos.x.to_num(), pos.y.to_num()),
                        std::time::Duration::ZERO,
                    ));
                }
                camera.0.translation += Vec3::new(
                    pos.x.to_num::<f32>() + spacing as f32 * 0.5,
                    0.,
                    pos.y.to_num(),
                );
                if let Projection::Orthographic(p) = &mut *camera.1 {
                    p.scale = spacing as f32 / 2.5;
                }
                let mut res = BuildingRes::default();
                res.decals.insert(1, None);
                sync_ruins(
                    &mut commands,
                    &mut res,
                    &w,
                    &Game::new(),
                    &GameDirRes(Some(importer::find_game_dir(None).unwrap())),
                    &crate::scene::ReliefRes(None),
                    &mut meshes,
                    &mut materials,
                    &mut standard,
                    &mut images,
                );
                assert_eq!(res.ruins.len(), 2);
                assert!(res.decals[&0].is_some());
                assert!(
                    res.stage_models[&(0, 0, importer::BuildStage::Ruin(w.ruins()[0].stage))]
                        .is_some()
                );
            },
        );
    });
}
