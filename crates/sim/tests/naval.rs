//! Море, первый слой (кирпич N-K81, спека `docs/spec/naval.md` §3-§5):
//! точка воды верфи, найм и спуск корабля, ход по воде.
//!
//! Планка сверки — **data**: числа берутся из оригинала со ссылкой
//! `файл:строка` (пути от `data\` Steam-копии), допуск ноль.
//!
//! N-K91 — самопоиск боевых кораблей (§7.4).

use sim::building::{BuildingClass, Footprint, PlaceError, USAGE_PORT};
use sim::class::{UnitClass, MEDIA_WATER};
use sim::map::{Layer, TAG_WATER};
use sim::naval;
use sim::production::ProduceEntry;
use sim::scenario::{m1_classes, CLASS_PIKEMAN};
use sim::world::Order;
use sim::{Command, Fx, Map, Target, World, NUM_RESOURCES, V2};

/// Индекс класса лодки в наборе тестов ([`classes`]).
const CLASS_BOAT: u16 = 6;

/// Набор классов: шесть сухопутных из `m1_classes` плюс ФРЕГАТ с настоящими
/// морскими числами.
///
/// Скорость 0.028125 тайла за шаг при `MoveStepInterval = 25` мс
/// (`animations/ref/refspeed.acl:124-129` — пресет `frigatewalk`,
/// `data/objects/ref/refunit.prop:177`) = 1.125 тайла/с; поворот корпуса
/// `TrackPointTurnStep = 2.225` за шаг `TurnStepInterval = 50` мс
/// (`refunit.prop:191`), то есть 2.225 °/тик. Радиус тела —
/// `objprop.radius` = 90 px (`gc_obj_radius_ship_frigate`, `unit.script:1962`,
/// `dmscript.global:674`) = 1.6875 тайла — та же величина, что у пехоты
/// (радиус инерции столкновений, 9 × 0.16, в ядро не переносится: N-K81b).
fn classes() -> Vec<UnitClass> {
    let mut v = m1_classes();
    assert_eq!(v.len(), CLASS_BOAT as usize, "фрегат — хвост набора");
    let mut ship = v[CLASS_PIKEMAN as usize].clone();
    ship.sid = "frigate".into();
    ship.media = MEDIA_WATER;
    ship.speed = Fx::from_num(1125) / 1000;
    ship.move_turn_step = Fx::from_num(2225) / 1000;
    ship.move_step_interval_ms = 25;
    ship.radius = Fx::from_num(90 * 3) / 160;
    ship.build_ticks = 10;
    ship.price = [0; NUM_RESOURCES];
    v.push(ship);
    v
}

/// Верфь: `usage = gc_obj_usage_port` (dmscript.global:326), нанимает фрегат
/// в ячейке (5,0) — как `<com>por` в таблице нации (country.script:3108).
/// Точек выхода у портов в `objcustom.cfg` НЕТ ни у одного из пяти, поэтому
/// список пуст: корабль выходит на воду, а не по коридору.
fn port() -> BuildingClass {
    let mut c = BuildingClass::simple("eurpor", 2000, Footprint::rect(4, 4));
    c.usage = USAGE_PORT;
    c.farm = 150;
    c.produces = vec![ProduceEntry::new(CLASS_BOAT, 5, 0)];
    c
}

/// Карта 64×64: суша, а ниже `top` (в ТАЙЛАХ) — сплошная вода в обоих слоях
/// (`MapDrawCollision(..., 1, True)`, texturemap.inc:83-86).
fn sea_map(top: i32) -> Map {
    let mut map = Map::open(64, 64);
    for hz in top * 2..128 {
        for hx in 0..128 {
            map.set_tag_both(hx, hz, TAG_WATER);
        }
    }
    map
}

fn world(map: Map) -> World {
    let mut w = World::new(7, map, classes()).with_building_classes(vec![port()]);
    w.set_resources(0, [10_000; NUM_RESOURCES]);
    w
}

// ---- §3.2 точка воды верфи ----------------------------------------------

/// `_misc_GetPortResourcePoint` при `bPrecise = True` (misc.script:4530-4634):
/// угол кратен 5°, дистанция не меньше 7.5, точка — на воде.
#[test]
fn port_point_is_a_ray_of_five_degrees_at_least_seven_and_a_half() {
    // Берег по прямой: вода ниже y = 40, верфь в (32, 32) — до кромки 8
    // тайлов, то есть внутри окна перебора 3..11.
    let map = sea_map(40);
    let port = Map::tile_center(32, 32);
    let p = naval::port_resource_point(&map, port).expect("вода рядом с верфью");
    let d = (p - port).len();
    assert!(
        d >= Fx::from_num(15) / 2,
        "дистанция {d} меньше 7.5 (misc.script:4626-4627)"
    );
    assert!(
        d <= Fx::from_num(11),
        "дистанция {d} больше maxDist = 11 (misc.script:4528)"
    );
    // Луч кратен 5° и смотрит в воду: у прямого берега это ровно «вниз»
    // (+Z наших осей), то есть угол 270°.
    assert_eq!(map.tag_at(p, Layer::Units), TAG_WATER, "точка не на воде");
    assert_eq!(p.x, port.x, "прямой берег — луч строго поперёк");
}

