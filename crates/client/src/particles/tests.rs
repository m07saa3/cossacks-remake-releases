use super::*;
use sim::{projectile::ProjectileImpact, weapon::*, Map, UnitId, V2};

#[test]
#[ignore = "M4-match-fx, Vulkan"]
fn gpu_fx() {
    use bevy::camera::RenderTarget;
    use bevy::render::view::screenshot::{save_to_disk, Screenshot};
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
    )
    .add_plugins(MaterialPlugin::<RibbonMaterial>::default())
    .init_resource::<ReliefRes>()
    .init_resource::<ProjRes>()
    .init_resource::<crate::worldfx::WorldFxRes>()
    .init_resource::<FowRes>()
    .insert_resource(crate::GameDirRes(Some(
        importer::find_game_dir(None).unwrap(),
    )))
    .add_systems(Update, (crate::worldfx::sync_building_smoke, sync).chain());
    let mut game = Game::new();
    let mut world = sim::World::new(1, Map::open(64, 64), sim::scenario::m1_classes())
        .with_building_classes(vec![sim::building::BuildingClass::simple(
            "ausbar",
            4300,
            sim::building::Footprint::rect(3, 4),
        )]);
    let root = Vec3::new(32., 0., 32.);
    let mut fow = client::logic::fow::Fow::new(64., 64.);
    fow.recompute([client::logic::fow::Source {
        x: 32.,
        y: 32.,
        dov: 40,
    }]);
    app.world_mut().resource_mut::<FowRes>().fow = fow;
    let mut image = Image::new_target_texture(
        1280,
        720,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        None,
    );
    image.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    app.world_mut().spawn((
        Camera3d::default(),
        Transform::from_translation(root + Vec3::new(0., 10., 16.)).looking_at(root, Vec3::Y),
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: bevy::camera::ScalingMode::FixedVertical {
                viewport_height: 17.,
            },
            ..OrthographicProjection::default_3d()
        }),
        RenderTarget::Image(target.clone().into()),
    ));
    let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
    let cube = meshes.add(Cuboid::new(3., 1.4, 3.));
    let floor = meshes.add(Plane3d::default().mesh().size(64., 64.));
    let wall = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            unlit: true,
            base_color: Color::srgb(0.39, 0.32, 0.24),
            ..default()
        });
    app.world_mut().spawn((
        Mesh3d(floor),
        MeshMaterial3d(wall.clone()),
        Transform::from_translation(root),
    ));
    for z in [24, 29, 34, 39] {
        for x in [23, 29, 35, 41] {
            world
                .place_building_forced(0, 0, Map::tile_center(x, z))
                .unwrap();
        }
    }
    game.buildings = client::logic::view_buildings(&world);
    let damaged = std::env::var("CR_FX_HOUSES").map_or(16, |n| n.parse::<usize>().unwrap());
    for (index, b) in game.buildings.iter_mut().enumerate() {
        b.hp = if index < damaged { 1 } else { b.maxhp };
        b.built = true;
        app.world_mut().spawn((
            Mesh3d(cube.clone()),
            MeshMaterial3d(wall.clone()),
            Transform::from_xyz(b.x, 0.7, b.y),
        ));
    }
    app.insert_resource(game)
        .insert_resource(crate::game::NetRes::for_test_world(world));
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
    let prefix = std::env::var("CR_FX_PREFIX").unwrap_or_else(|_| "current".into());
    for tick in 0..=700 {
        let mut game = app.world_mut().resource_mut::<Game>();
        game.tick = Some(tick);
        game.world_time = Duration::from_millis(tick * 50);
        app.update();
    }
    for mode in ["fire", "volley"] {
        if mode == "volley" {
            app.world_mut().resource_mut::<Game>().buildings.clear();
        }
        let mut intervals = Vec::new();
        let mut peak = 0;
        for i in 0..600 {
            let start = Instant::now();
            let mut game = app.world_mut().resource_mut::<Game>();
            game.world_time += Duration::from_millis(10);
            if mode == "volley" {
                if i % 200 == 0 {
                    game.particles.resync();
                    game.particles.emit_all((0..1200).map(|k| {
                        shot(
                            Kind::Musket,
                            Vec2::new(20. + (k % 48) as f32 * 0.5, 24. + (k / 48) as f32 * 0.65),
                        )
                    }));
                }
                game.particles.advance(0.01);
            }
            app.update();
            let count = app
                .world()
                .resource::<crate::worldfx::WorldFxRes>()
                .fire_count()
                + app.world().resource::<Game>().particles.live.len();
            peak = peak.max(count);
            if i >= 100 {
                intervals.push(start.elapsed().as_secs_f64() * 1000.);
            }
        }
        intervals.sort_by(f64::total_cmp);
        println!(
            "{mode} peak={peak} n={} p95={:.3} p99={:.3}",
            intervals.len(),
            intervals[474],
            intervals[494]
        );
        for ms in [20, 450, 2000] {
            let mut game = app.world_mut().resource_mut::<Game>();
            if mode == "volley" {
                game.particles.resync();
                game.particles.emit_all([shot(Kind::Musket, root.xz())]);
                game.particles.advance(ms as f32 * 0.001);
            } else {
                game.world_time = Duration::from_secs(41) + Duration::from_millis(ms);
            }
            app.update();
            let path = dir.join(format!("_m4fx.{prefix}.{mode}.{ms}.png"));
            app.world_mut()
                .spawn(Screenshot::image(target.clone()))
                .observe(save_to_disk(path));
            for _ in 0..15 {
                app.update();
            }
        }
    }
}

