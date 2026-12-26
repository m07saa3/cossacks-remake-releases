use super::*;
use crate::{camera::Terrain, game::Game, input::SelRes, render::water::HeightField};
use sim::{
    building::{BuildingClass, Footprint},
    Fx, Map,
};
use std::sync::Arc;

fn terrain(m: &Map) -> Terrain {
    let h = Arc::new(HeightField::from_map(m));
    Terrain::new(h.clone(), h.range())
}

#[test]
fn wet_and_dry_depressions_are_not_interchangeable() {
    let mut map = Map::open(32, 32);
    map.set_height(16, 16, Fx::from_num(-2));
    let at = |m: &Map| marker_pos(&terrain(m), Some(m), (16., 16.)).y;
    assert_eq!(at(&map), -2. + Y_ARROW);
    map.build_water_fields(&sim::map::HeightMask::new(32, 32, vec![255; 1024]));
    assert_eq!(at(&map), -0.5 + Y_ARROW);
    map.set_height(16, 16, Fx::from_num(2));
    assert_eq!(at(&map), 2. + Y_ARROW);
    assert_eq!(
        marker_pos(&Terrain::default(), None, (4., 5.)),
        Vec3::new(4., Y_ARROW, 5.)
    );
}

#[test]
fn flag_and_arrow_appear_at_target_height_and_do_not_drift() {
    let cls = BuildingClass::simple("denbar", 1000, Footprint::rect(4, 4));
    let mut w = sim::World::new(1, Map::open(32, 32), Vec::new()).with_building_classes(vec![cls]);
    let id = w.place_building(0, 0, Map::tile_center(6, 6)).unwrap();
    w.map.set_height(12, 12, Fx::from_num(3));
    w.map.set_height(13, 13, Fx::from_num(-1));
    let mut game = Game::new();
    game.terrain = terrain(&w.map);
    game.buildings = client::logic::view_buildings(&w);
    let b = &mut game.buildings[0];
    b.can_rally = true;
    b.rally_set = true;
    b.rally = (12., 12.);
    let mut sel = SelRes::default();
    sel.buildings.push(id);
    let mut markers = MarkerRes {
        rally_assets: Some(default()),
        rally_tried: true,
        arrow: Some(ArrowAssets {
            frames: vec![default()],
            material: default(),
            fps: 1.,
        }),
        tried: true,
        ..default()
    };
    markers.move_arrow(b.rally);
    let mut app = App::new();
    app.insert_resource(markers)
        .insert_resource(game)
        .insert_resource(sel)
        .insert_resource(GameDirRes(None))
        .init_resource::<Time>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<StandardMaterial>>()
        .add_systems(Update, (sync_rally, sync_markers).chain());
    app.update();
    let state = app.world().resource::<MarkerRes>();
    let (flag, arrow) = (state.rally[0], state.live[0].ent);
    let pos = |app: &App, e| app.world().get::<Transform>(e).unwrap().translation;
    for _ in 0..3 {
        for e in [flag, arrow] {
            assert_eq!(pos(&app, e), Vec3::new(12., 3. + Y_ARROW, 12.));
        }
        app.update();
    }
    app.world_mut().resource_mut::<Game>().buildings[0].rally = (13., 13.);
    app.update();
    assert_eq!(pos(&app, flag), Vec3::new(13., -1. + Y_ARROW, 13.));
    app.world_mut().resource_mut::<Game>().buildings[0].alive = false;
    app.update();
    assert_eq!(
        *app.world().get::<Visibility>(flag).unwrap(),
        Visibility::Hidden
    );
}
