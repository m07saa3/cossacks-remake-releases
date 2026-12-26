use super::*;
use client::logic::fow::{Fow, Source};
use sim::building::{BuildingClass, Footprint};

fn app() -> App {
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<ReliefRes>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<WorldFxRes>()
        .init_resource::<FowRes>();
    app.world_mut().resource_mut::<FowRes>().fow = Fow::new(64., 64.);
    app
}

fn look(app: &mut App, x: f32) {
    app.world_mut()
        .resource_mut::<FowRes>()
        .fow
        .recompute([Source { x, y: 8., dov: 4 }]);
}

#[test]
fn smoke_and_fire_hidden_from_first_frame_then_follow_sight() {
    let mut world = sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes())
        .with_building_classes(vec![BuildingClass::simple(
            "house",
            4300,
            Footprint::rect(3, 4),
        )]);
    world
        .place_building_forced(1, 0, sim::Map::tile_center(8, 8))
        .unwrap();
    let mut game = Game::new();
    game.buildings = client::logic::view_buildings(&world);
    game.buildings[0].hp = 1;
    game.buildings[0].built = true;
    let mut app = app();
    app.insert_resource(game)
        .insert_resource(NetRes::for_test_world(world))
        .insert_resource(crate::GameDirRes(None))
        .add_systems(Update, sync_building_smoke);
    app.world_mut().resource_mut::<WorldFxRes>().points.insert(
        0,
        vec![SmokePoint {
            x: 0.,
            height: 1.,
            y: 0.,
            normal: [0.; 3],
        }]
        .into(),
    );
    // Проверяем именно первый кадр после случайного розжига.
    for tick in 0..200 {
        app.world_mut().resource_mut::<Game>().tick = Some(tick);
        app.update();
        if app.world().resource::<WorldFxRes>().smoke[0]
            .as_ref()
            .unwrap()
            .lit
            > 0
        {
            break;
        }
    }
    let puffs = &app.world().resource::<WorldFxRes>().smoke[0]
        .as_ref()
        .unwrap()
        .puffs;
    assert_eq!(puffs.len(), 1);
    let ids = [puffs[0].smoke, puffs[0].fire];
    let check = |app: &App, expected| {
        for id in ids {
            assert_eq!(*app.world().get::<Visibility>(id).unwrap(), expected);
        }
    };
    check(&app, Visibility::Hidden);
    look(&mut app, 8.);
    app.update();
    check(&app, Visibility::Inherited);
    look(&mut app, 32.);
    app.update();
    check(&app, Visibility::Hidden);

    // Возраст идёт в тумане, но замирает вместе со временем матча.
    let flame = *app.world().get::<Transform>(ids[1]).unwrap();
    app.world_mut().resource_mut::<Game>().world_time = Duration::from_millis(1792);
    app.update();
    let loop_flame = *app.world().get::<Transform>(ids[1]).unwrap();
    assert_ne!(flame, loop_flame);
    app.update();
    assert_eq!(*app.world().get::<Transform>(ids[1]).unwrap(), loop_flame);
    app.world_mut().resource_mut::<Game>().buildings[0].hp = 4300;
    for tick in 201..400 {
        app.world_mut().resource_mut::<Game>().tick = Some(tick);
        app.update();
        if app.world().resource::<WorldFxRes>().fire_count() == 0 {
            break;
        }
    }
    assert!(ids
        .iter()
        .all(|id| app.world().get::<Transform>(*id).is_none()));
    app.world_mut().resource_mut::<Game>().buildings[0].hp = 1;
    for tick in 400..600 {
        app.world_mut().resource_mut::<Game>().tick = Some(tick);
        app.update();
        if app.world().resource::<WorldFxRes>().fire_count() == 1 {
            break;
        }
    }
    let relit = &app.world().resource::<WorldFxRes>().smoke[0]
        .as_ref()
        .unwrap()
        .puffs[0];
    assert_eq!(relit.born, Duration::from_millis(1792));
    assert_eq!(relit.frame, 0);
    app.world_mut().resource_mut::<Game>().buildings[0]
        .id
        .generation += 1;
    app.update();
    assert_eq!(app.world().resource::<WorldFxRes>().fire_count(), 0);
    app.world_mut().resource_mut::<Game>().buildings[0].built = false;
    app.update();
    assert!(app.world().resource::<WorldFxRes>().smoke[0].is_none());
}

#[test]
fn moving_fragment_and_fresh_dust_follow_sight() {
    let mut app = app();
    app.add_systems(Update, advance_debris);
    let ent = app
        .world_mut()
        .spawn((Transform::default(), Visibility::Inherited))
        .id();
    app.world_mut()
        .resource_mut::<WorldFxRes>()
        .chunks
        .push(Chunk {
            ent,
            pos: Vec3::new(8., 1., 8.),
            vel: Vec3::X * 30.,
            spin: Vec3::ZERO,
        });
    look(&mut app, 8.);
    app.update();
    assert_eq!(
        app.world().get::<Visibility>(ent),
        Some(&Visibility::Inherited)
    );
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(std::time::Duration::from_millis(200));
    app.update(); // x=14 — за краем обзора, ещё в воздухе.
    assert_eq!(
        app.world().get::<Visibility>(ent),
        Some(&Visibility::Hidden)
    );
    app.update(); // посадка и отложенная команда спавна пыли
    assert!(app.world().get_entity(ent).is_err());
    let dust = app.world().resource::<WorldFxRes>().flashes[0].ent;
    assert_eq!(
        app.world().get::<Visibility>(dust),
        Some(&Visibility::Hidden)
    );
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(std::time::Duration::ZERO);
    look(&mut app, 20.);
    app.update();
    assert_eq!(
        app.world().get::<Visibility>(dust),
        Some(&Visibility::Inherited)
    );
    look(&mut app, 8.);
    app.update();
    assert_eq!(
        app.world().get::<Visibility>(dust),
        Some(&Visibility::Hidden)
    );
}
