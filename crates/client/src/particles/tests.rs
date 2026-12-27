use super::*;
use sim::{projectile::ProjectileImpact, weapon::*, Map, UnitId, V2};

#[test]
#[ignore = "M4-match-fx, Vulkan"]
fn gpu_fx() {
    use bevy::camera::RenderTarget;
    use bevy::render::view::screenshot::{save_to_disk, Screenshot};
    use std::time::{Duration, Instant};
    // Автономный стенд огня без установки игры. Штатный прогон с точками
    // из локальных данных остаётся вариантом по умолчанию.
    let procedural = std::env::var_os("CR_FX_PROCEDURAL").is_some();
    let single = std::env::var("CR_FX_PROCEDURAL").as_deref() == Ok("single");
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
    .insert_resource(crate::GameDirRes(
        (!procedural).then(|| importer::find_game_dir(None).unwrap()),
    ))
    .add_systems(Update, (crate::worldfx::sync_building_smoke, sync).chain());
    if procedural {
        app.world_mut()
            .resource_mut::<crate::worldfx::WorldFxRes>()
            .install_test_points(single);
    }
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
    let camera = app
        .world_mut()
        .spawn((
            Camera3d::default(),
            Transform::from_translation(root + Vec3::new(0., 10., 16.)).looking_at(root, Vec3::Y),
            Projection::Orthographic(OrthographicProjection {
                scaling_mode: bevy::camera::ScalingMode::FixedVertical {
                    viewport_height: 17.,
                },
                ..OrthographicProjection::default_3d()
            }),
            RenderTarget::Image(target.clone().into()),
        ))
        .id();
    if procedural {
        app.world_mut()
            .entity_mut(camera)
            .insert(bevy::core_pipeline::tonemapping::Tonemapping::None);
    }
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
    let damaged = if single {
        let b = &game.buildings[0];
        let center = Vec3::new(b.x, 2.5, b.y + 1.5);
        app.world_mut().entity_mut(camera).insert(
            Transform::from_translation(center + Vec3::new(0., 10., 16.))
                .looking_at(center, Vec3::Y),
        );
        1
    } else {
        std::env::var("CR_FX_HOUSES").map_or(16, |n| n.parse::<usize>().unwrap())
    };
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
        if single && mode == "volley" {
            break;
        }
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
        let samples: &[u64] = if procedural && mode == "fire" {
            &[20, 450, 2000, 3570, 3584]
        } else {
            &[20, 450, 2000]
        };
        let first_birth = if procedural && mode == "fire" {
            app.world()
                .resource::<crate::worldfx::WorldFxRes>()
                .first_birth()
        } else {
            Duration::ZERO
        };
        for &ms in samples {
            let mut game = app.world_mut().resource_mut::<Game>();
            if mode == "volley" {
                game.particles.resync();
                game.particles.emit_all([shot(Kind::Musket, root.xz())]);
                game.particles.advance(ms as f32 * 0.001);
            } else {
                // Для стыка отсчитываем время от первого розжига.
                game.world_time = if single || ms >= 3570 {
                    first_birth + Duration::from_millis(ms)
                } else {
                    Duration::from_secs(41) + Duration::from_millis(ms)
                };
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
        artillery: None,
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
fn paced_batch_keeps_both_shots_when_the_index_is_reused() {
    use client::logic::{anim::Animator, interp::Interp, view_units};
    let mut world = sim::World::new(1, Map::open(16, 16), sim::scenario::m1_classes());
    world.spawn(0, 1, V2::from_int(2, 2));
    let initial = view_units(&world);
    let mut interp = Interp::new();
    interp.resync(initial.clone());
    let mut anim = Animator::new();
    anim.resync(&initial);
    let mut first = initial.clone();
    first[0].strike_seq += 1;
    first[0].facing = (1., 0.);
    let mut second = initial.clone();
    second[0].id.generation += 1;
    second[0].x = 6.;
    second[0].y = 7.;
    second[0].facing = (0., -1.);
    let mut third = second.clone();
    third[0].strike_seq += 1;
    let mut hits = Vec::new();
    for snapshot in [first, second, third] {
        interp.push_paced(snapshot, Some(&world));
        anim.on_tick_with_world(&interp.prev, &interp.curr, Some(&world));
        hits.extend(anim.take_hits());
    }
    assert_eq!(hits.len(), 2);
    interp.facing[0] = std::f32::consts::FRAC_PI_2;
    let mut timeline = Timeline::default();
    for (i, h) in hits.iter().enumerate() {
        timeline.strike(&world, h, &interp, (i == 1).then_some(0.5), |x, z| x + z);
    }
    assert_eq!(timeline.live.len(), 2);
    let before = timeline.live[0].event;
    let last = timeline.live[1].event;
    assert!(before.heading.distance(Vec2::X) < 1e-6);
    assert!(last.heading.distance(Vec2::NEG_X) < 1e-6);
    assert!(before.muzzle.unwrap().distance(Vec3::new(3., 4.775, 2.1)) < 1e-5);
    assert!(last.muzzle.unwrap().distance(Vec3::new(5., 13.775, 6.9)) < 1e-5);
    assert!(timeline.live.iter().all(|e| e.age == 0.));
    timeline.advance(1. / 30.);
    assert_eq!(timeline.live[0].event.muzzle, before.muzzle);
    assert_eq!(timeline.live[1].event.muzzle, last.muzzle);
}

#[test]
fn one_charge_in_a_batch_yields_one_musket_hit_sound_and_effect() {
    use client::logic::{self, anim::Animator, interp::Interp, soundgrid::Cue, view_units};
    use sim::scenario::{CLASS_MUSKETEER, CLASS_PIKEMAN};
    // sim/tests/combat.rs:943–984. Both enter preparation, only A fires.
    let mut w = sim::World::new(1, Map::open(32, 32), sim::scenario::m1_classes());
    let a = w.spawn(0, CLASS_MUSKETEER, V2::from_int(10, 10));
    let b = w.spawn(0, CLASS_MUSKETEER, V2::from_int(10, 12));
    let p = w.spawn(1, CLASS_PIKEMAN, V2::from_int(20, 11));
    for id in [a, b] {
        w.units[id.index as usize].facing =
            (w.unit(p).unwrap().pos - w.unit(id).unwrap().pos).norm();
    }
    w.units[p.index as usize].search_enemy = false;
    let weapon = w.classes[CLASS_MUSKETEER as usize].weapon.as_ref().unwrap();
    let windup = weapon.windup_ticks;
    w.set_resources(0, weapon.shot_cost);
    w.step(&[sim::Command::Attack {
        units: vec![a, b],
        target: p.into(),
    }]);
    assert!(w.unit(a).unwrap().attack_state.is_some() && w.unit(b).unwrap().attack_state.is_some());
    for _ in 1..windup {
        w.step(&[]);
    }
    let mut interp = Interp::new();
    let mut anim = Animator::new();
    let before = view_units(&w);
    interp.resync(before.clone());
    anim.resync(&before);
    let mut hits = Vec::new();
    for tick in 0..3 {
        w.step(&[]);
        if tick == 0 {
            assert_eq!(w.unit(b).unwrap().cooldown, 40);
        }
        interp.push_paced(view_units(&w), Some(&w));
        anim.on_tick_with_world(&interp.prev, &interp.curr, Some(&w));
        hits.extend(anim.take_hits());
    }
    assert_eq!(w.unit(a).unwrap().strike_seq, 1);
    let dry = w.unit(b).unwrap();
    assert_eq!((dry.strike_seq, dry.attack_state), (0, None));
    let [confirmed] = hits.as_slice() else {
        panic!("expected exactly one hit")
    };
    assert_eq!(confirmed.id, a);
    let sounds = logic::class_sound_table(&w);
    assert_eq!(
        logic::strike_cue(sounds[confirmed.class as usize]),
        Some(Cue::Musket)
    );
    let mut t = Timeline::default();
    t.strike(&w, confirmed, &interp, None, |_, _| 0.);
    assert_eq!(t.live.len(), 1);
    assert_eq!(t.live[0].event.kind, Kind::Musket);
    assert_eq!(t.live[0].age, 0.);
    t.advance(0.125);
    let current = view_units(&w);
    anim.on_tick_with_world(&current, &current, Some(&w));
    assert!(anim.take_hits().is_empty());
    assert_eq!(t.live.len(), 1);
    assert_eq!(t.live[0].age, 0.125);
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
                artillery: Some(Artillery::Cannon(slot)),
                ..shot(Kind::Cannon, Vec2::new(hit.x, hit.y))
            };
            2
        ];
        suppress_artillery_emissions(&mut events, &[hit], &world);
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
fn artillery_replaces_only_its_own_child_at_a_shared_root() {
    for (sid, weapon, kind) in [
        ("howitzer", W_DIMMORT1, Kind::Howitzer),
        ("mortar", W_DIMMORT2NEW, Kind::Mortar),
        ("multicannon", W_PSMPOINTT, Kind::Rifle),
    ] {
        let mut classes = sim::scenario::m1_classes();
        classes[1].sid = sid.into();
        classes[1].weapon.as_mut().unwrap().weapon_type = weapon;
        let mut w = sim::World::new(1, Map::open(8, 8), classes);
        for weapon in [W_SHOTHOWITZER, W_SHOTMORTAR, W_SHOTMULTICANNON] {
            w.projectile_impacts.push(ProjectileImpact {
                source: None,
                at: V2::from_int(2, 1),
                weapon,
                media: sim::class::EXPLMEDIA_GRASS,
                collision_tag: sim::map::TAG_NONE,
            });
        }
        let h = hit(1);
        let mut events = snapshot(&w);
        assert_eq!(events.len(), 3);
        suppress_artillery_emissions(&mut events, &[h], &w);
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|e| e.kind != kind));
        let mut timeline = Timeline::default();
        timeline.strike(
            &w,
            &h,
            &client::logic::interp::Interp::new(),
            None,
            |_, _| 3.,
        );
        assert_eq!(timeline.live.len(), 1);
        let e = &timeline.live[0];
        assert_eq!(e.event.kind, kind);
        assert!(e.event.heading.distance(Vec2::X) < 1e-6);
        if kind == Kind::Rifle {
            let mut batch = Batch::new(&Transform::IDENTITY);
            timeline.advance(0.02);
            timeline.live[0].paint(&mut batch, Vec3::new(2., 3., 1.));
            assert_eq!(batch.counts(), [2, 3]);
        }
    }
}

