//! Фундамент карты (пакет Ф1, docs/spec/terrain.md): полутайловая решётка
//! коллизий в два слоя, слой высот, бонус дальности от высоты, двенадцать
//! слотов игроков. Проверяется наблюдаемое поведение мира, а не внутренности
//! карты — юнит-тесты самой решётки живут в `crates/sim/src/map.rs`.

use sim::building::half_cell_center;
use sim::map::{half_cell_of, Layer, TAG_NONE};
use sim::scenario::{self, CLASS_MUSKETEER, CLASS_PIKEMAN};
use sim::snapshot::{load, save, state_hash};
use sim::{BuildingClass, Command, Footprint, Fx, Map, PlaceError, World, V2};

fn fx(n: i64, d: i64) -> Fx {
    Fx::from_num(n) / d
}

/// «Хижина» 3×3 полуклетки без запаса вокруг — тот самый случай спеки §5.8:
/// два таких здания обязаны вставать с зазором в ОДНУ полуклетку.
fn hut_classes() -> Vec<BuildingClass> {
    let mut hut = BuildingClass::simple("hut", 100, Footprint::rect(3, 3));
    hut.clearance = 0;
    vec![hut]
}

const CLASS_HUT: u16 = 0;

/// §5.8 спеки: постановка вплотную. Футпринт 3×3 полуклетки с якорем в (10,10)
/// кроет полуклетки 9..11; сосед с якорем в (13,10) кроет 12..14 — между ними
/// ровно одна свободная полуклетка. На тайловой решётке (до Ф1) занятость
/// огрублялась до тайлов 4..5 и 6..7, и такая пара была невозможна.
#[test]
fn two_buildings_stand_one_half_cell_apart() {
    let mut w = World::new(1, Map::open(32, 32), Vec::new()).with_building_classes(hut_classes());
    let a = w
        .place_building(0, CLASS_HUT, half_cell_center(10, 10))
        .expect("первая хижина");
    let b = w
        .place_building(0, CLASS_HUT, half_cell_center(13, 10))
        .expect("вторая хижина обязана встать через одну полуклетку");
    assert_eq!(w.building(a).unwrap().anchor, (10, 10));
    assert_eq!(w.building(b).unwrap().anchor, (13, 10));

    // Зазор между ними — свободная полуклетка, а тайл 5 (полуклетки 10..11)
    // и тайл 6 (12..13) заняты частично.
    assert_eq!(w.map.occupancy_half(11, 10), 1);
    assert_eq!(w.map.occupancy_half(12, 10), 1);
    assert_eq!(w.map.occupancy_half(11, 12), 0, "ниже футпринта чисто");

    // Наложение по-прежнему запрещено: якорь в (12,10) накрыл бы клетки
    // 11..13 по X, то есть и хвост первой хижины, и голову второй.
    assert_eq!(
        w.place_building(0, CLASS_HUT, half_cell_center(12, 10)),
        Err(PlaceError::Blocked)
    );
}