fn shot(kind: Kind, origin: Vec2) -> Emission {
    Emission {
        kind,
        origin,
        heading: Vec2::X,
        muzzle: None,
        cannon_slot: None,
    }
}

fn hit(class: u16) -> StrikeHit {
    StrikeHit {
        slot: 0,
        id: UnitId {
            index: 0,
            generation: 0,
        },
        class,
        x: 2.,
        y: 1.,
        at: 0.,
        muzzle_local: None,
        weapon_slot: 0,
        strike_seq: 1,
        facing: (1., 0.),
    }
}

#[test]
fn acl_uses_actual_slot_for_instant_events() {
    let mut w = sim::World::new(1, Map::open(8, 8), sim::scenario::m1_classes());
    let mut t = Timeline::default();
    let interp = client::logic::interp::Interp::new();
    let ground = |_, _| 0.0;
    t.strike(&w, &hit(0), &interp, None, ground);
    t.strike(&w, &hit(1), &interp, None, ground);
    assert_eq!(t.live.len(), 1);
    let other = w.classes[0].weapon.clone().unwrap();
    w.classes[1].weapons = vec![other, w.classes[1].weapon.clone().unwrap()];
    t.strike(&w, &hit(1), &interp, None, ground);
    assert_eq!(t.live.len(), 1);
    t.strike(
        &w,
        &StrikeHit {
            weapon_slot: 1,
            ..hit(1)
        },
        &interp,
        None,
        ground,
    );
    assert_eq!(t.live.len(), 2);
    assert!(t.live[1].event.heading.distance(Vec2::X) < 1e-6);
}

#[test]
fn musket_birth_uses_confirmed_pose_and_freezes_historical_point() {
    use client::logic::{interp::Interp, view_units};
    let mut w = sim::World::new(1, Map::open(8, 8), sim::scenario::m1_classes());
    w.spawn(0, 1, V2::from_int(2, 1));
    let mut interp = Interp::new();
    let mut units = view_units(&w);
    let h = StrikeHit {
        id: units[0].id,
        ..hit(1)
    };
    interp.resync(units.clone());
    units[0].x = 4.;
    units[0].strike_seq = h.strike_seq;
    interp.push(units);
    interp.facing[0] = 0.;
    let ground = |x, z| x + 2.0 * z;
    let mut t = Timeline::default();
    t.strike(&w, &h, &interp, None, ground);
    t.strike(&w, &h, &interp, Some(0.5), ground);
    let historical = Vec3::new(3., 4.775, 1.1);
    let displayed = Vec3::new(4.1, 6.775, 0.);
    assert!(t.live[0].event.muzzle.unwrap().distance(historical) < 1e-5);
    assert!(t.live[1].event.muzzle.unwrap().distance(displayed) < 1e-5);
    assert!(t.live[1].event.heading.distance(Vec2::NEG_Y) < 1e-6);
    assert!(t.live.iter().all(|e| e.age == 0.0));

    // A new generation or strike uses the saved root even if its slot is drawn.
    interp.curr[0].id.generation += 1;
    t.strike(&w, &h, &interp, Some(0.5), ground);
    assert!(t.live[2].event.muzzle.unwrap().distance(historical) < 1e-5);
    interp.curr[0].id = h.id;
    interp.curr[0].strike_seq = h.strike_seq.wrapping_add(1);
    t.strike(&w, &h, &interp, Some(0.5), ground);
    assert!(t.live[3].event.muzzle.unwrap().distance(historical) < 1e-5);
    interp.curr[0].strike_seq = h.strike_seq;
    t.strike(
        &w,
        &StrikeHit {
            muzzle_local: Some([0.125, 0.9, -0.75]),
            ..h
        },
        &interp,
        Some(0.5),
        ground,
    );
    assert!(
        t.live[4]
            .event
            .muzzle
            .unwrap()
            .distance(Vec3::new(4.125, 6.9, 0.25))
            < 1e-5
    );
    t.advance(0.05);
    assert!(t.live[1].event.muzzle.unwrap().distance(displayed) < 1e-5);
    t.resync();
    assert!(t.live.is_empty());
}