/// Воды вокруг нет — точки нет, и верфь поставить нельзя
/// (`bport` в `_misc_CanPlaceBuilding`, misc.script:4665-4670).
#[test]
fn dry_map_has_no_port_point_and_no_port() {
    let dry = Map::open(64, 64);
    assert_eq!(
        naval::port_resource_point(&dry, Map::tile_center(32, 32)),
        None
    );
    let mut dry_world = world(dry);
    assert_eq!(
        dry_world.place_building(0, 0, Map::tile_center(32, 32)),
        Err(PlaceError::NoWater),
        "верфь без воды"
    );
    // У воды — можно.
    let mut w2 = world(sea_map(40));
    assert!(w2.place_building(0, 0, Map::tile_center(32, 32)).is_ok());
    // А в глубине суши — по-прежнему нельзя: до воды 30 тайлов, а перебор
    // идёт только до 11 (misc.script:4528).
    assert_eq!(
        w2.place_building(0, 0, Map::tile_center(32, 8)),
        Err(PlaceError::NoWater)
    );
}

/// Вода ДАЛЬШЕ `maxDist = 11` не считается: перебор начинается с пробного
/// луча ровно на одиннадцати тайлах (misc.script:4540-4543).
#[test]
fn water_beyond_eleven_tiles_is_not_seen() {
    let map = sea_map(40);
    // Центр верфи — центр полуклетки: `tile_center(32, 26)` даёт (32.5, 26.5),
    // а здание встаёт в (32.75, 26.75), до кромки воды 13.25 тайла. Пробный
    // луч бьёт на 11 и читает тег радиусом в полуклетку, то есть достаёт
    // 11.25 — воды не видит.
    let far = sim::map::half_cell_center(65, 53);
    assert_eq!(naval::port_resource_point(&map, far), None);
    // Пододвинули на два тайла — вода в окне, точка нашлась.
    let near = sim::map::half_cell_center(65, 57);
    assert!(naval::port_resource_point(&map, near).is_some());
}

// ---- §4 найм и спуск корабля --------------------------------------------

/// Корабль сходит со стапеля В ТОЧКЕ ВОДЫ верфи, а не в центре здания и не в
/// точке выхода (`_unit_OrderLeave`, unit.script:4438-4439;
/// `doprogressorders.inc:269-270`).
#[test]
fn hired_ship_is_launched_at_the_water_point() {
    let mut w = world(sea_map(40));
    let b = w.place_building(0, 0, Map::tile_center(32, 32)).unwrap();
    // Точка считается от ЦЕНТРА здания (`Building::pos`, полуклетка), а не от
    // координаты клика: `GetGameObjectPositionXByHandle(goHnd)`,
    // misc.script:4523-4524.
    let centre = w.buildings[b.index as usize].pos();
    let point = naval::port_resource_point(&w.map, centre).expect("точка");
    w.step(&[Command::Produce {
        buildings: vec![b],
        class: CLASS_BOAT,
        amount: 1,
    }]);
    for _ in 0..20 {
        w.step(&[]);
        if w.units.iter().any(|u| u.alive) {
            break;
        }
    }
    let ship = w.units.iter().find(|u| u.alive).expect("корабль нанят");
    assert_eq!(ship.class, CLASS_BOAT);
    // Рождён РОВНО в точке воды верфи.
    assert_eq!(ship.pos, point, "корабль родился не в точке воды");
    // Сама точка при этом может лежать на полуклетке СУШИ: тег читается
    // радиусом 1 (`GetMapCollisionTagInRadius(..., 1, True)`,
    // misc.script:4543), то есть «вода рядом», а не «вода здесь». Оригинал
    // сталкивает такой корабль на воду мувером, у нас это делает ветка
    // «уплыть на воду» (`unit.inc/nothing.inc:566-584`) — проверяем, что она
    // доводит дело до конца.
    let id = sim::world::UnitId {
        index: 0,
        generation: ship.generation,
    };
    for _ in 0..200 {
        w.step(&[]);
    }
    assert_eq!(
        w.map.tag_at(w.units[id.index as usize].pos, Layer::Units),
        TAG_WATER,
        "спущенный корабль остался на суше"
    );
}

