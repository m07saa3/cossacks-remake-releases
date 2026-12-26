use super::*;
use crate::camera::{cursor_ground, ground_offset, FOV_Y};
use crate::game::Game;
use crate::order_feedback::Press;
use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
use client::logic::{fow::Fow, orders, select, view_units};
use sim::{scenario, Command, Fx, Map, OrderRequest, V2};

fn map_with(h: impl Fn(i32, i32) -> f32) -> Map {
    let mut map = Map::open(64, 64);
    for z in 0..=64 {
        for x in 0..=64 {
            map.set_height(x, z, Fx::from_num(h(x, z)));
        }
    }
    map
}

fn terrain(map: &Map) -> Terrain {
    let hf = Arc::new(HeightField::from_map(map));
    Terrain::new(hf.clone(), hf.range())
}

fn view(eye: Vec3, target: Vec3) -> (Camera, GlobalTransform) {
    let camera = Camera {
        computed: ComputedCameraValues {
            target_info: Some(RenderTargetInfo {
                physical_size: UVec2::new(1280, 720),
                scale_factor: 1.,
            }),
            clip_from_view: Mat4::perspective_infinite_reverse_rh(FOV_Y, 1280. / 720., 0.1),
            ..default()
        },
        ..default()
    };
    (
        camera,
        Transform::from_translation(eye)
            .looking_at(target, Vec3::Y)
            .into(),
    )
}

#[test]
fn flat_camera_and_empty_world_preserve_projection() {
    let target = Vec3::new(32., 0., 32.);
    let (camera, tf) = view(target + Vec3::new(0., 20., ground_offset(20.)), target);
    for field in [Terrain::default(), terrain(&Map::open(64, 64))] {
        for pixel in [
            Vec2::ZERO,
            Vec2::new(1279., 0.),
            Vec2::new(0., 719.),
            Vec2::new(1279., 719.),
            Vec2::new(640., 360.),
        ] {
            let old = cursor_ground(&camera, &tf, pixel).unwrap();
            assert_eq!(field.cursor(&camera, &tf, pixel), Some(old));
        }
    }
}

#[test]
fn elevated_selection_and_editor_snap_follow_the_screen_ray() {
    let map = map_with(|_, _| 3.);
    let mut game = Game::new();
    game.map_w = 64.;
    game.map_h = 64.;
    game.terrain = terrain(&map);
    let target = Vec3::new(32., 0., 32.);
    let (camera, tf) = view(target + Vec3::new(0., 20., ground_offset(20.)), target);
    let center = Vec2::new(640., 360.);
    let hit = game.terrain.ray(&camera, &tf, center).unwrap();
    let old = cursor_ground(&camera, &tf, center).unwrap();
    assert!((hit.ground.2 - old.1 - 4.801).abs() < 0.0001);
    let point = Vec3::new(35.81, 3., 37.71);
    let pixel = camera.world_to_viewport(&tf, point).unwrap();
    let ray = game.terrain.ray(&camera, &tf, pixel).unwrap();
    assert!(Vec3::from(ray.ground).distance(point) < 0.0001);
    assert_eq!(
        crate::editor::place_pos(&camera, &tf, pixel, &game, true),
        Some((35.75, 37.75))
    );
    let mut world = sim::World::new(5, map, scenario::m1_classes());
    let id = world.spawn(
        0,
        scenario::CLASS_PIKEMAN,
        V2::new(Fx::from_num(point.x), Fx::from_num(point.z)),
    );
    let mut units = view_units(&world);
    assert_eq!(select::click_pick_own(&units, 0, ray), None);
    game.terrain.raise_boxes(&mut units);
    assert_eq!(select::click_pick_own(&units, 0, ray), Some(id));
    let mut fog = Fow::new(64., 64.);
    fog.set_enabled(false);
    assert_eq!(select::click_pick_any(&units, ray, &fog), Some(id));
    assert!(!units[0].pick_box.hits(ray, (point.x, point.z - 2.)));
}

