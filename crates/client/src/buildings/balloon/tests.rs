use super::*;

fn academy() -> (building::BuildingClass, sim::UpgradeDef) {
    let class = building::BuildingClass::simple("ausaca", 1000, Footprint::rect(2, 2));
    let def = sim::UpgradeDef {
        cid: 0,
        sid: "ausaca.25".into(),
        place: "ausaca".into(),
        level: 1,
        itype: sim::upgrade::upg_type::BALLOON,
        value: 0,
        enabled: true,
        time_frames: 8,
        x: 0,
        y: 0,
        price: [0; sim::NUM_RESOURCES],
        individual: false,
        requirements: vec![],
        links: vec![],
    };
    (class, def)
}

fn research() -> (sim::World, Launch) {
    let (class, def) = academy();
    let mut w = sim::World::new(5, sim::Map::open(96, 96), vec![])
        .with_building_classes(vec![class])
        .with_upgrades(vec![def]);
    let _other = w
        .place_building_forced(0, 0, sim::Map::tile_center(12, 12))
        .unwrap();
    let building = w
        .place_building_forced(0, 0, sim::Map::tile_center(43, 41))
        .unwrap();
    let p = w.building(building).unwrap().pos();
    w.step(&[sim::Command::Upgrade {
        buildings: vec![building],
        upgrade: 0,
    }]);
    for _ in 0..3 {
        assert!(pending(&w).is_empty());
        w.step(&[]);
    }
    let launches = pending(&w);
    assert_eq!(launches.len(), 1);
    let l = launches[0];
    assert_eq!(l.center, (p.x.to_num(), p.y.to_num()));
    assert!(!l.confirmed(&w));
    let mut canceled = w.clone();
    canceled.step(&[sim::Command::CancelUpgrade {
        buildings: vec![building],
    }]);
    assert!(!l.confirmed(&canceled));
    w.step(&[]);
    assert!(l.confirmed(&w));
    assert!(w.player(0).balloon());
    assert!(pending(&w).is_empty());
    (w, l)
}

#[test]
fn balloon_playback_keeps_launch_between_ticks_of_one_frame() {
    use crate::simthread::{spawn_playback, SimOut};
    use sim::{Command, Map};
    use std::time::{Duration, Instant};

    let (class, def) = academy();
    let mut replay = sim::scenario::sandbox_with(vec![], vec![class], 8, 5);
    replay.upgrades.push(def);
    for pos in [Map::tile_center(12, 12), Map::tile_center(43, 41)] {
        replay.commands.push((
            0,
            Command::PlaceBuilding {
                owner: 0,
                class: 0,
                pos,
            },
        ));
    }
    replay.commands.push((
        1,
        Command::Upgrade {
            buildings: vec![building::BuildingId {
                index: 1,
                generation: 0,
            }],
            upgrade: 0,
        },
    ));
    let reference = replay.run_with(|_, _| {});
    assert_eq!(reference.upgrade_done_tick(0, 0), Some(5));
    let source = reference.buildings[1].pos();
    replay.expected_hash = sim::snapshot::state_hash(&reference);

    let (shared, worker) = spawn_playback(replay).unwrap();
    assert_eq!(shared.take_frame().1.unwrap().tick, 0);
    assert!(shared.balloon_sites.set(Sites(vec![(0, 4.)])).is_ok());
    let mut events = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    for end in [4, 8] {
        shared.add_budget(4);
        while shared.take_frame().1.is_none() {
            if Instant::now() > deadline {
                shared.stop();
                panic!("повтор не дошёл до тика {end}");
            }
            std::thread::yield_now();
        }
        assert_eq!(shared.playback().unwrap().tick, end);
        for out in shared.drain() {
            match out {
                SimOut::Tick(t) => {
                    events.extend(t.launches.into_iter().map(|event| (t.tick, event)))
                }
                SimOut::Resync(t) => assert!(t.launches.is_empty()),
                SimOut::Event(_) | SimOut::Log(_) => {}
            }
        }
    }
    worker.join().unwrap();
    let playback = shared.playback().unwrap();
    assert_eq!(playback.actual_hash, Some(playback.expected_hash));
    assert_eq!(events.len(), 1);
    let (tick, (launch, point)) = events[0];
    assert_eq!((tick, launch.tick), (6, 5));
    assert_eq!(launch.center, (source.x.to_num(), source.y.to_num()));
    assert_eq!(point, launch.origin(&reference, 4.));
}