/// `GetPortPlaceIsFree` (building.inc/doprogressorders.inc:16-49) переносится
/// ВМЕСТЕ с вывернутым условием оригинала: `continue` при
/// `not CIMovable(порт)` (`:37-38`, `ref/refbuilding.prop:106`) уносит и
/// приказ «отойди», и `Result := False`.
///
/// Наблюдаемо: корабль С приказом движения у стапеля производство СТОПОРИТ,
/// а стоящий без приказа — НЕТ.
#[test]
fn slipway_is_blocked_by_a_moving_ship_not_by_an_idle_one() {
    let mut w = world(sea_map(40));
    let b = w.place_building(0, 0, Map::tile_center(32, 32)).unwrap();
    let centre = w.buildings[b.index as usize].pos();
    let point = naval::port_resource_point(&w.map, centre).expect("точка");

    // Стоящий у стапеля корабль места не занимает.
    w.spawn(0, CLASS_BOAT, point);
    w.step(&[Command::Produce {
        buildings: vec![b],
        class: CLASS_BOAT,
        amount: 1,
    }]);
    w.step(&[]);
    assert!(
        w.buildings[b.index as usize].orders[0].progress > 0,
        "стоящий корабль стапель не занимает (`continue`, :37-38)"
    );

    // А идущий — занимает: прогресс встаёт на первом же тике заказа.
    let mut w2 = world(sea_map(40));
    let b2 = w2.place_building(0, 0, Map::tile_center(32, 32)).unwrap();
    assert_eq!(w2.buildings[b2.index as usize].pos(), centre);
    let moving = w2.spawn(0, CLASS_BOAT, point);
    w2.step(&[Command::Move {
        units: vec![moving],
        goal: Map::tile_center(50, 50),
        attack: false,
        dir: V2::ZERO,
    }]);
    w2.step(&[Command::Produce {
        buildings: vec![b2],
        class: CLASS_BOAT,
        amount: 1,
    }]);
    for _ in 0..3 {
        w2.step(&[]);
    }
    assert!(
        matches!(w2.units[moving.index as usize].order, Order::Move { .. }),
        "корабль всё ещё идёт"
    );
    assert_eq!(
        w2.buildings[b2.index as usize].orders[0].progress, 0,
        "идущий корабль стапель занимает (`Result := False`, :43)"
    );
}

// ---- §5 ход по воде ------------------------------------------------------

/// Корабль ходит ТОЛЬКО по воде: тег `gc_collisiontag_water = 87`
/// (`squad.script:727-730`), суша ему непроходима.
#[test]
fn ship_walks_on_water_and_never_steps_ashore() {
    let mut w = world(sea_map(32));
    let start = Map::tile_center(10, 40);
    let id = w.spawn(0, CLASS_BOAT, start);
    // Цель — на воде у самой кромки: корабль идёт к берегу, но выйти на сушу
    // не имеет права ни на одном тике.
    w.step(&[Command::Move {
        units: vec![id],
        goal: Map::tile_center(10, 32),
        attack: false,
        dir: V2::ZERO,
    }]);
    for _ in 0..200 {
        w.step(&[]);
        let p = w.units[id.index as usize].pos;
        assert_eq!(
            w.map.tag_at(p, Layer::Units),
            TAG_WATER,
            "корабль вышел на сушу в {p:?}"
        );
    }
    // При этом он всё-таки СДВИНУЛСЯ к берегу.
    assert!(w.units[id.index as usize].pos.y < start.y);
}

/// При достижении STP охрана остаётся активной, ходьба заканчивается
/// (miscext.script:552–574, onendpointreached.inc:15–67).
#[test]
fn frigate_guard_stops_at_its_escort_point() {
    let mut w = world(sea_map(0));
    let target_pos = Map::tile_center(10, 10);
    let target = w.spawn(0, CLASS_BOAT, target_pos);
    let guard = w.spawn(0, CLASS_BOAT, Map::tile_center(16, 10));
    w.step(&[Command::Guard {
        units: vec![guard],
        target: Target::Unit(target),
    }]);
    let ship = w.unit(guard).unwrap();
    assert!(matches!(ship.order, Order::Guard { moving: true, .. }));
    assert!(ship.walking);

    let goal = target_pos + V2::new(Fx::ONE / 2, Fx::ZERO);
    for _ in 0..200 {
        w.step(&[]);
        if !w.unit(guard).unwrap().walking {
            break;
        }
    }
    let ship = w.unit(guard).unwrap();
    assert_eq!(ship.pos, goal);
    assert_eq!(
        ship.order,
        Order::Guard {
            target: Target::Unit(target),
            goal,
            moving: false,
        }
    );
    assert!(!ship.walking);
    w.step(&[]);
    let ship = w.unit(guard).unwrap();
    assert_eq!(ship.pos, goal);
    assert!(!ship.walking);
}

/// Скорость — из класса: `MoveStep`/`MoveStepInterval` пресета `frigatewalk`
/// (refspeed.acl:124-129) = 1.125 тайла/с, то есть 0.05625 тайла за тик.
#[test]
fn ship_speed_comes_from_the_walk_preset() {
    let mut w = world(sea_map(0));
    let id = w.spawn(0, CLASS_BOAT, Map::tile_center(10, 32));
    // Приказ движет юнита В ТОМ ЖЕ тике (фаза `commands` идёт до `movement`),
    // поэтому отсчёт ведём от позиции ПОСЛЕ командного тика.
    w.step(&[Command::Move {
        units: vec![id],
        goal: Map::tile_center(40, 32),
        attack: false,
        dir: V2::ZERO,
    }]);
    let from = w.units[id.index as usize].pos;
    for _ in 0..20 {
        w.step(&[]);
    }
    // Двадцать тиков = секунда.
    let gone = (w.units[id.index as usize].pos - from).len();
    let step = Fx::from_num(1125) / 1000 / 20;
    // Допуск — накопленная ошибка нормировки направления (Fx, 20 шагов).
    let eps = Fx::from_num(1) / 1_000_000;
    assert!(
        (gone - step * 20).abs() < eps,
        "1.125 тайла/с (refspeed.acl:124-129): прошёл {gone}"
    );
}

