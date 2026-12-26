use super::*;

#[test]
fn player_hud_does_not_report_hidden_units_or_projectiles() {
    let mut world = sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes());
    world.spawn(0, 0, sim::Map::tile_center(3, 3));
    let mut game = Game::new();
    game.stage = sim::MatchStage::Running;
    game.side = Some(0);
    game.units = client::logic::view_units(&world);
    world.spawn(1, 0, sim::Map::tile_center(55, 55));
    let with_enemy = client::logic::view_units(&world);
    let mut app = App::new();
    app.insert_resource(game)
        .insert_resource(NetRes::for_test_world(world))
        .init_resource::<SelRes>()
        .init_resource::<VatRes>()
        .init_resource::<DiagnosticsStore>()
        .add_systems(Update, update);
    let id = app.world_mut().spawn((HudText, Text::default())).id();
    let read = |app: &mut App| {
        app.update();
        app.world().get::<Text>(id).unwrap().0.clone()
    };
    let first = read(&mut app);
    assert!(first.contains("own 1"));
    app.world_mut().resource_mut::<Game>().units = with_enemy;
    assert_eq!(read(&mut app), first);
    app.world_mut().resource_mut::<Game>().projectiles = 9;
    assert_eq!(read(&mut app), first);
    app.world_mut().resource_mut::<Game>().side = Some(SIDE_OBSERVER);
    assert!(read(&mut app).contains("side0 1 / side1 1 | proj 9"));
}
