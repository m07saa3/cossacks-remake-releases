//! N-K13: «цель стала недостижима — стоп» (пункт 4 контракта топологии,
//! `docs/spec/topology.md` §12.1, оригинал `unit/nothing.inc:538-563`).
//!
//! Карта та же, что у региональных тестов боя: сплошная стена рельефа поперёк
//! делит её на два региона. Приказ «идти за стену» юнит обязан бросить, а не
//! упираться в неё вечно.

use sim::map::Map;
use sim::scenario::{self, CLASS_PIKEMAN};
use sim::{Command, Order, World, V2};

fn tc(x: i32, y: i32) -> V2 {
    Map::tile_center(x, y)
}

/// Карта 16×8 со сплошной стеной рельефа в столбце тайлов x = 8.
fn walled() -> World {
    let mut map = Map::open(16, 8);
    for ty in 0..8 {
        map.set_blocked(8, ty, true);
    }
    World::new(1, map, scenario::m1_classes())
}

/// Приказ в чужой регион снимается на ближайшей сверке: `myRegion >= 0`,
/// `endRegion >= 0`, `myRegion <> endRegion` ⇒ `_unit_Stop`
/// (`unit/nothing.inc:561-562`). Стоп — это снос очереди целиком
/// (`unit.script:4767-4774`), поэтому у юнита остаётся `Order::Idle`.
///
/// «Ближайшая», а не «первая же»: сверка стои́т за гейтом
/// `progresstick mod cProgressTestReach = 0` (`:537`), то есть раз в три
/// такта стейт-машины ЮНИТА — 0.3 с, шесть наших тиков (кирпич N-K63). Фаза
/// такта разыгрывается на рождении (`unit.script:2707`), поэтому конкретный
/// тик срабатывания зависит от юнита, а ПРЕДЕЛ — шесть тиков.
#[test]
fn move_into_other_region_is_dropped() {
    let mut w = walled();
    let id = w.spawn(0, CLASS_PIKEMAN, tc(4, 4));
    assert_ne!(
        w.region_at(tc(4, 4)),
        w.region_at(tc(12, 4)),
        "стена обязана делить регионы, иначе тест ничего не проверяет"
    );
    let start = w.unit(id).unwrap().pos;
    w.step(&[Command::Move {
        units: vec![id],
        goal: tc(12, 4),
        attack: false,
        dir: V2::ZERO,
    }]);
    // Ждём открытия гейта `mod 3`: не дольше 3 тактов юнита = 6 тиков мира.
    for _ in 0..6 {
        if matches!(w.unit(id).unwrap().order, Order::Idle) {
            break;
        }
        w.step(&[]);
    }
    assert!(
        matches!(w.unit(id).unwrap().order, Order::Idle),
        "приказ в недостижимый регион обязан быть снят"
    );
    // До открытия гейта юнит успевает шагнуть — как и в оригинале, где сверка
    // идёт раз в 0.3 с. Шаг обязан быть КОРОТКИМ (меньше полтайла) и на этом
    // кончиться: дальше снятый приказ юнита не двигает.
    let stopped = w.unit(id).unwrap().pos;
    assert!(
        (stopped - start).len() < sim::Fx::ONE / 2,
        "до сверки юнит ушёл на {} — это уже не «шаг до гейта»",
        (stopped - start).len()
    );
    for _ in 0..40 {
        w.step(&[]);
    }
    assert_eq!(
        w.unit(id).unwrap().pos,
        stopped,
        "снятый приказ не должен двигать юнита дальше"
    );
}