/// Проход шириной в одну полуклетку — настоящий: юнит по нему проходит.
/// Стена из тегов рельефа с дыркой в одну полуклетку; на тайловой решётке
/// такой дырки не существовало бы вовсе.
#[test]
fn unit_walks_through_a_half_cell_gap() {
    let mut map = Map::open(24, 16);
    // Стена по полуклетке hx = 24 (мировая координата 12.0..12.5), дырка в
    // hz = 16 (мировая 8.0..8.5).
    for hz in 0..map.half_height() {
        if hz != 16 {
            map.set_tag_both(24, hz, sim::map::TAG_TERRAIN);
        }
    }
    let mut w = World::new(1, map, scenario::m1_classes());
    let u = w.spawn(0, CLASS_PIKEMAN, V2::new(fx(6, 1), fx(17, 2)));
    let goal = V2::new(fx(18, 1), fx(17, 2));
    w.step(&[Command::Move {
        units: vec![u],
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    for _ in 0..900 {
        w.step(&[]);
    }
    let pos = w.unit(u).unwrap().pos;
    assert!(
        pos.x > fx(25, 2),
        "юнит обязан пройти сквозь дырку в полуклетку, а он застрял на x = {pos:?}"
    );
}

/// Здание перестало быть «тайловой» преградой: юнит проходит между зданием и
/// тем, что раньше было занятым тайлом. Здесь проверяется главный смысл Ф1 —
/// проходимость считается по тем же клеткам, что и футпринт.
#[test]
fn half_cell_next_to_building_is_walkable() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes())
        .with_building_classes(hut_classes());
    w.place_building(0, CLASS_HUT, half_cell_center(20, 20))
        .expect("хижина");
    // Футпринт кроет полуклетки 19..21 → тайлы 9..10 частично.
    assert!(w.map.is_blocked(10, 10), "тайл под зданием занят целиком");
    // А полуклетка 18 (мировая 9.0..9.5) в том же тайле 9 свободна.
    assert!(!w.map.blocked_half(18, 20));
    assert_eq!(w.map.tag(18, 20, Layer::Units), TAG_NONE);
    assert_eq!(w.map.tag(19, 20, Layer::Units), sim::map::TAG_BUILDING);
    // И в слое зданий она тоже занята — новое место рядом не встанет.
    assert_eq!(w.map.tag(19, 20, Layer::Buildings), sim::map::TAG_BUILDING);
}

/// §5.5 спеки в поведении мира: стрелок с плато держит цель на бо́льшей
/// дистанции. Мушкетёр захватывает безоружного барабанщика, тот убегает;
/// стрелок идёт следом ровно до своей эффективной дальности
/// `radiusmax + rbonus` (unit.script:8033) и там останавливается.
///
/// Барабанщик выбран целью намеренно: без оружия он не ищет целей сам и не
/// отвечает — замер меряет одну величину.
///
/// Цель назначается ПРИКАЗОМ (`attackobj` с lock-target), а не автозахватом:
/// с пакета Ядро-1 гистерезиса нет, и автозахваченная цель отваливается,
/// едва уйдя за `searchradius` (`unit.script:8088`) — у мушкетёра он равен
/// `radiusmax`, то есть ровно дистанции удержания. У lock-цели предела нет
/// вовсе, поэтому замер меряет именно `radiusmax + rbonus`.
#[test]
fn shooter_on_a_plateau_keeps_target_further_away() {
    // Дистанция, на которой мушкетёр встал за убегающей целью.
    fn hold_distance(map: Map) -> Fx {
        let mut w = World::new(1, map, scenario::m1_classes());
        let shooter = w.spawn(0, CLASS_MUSKETEER, V2::new(fx(8, 1), fx(16, 1)));
        // Зафиксировать личную поправку на ходу для замера только высоты.
        w.units[shooter.index as usize].uniqrnd = Fx::ZERO;
        let runner = w.spawn(1, scenario::CLASS_DRUMMER, V2::new(fx(20, 1), fx(16, 1)));
        w.step(&[Command::Attack {
            units: vec![shooter],
            target: sim::Target::Unit(runner),
        }]);
        for _ in 0..16 {
            w.step(&[]);
        }
        w.step(&[Command::Move {
            units: vec![runner],
            goal: V2::new(fx(40, 1), fx(16, 1)),
            attack: false,
            dir: V2::ZERO,
        }]);
        for _ in 0..600 {
            w.step(&[]);
        }
        let s = w.unit(shooter).expect("стрелок жив").pos;
        let r = w.unit(runner).expect("цель жива").pos;
        (r - s).len()
    }

    // На равнине стрелок держит цель на range_max = 15.
    let flat = hold_distance(Map::open(48, 32));
    assert!(
        (flat - Fx::from_num(15)).abs() < fx(1, 10),
        "на равнине дистанция удержания обязана быть 15 тайлов, вышло {flat}"
    );

    // Плато высотой 2 на левой половине карты (вершины до x = 24): прибавка
    // (2 - 0) * 2 = 4 тайла, стрелок встаёт на 19 и с плато не сходит.
    let mut hill = Map::open(48, 32);
    for vy in 0..=32 {
        for vx in 0..=24 {
            hill.set_height(vx, vy, Fx::from_num(2));
        }
    }
    let uphill = hold_distance(hill);
    assert!(
        (uphill - Fx::from_num(19)).abs() < fx(1, 10),
        "с плато дистанция удержания обязана быть 15+4 тайла, вышло {uphill}"
    );
}

/// Двенадцать слотов игроков (решение владельца 2026-08-07): слот 11 —
/// «игрок-наёмник» оригинала. Проверяем, что слоты 8..11 больше не
/// отбрасываются.
#[test]
fn twelve_player_slots() {
    assert_eq!(sim::MAX_PLAYERS, 12);
    let mut w = World::new(1, Map::open(16, 16), scenario::m1_classes());
    w.set_resources(11, [100; 6]);
    assert_eq!(w.resources(11)[0], 100);
    assert_eq!(w.resources(8)[0], 0);
    let u = w.spawn(11, CLASS_PIKEMAN, V2::from_int(4, 4));
    assert!(w.unit(u).is_some(), "юнит слота 11 обязан родиться");
    assert_eq!(w.alive_by_owner(11), 1);
    // Слот 12 по-прежнему за границей.
    w.set_resources(12, [7; 6]);
    assert_eq!(w.resources(12)[0], 0);
}

/// Карта целиком (теги обоих слоёв, занятость, высоты) едет в снапшот и,
/// значит, в state-hash: правило 4 CLAUDE.md.
#[test]
fn map_layers_and_heights_survive_snapshot() {
    let mut map = Map::open(12, 12);
    map.set_tag(4, 5, Layer::Units, sim::map::TAG_WATER);
    map.set_tag(6, 7, Layer::Buildings, sim::map::TAG_TERRAIN);
    map.set_height(3, 3, fx(7, 4));
    let mut w = World::new(5, map, scenario::m1_classes()).with_building_classes(hut_classes());
    w.place_building(0, CLASS_HUT, half_cell_center(16, 16))
        .expect("хижина");
    let before = state_hash(&w);

    let bytes = save(&w).expect("снапшот");
    let restored = load(&bytes).expect("загрузка");
    assert_eq!(state_hash(&restored), before);
    assert_eq!(restored.map.tag(4, 5, Layer::Units), sim::map::TAG_WATER);
    assert_eq!(restored.map.tag(4, 5, Layer::Buildings), TAG_NONE);
    assert_eq!(
        restored.map.tag(6, 7, Layer::Buildings),
        sim::map::TAG_TERRAIN
    );
    assert_eq!(restored.map.height_at_vertex(3, 3), fx(7, 4));
    assert_eq!(restored.map.occupancy_half(16, 16), 1);

    // Высота — часть состояния: правка одной вершины меняет hash.
    let mut other = restored.clone();
    other.map.set_height(3, 3, fx(7, 4) + Fx::DELTA);
    assert_ne!(state_hash(&other), before, "высоты обязаны быть в hash");
}

/// Адресация: точка и её полуклетка согласованы на границах клеток.
#[test]
fn addressing_round_trip() {
    for k in [0, 1, 2, 63, 639] {
        let c = half_cell_center(k, k);
        assert_eq!(half_cell_of(c), (k, k));
    }
    // Граница клетки принадлежит правой: [k/2, (k+1)/2).
    assert_eq!(half_cell_of(V2::new(fx(1, 2), fx(1, 2))), (1, 1));
    assert_eq!(
        half_cell_of(V2::new(fx(1, 2) - Fx::DELTA, fx(1, 2) - Fx::DELTA)),
        (0, 0)
    );
}