#[test]
fn confirmed_cannon_replaces_only_its_matching_emission() {
    let mut classes = sim::scenario::m1_classes();
    let gun = &mut classes[1];
    gun.sid = "cannon".into();
    let mut ball = gun.weapon.clone().unwrap();
    ball.weapon_type = W_PPOINTT;
    let mut canister = ball.clone();
    canister.weapon_type = W_PSMPOINTTPUS;
    gun.weapons = vec![ball, canister];
    let world = sim::World::new(1, Map::open(8, 8), classes);
    for slot in [0, 1] {
        let hit = StrikeHit {
            weapon_slot: slot,
            ..hit(1)
        };
        let mut events = vec![
            Emission {
                cannon_slot: Some(slot),
                ..shot(Kind::Cannon, Vec2::new(hit.x, hit.y))
            };
            2
        ];
        suppress_cannon_emissions(&mut events, &[hit], &world);
        assert_eq!(events.len(), 1);
        let mut timeline = Timeline::default();
        timeline.strike(
            &world,
            &hit,
            &client::logic::interp::Interp::new(),
            None,
            |_, _| 0.,
        );
        assert_eq!(timeline.live.len(), 1);
        let emitter = &timeline.live[0];
        let [smoke, flash, sparks, ..] =
            emitter
                .shot
                .unwrap()
                .positions(emitter.event, Vec3::ZERO, Vec3::X, Vec3::Y);
        assert!(smoke.distance(Vec3::new(3.3, 0.575, 1.)) < 1e-6);
        assert!(flash.distance(Vec3::new(2.7, 0.575, 1.)) < 1e-6);
        assert!(sparks.distance(Vec3::new(2.8, 0.575, 1.)) < 1e-6);
    }
}

#[test]
fn immediate_children_only_once_at_actual_impact() {
    let mut w = sim::World::new(1, Map::open(8, 8), vec![]);
    for weapon in [
        W_PPOINTT,
        W_SHOTCANNON,
        W_NUCL2P,
        W_PUEXP,
        W_POINTOTVZRIV,
        W_SMALL2,
        W_VODABUL2,
        W_STRELA,
    ] {
        w.projectile_impacts.push(ProjectileImpact {
            source: (weapon == W_NUCL2P).then_some((2, 17)),
            at: V2::new(3.into(), 4.into()),
            weapon,
            media: sim::class::EXPLMEDIA_GRASS,
            collision_tag: sim::map::TAG_NONE,
        });
    }
    let events = snapshot(&w);
    assert_eq!(
        events.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [
            Kind::Cannon,
            Kind::Blast,
            Kind::Chip,
            Kind::Dust,
            Kind::Splash,
            Kind::ArrowImpact
        ]
    );
    assert!(events.iter().all(|e| e.origin == Vec2::new(3., 4.)));
}

#[test]
fn sublayers_expire_on_their_own_clock() {
    let mut t = Timeline::default();
    t.emit_all([shot(Kind::Rifle, Vec2::ZERO)]);
    let mut layers = Kind::Rifle.layers();
    t.live[0].shot = Shot::sample(Kind::Rifle, &mut layers, [0.; 7]);
    for (age, expected) in [
        (0., [4, 6]),
        (0.1, [4, 5]),
        (0.24, [4, 1]),
        (0.25, [4, 0]),
        (0.64, [3, 0]),
    ] {
        let e = &mut t.live[0];
        e.age = age;
        let mut b = Batch::new(&Transform::IDENTITY);
        e.paint(&mut b, Vec3::ZERO);
        assert_eq!(b.counts(), expected);
    }
    t.advance(1.61);
    assert!(t.live.is_empty());
}