#[test]
fn balloon_tick_order_and_no_duplicate_on_resync() {
    let (mut world, launch) = research();
    let mut flights = Flights::default();
    let events = Sites(vec![(0, 4.)]).completed(&world, vec![launch]);
    flights.push(world.tick, events.clone());
    world.step(&[]);
    flights.push(world.tick, vec![]);
    flights.push(world.tick, events);
    flights.resync(world.tick, Some(&world));
    assert_eq!(flights.launches.len(), 1);
    assert_eq!(flights.launches[0].0.tick + 2, flights.tick);
    flights.resync(launch.tick, Some(&world));
    assert!(flights.launches.is_empty());
    sim::upgrade::apply(&mut world, None, 1, 0);
    assert!(world.player(1).balloon());
    assert!(pending(&world).is_empty());
}

#[test]
fn balloon_placement_uses_resources_at_completion_not_display() {
    let (mut world, launch) = research();
    let sites = Sites(vec![(launch.class, 4.)]);
    let candidate = |i| Vec2::from(path::place_candidate(launch.center, 4., i));
    let position = |p: Vec2| V2::new(Fx::from_num(p.x), Fx::from_num(p.y));
    let first = candidate(0);
    let second = candidate(1);
    assert_eq!(launch.origin(&world, 4.), first);
    world.spawn_resource_node(sim::economy::RES_STONE, position(first), 50);
    world.rebuild_node_grid();
    let tick = world.tick;
    let events = sites.completed(&world, vec![launch]);
    assert_eq!(events, [(launch, second)]);

    // Между заказом и разбором TickOut прошёл ещё один тик. В копии мира
    // для кадра второй кандидат тоже уже занят.
    world.spawn_resource_node(sim::economy::RES_FOOD, position(second), 50);
    world.step(&[]);
    assert_ne!(launch.origin(&world, 4.), second);
    let mut flights = Flights::default();
    flights.push(tick, events);
    flights.push(world.tick, vec![]);
    assert_eq!(flights.launches, [(launch, second)]);
}