#[test]
fn slope_move_and_rally_use_the_hit_before_formation_offsets() {
    let map = map_with(|_, z| (z as f32 - 2.) * 0.5);
    let field = terrain(&map);
    let origin = Vec3::new(4., 6., 10.);
    let d = Vec3::new(0., -1., -1.);
    let p = field.hit(origin, d).unwrap();
    assert_eq!(p, Vec3::new(4., 2., 6.));
    let (camera, tf) = view(origin, p);
    let pixel = Vec2::new(640., 360.);
    // Тот же путь, что у orders_system, включая реальный Window, камеру
    // и обе ветки чтения клика. Окно на рабочем столе не создаётся.
    use bevy::ecs::system::RunSystemOnce;
    let mut scene = bevy::prelude::World::new();
    let mut window = Window::default();
    window.resolution.set(1280., 720.);
    window.set_cursor_position(Some(pixel));
    scene.spawn(window);
    scene.spawn((Camera3d::default(), camera, tf));
    let mut game = Game::new();
    game.terrain = field;
    game.map_w = 64.;
    game.map_h = 64.;
    scene.insert_resource(game);
    let (ray, at) = scene
        .run_system_once(
            move |windows: Query<&Window>,
                  cam: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
                  game: Res<Game>| {
                let ray = crate::input::cursor_ray(&windows, &cam, &game).unwrap();
                let at = crate::input::cursor_world(&windows, &cam, &game).unwrap();
                let (camera, tf) = cam.single().unwrap();
                assert_eq!(
                    game.terrain.wall_cursor(camera, tf, pixel, (64., 64.)),
                    Some(at)
                );
                assert_eq!(
                    crate::editor::place_pos(camera, tf, pixel, &game, false),
                    Some(at)
                );
                (ray, at)
            },
        )
        .unwrap();
    assert!(Vec3::from(ray.ground).distance(p) < 1e-5);
    assert_eq!(at, (ray.ground.0, ray.ground.2));
    let press = Press {
        at,
        ray,
        attack: false,
        dir_lock: false,
        locked_front: None,
        map_size: (64., 64.),
        use_stretch_radius: false,
    };
    let mut world = sim::World::new(1, map, scenario::m1_classes());
    let id = world.spawn(0, scenario::CLASS_PIKEMAN, Map::tile_center(10, 6));
    let units = view_units(&world);
    let expected = V2::new(Fx::from_num(at.0), Fx::from_num(at.1));
    let cmd = orders::release_brush(&[id], at, false, false, false, || panic!()).unwrap();
    let mut fog = Fow::new(64., 64.);
    fog.set_enabled(false);
    assert!(orders::spawns_move_arrow(
        &cmd,
        &units,
        &[],
        &[],
        press.ray,
        false,
        &fog
    ));
    assert!(!orders::spawns_move_arrow(
        &cmd,
        &units,
        &[],
        &[],
        press.ray,
        true,
        &fog
    ));
    assert!(matches!(orders::rally_command(&[],at), Command::SetRally{pos,..} if pos==expected));
    let queued = press.commands(cmd.clone(), &units, &[], (8., 6.), true);
    assert!(
        matches!(&queued[..],[Command::Enqueue{order: OrderRequest::Move{goal,..},..}] if *goal==expected)
    );
    let cmds = press.commands(cmd, &units, &[], at, false);
    assert!(matches!(&cmds[..],[Command::Move{goal,..}] if *goal==expected));
    world.step(&cmds);
    for _ in 0..180 {
        world.step(&[]);
    }
    let pos = world.unit(id).unwrap().pos;
    assert!(
        Vec2::new(pos.x.to_num(), pos.y.to_num()).distance(Vec2::from(at)) < 0.75,
        "{pos:?}"
    );
}

#[test]
#[ignore = "N-C129: cargo test --release -p client --bin cossacks-remake terrain_pick_cost -- --ignored --nocapture"]
fn terrain_pick_cost() {
    use std::{hint::black_box, time::Instant};
    let map = map_with(|x, z| ((x * 3 + z * 5) % 17) as f32 * 0.5 - 4.);
    let field = terrain(&map);
    let focus = Vec3::new(32., 0., 32.);
    let (camera, tf) = view(focus + Vec3::new(0., 20., ground_offset(20.)), focus);
    let mut world = sim::World::new(1, map, scenario::m1_classes());
    world.spawn(0, scenario::CLASS_PIKEMAN, Map::tile_center(1, 1));
    let mut units = vec![view_units(&world)[0]; 20_000];
    for (i, u) in units.iter_mut().enumerate() {
        u.x = (i % 64) as f32 + 0.25;
        u.y = (i / 64 % 64) as f32 + 0.5;
    }
    let start = Instant::now();
    for _ in 0..200 {
        field.raise_boxes(black_box(&mut units));
    }
    let boxes_us = start.elapsed().as_secs_f64() * 1e6 / 200.;
    let start = Instant::now();
    for i in 0..200_000 {
        let pixel = Vec2::new((i % 1280) as f32, (i * 7 % 720) as f32);
        black_box(field.ray(&camera, &tf, pixel));
    }
    eprintln!(
        "20k boxes {boxes_us:.1} us, ray {:.3} us",
        start.elapsed().as_secs_f64() * 1e6 / 200_000.
    );
}

#[test]
fn sampled_ridge_occludes_but_one_between_samples_does_not() {
    let narrow = terrain(&map_with(|_, z| if z == 8 { 4. } else { 0. }));
    let broad = terrain(&map_with(|_, z| if (7..=9).contains(&z) { 4. } else { 0. }));
    for sign in [1., -1.] {
        let eye = Vec3::new(7., 5., 8. - sign * 3.);
        let dir = Vec3::new(0., -0.5, sign).normalize();
        // N-C129 §3.3. Оба отсчёта по сторонам узкой вершины выше земли.
        // При движении к +Z это 6,789 и 8,578, а не пересечение в 7,889.
        let far = narrow.hit(eye, dir).unwrap();
        assert!(
            far.distance(Vec3::new(7., 0., 8. + sign * 7.)) < 1e-5,
            "{far}"
        );
        let near = broad.hit(eye, dir).unwrap();
        assert!(near.distance(Vec3::new(7., 4., 8. - sign)) < 1e-5, "{near}");
    }
}