#[test]
fn arrow_contact_uses_water_surface_and_falls_back_to_terrain() {
    let mut map = Map::open(32, 32);
    let mut blue = vec![0; 32 * 32];
    for z in 8..24 {
        blue[z * 32 + 8..z * 32 + 24].fill(255);
    }
    map.generate_terrain(&sim::map::HeightMask::new(32, 32, blue));
    let mut w = sim::World::new(1, map, vec![]);
    let relief = ReliefRes(Some(std::sync::Arc::new(
        crate::render::water::HeightField::from_map(&w.map),
    )));
    let lake = V2::from_int(16, 16);
    let dry = V2::from_int(3, 3);
    let level = w.map.water_surface_at(lake).unwrap().to_num::<f32>();
    assert!(relief.y(16., 16.) < level);
    assert!(w.map.water_surface_at(dry).is_none());
    for weapon in [W_STRELA, W_OSTRELA] {
        for (at, media, expected) in [
            (lake, sim::class::EXPLMEDIA_WATER, level),
            (dry, sim::class::EXPLMEDIA_WATER, relief.y(3., 3.)),
            (dry, sim::class::EXPLMEDIA_GRASS, relief.y(3., 3.)),
        ] {
            w.projectile_impacts.clear();
            w.projectile_impacts.push(ProjectileImpact {
                source: Some((0, 1)),
                weapon,
                at,
                media,
                collision_tag: sim::map::TAG_NONE,
            });
            let events = snapshot(&w);
            assert_eq!(events.len(), 1);
            let base = events[0].base(&relief);
            assert_eq!(base, Vec3::new(at.x.to_num(), expected, at.y.to_num()));
        }
    }
}