#[test]
fn balloon_models_and_phases() {
    let Ok(dir) = importer::find_game_dir(None) else {
        return;
    };
    let (world, l) = research();
    let mut game = Game::new();
    let sites = Sites::load(&world, &dir);
    game.flights
        .push(world.tick, sites.completed(&world, vec![l]));
    let origin = game.flights.launches[0].1;
    assert!(origin.distance(l.center.into()) > path::PLACE_SHIFT);
    let mut images = Assets::<Image>::default();
    let models = Models::load(&dir, &mut images).expect("balloon and ropes");
    for m in &models.parts {
        assert!(m.team_mask);
        assert_eq!(m.texture_path, models.parts[0].texture_path);
        for phase in [Phase::Transform, Phase::Rope, Phase::Fly] {
            let mut mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            );
            morph(m, &mut mesh, phase, path::FRAME_SECS * 0.5);
            let first = phase.cycle().first as usize;
            let bevy::mesh::VertexAttributeValues::Float32x3(pos) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap()
            else {
                panic!("position");
            };
            for (i, v) in pos.iter().enumerate() {
                let a = Vec3::from(to_world(m.frames[first][i], [path::SCALE; 3]));
                let b = Vec3::from(to_world(m.frames[first + 1][i], [path::SCALE; 3]));
                assert!(Vec3::from(*v).distance((a + b) * 0.5) < 0.0001);
            }
        }
    }
    let mut app = App::new();
    app.insert_resource(game)
        .insert_resource(GameDirRes(Some(dir)))
        .init_resource::<FowRes>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<TintedMaterial>>()
        .add_systems(Update, sync);
    for (elapsed, n) in [(0, 2), (90, 2), (102, 1), (800, 1)] {
        app.world_mut().resource_mut::<Game>().flights.tick = world.tick + elapsed;
        app.update();
        let w = app.world_mut();
        let mut q = w.query::<(&Balloon, &MeshMaterial3d<TintedMaterial>, &Transform)>();
        assert_eq!(q.iter(w).count(), n);
        for (b, material, t) in q.iter(w) {
            let mat = &w
                .resource::<Assets<TintedMaterial>>()
                .get(&material.0)
                .unwrap()
                .extension;
            assert_eq!(b.launch, l);
            assert_eq!(
                mat.cust_color,
                TeamTint::new(0, models.parts[b.child as usize].team_mask).cust_color
            );
            if b.child && elapsed == 90 {
                assert!((mat.ghost.x - (1. - 0.6 * 0.48 / 1.1)).abs() < 0.0001);
            }
            if elapsed == 800 {
                assert!((t.translation.xz().distance(origin) - 50.).abs() < 1.);
            }
        }
    }
}

#[test]
#[ignore = "N-C85: внеэкранный Vulkan, модели из локальной установки"]
fn balloon_stages() {
    crate::render::vat_views::capture_views(1280, "_nc85.poses", |app| {
        let dir = importer::find_game_dir(None).unwrap();
        let mut game = Game::new();
        game.flights.tick = 500;
        for (i, age) in [0, 79, 90, 100, 102].into_iter().enumerate() {
            let at = Vec2::new((i as f32 - 2.) * 2.2, 0.);
            let launch = Launch {
                owner: i as u8,
                class: 0,
                upgrade: 0,
                tick: 499 - age,
                center: at.into(),
            };
            game.flights.launches.push((launch, at));
        }
        app.insert_resource(game)
            .insert_resource(GameDirRes(Some(dir)))
            .init_resource::<FowRes>()
            .add_systems(Update, sync)
            .add_systems(
                Startup,
                |mut q: Query<(&mut Transform, &mut Projection), With<Camera3d>>| {
                    for (mut pose, mut lens) in &mut q {
                        pose.translation.y += 1.1;
                        if let Projection::Orthographic(p) = &mut *lens {
                            p.scale = 1.9;
                        }
                    }
                },
            );
    });
}

#[test]
#[ignore = "N-C85: CPU, восемь монгольфьеров с верёвками, release"]
fn balloon_sync_cost() {
    let dir = importer::find_game_dir(None).unwrap();
    let mut game = Game::new();
    for owner in 0..8 {
        game.flights.launches.push((
            Launch {
                owner,
                class: 0,
                upgrade: 0,
                tick: 0,
                center: (0., 0.),
            },
            Vec2::ZERO,
        ));
    }
    let mut app = App::new();
    app.insert_resource(game)
        .insert_resource(GameDirRes(Some(dir)))
        .init_resource::<FowRes>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<TintedMaterial>>()
        .add_systems(Update, sync);
    app.world_mut().resource_mut::<Game>().flights.tick = 1;
    app.update();
    let t = std::time::Instant::now();
    for i in 0..1000 {
        app.world_mut().resource_mut::<Game>().alpha = (i % 10) as f32 / 10.;
        app.world_mut().resource_mut::<Game>().flights.tick = 1 + i / 10;
        app.update();
    }
    println!("8 balloons CPU avg {:.3} ms", t.elapsed().as_secs_f64());
    assert_eq!(
        app.world_mut()
            .query::<&Balloon>()
            .iter(app.world())
            .count(),
        16
    );
}
