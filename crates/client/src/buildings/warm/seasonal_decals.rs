use super::*;

/// Разовая работа при отсутствии записи класса в кэше. Заливка на GPU
/// и декодирование корпуса сюда не входят.
#[test]
#[ignore = "N-C133: время подготовки декали на локальных данных"]
fn seasonal_decal_cost() {
    use std::time::Instant;
    let dir = importer::find_game_dir(None).unwrap();
    let mut timings = [Vec::new(), Vec::new()];
    for n in 0..=50 {
        for side in [n % 2, 1 - n % 2] {
            let start = Instant::now();
            let mut pool = ImagePool::new(&dir, side != 0);
            let raw = parse_decal(&dir, "polbar", &mut pool).unwrap();
            std::hint::black_box((&raw, &pool));
            if n > 0 {
                timings[side].push(start.elapsed());
            }
        }
    }
    for (label, mut samples) in ["polbard", "polbardw"].into_iter().zip(timings) {
        samples.sort();
        println!("{label}: median {:?}, p95 {:?}", samples[25], samples[47]);
    }
}

#[test]
fn warm_and_immediate_paths_install_the_selected_dds_on_every_map() {
    let Ok(dir) = importer::find_game_dir(None) else {
        return;
    };
    let mut meshes = Assets::default();
    let mut images = Assets::default();
    let mut materials = Assets::default();
    // Ключи decals.lib:76–79,679–682,847–850. В последнем случае
    // даже летний материал не совпадает с именем декали.
    for (sid, summer, winter) in [
        ("polbar", "polbard", "polbardw"),
        ("ruscen", "ruscend", "ruscendw"),
        ("algaca", "turacad", "turacadw"),
    ] {
        let mut transforms = Vec::new();
        for snow in [false, true, false] {
            let name = if snow { winter } else { summer };
            let path = importer::decal::decal_texture(&dir, name).unwrap();
            let expected = decode_texture(&path, name).unwrap().data.unwrap();
            let job = Job {
                class: 0,
                light: true,
                stages: false,
            };
            let warm = warm_class(job, sid.into(), dir.clone(), false, snow);
            assert_eq!(
                warm.decal.as_ref().unwrap().texture,
                TextureKey::Decal(path)
            );
            // Как game_enter: новая карта получает новый кэш даже при том же классе.
            let mut res = BuildingRes::default();
            install_warmed(*warm, &mut res, &mut meshes, &mut images, &mut materials);
            let direct =
                build_now_decal(&dir, sid, snow, &mut meshes, &mut images, &mut materials).unwrap();
            for decal in [res.decals[&0].as_ref().unwrap(), &direct] {
                let mat = materials.get(&decal.material).unwrap();
                assert_eq!(mat.alpha_mode, AlphaMode::Blend);
                let texture = images
                    .get(mat.base_color_texture.as_ref().unwrap())
                    .unwrap();
                assert!(texture.data.as_ref().unwrap() == &expected, "{name}");
                assert!(matches!(texture.sampler, ImageSampler::Default));
                let mesh = meshes.get(&decal.mesh).unwrap();
                let pos = mesh
                    .attribute(Mesh::ATTRIBUTE_POSITION)
                    .unwrap()
                    .as_float3()
                    .unwrap();
                transforms.push((decal.angle, decal.offset, pos.to_vec()));
            }
        }
        assert!(transforms.windows(2).all(|p| p[0] == p[1]), "{sid}");
    }
}

/// Изолируем вклад текстуры. Одинаковые корпус, свет и снег для обеих
/// половин. Слева прежняя летняя декаль, справа зимняя.
#[test]
#[ignore = "N-C133: Vulkan и установленная игра"]
fn winter_decal_pair() {
    crate::render::vat_views::capture_views(1024, "_nc133.decal", |app| {
        app.add_systems(PostStartup, spawn_barracks);
    });
}

fn spawn_barracks(
    mut commands: Commands,
    mut camera: Single<&mut Projection, With<Camera3d>>,
    floor: Single<Entity, With<MeshMaterial3d<StandardMaterial>>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut standard: ResMut<Assets<StandardMaterial>>,
    mut materials: ResMut<Assets<TintedMaterial>>,
) {
    if let Projection::Orthographic(projection) = &mut **camera {
        projection.scale = 4.8;
    }
    commands.entity(*floor).despawn();
    let dir = importer::find_game_dir(None).unwrap();
    // tiles.mat:454–455. На обоих квадах повторяем один зимний узор.
    let snow = client::logic::season::tile_texture(&dir, "grass1_winter").unwrap();
    let plane = meshes.add(Plane3d::default().mesh().size(12., 32.));
    let snow_mat = standard.add(StandardMaterial {
        base_color_texture: Some(images.add(decode_texture(&snow, "grass1_winter").unwrap())),
        ..default()
    });
    let body = build_now_model(&dir, "polbar", 0, true, &mut meshes, &mut images).unwrap();
    let mat = tinted(
        &mut BuildingRes::default(),
        &mut materials,
        body.texture,
        body.surface,
        0,
    );
    let mut hall =
        sim::building::BuildingClass::simple("polbar", 1000, sim::building::Footprint::rect(3, 3));
    hall.roll_deg = 135; // objects/buildings/polbar.prop:122.
    let world =
        sim::World::new(1, sim::map::Map::open(64, 64), vec![]).with_building_classes(vec![hall]);
    for (x, winter) in [(-6., false), (6., true)] {
        commands.spawn((
            Mesh3d(plane.clone()),
            MeshMaterial3d(snow_mat.clone()),
            Transform::from_xyz(x, 0., 0.),
        ));
        let decal = build_now_decal(
            &dir,
            "polbar",
            winter,
            &mut meshes,
            &mut images,
            &mut standard,
        )
        .unwrap();
        let parent = commands
            .spawn((
                Mesh3d(body.mesh.clone()),
                MeshMaterial3d(mat.clone()),
                Transform::from_xyz(x, 0., 0.).with_rotation(building_rotation(&world, 0, 0)),
            ))
            .id();
        commands.spawn((
            Mesh3d(decal.mesh),
            MeshMaterial3d(decal.material),
            Transform::from_xyz(decal.offset.x, 0., decal.offset.y)
                .with_rotation(Quat::from_rotation_y(decal.angle)),
            NotShadowCaster,
            ChildOf(parent),
        ));
    }
}