#[test]
fn shot_layers_have_independent_ranges_and_anchors() {
    let mut layers = Kind::Rifle.layers();
    let slow = Shot::sample(Kind::Rifle, &mut layers, [0.; 7]).unwrap();
    assert_eq!(layers.life, 128. / 80.);
    assert_eq!(slow.upper_smoke, (0.64, 256. / 600.));
    assert_eq!(slow.upper_flash, (0.25, 128. / 800.));
    let fast = Shot::sample(Kind::Rifle, &mut layers, [1.; 7]).unwrap();
    assert_eq!(layers.life, 128. / 120.);
    assert_eq!(fast.upper_smoke, (64. / 150., 256. / 650.));
    assert_eq!(fast.upper_flash, (1. / 54., 128. / 850.));
    let mut rolls = [0.5; 7];
    rolls[3] = 0.;
    rolls[5] = 1.;
    let sampled = Shot::sample(Kind::Rifle, &mut layers, rolls).unwrap();
    assert_eq!(sampled.upper_smoke.0, 0.64);
    assert_eq!(sampled.upper_flash.0, 1. / 54.);
    let check = |event: Emission, expected: &[Vec3]| {
        let actual = sampled.positions(event, Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        for (p, target) in actual.iter().zip(expected) {
            assert!(p.distance(*target) < 1e-6, "{p:?} != {target:?}");
        }
    };
    check(
        shot(Kind::Rifle, Vec2::ZERO),
        &[
            Vec3::new(0., 0.805, -1.25),
            Vec3::new(0., 0.805, -0.75),
            Vec3::new(0., 0.805, -0.85),
            Vec3::new(0., 0.93, -0.2),
            Vec3::new(0., 0.83, -0.2),
        ],
    );
    for (sid, kind, upper) in [
        ("dragoon", Kind::RifleCav, Vec3::new(0.15, 1.28, -0.375)),
        (
            "kingmusketeer",
            Kind::RifleKing,
            Vec3::new(0.135, 1.275, -0.3),
        ),
        ("dragoon18", Kind::RifleDrag, Vec3::new(0.135, 1.275, -0.35)),
    ] {
        assert_eq!(Kind::musket(sid, 0), kind);
        assert_eq!(Kind::musket(sid, 1), Kind::Musket);
        let positions = sampled.positions(shot(kind, Vec2::ZERO), Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        assert!(positions[3].distance(upper) < 1e-6);
        assert!(positions[4].distance(upper - Vec3::Y * 0.1) < 1e-6);
    }
    let mut cannon = shot(Kind::Cannon, Vec2::ZERO);
    cannon.muzzle = Some(Vec3::new(0., 0.5625, -0.4));
    check(
        cannon,
        &[
            Vec3::new(0., 0.575, -1.3),
            Vec3::new(0., 0.575, -0.7),
            Vec3::new(0., 0.575, -0.8),
        ],
    );
}

#[test]
fn clocks_survive_multiple_ticks_and_end_at_last_frame() {
    for (kind, duration) in [
        (Kind::Blast, 3.072),
        (Kind::BuildingBlast, 1.792),
        (Kind::Smoke, 1.792),
        (Kind::Grenade, 1.792),
        (Kind::Spray, 2.048),
        (Kind::Splash, 1.024),
        (Kind::Dust, 1.792),
    ] {
        let mut t = Timeline::default();
        t.emit_all([shot(kind, Vec2::ZERO)]);
        t.emit_all([shot(kind, Vec2::Y)]);
        assert_eq!(t.live.len(), 2);
        t.advance(duration);
        assert!(t.live.is_empty());
    }
    let mut t = Timeline::default();
    t.emit_all((0..LIMIT + 1).map(|x| shot(Kind::Cannon, Vec2::X * x as f32)));
    assert_eq!(t.live.len(), LIMIT);
    assert_eq!(t.live[0].event.origin, Vec2::X);
    assert!(t
        .live
        .iter()
        .all(|e| (128. / 125. ..=128. / 75.).contains(&e.layers.life)));
}

#[test]
fn tower_uses_one_immediate_child_and_two_separate_point_slots() {
    use client::logic::projectiles::{impacts, view, ProjInterp};
    let mut w = sim::World::new(2, Map::open(64, 64), sim::scenario::m1_classes())
        .with_building_classes(vec![sim::scenario::m1_tower_class()]);
    w.set_resources(0, [10000; 6]);
    w.place_building(0, 0, V2::from_int(20, 20)).unwrap();
    w.spawn(1, 0, V2::from_int(35, 20));
    let mut projs = ProjInterp::new();
    w.step(&[]);
    let hash = sim::snapshot::state_hash(&w);
    let events = snapshot(&w);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, Kind::Tower);
    assert!(events[0].heading.x > 0.9);
    projs.push(view(&w), &impacts(&w));
    assert_eq!(projs.take_births().len(), 3);
    assert_eq!(sim::snapshot::state_hash(&w), hash);
    for _ in 0..8 {
        for (i, p) in w.projectiles.iter().enumerate() {
            if matches!(p.weapon, W_PUSSTRELA | W_PUSSTRELA1) {
                assert_eq!(
                    projs.sample(i, 0.5).map(|s| s.obj),
                    p.alive.then_some(ProjObject::Point)
                );
            }
        }
        w.step(&[]);
        assert!(!snapshot(&w).iter().any(|e| e.kind == Kind::Tower));
        projs.push(view(&w), &impacts(&w));
    }
    assert!(w
        .projectiles
        .iter()
        .all(|p| !p.alive || !matches!(p.weapon, W_PUSSTRELA | W_PUSSTRELA1)));
}

#[test]
#[ignore = "N-C72: CPU-построение пакетов, release"]
fn paint_cost() {
    let mut t = Timeline::default();
    t.emit_all((0..1024).map(|_| shot(Kind::Rifle, Vec2::ZERO)));
    t.advance(0.025);
    let start = std::time::Instant::now();
    for _ in 0..200 {
        let mut b = Batch::new(&Transform::IDENTITY);
        for e in &t.live {
            e.paint(&mut b, Vec3::ZERO);
        }
        assert_eq!(b.counts()[0], 4096);
        std::hint::black_box(b);
    }
    println!(
        "1024 simultaneous, CPU: {:.3} ms",
        start.elapsed().as_secs_f64() * 5.
    );
}

#[test]
#[ignore = "N-C72: внеэкранная съёмка через Vulkan с установленными моделями"]
fn three_stages() {
    crate::render::vat_views::capture_views(2458, "_nc72.phase", |app| {
        let mut game = Game::new();
        for (x, age) in [(-4., 0.02), (0., 0.45), (4., 2.)] {
            let mut t = Timeline::default();
            t.emit_all([
                shot(Kind::Musket, Vec2::new(x - 1.25, 0.)),
                shot(Kind::Mortar, Vec2::new(x + 0.6, 0.)),
            ]);
            t.advance(age);
            game.particles.live.extend(t.live);
        }
        app.insert_resource(game)
            .init_resource::<FowRes>()
            .init_resource::<ReliefRes>()
            .init_resource::<ProjRes>()
            .add_systems(Startup, crate::render::vat_views::particle_models)
            .add_systems(Update, sync);
    });
}

#[test]
fn cannon_impact_layers_expire_separately() {
    assert_eq!(Kind::from_sid("PUEXP"), Some(Kind::Blast));
    assert_eq!(Kind::from_sid("PUNOEXP"), Some(Kind::Blast));
    assert_eq!(Kind::from_sid("PUEXPBLD"), Some(Kind::BuildingBlast));
    assert_eq!(Kind::from_sid("PUNOEXPBLD"), Some(Kind::BuildingBlast));
    assert_eq!(Kind::from_sid("SMALL2BLD"), Some(Kind::Smoke));
    assert_eq!(Kind::from_sid("PUEXPBUILDINGDEATH"), Some(Kind::Grenade));
    assert_eq!(Kind::BuildingBlast.layers().span, 4.267);
    assert_eq!(Kind::Dust.layers().span, 1.28);
    let mut t = Timeline::default();
    t.emit_all([shot(Kind::Blast, Vec2::ZERO)]);
    for (age, counts) in [(0., [3, 1]), (0.1, [3, 1]), (0.4, [3, 1]), (1.2, [3, 0])] {
        let mut b = Batch::new(&Transform::IDENTITY);
        t.live[0].age = age;
        t.live[0].paint(&mut b, Vec3::ZERO);
        assert_eq!(b.counts(), counts);
    }
    t.resync();
    assert!(t.live.is_empty());
}

#[test]
fn emitter_cache_preserves_seed_draw_order() {
    for seed in [1, 2, 12345, u64::MAX] {
        let cache = EmitterRandom::new(seed);
        let mut rng = FxRng::new(seed);
        for [cos, vertical, sin] in cache.puffs {
            let angle = rng.next_f32() * std::f32::consts::TAU;
            assert_eq!(cos.to_bits(), angle.cos().to_bits());
            assert_eq!(vertical.to_bits(), rng.next_f32().to_bits());
            assert_eq!(sin.to_bits(), angle.sin().to_bits());
        }
        for spark in cache.spark_offsets {
            assert_eq!(
                spark,
                Vec3::new(
                    rng.next_f32() - 0.5,
                    rng.next_f32() - 0.5,
                    rng.next_f32() - 0.5
                )
            );
        }
    }
}