#[test]
fn immediate_children_only_once_at_actual_impact() {
    let mut w = sim::World::new(1, Map::open(8, 8), vec![]);
    for weapon in [
        W_PPOINTT,
        W_SHOTTOWER,
        W_PPOINTTKOR,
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
            Kind::Tower,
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
fn blockhouse_emits_only_from_confirmed_ports() {
    let mut world = sim::World::new(7, Map::open(64, 64), sim::scenario::m1_classes());
    let building = sim::BuildingId {
        index: 0,
        generation: 0,
    };
    let mut timeline = Timeline::default();
    for (start, dest, height) in [
        (V2::from_int(21, 20), V2::from_int(29, 12), 3.4),
        (V2::from_int(17, 19), V2::from_int(8, 27), 4.15),
    ] {
        world.blockhouse_shots.clear();
        world
            .blockhouse_shots
            .push(sim::building_combat::BlockhouseShot {
                building,
                port: 1,
                start,
                height: sim::Fx::from_num(height),
                dest,
            });
        let events = snapshot(&world);
        assert_eq!(events.len(), 1);
        let e = events[0];
        assert_eq!(e.kind, Kind::Blockhouse);
        let port = Vec3::new(start.x.to_num(), height, start.y.to_num());
        assert_eq!(e.muzzle, Some(port));
        let d = dest - start;
        let axis = Vec3::new(d.x.to_num(), 0., d.y.to_num()).normalize();
        assert!(e.heading.distance(axis.xz()) < 1e-5);
        timeline.emit_all(events);
        let emitter = timeline.live.back().unwrap();
        let shot = emitter.shot.unwrap();
        let positions = shot.positions(e, Vec3::Y * 50., axis, Vec3::Y);
        assert!(positions[0].distance(port + axis * (0.6 + shot.smoke_shift)) < 1e-5);
        assert!(positions[2].distance(port + axis * 0.4) < 1e-5);
        let mut b = Batch::new(&Transform::IDENTITY);
        emitter.paint(&mut b, Vec3::Y * 50.);
        assert_eq!(b.counts(), [1, 1]);
    }
    assert_eq!(timeline.live.len(), 2);
    assert!(timeline.live.iter().all(|e| e.age == 0.));
    world.blockhouse_shots.clear();
    assert!(snapshot(&world).is_empty());
    timeline.advance(0.24);
    for e in &timeline.live {
        let mut b = Batch::new(&Transform::IDENTITY);
        e.paint(&mut b, Vec3::ZERO);
        assert_eq!(b.counts(), [1, 0]);
    }
}

#[test]
#[ignore = "требует extracted/buildings.ron"]
fn installed_blockhouses_emit_from_two_actual_ports() {
    use sim::{classgen, scenario::CLASS_MUSKETEER, Fx};
    let db = classgen::BuildingDb::load(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/buildings.ron"),
    )
    .unwrap();
    for sid in ["misblg", "misblg2"] {
        let mut classes = sim::scenario::m1_classes();
        classes[CLASS_MUSKETEER as usize].maxhp = 1000;
        let mut w = sim::World::new(7, Map::open(64, 64), classes)
            .with_building_classes(classgen::build_buildings(&db));
        w.set_resources(0, [100; sim::NUM_RESOURCES]);
        let class = classgen::building_index_for(&w.building_classes, 12, sid).unwrap();
        let building = w
            .place_building_forced(0, class, V2::from_int(20, 20))
            .unwrap();
        let from = w.building(building).unwrap().pos();
        let diagonal = sim::fx::fx_sqrt(Fx::from_num(72));
        let target = w.spawn(1, CLASS_MUSKETEER, from + V2::new(diagonal, diagonal));
        w.units[target.index as usize].search_enemy = false;
        w.step(&[]);
        assert_eq!(w.unit(target).unwrap().hp, 915);
        let [event] = w.blockhouse_shots.as_slice() else {
            panic!("{sid}")
        };
        let emissions = snapshot(&w);
        let [e] = emissions.as_slice() else {
            panic!("{sid}")
        };
        let port = e.muzzle.unwrap();
        assert_eq!(
            port,
            Vec3::new(
                event.start.x.to_num(),
                event.height.to_num(),
                event.start.y.to_num()
            )
        );
        assert_eq!(e.kind, Kind::Blockhouse);
        assert!(w.projectiles.is_empty());
        assert!(w.projectile_impacts.is_empty());
        println!("{sid} port={} xyz={port:?} dir={:?}", event.port, e.heading);
    }
}

#[test]
fn rifle_lifetimes_are_render_time_not_tick_counts() {
    for fps in [30., 60., 144.] {
        let mut timeline = Timeline::default();
        timeline.emit_all([shot(Kind::Musket, Vec2::ZERO)]);
        let smoke_duration = timeline.live[0].layers.life;
        let mut sparks = 0;
        let mut flash = 0;
        let mut smoke = 0;
        while let Some(e) = timeline.live.front() {
            let mut b = Batch::new(&Transform::IDENTITY);
            e.paint(&mut b, Vec3::ZERO);
            let [clouds, glow] = b.counts();
            assert!(clouds > 0);
            assert_eq!(
                glow,
                usize::from(e.age < 0.24)
                    + usize::from((0.02..0.12).contains(&e.age))
                    + usize::from((0.02..0.02 + e.shot.unwrap().upper_flash.0).contains(&e.age))
            );
            sparks += usize::from(e.age < 0.24);
            flash += usize::from((0.02..0.12).contains(&e.age));
            smoke += 1;
            timeline.advance(1. / fps);
        }
        assert!((sparks as f32 / fps - 0.24).abs() <= 1. / fps);
        assert!((flash as f32 / fps - 0.10).abs() <= 1. / fps);
        assert!((smoke as f32 / fps - smoke_duration).abs() <= 1. / fps);
    }
}

#[test]
fn long_frame_keeps_original_timeline_without_replaying_flash() {
    let mut timeline = Timeline::default();
    timeline.emit_all([shot(Kind::Musket, Vec2::ZERO), shot(Kind::Musket, Vec2::Y)]);
    for event in &mut timeline.live {
        let mut rolls = [[0.; 8]; 5];
        rolls[4][3] = 1.; // Upper flash expired by 39 ms.
        event.shot = Shot::sample(event.event.kind, &mut event.layers, rolls);
    }
    let mut previous = 0.;
    for (age, glow) in [
        (0., 2),
        (0.1, 4),
        (0.119, 4),
        (0.12, 2),
        (0.125, 2),
        (0.2, 2),
        (0.3, 0),
    ] {
        timeline.advance(age - previous);
        previous = age;
        for dt in [0., 0.] {
            timeline.advance(dt);
            let mut batch = Batch::new(&Transform::IDENTITY);
            for e in &timeline.live {
                assert_eq!(e.age, age);
                e.paint(&mut batch, Vec3::ZERO);
            }
            assert_eq!(batch.counts(), [4, glow], "{age}");
        }
    }
    timeline.resync();
    assert!(timeline.live.is_empty());
}

#[test]
fn rifle_projects_along_the_barrel_and_keeps_the_origin() {
    let camera = Transform::from_xyz(1., 3., 4.).looking_at(Vec3::ZERO, Vec3::Y);
    for heading in [
        Vec2::X,
        Vec2::NEG_X,
        Vec2::Y,
        Vec2::NEG_Y,
        Vec2::ONE.normalize(),
    ] {
        let mut event = shot(Kind::Musket, Vec2::ZERO);
        event.heading = heading;
        let muzzle = Vec3::new(1., 2., 3.);
        event.muzzle = Some(muzzle);
        let mut timeline = Timeline::default();
        timeline.emit_all([event]);
        let mut b = Batch::new(&camera);
        timeline.live[0].paint(&mut b, Vec3::ZERO);
        let (start, end, height) = b.shot_edges(ShotLayer::Sparks);
        assert!((height - 128. / 180.).abs() < 1e-5);
        let d = Vec3::new(heading.x, 0., heading.y);
        let project = |v: Vec3| Vec2::new(v.dot(*camera.right()), v.dot(*camera.up()));
        let contact = start.lerp(end, 4. / 170.);
        assert!(project(contact - muzzle).length() < 1e-5);
        assert!(
            project(end - start)
                .normalize()
                .distance(project(d).normalize())
                < 1e-5
        );
        assert!((start.distance(end) - 170. / 180.).abs() < 1e-5);
        timeline.advance(0.02);
        let mut b = Batch::new(&camera);
        timeline.live[0].paint(&mut b, Vec3::ZERO);
        assert!(b.shot_edges(ShotLayer::Sparks).0.distance(start) < 1e-5);
        assert_eq!(timeline.live[0].event.muzzle, Some(muzzle));
    }
}

#[test]
fn rifle_atlas_frames_and_full_sizes_follow_each_layer() {
    let mut t = Timeline::default();
    t.emit_all([shot(Kind::Rifle, Vec2::ZERO)]);
    let event = &mut t.live[0];
    let mut rolls = [[0.; 8]; 5];
    rolls[1][0] = 1.;
    rolls[2][0] = 0.66;
    rolls[2][1] = 1.;
    rolls[3][0] = 1.;
    event.shot = Shot::sample(Kind::Rifle, &mut event.layers, rolls);
    let shot = event.shot.unwrap();
    event.age = 0.1;
    let mut b = Batch::new(&Transform::IDENTITY);
    event.paint(&mut b, Vec3::ZERO);
    let check_size = |layer, size: Vec2| {
        let (start, end, height) = b.shot_edges(layer);
        assert!(Vec2::new(start.distance(end), height).distance(size) < 1e-5);
    };
    check_size(ShotLayer::Flash, Vec2::new(256., 128.) / 350.);
    check_size(ShotLayer::UpperFlash, Vec2::splat(shot.upper_flash.1));
    check_size(ShotLayer::UpperSmoke, Vec2::splat(shot.upper_smoke.1));
    assert_eq!(b.shot_uv(ShotLayer::Flash), [511.5 / 512., 128.5 / 256.]);
    assert_eq!(b.shot_uv(ShotLayer::Sparks), [850.5 / 2048., 383.5 / 512.]);
    assert_eq!(
        b.shot_uv(ShotLayer::UpperSmoke),
        [1535.5 / 2048., 0.5 / 2048.]
    );
    assert_eq!(b.shot_uv(ShotLayer::Smoke), [0.5 / 2048., 128.5 / 2048.]);
    event.age = 0.4;
    let mut b = Batch::new(&Transform::IDENTITY);
    event.paint(&mut b, Vec3::ZERO);
    let (start, end, height) = b.shot_edges(ShotLayer::Smoke);
    assert!(Vec2::new(start.distance(end), height).distance(shot.smoke_size) < 1e-5);
}

#[test]
fn sublayers_expire_on_their_own_clock() {
    let mut t = Timeline::default();
    t.emit_all([shot(Kind::Rifle, Vec2::ZERO)]);
    let mut layers = Kind::Rifle.layers();
    t.live[0].shot = Shot::sample(Kind::Rifle, &mut layers, [[0.; 8]; 5]);
    for (age, expected) in [
        (0., [2, 1]),
        (0.02, [2, 3]),
        (0.1, [2, 3]),
        (0.12, [2, 2]),
        (0.24, [2, 1]),
        (0.27, [2, 0]),
        (0.64, [2, 0]),
        (1.279, [2, 0]),
        (1.28, [1, 0]),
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
fn smoke_uses_integer_ms_per_selected_animation() {
    for (kind, slow, fast) in [
        (Kind::Musket, 1.536, 1.024),
        (Kind::Blockhouse, 1.536, 1.024),
        (Kind::Cannon, 1.664, 1.024),
        (Kind::Tower, 1.664, 1.024),
        (Kind::Howitzer, 0.768, 0.512),
        (Kind::Mortar, 0.768, 0.512),
    ] {
        let mut layers = kind.layers();
        Shot::sample(kind, &mut layers, [[0.; 8]; 5]);
        assert_eq!(layers.life, slow, "{kind:?}");
        Shot::sample(kind, &mut layers, [[1.; 8]; 5]);
        assert_eq!(layers.life, fast, "{kind:?}");
    }
    let mut t = Timeline::default();
    t.emit_all([shot(Kind::Musket, Vec2::ZERO)]);
    let e = &mut t.live[0];
    let mut rolls = [[0.; 8]; 5];
    rolls[3][1] = 1.;
    rolls[4][3] = 1.;
    e.shot = Shot::sample(e.event.kind, &mut e.layers, rolls);
    for (age, expected) in [
        (0.038, [2, 3]),
        (0.039, [2, 2]),
        (0.639, [2, 0]),
        (0.640, [1, 0]),
        (1.535, [1, 0]),
    ] {
        e.age = age;
        let mut batch = Batch::new(&Transform::IDENTITY);
        e.paint(&mut batch, Vec3::ZERO);
        assert_eq!(batch.counts(), expected, "{age}");
    }
    t.advance(0.001);
    assert!(t.live.is_empty());
}

#[test]
fn shot_layers_have_independent_ranges_and_anchors() {
    let mut layers = Kind::Rifle.layers();
    let slow = Shot::sample(Kind::Rifle, &mut layers, [[0.; 8]; 5]).unwrap();
    assert_eq!(layers.life, 1.536);
    assert_eq!(slow.upper_smoke, (1.28, 256. / 600.));
    assert_eq!(slow.upper_flash, (0.25, 128. / 800.));
    let fast = Shot::sample(Kind::Rifle, &mut layers, [[1.; 8]; 5]).unwrap();
    assert_eq!(layers.life, 1.024);
    assert_eq!(fast.upper_smoke, (0.64, 256. / 650.));
    assert_eq!(fast.upper_flash, (0.019, 128. / 850.));
    let mut rolls = [[0.5; 8]; 5];
    rolls[3][1] = 0.;
    rolls[4][3] = 1.;
    let sampled = Shot::sample(Kind::Rifle, &mut layers, rolls).unwrap();
    assert_eq!(sampled.upper_smoke.0, 1.28);
    assert_eq!(sampled.upper_flash.0, 0.019);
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
        .all(|e| (1.024..=1.664).contains(&e.layers.life)));
}

#[test]
fn tower_uses_one_immediate_child_and_two_separate_point_slots() {
    use client::logic::projectiles::{impacts, view, ProjInterp};
    let mut w = sim::World::new(2, Map::open(64, 64), sim::scenario::m1_classes())
        .with_building_classes(vec![sim::scenario::m1_tower_class()]);
    w.set_resources(0, [10000; 6]);
    w.place_building(0, 0, V2::from_int(20, 20)).unwrap();
    w.spawn(1, 0, V2::from_int(31, 31));
    let mut projs = ProjInterp::new();
    w.step(&[]);
    let hash = sim::snapshot::state_hash(&w);
    let events = snapshot(&w);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, Kind::Tower);
    let [port] = w.tower_shots.as_slice() else {
        panic!("one SHOTTOWER per volley")
    };
    let start = Vec3::new(
        port.start.x.to_num(),
        port.height.to_num(),
        port.start.y.to_num(),
    );
    let delta = port.dest - port.start;
    let d = Vec3::new(delta.x.to_num(), 0., delta.y.to_num()).normalize();
    assert_eq!(events[0].muzzle, Some(start));
    assert!(events[0].heading.distance(d.xz()) < 1e-6);
    let mut timeline = Timeline::default();
    timeline.emit_all(events);
    let e = &timeline.live[0];
    let layers = e
        .shot
        .unwrap()
        .positions(e.event, Vec3::Y * 50., d, Vec3::Y);
    assert_eq!(layers[..3], [start + d, start + d * 0.4, start + d * 0.5]);
    let root = w
        .projectile_impacts
        .iter()
        .find(|h| h.weapon == W_PPOINTTTOW)
        .unwrap();
    projs.push(view(&w), &impacts(&w));
    let sounds = projs.take_births();
    assert_eq!(sounds.len(), 1);
    assert_eq!(
        (sounds[0].x, sounds[0].y),
        (root.at.x.to_num(), root.at.y.to_num())
    );
    for (i, p) in w.projectiles.iter().enumerate().filter(|(_, p)| p.alive) {
        assert_eq!(
            projs.sample(i, 0.).unwrap().pos,
            [
                p.start.x.to_num::<f32>(),
                p.start_y.to_num(),
                p.start.y.to_num()
            ]
        );
    }
    projs.resync(view(&w));
    assert!(projs.take_births().is_empty());
    timeline.resync();
    assert!(timeline.live.is_empty());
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
        assert_eq!(b.counts()[0], 2048);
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
            .insert_resource(crate::GameDirRes(Some(
                importer::find_game_dir(None).unwrap(),
            )))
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
