//! Сходится ли «резинка» стены с тем, что построит ядро.
//!
//! Клиент рисует предпросмотр чистыми функциями ядра
//! ([`sim::wall::line_cells`] / [`sim::wall::sprites`]), а вердикт клетки берёт
//! у [`sim::World::can_place_building`]. Тест проверяет ровно стык: набор
//! клеток совпадает клетка в клетку, а «зелёные» клетки предпросмотра — те же,
//! что ядро действительно заложило.
//!
//! Разбор расхождения (клетки, которые предпросмотр красит красным, а команда
//! всё-таки строит) — `docs/design/client-wiring.md` §7.

use client::logic::walls::{self, WallDraft};
use sim::building::USAGE_HARDWALL;
use sim::class::USAGE_PEASANT;
use sim::{BuildingClass, Command, Footprint, Fx, Map, World, V2};

const WALL: u16 = 0;
const HOUSE: u16 = 1;

fn stone_wall() -> BuildingClass {
    let mut c = BuildingClass::simple("eurswa", 50_000, Footprint::rect(2, 2));
    c.usage = USAGE_HARDWALL;
    c.bwall = true;
    c.price = [0, 0, 50, 0, 0, 0];
    c.buildtime = 288;
    c
}

/// Обычное здание — источник «зазора от построек» (misc.script:4698-4711).
fn house() -> BuildingClass {
    BuildingClass::simple("eurhou", 1000, Footprint::rect(4, 4))
}

fn world() -> World {
    let mut peasant = sim::scenario::m1_classes().remove(0);
    peasant.sid = "peaaus".into();
    peasant.usage = USAGE_PEASANT;
    peasant.weapon = None;
    let mut w = World::new(1, Map::open(64, 64), vec![peasant])
        .with_building_classes(vec![stone_wall(), house()]);
    w.set_resources(0, [1000; sim::NUM_RESOURCES]);
    w
}

/// Тайлы, на которых реально появились сегменты.
fn built_tiles(w: &World) -> Vec<(i32, i32)> {
    let mut v: Vec<(i32, i32)> = w
        .walls
        .iter()
        .flat_map(|c| c.cells.iter())
        .map(|c| c.tile)
        .collect();
    v.sort();
    v
}

/// Клетки предпросмотра, которые клиент красит «можно» (вердикт ядра без
/// призраков кластера).
fn preview_ok(w: &World, draft: &WallDraft, cursor: (i32, i32)) -> Vec<(i32, i32)> {
    walls::preview(&draft.line(Some(cursor)), &w.map)
        .into_iter()
        .filter(|(tile, _)| {
            !matches!(
                w.can_place_building(0, draft.class, sim::wall::cell_center(*tile)),
                Err(e) if e != sim::PlaceError::NoResources
            )
        })
        .map(|(tile, _)| tile)
        .collect()
}

/// Чистое поле: предпросмотр обещает N клеток — ядро кладёт ровно те же N.
#[test]
fn clean_polyline_is_built_exactly_as_previewed() {
    let mut w = world();
    let mut draft = WallDraft::new(WALL);
    draft.push((10, 30));
    draft.push((24, 30));
    let cursor = (30, 24);
    let planned: Vec<(i32, i32)> = walls::preview(&draft.line(Some(cursor)), &w.map)
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    let mut ok = preview_ok(&w, &draft, cursor);
    assert_eq!(ok.len(), planned.len(), "в чистом поле красных клеток нет");

    let mut vertices = draft.vertices.clone();
    vertices.push(cursor);
    w.step(&[Command::BuildWall {
        owner: 0,
        class: WALL,
        vertices,
        builders: Vec::new(),
    }]);
    ok.sort();
    assert_eq!(built_tiles(&w), ok, "построено ровно то, что обещал показ");
    assert!(planned.len() > 15, "ломаная длиннее пятнадцати клеток");
}

/// Дом посреди ломаной: клетки его зазора предпросмотр красит красным, и ядро
/// их действительно пропускает — «молчаливая дырка» видна ДО двойного клика.
#[test]
fn building_gap_shows_as_holes_and_the_core_skips_them() {
    let mut w = world();
    w.place_building(0, HOUSE, Map::tile_center(17, 30))
        .expect("дом поставлен");
    let mut draft = WallDraft::new(WALL);
    draft.push((10, 30));
    let cursor = (24, 30);
    let planned: Vec<(i32, i32)> = walls::preview(&draft.line(Some(cursor)), &w.map)
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    let mut ok = preview_ok(&w, &draft, cursor);
    assert!(
        ok.len() < planned.len(),
        "часть клеток обязана быть красной: {ok:?}"
    );

    let mut vertices = draft.vertices.clone();
    vertices.push(cursor);
    w.step(&[Command::BuildWall {
        owner: 0,
        class: WALL,
        vertices,
        builders: Vec::new(),
    }]);
    ok.sort();
    assert_eq!(built_tiles(&w), ok, "дырки ровно там, где показано");
}

/// Крестьянин, стоящий на клетке будущей стены, тоже даёт дырку
/// (`unit_in_way`, misc.script:5039-5057) — и она видна в предпросмотре.
#[test]
fn unit_in_the_way_shows_as_a_hole() {
    let mut w = world();
    w.spawn(
        0,
        0,
        V2::new(
            Fx::from_num(15) + Fx::ONE / 2,
            Fx::from_num(30) + Fx::ONE / 2,
        ),
    );
    let mut draft = WallDraft::new(WALL);
    draft.push((10, 30));
    let cursor = (20, 30);
    let mut ok = preview_ok(&w, &draft, cursor);
    assert!(
        !ok.contains(&(15, 30)),
        "клетка под крестьянином — красная: {ok:?}"
    );
    let mut vertices = draft.vertices.clone();
    vertices.push(cursor);
    w.step(&[Command::BuildWall {
        owner: 0,
        class: WALL,
        vertices,
        builders: Vec::new(),
    }]);
    ok.sort();
    assert_eq!(built_tiles(&w), ok);
}