/// РАЗВОРОТ: корпус доворачивается на `TrackPointTurnStep` за тик
/// (2.225° у фрегата), а не мгновенно.
#[test]
fn ship_turns_hull_by_the_walk_turn_step() {
    let mut w = world(sea_map(0));
    let id = w.spawn(0, CLASS_BOAT, Map::tile_center(32, 32));
    // Ставим корпус носом на восток и гоним корабль на запад — разворот на 180°.
    w.units[id.index as usize].facing = V2::new(Fx::ONE, Fx::ZERO);
    w.step(&[Command::Move {
        units: vec![id],
        goal: Map::tile_center(10, 32),
        attack: false,
        dir: V2::ZERO,
    }]);
    // Один тик — один шаг поворота: команда движет юнита в том же тике.
    let after_one = w.units[id.index as usize].facing;
    // За один тик — не больше 2.225°: косинус угла с исходным курсом не ниже
    // cos(2.225°).
    let dot = after_one.x * Fx::ONE + after_one.y * Fx::ZERO;
    assert!(
        dot >= sim::rotate::cos_deg(Fx::from_num(2225) / 1000),
        "за тик корпус повернулся больше чем на 2.225° (dot = {dot})"
    );
    assert!(dot < Fx::ONE, "корпус вообще не повернулся");
    // Полный разворот (176° сверх порога `CIEpsilonAngle = 4`,
    // unit.inc/initial.inc:36) занимает 80 шагов по 2.225°.
    let mut ticks = 1;
    while w.units[id.index as usize].facing.x > -Fx::from_num(999) / 1000 && ticks < 200 {
        w.step(&[]);
        ticks += 1;
    }
    assert!(
        (75..=85).contains(&ticks),
        "разворот на 180° занял {ticks} тиков вместо ~80"
    );
}

// ---- §5.3 «уплыть на воду» ----------------------------------------------

/// `unit.inc/nothing.inc:566-584`: корабль, оказавшийся не на воде и никуда не
/// идущий, сам получает приказ идти к случайной водной точке и уходит на воду.
#[test]
fn beached_ship_orders_itself_to_water() {
    let mut w = world(sea_map(32));
    // Полуклетка 63 (`y ∈ [31.5, 32)`) — ещё суша, соседняя снизу уже вода.
    let ashore = V2::new(Fx::from_num(20), Fx::from_num(319) / 10);
    let id = w.spawn(0, CLASS_BOAT, ashore);
    assert_ne!(
        w.map.tag_at(ashore, Layer::Units),
        TAG_WATER,
        "старт на суше"
    );
    // Приказа никто не даёт: сдвинуть корабль может только эта ветка.
    for _ in 0..300 {
        w.step(&[]);
    }
    let p = w.units[id.index as usize].pos;
    assert_eq!(
        w.map.tag_at(p, Layer::Units),
        TAG_WATER,
        "корабль остался на суше: {p:?}"
    );
}

/// N-K104 §8.5. Диагностика водной маски для одного и того же Move.
/// В этой модели корпус может пересечь кромку из 63, из 62 для этого
/// потребовалось бы сначала войти в ещё одну сухую полуклетку.
#[test]
fn beached_ship_water_mask_depends_on_the_starting_half_cell() {
    use sim::map::{half_cell_center, half_cell_of};
    let goal = half_cell_center(40, 72);
    for (start_z, expected_z) in [(62, 62), (63, 64)] {
        let mut w = world(sea_map(32));
        let id = w.spawn(0, CLASS_BOAT, half_cell_center(40, start_z));
        let u = &mut w.units[id.index as usize];
        u.facing = V2::from_int(0, 1);
        u.order = Order::Move {
            field: goal,
            goal,
            loose_slot: false,
            arrived: false,
            attack: false,
            dir: u.facing,
            landing: false,
            runaway: false,
        };
        for _ in 0..12 {
            w.step(&[]);
        }
        let u = w.unit(id).unwrap();
        assert_eq!(half_cell_of(u.pos), (40, expected_z));
        assert!(matches!(u.order, Order::Move { arrived: false, .. }));
    }
}

/// Ветка НЕ трогает корабль, который уже на воде, — иначе он каждые 3.075 с
/// получал бы приказ в голову очереди (`nothing.inc:574`).
#[test]
fn ship_on_water_is_never_reordered() {
    let mut w = world(sea_map(0));
    let id = w.spawn(0, CLASS_BOAT, Map::tile_center(20, 20));
    let start = w.units[id.index as usize].pos;
    for _ in 0..300 {
        w.step(&[]);
    }
    assert!(matches!(w.units[id.index as usize].order, Order::Idle));
    assert_eq!(w.units[id.index as usize].pos, start, "корабль стои́т");
}