#[test]
fn exact_height_reverses_the_sign_and_continues_refinement() {
    let field = terrain(&map_with(|_, z| match z {
        5 => 4.,
        6 => 5.,
        _ => 0.,
    }));
    let eye = Vec3::new(7., 6., 7.);
    let dir = Vec3::new(0., -1., -1.).normalize();
    // На t=2 луч точно совпадает с наклонной гранью. После разворота
    // следующие уточнения идут вперёд до t≈4 (N-C129 §3.3 и §8 п.4).
    let hit = field.hit(eye, dir).unwrap();
    assert!(hit.distance(eye + dir * 4.) < 1e-6, "{hit}");
    assert_eq!(hit.z.floor(), 4.);
    assert!(hit.y > field.height(hit.x, hit.z) + 2.);
}

#[test]
fn sign_is_determined_at_origin_before_skipping_empty_space() {
    let field = terrain(&map_with(|_, _| 1.));
    // Первая проба после пропуска 4 тайлов попадает точно на плоскость.
    // Знак остаётся положительным, поскольку P₀ выше неё.
    let high = Vec3::new(7., 5., 7.);
    let hit = field.hit(high, Vec3::NEG_Y).unwrap();
    assert!(hit.distance(Vec3::new(7., 1., 7.)) < 1e-6, "{hit}");
    // Если сам P₀ уже на ней, начальный знак отрицателен. После
    // первого разворота уточнение пройдёт целиком вперёд.
    let level = Vec3::new(7., 1., 7.);
    let hit = field.hit(level, Vec3::NEG_Y).unwrap();
    assert!(hit.distance(Vec3::new(7., -1., 7.)) < 1e-6, "{hit}");
}

#[test]
fn diagonal_matches_rendered_triangles_and_bottom_is_pickable() {
    let field = terrain(&map_with(|x, z| if (x, z) == (3, 3) { 4. } else { -2. }));
    for (x, z, y) in [
        (2.5, 2.5, 1.),
        (2.75, 2.25, -0.5),
        (2.25, 2.75, -0.5),
        (64., 64., -2.),
        (0., 0., -2.),
    ] {
        let hit = field.hit(Vec3::new(x, 10., z), Vec3::NEG_Y).unwrap();
        assert_eq!((hit.x, hit.z), (x, z));
        // Последний выполненный полушаг < 2e−7, на выходе Y не заменяется высотой поля.
        assert!((hit.y - y).abs() < 2e-7, "{hit}");
    }
}

#[test]
fn outside_and_invalid_rays_never_issue_a_command_at_zero() {
    let field = terrain(&map_with(|_, _| 1.));
    let origin = Vec3::new(32., 2., 32.);
    for direction in [Vec3::NAN, Vec3::X, Vec3::Y, Vec3::ZERO] {
        assert_eq!(field.hit(origin, direction), None);
    }
    assert_eq!(field.hit(Vec3::new(-1., 3., 2.), Vec3::NEG_Y), None);
    let entry = field
        .hit(Vec3::new(-1., 3., 2.), Vec3::new(1., -1., 0.))
        .unwrap();
    assert!(entry.distance(Vec3::new(1., 1., 2.)) <= 1e-7, "{entry}");
    let dir = Vec3::new(1., -1., 0.);
    let edge = Vec3::new(62., 3., 2.);
    assert_eq!(field.hit(edge, dir), Some(Vec3::new(64., 1., 2.)));
    assert_eq!(field.hit(edge + 0.001 * Vec3::X, dir), None);
    assert_eq!(field.hit(Vec3::NAN, Vec3::NEG_Y), None);
}

#[test]
fn gate_click_through_viewport_hits_elevated_box() {
    use sim::building::{BuildingClass, Footprint};
    let map = map_with(|_, _| 3.);
    let field = terrain(&map);
    let mut class = BuildingClass::simple("russga", 100, Footprint::from_mask(&[]));
    class.bgate = true;
    class.bwall = true;
    let mut world = sim::World::new(1, map, vec![]).with_building_classes(vec![class]);
    let id = world
        .place_building_forced(0, 0, Map::tile_center(20, 20))
        .unwrap();
    world.buildings[id.index as usize].variation = 14;
    let mut views = client::logic::view_buildings(&world);
    let b = &views[id.index as usize];
    let center = Vec3::new(b.x, 3., b.y);
    let (camera, tf) = view(center + Vec3::new(0., 12., 18.), center);
    let top = center + Vec3::new(0.9, 2.0, 0.0);
    let pixel = camera.world_to_viewport(&tf, top).unwrap();
    let ray = field.ray(&camera, &tf, pixel).unwrap();
    assert!(!b.contains((ray.ground.0, ray.ground.2)));
    assert_eq!(select::click_pick_building(&views, 0, ray), None);
    field.raise_building_pick_boxes(&mut views);
    assert_eq!(select::click_pick_building(&views, 0, ray), Some(id));
}