/// Контроль: та же карта, цель в СВОЁМ регионе — приказ живёт и исполняется.
/// Без этого теста «стоп» мог бы просто отменять любое движение.
#[test]
fn move_inside_own_region_survives() {
    let mut w = walled();
    let id = w.spawn(0, CLASS_PIKEMAN, tc(2, 4));
    let goal = tc(6, 6);
    assert_eq!(w.region_at(tc(2, 4)), w.region_at(goal));
    w.step(&[Command::Move {
        units: vec![id],
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    assert!(
        matches!(w.unit(id).unwrap().order, Order::Move { .. }),
        "приказ в своём регионе снимать нельзя"
    );
    for _ in 0..200 {
        w.step(&[]);
    }
    let u = w.unit(id).unwrap();
    assert!(
        (u.pos - goal).len() < sim::Fx::from_num(1),
        "юнит обязан дойти: pos={:?}",
        u.pos
    );
}

/// Оба региона обязаны быть ИЗВЕСТНЫ (`myRegion >= 0 and endRegion >= 0`,
/// `unit/nothing.inc:561`). Цель внутри непроходимой полосы региона не имеет —
/// приказ остаётся, юнит идёт к стене и упирается, как в оригинале.
#[test]
fn unknown_end_region_does_not_stop() {
    let mut w = walled();
    let id = w.spawn(0, CLASS_PIKEMAN, tc(4, 4));
    let goal = tc(8, 4); // сам столбец стены: региона нет
    assert_eq!(w.region_at(goal), None, "клетка стены вне регионов");
    w.step(&[Command::Move {
        units: vec![id],
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    assert!(
        matches!(w.unit(id).unwrap().order, Order::Move { .. }),
        "при неизвестном регионе конца маршрута приказ не снимается"
    );
}

/// Открытая карта — один регион на всю: ни один марш не отменяется. Это же
/// свойство держит голдены (`march_gate` — марш без стен поперёк).
#[test]
fn open_map_never_stops_a_march() {
    let mut w = World::new(1, Map::open(24, 12), scenario::m1_classes());
    let id = w.spawn(0, CLASS_PIKEMAN, tc(2, 6));
    w.step(&[Command::Move {
        units: vec![id],
        goal: tc(20, 6),
        attack: false,
        dir: V2::ZERO,
    }]);
    for _ in 0..600 {
        w.step(&[]);
    }
    assert!(
        w.unit(id).unwrap().pos.x > sim::Fx::from_num(19),
        "на открытой карте марш обязан дойти"
    );
}

/// `media <> gc_obj_media_water` (`unit/nothing.inc:538`, кирпич N-K73):
/// водный объект по смене региона НЕ останавливается — гейт стои́т первой же
/// конъюнкцией и до проверки регионов дело не доходит.
///
/// Сцена — та же стена и тот же приказ, что в
/// `move_into_other_region_is_dropped`, отличается ОДНИМ полем класса: рядом с
/// пикинёром идёт «лодка» (`media = water`). Сухопутный приказ бросает, водный
/// держит.
#[test]
fn a_water_unit_keeps_the_order_across_regions() {
    let mut classes = scenario::m1_classes();
    let boat = classes.len() as u16;
    let mut c = classes[CLASS_PIKEMAN as usize].clone();
    c.sid = "fishboat".into();
    c.media = sim::class::MEDIA_WATER;
    classes.push(c);

    let mut map = Map::open(16, 8);
    for ty in 0..8 {
        map.set_blocked(8, ty, true);
    }
    let mut w = World::new(1, map, classes);
    let land = w.spawn(0, CLASS_PIKEMAN, tc(4, 4));
    let ship = w.spawn(0, boat, tc(4, 6));
    assert_ne!(
        w.region_at(tc(4, 4)),
        w.region_at(tc(12, 4)),
        "стена обязана делить регионы, иначе тест ничего не проверяет"
    );
    w.step(&[Command::Move {
        units: vec![land, ship],
        goal: tc(12, 4),
        attack: false,
        dir: V2::ZERO,
    }]);
    // Тот же гейт `mod 3`, что и выше: ждём до шести тиков мира.
    for _ in 0..6 {
        if matches!(w.unit(land).unwrap().order, Order::Idle) {
            break;
        }
        w.step(&[]);
    }
    assert!(
        matches!(w.unit(land).unwrap().order, Order::Idle),
        "сухопутный приказ снят"
    );
    assert!(
        matches!(w.unit(ship).unwrap().order, Order::Move { .. }),
        "водный приказ цел: гейт media <> water"
    );
}

/// Сцена голдена `water_march` (кирпич N-K74) действительно РАЗЛИЧАЕТ водный
/// класс и сухопутный — иначе её хэш не сторожил бы морскую часть, а был бы
/// хэшем восьми стоящих юнитов.
///
/// Тест держит смысл сцены отдельно от её хэша: голден краснеет при любом
/// сдвиге, а этот тест говорит, ПОЧЕМУ он должен был позеленеть.
#[test]
fn the_water_golden_scene_really_splits_water_and_land() {
    let replay = sim::scenario::water_march(600, 17);
    // В наборе сцены есть водный класс, и ровно один.
    let water: Vec<&str> = replay
        .classes
        .iter()
        .filter(|c| c.is_water())
        .map(|c| c.sid.as_str())
        .collect();
    assert_eq!(water, vec!["fishboat"], "в сцене ровно один водный класс");

    // Точки спавна берём из САМОЙ сцены, а не переписываем руками: переедет
    // раскладка — тест поедет с ней (нит судьи N-K74). Порядок `Command::Spawn`
    // в реплее и есть порядок индексов юнитов.
    let spawns: Vec<(u16, V2)> = replay
        .commands
        .iter()
        .filter_map(|(_, c)| match c {
            Command::Spawn { class, pos, .. } => Some((*class, *pos)),
            _ => None,
        })
        .collect();
    // Девять: четыре лодки на воде, четверо пикинёров, девятая — лодка,
    // выброшенная на берег (приказа ей не дают, её двигает только ветка
    // «уплыть на воду»).
    assert_eq!(spawns.len(), 9, "девять юнитов сцены");
    const BEACHED: usize = 8;

    let w = replay.run_with(|_, _| {});
    let mut boats = 0usize;
    let mut foot = 0usize;
    for (i, (class, spawn)) in spawns.iter().enumerate() {
        let u = &w.units[i];
        if i == BEACHED {
            continue;
        }
        if *class == sim::scenario::CLASS_BOAT {
            boats += 1;
            assert!(
                u.pos.x - spawn.x > sim::Fx::from_num(5),
                "лодка {i} обязана уйти на восток: гейт media <> water"
            );
            // И идти она обязана ПО ВОДЕ: сухопутный тег ей непроходим.
            assert_eq!(
                w.map.tag_at(u.pos, sim::map::Layer::Units),
                sim::map::TAG_WATER,
                "лодка {i} вышла на сушу"
            );
        } else {
            foot += 1;
            assert!(
                (u.pos.x - spawn.x).abs() < sim::Fx::ONE,
                "пикинёр {i} обязан остаться на месте: приказ снят по смене региона"
            );
            assert!(matches!(u.order, Order::Idle), "и без приказа");
        }
    }
    assert_eq!(
        (boats, foot),
        (4, 4),
        "сцена: четверо на воде, четверо на суше"
    );
    // Девятая лодка сама сошла на воду — приказа ей никто не давал
    // (`unit.inc/nothing.inc:566-584`).
    let beached = &w.units[BEACHED];
    assert_eq!(
        w.map.tag_at(beached.pos, sim::map::Layer::Units),
        sim::map::TAG_WATER,
        "выброшенная на берег лодка обязана уйти на воду сама"
    );
}