/// Ветка НЕ перебивает приказ идущему кораблю: гейт
/// `GetGameObjectMyTrackPointMovementModeInt = 0` (`nothing.inc:570`).
#[test]
fn moving_ship_keeps_its_order_even_ashore() {
    let mut w = world(sea_map(32));
    let ashore = V2::new(Fx::from_num(20), Fx::from_num(319) / 10);
    let id = w.spawn(0, CLASS_BOAT, ashore);
    let goal = Map::tile_center(40, 40);
    w.step(&[Command::Move {
        units: vec![id],
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    for t in 0..70 {
        w.step(&[]);
        // Сверяем ТОЧКУ приказа (`field`): личная цель юнита — слот строя и
        // от точки приказа отличается всегда ([`sim::formation::slot`]).
        match w.units[id.index as usize].order {
            Order::Move { field, .. } => assert_eq!(field, goal, "тик {t}: приказ подменён"),
            ref o => panic!("тик {t}: приказ снят: {o:?}"),
        }
    }
}

// ---- §3.4 апгрейд скорости ----------------------------------------------

/// `<csid>aca.28` даёт `speedperc` +40 (country.script:3639-3640), но правит
/// ИНТЕРВАЛ шага целыми миллисекундами: `Floor(25*0.714286) = 17`
/// (`units/unit.inc/initial.inc:234`, `player.script:1930`). Фрегат идёт 1.654 тайла/с, а не 1.575
/// (спека `naval.md` §13.2).
#[test]
fn ship_speed_upgrade_floors_the_step_interval() {
    let defs = vec![sim::upgrade::UpgradeDef {
        cid: 0,
        sid: "ausaca.28".into(),
        place: "eurpor".into(),
        level: 1,
        itype: sim::upgrade::upg_type::SPEEDPERC,
        value: 40,
        enabled: true,
        time_frames: 1,
        x: 0,
        y: 0,
        price: [0; NUM_RESOURCES],
        individual: false,
        requirements: Vec::new(),
        links: Vec::new(),
    }];
    let effects = vec![sim::upgrade::UpgradeEffect {
        cid: 0,
        sid: "ausaca.28".into(),
        tooltip_type: 0,
        weapon_kinds: [0; 3],
        targets: vec!["frigate".into()],
    }];
    let mut w = World::new(7, sea_map(0), classes())
        .with_building_classes(vec![port()])
        .with_upgrades(defs)
        .with_upgrade_effects(effects);
    w.set_resources(0, [10_000; NUM_RESOURCES]);
    let base = sim::upgrade::speed_of(&w, 0, CLASS_BOAT);
    assert_eq!(base, Fx::from_num(1125) / 1000);
    sim::upgrade::apply(&mut w, None, 0, 0);
    let fast = sim::upgrade::speed_of(&w, 0, CLASS_BOAT);
    // 0.028125 * 1000 / 17 = 1.654411764…
    assert_eq!(fast, base * Fx::from_num(25) / Fx::from_num(17));
    assert!(fast > Fx::from_num(1654) / 1000 && fast < Fx::from_num(1655) / 1000);
}

/// Штраф ×1.1 наблюдаем НА КАРТЕ, а не только в чистой функции: два луча
/// находят воду на одной дистанции 3, и побеждает БОЛЬШИЙ индекс — потому что
/// меньший (i = 6, 30°) оштрафован (`misc.script:4556-4561`).
///
/// Сцена собрана так, что других претендентов нет: вода — четыре полуклетки,
/// по паре на луч (на `maxDist = 11`, чтобы луч вообще рассматривался, и на
/// `j = 3`, чтобы внутренний цикл встал на трёх). Соседние лучи отсеиваются
/// пробным лучом: 5° на одиннадцати тайлах — это почти тайл в сторону.
#[test]
fn the_ray_penalty_decides_the_winner_on_a_real_map() {
    let mut map = Map::open(64, 64);
    let port = sim::map::half_cell_center(65, 65);
    let paint = |map: &mut Map, p: V2| {
        let (hx, hz) = sim::map::half_cell_of(p);
        map.set_tag_both(hx, hz, TAG_WATER);
    };
    // Лучи 6 (30°) и 12 (60°): штраф стои́т только на шестом.
    for ray in [6i64, 12] {
        let angle = Fx::from_num(ray * 5);
        paint(
            &mut map,
            port + sim::rotate::rotate_y(Fx::from_num(11), angle),
        );
        paint(
            &mut map,
            port + sim::rotate::rotate_y(Fx::from_num(3), angle),
        );
    }
    let p = naval::port_resource_point(&map, port).expect("вода есть на обоих лучах");
    // Дистанция обоих — 3, но у шестого она стала 3.3, поэтому побеждает
    // двенадцатый; итоговая дистанция поднята до 7.5 (`misc.script:4626-4627`).
    let want = port + sim::rotate::rotate_y(Fx::from_num(15) / 2, Fx::from_num(60));
    assert_eq!(p, want, "победил не 60°: штраф ×1.1 не сработал");
    // Контроль: без штрафа победил бы шестой луч (меньший индекс при равной
    // дистанции — строгое `<`, misc.script:4570).
    let unpenalised = port + sim::rotate::rotate_y(Fx::from_num(15) / 2, Fx::from_num(30));
    assert_ne!(p, unpenalised);
}

// ---- N-K91: nothing.inc:268–336, unit.script:11184–11416 -------------------

fn armed_sea() -> World {
    let mut w = world(sea_map(0));
    let c = &mut w.classes[CLASS_BOAT as usize];
    c.material = sim::class::MATERIAL_WOOD;
    c.kmask = sim::class::mmask(sim::class::MATERIAL_WOOD)
        | sim::class::mmask(sim::class::MATERIAL_BUILDING)
        | sim::class::mmask(sim::class::MATERIAL_BODY);
    let wp = c.weapon.as_mut().unwrap();
    wp.range_min = Fx::from_num(4);
    wp.range_max = Fx::from_num(20);
    wp.detect = Fx::from_num(16);
    wp.detect_min = Fx::ZERO;
    wp.detect_max = Fx::from_num(100);
    wp.weapon_type = sim::weapon::W_PPOINTT;
    w
}

fn ship(w: &mut World, owner: u8, x: i32, y: i32) -> sim::UnitId {
    let id = w.spawn(owner, CLASS_BOAT, V2::from_int(x, y));
    let u = &mut w.units[id.index as usize];
    u.search_timer = 0;
    u.search_enemy = owner == 0;
    id
}

#[test]
fn ship_search_uses_strict_cell_center_bounds_and_bot_range() {
    // Центры ячеек: 10, 14, 26, 30 (misc.script:2004–2011).
    for (bot, x, found) in [
        (false, 14, false),
        (false, 26, false),
        (false, 30, false),
        (true, 26, true),
        (true, 30, false),
    ] {
        let mut w = armed_sea();
        w.set_bot(0, bot);
        let a = ship(&mut w, 0, 10, 10);
        let b = ship(&mut w, 1, x, 10);
        w.step(&[]);
        let u = w.unit(a).unwrap();
        assert_eq!(u.chase, found.then_some(Target::Unit(b)), "{bot} {x}");
        assert_eq!(sim::orders::is_static(u, 0), found && bot);
    }
}

#[test]
fn ship_search_prefers_ship_weight_and_draws_once_in_the_best_cell() {
    let mut w = armed_sea();
    let a = ship(&mut w, 0, 10, 10);
    // Один пехотинец ближе, два корабля дальше. При равном счёте
    // клеток первым идёт x, затем y (unit.script:11307–11309, 11326–11334).
    let land = w.spawn(1, CLASS_PIKEMAN, V2::from_int(18, 10));
    w.units[land.index as usize].search_enemy = false;
    let b = ship(&mut w, 1, 21, 10);
    let c = ship(&mut w, 1, 23, 10);
    ship(&mut w, 1, 21, 14);
    ship(&mut w, 1, 23, 14);
    let mut rng = w.rng.clone();
    let expected = if rng.next_u64() >> 63 == 0 { b } else { c };
    w.step(&[]);
    let u = w.unit(a).unwrap();
    assert_eq!(
        u.order,
        Order::Attack {
            target: Target::Unit(expected),
            lock: false
        }
    );
    assert_eq!(u.art_target.unwrap().distance_factor, Fx::ONE / 2);
    assert_eq!(w.rng, rng);
}

#[test]
fn ship_search_respects_move_guard_reload_and_manual_orders() {
    let mut w = armed_sea();
    let a = ship(&mut w, 0, 10, 10);
    let escort = ship(&mut w, 0, 10, 18);
    w.units[escort.index as usize].search_enemy = false;
    let b = ship(&mut w, 1, 18, 10);
    let c = ship(&mut w, 1, 22, 14);
    let movement = |attack| Command::Move {
        units: vec![a],
        goal: V2::from_int(40, 10),
        attack,
        dir: V2::ZERO,
    };
    w.step(&[movement(false)]);
    assert!(matches!(
        w.unit(a).unwrap().order,
        Order::Move { attack: false, .. }
    ));
    let u = &mut w.units[a.index as usize];
    u.search_timer = 0;
    u.cooldown = 2;
    w.step(&[movement(true)]);
    assert!(matches!(
        w.unit(a).unwrap().order,
        Order::Move { attack: true, .. }
    ));
    w.units[a.index as usize].search_timer = 0;
    w.step(&[Command::Guard {
        units: vec![a],
        target: Target::Unit(escort),
    }]);
    let u = w.unit(a).unwrap();
    assert_eq!(u.chase, Some(Target::Unit(b)));
    assert!(
        matches!(u.queue.as_slice(), [Order::Guard { target, .. }] if *target == Target::Unit(escort))
    );
    w.step(&[Command::Attack {
        units: vec![a],
        target: Target::Unit(c),
    }]);
    let u = w.unit(a).unwrap();
    assert_eq!(
        u.order,
        Order::Attack {
            target: Target::Unit(c),
            lock: true
        }
    );
    assert!(u.queue.is_empty());
    w.step(&[movement(false)]);
    assert_eq!(w.unit(a).unwrap().chase, None);
    w.units[a.index as usize].search_timer = 0;
    w.step(&[
        Command::Stop { units: vec![a] },
        Command::SearchEnemy {
            units: vec![a],
            on: false,
        },
    ]);
    assert_eq!(w.unit(a).unwrap().order, Order::Idle);
}

#[test]
fn bot_static_order_survives_clear_and_snapshot_but_slot_rewrite_clears_it() {
    let mut w = armed_sea();
    w.set_bot(0, true);
    let a = ship(&mut w, 0, 10, 10);
    let b = ship(&mut w, 1, 18, 10);
    w.step(&[Command::Move {
        units: vec![a],
        goal: V2::from_int(40, 10),
        attack: false,
        dir: V2::ZERO,
    }]);
    let u = w.unit(a).unwrap();
    assert!(sim::orders::is_static(u, 0));
    assert!(matches!(u.queue.as_slice(), [Order::Move { .. }]));
    let mut copy = sim::snapshot::load(&sim::snapshot::save(&w).unwrap()).unwrap();
    for world in [&mut w, &mut copy] {
        world.step(&[Command::ClearOrders { units: vec![a] }]);
        let u = world.unit(a).unwrap();
        assert!(u.queue.is_empty());
        assert!(sim::orders::is_static(u, 0));
        assert_eq!(u.chase, Some(Target::Unit(b)));
        world.step(&[Command::Attack {
            units: vec![a],
            target: Target::Unit(b),
        }]);
        assert!(!sim::orders::is_static(world.unit(a).unwrap(), 0));
    }
    assert_eq!(
        sim::snapshot::state_hash(&w),
        sim::snapshot::state_hash(&copy)
    );
}

#[test]
fn bot_move_and_guard_replace_only_the_tail_during_auto_attack_windup() {
    // writemove.inc:122–125, readmove.inc:35–37, player.script:2425–2427.
    for guard in [false, true] {
        let mut w = armed_sea();
        w.set_bot(0, true);
        let weapon = w.classes[CLASS_BOAT as usize].weapon.as_mut().unwrap();
        weapon.windup_ticks = 10;
        let a = ship(&mut w, 0, 10, 10);
        let escort = ship(&mut w, 0, 10, 18);
        w.units[escort.index as usize].search_enemy = false;
        let b = ship(&mut w, 1, 18, 10);
        let movement = |x| Command::Move {
            units: vec![a],
            goal: V2::from_int(x, 10),
            attack: false,
            dir: V2::ZERO,
        };
        w.step(&[movement(40)]);
        let u = w.unit(a).unwrap();
        assert!(sim::orders::is_static(u, 0));
        assert!(matches!(u.queue.as_slice(), [Order::Move { .. }]));
        assert!(u.attack_state.is_some() && u.clip_ticks > 1 && !u.clip_after_strike);
        let (head, state, ticks) = (u.order, u.attack_state, u.clip_ticks);
        let command = if guard {
            Command::Guard {
                units: vec![a],
                target: Target::Unit(escort),
            }
        } else {
            movement(32)
        };
        w.step(&[command]);
        let u = w.unit(a).unwrap();
        assert_eq!(u.order, head);
        assert!(sim::orders::is_static(u, 0));
        assert_eq!(u.chase, Some(Target::Unit(b)));
        assert_eq!(u.attack_state, state);
        assert_eq!(u.clip_ticks, ticks - 1);
        assert_eq!(u.queue.len(), 1);
        let check_order = |order| {
            if guard {
                assert!(
                    matches!(order, Order::Guard { target, .. } if target == Target::Unit(escort))
                );
            } else {
                assert!(
                    matches!(order, Order::Move { field, .. } if field == V2::from_int(32, 10))
                );
            }
        };
        check_order(u.queue[0]);
        w.kill(b);
        w.step(&[]);
        let u = w.unit(a).unwrap();
        assert!(!sim::orders::is_static(u, 0));
        assert!(u.queue.is_empty());
        check_order(u.order);
    }
}

#[test]
fn ship_chooses_first_registered_open_tower_after_slot_reuse_and_snapshot() {
    // unit.script:3746, 3778, 11252–11286. Обе башни открыты, новая ближе.
    let mut w = armed_sea();
    let mut tower = sim::scenario::m1_tower_class();
    tower.weapon = None;
    w.building_classes.push(tower);
    let a = ship(&mut w, 0, 10, 10);
    let first = w.place_building_forced(1, 1, V2::from_int(2, 10)).unwrap();
    let second = w.place_building_forced(1, 1, V2::from_int(20, 10)).unwrap();
    w.demolish_building(first);
    let third = w.place_building_forced(1, 1, V2::from_int(10, 18)).unwrap();
    assert_eq!(third.index, first.index);
    assert_ne!(third.generation, first.generation);
    let mut copy = sim::snapshot::load(&sim::snapshot::save(&w).unwrap()).unwrap();
    for world in [&mut w, &mut copy] {
        world.step(&[]);
        let u = world.unit(a).unwrap();
        assert_eq!(u.art_target.unwrap().target, Some(Target::Building(second)));
        world.demolish_building(second);
        world.step(&[]);
        world.units[a.index as usize].search_timer = 0;
        world.step(&[]);
        assert_eq!(
            world.unit(a).unwrap().art_target.unwrap().target,
            Some(Target::Building(third))
        );
    }
    assert_eq!(
        sim::snapshot::state_hash(&w),
        sim::snapshot::state_hash(&copy)
    );
}

#[test]
fn ship_tower_priority_checks_the_ray_and_strict_three_quarters() {
    // unit.script:11279–11289. Позиции зданий по центрам полуклеток.
    for (x, blocked, tower_first) in [(18, false, true), (18, true, false), (22, false, false)] {
        let mut w = armed_sea();
        let mut tower = sim::scenario::m1_tower_class();
        tower.weapon = None;
        w.building_classes.push(tower);
        let a = ship(&mut w, 0, 10, 10);
        let b = ship(&mut w, 1, 10, 18);
        let tower = w.place_building_forced(1, 1, V2::from_int(x, 10)).unwrap();
        if blocked {
            w.place_building_forced(0, 0, V2::from_int(14, 10)).unwrap();
        }
        w.step(&[]);
        let aim = w.unit(a).unwrap().art_target.unwrap();
        if tower_first {
            assert_eq!(aim.target, Some(Target::Building(tower)));
            assert_eq!(aim.distance_factor, Fx::ONE);
        } else {
            assert_eq!(aim.target, Some(Target::Unit(b)));
            assert_eq!(aim.distance_factor, Fx::ONE / 2);
        }
    }
}

#[test]
fn ship_search_falls_back_to_nearest_eligible_building() {
    // unit.script:11336–11352 и 11392–11410: человек пропускает здания
    // при выборе объекта в ячейке. Общий кандидат — только разрешённая постройка.
    let mut w = armed_sea();
    let a = ship(&mut w, 0, 10, 10);
    let mut market = port();
    market.bcapture = true;
    market.bmarket = true;
    w.building_classes.push(market);
    w.building_classes[0].bcapture = true;
    w.place_building_forced(1, 0, V2::from_int(16, 10)).unwrap();
    let target = w.place_building_forced(1, 1, V2::from_int(22, 10)).unwrap();
    w.step(&[]);
    let u = w.unit(a).unwrap();
    assert_eq!(u.chase, Some(Target::Building(target)));
    assert_eq!(u.art_target.unwrap().distance_factor, Fx::ONE / 2);
}

#[test]
fn real_ships_search_and_shoot_on_water() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
    let Ok(db) = sim::classgen::SpecDb::load(&path) else {
        eprintln!("ПРОПУСК: {} отсутствует", path.display());
        return;
    };
    let classes = sim::classgen::build(&db);
    let ix = |sid: &str| sim::classgen::class_index(&classes, sid).expect(sid);
    // searchradius в пикселях (unit.script:1864,1888,1918,1945,1974,1995,
    // 2007,2023,2042), перевод в тайлы по dmscript.global:668–676.
    for (sid, radius_px) in [
        ("yacht", 1050),
        ("yachttur", 1050),
        ("chaika", 1050),
        ("frigate", 1800),
        ("xebec", 1800),
        ("galley", 1100),
        ("battleship", 1680),
        ("fishboat", 0),
        ("ferry", 0),
    ] {
        assert_eq!(
            classes[ix(sid) as usize].search_radius(),
            Fx::from_num(radius_px * 3) / 160,
            "{sid}"
        );
        let mut w = World::new(17, sea_map(0), classes.clone());
        w.set_resources(0, [100_000; NUM_RESOURCES]);
        let a = w.spawn(0, ix(sid), V2::from_int(10, 10));
        let b = w.spawn(1, ix("frigate"), V2::from_int(26, 10));
        w.units[b.index as usize].search_enemy = false;
        w.units[a.index as usize].search_timer = 0;
        w.step(&[]);
        let u = w.unit(a).unwrap();
        if matches!(sid, "fishboat" | "ferry") {
            assert!(u.chase.is_none() && u.art_target.is_none(), "{sid}");
            continue;
        }
        assert_eq!(
            u.order,
            Order::Attack {
                target: Target::Unit(b),
                lock: false
            },
            "{sid}"
        );
        assert!(!sim::orders::is_static(u, 0));
        for _ in 0..200 {
            if w.unit(a).unwrap().strike_seq != 0 {
                break;
            }
            w.step(&[]);
        }
        assert_ne!(w.unit(a).unwrap().strike_seq, 0, "{sid}");
    }
}
