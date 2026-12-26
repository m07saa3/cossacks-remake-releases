//! Снос своих объектов клавишей `Del` (`WriteDeath`, `mode = 0`,
//! `units/global.inc/writedeath.inc:14-77`). Реверс — `crates/sim/src/demolish.rs`.

use sim::building_combat::SLOW_DEATH_HP;
use sim::victory::SLOW_DEATH_RANDOM;
use sim::{BuildingClass, Command, Footprint, Map, World};

/// Классы: «изба» без догорания и «ратуша» с ним.
fn classes() -> Vec<BuildingClass> {
    let mut hut = BuildingClass::simple("hut", 100, Footprint::rect(2, 2));
    hut.clearance = 0;
    let mut hall = BuildingClass::simple("hall", 20_000, Footprint::rect(2, 2));
    hall.clearance = 0;
    hall.bslowdeath = true;
    vec![hut, hall]
}

const CLASS_HUT: u16 = 0;
const CLASS_HALL: u16 = 1;

fn world() -> World {
    World::new(2, Map::open(64, 64), sim::scenario::m1_classes()).with_building_classes(classes())
}

/// Внутри одного Del броски идут по списку, а за границей приказа ключ
/// прежний (`writedeath.inc:15-16,21-22,55-57,76`).
#[test]
fn demolition_rolls_in_list_order_without_advancing_the_world_stream() {
    let mut w = world();
    let a = w
        .place_building(0, CLASS_HALL, Map::tile_center(10, 10))
        .unwrap();
    let b = w
        .place_building(0, CLASS_HALL, Map::tile_center(20, 10))
        .unwrap();
    let hut = w
        .place_building(0, CLASS_HUT, Map::tile_center(30, 10))
        .unwrap();
    // Ключ команды — текущее состояние, даже если это уже не начало потока.
    w.rng.next_u64();
    let before = w.rng.clone();
    let mut rolls = before.clone();
    // Верхние 32 бита — дробная часть RandomExt. В тот же тик здание
    // теряет ещё floor(90 / 20) + 1 hp при догорании
    // (dmscript.global:129-131, building.inc/nothing.inc:456-458).
    let mut hp = || 1999 - (((rolls.next_u64() >> 32) * 300) >> 32) as i32 - 5;
    let (hp_b, hp_a) = (hp(), hp());
    assert_ne!(hp_a, hp_b);

    w.step(&[Command::Demolish {
        owner: 0,
        units: Vec::new(),
        // Повтор b уже под порогом, hut умирает только на втором проходе.
        buildings: vec![b, hut, b, a],
    }]);

    assert_eq!(w.building(b).unwrap().hp, hp_b);
    assert_eq!(w.building(a).unwrap().hp, hp_a);
    assert!(w.building(hut).is_none());
    assert_eq!(w.rng, before);
}

/// Здание С ДОГОРАНИЕМ `Del` не убивает: ему срезают запас до
/// `1999 − floor(RandomExt·300)` и оставляют гореть; убивает его уже штатная
/// медленная смерть (`bld/nothing.inc:456-470`).
#[test]
fn slow_death_building_is_set_on_fire_not_killed() {
    let mut w = world();
    let hall = w
        .place_building(0, CLASS_HALL, Map::tile_center(10, 10))
        .expect("ратуша");
    assert_eq!(w.building(hall).unwrap().hp, 20_000);

    w.step(&[Command::Demolish {
        owner: 0,
        units: Vec::new(),
        buildings: vec![hall],
    }]);

    let hp = w.building(hall).expect("ратуша ещё жива — горит").hp;
    assert!(
        (SLOW_DEATH_HP - SLOW_DEATH_RANDOM + 1..=SLOW_DEATH_HP).contains(&hp),
        "запас срезан в окно [1700, 1999], получено {hp}"
    );

    // Догорает сама и в конце концов взрывается.
    for _ in 0..2000 {
        if w.building(hall).is_none() {
            break;
        }
        w.step(&[]);
    }
    assert!(w.building(hall).is_none(), "догорело и снесено");
}

/// Здание БЕЗ догорания и юнит умирают сразу.
#[test]
fn plain_building_and_unit_die_at_once() {
    let mut w = world();
    let hut = w
        .place_building(0, CLASS_HUT, Map::tile_center(10, 10))
        .expect("изба");
    let u = w.spawn(0, sim::scenario::CLASS_PIKEMAN, Map::tile_center(20, 20));

    w.step(&[Command::Demolish {
        owner: 0,
        units: vec![u],
        buildings: vec![hut],
    }]);

    assert!(w.building(hut).is_none(), "изба снесена сразу");
    assert!(w.unit(u).is_none(), "юнит убит");
}

/// Чужое `Del` не трогает: у оригинала список собирается обходом объектов
/// НАЖАВШЕГО (`onshortcut.inc:1114`), так что подделать его нечем.
#[test]
fn foreign_objects_are_ignored() {
    let mut w = world();
    let theirs = w
        .place_building(1, CLASS_HUT, Map::tile_center(10, 10))
        .expect("чужая изба");
    let their_unit = w.spawn(1, sim::scenario::CLASS_PIKEMAN, Map::tile_center(20, 20));

    w.step(&[Command::Demolish {
        owner: 0,
        units: vec![their_unit],
        buildings: vec![theirs],
    }]);

    assert!(w.building(theirs).is_some(), "чужое здание цело");
    assert!(w.unit(their_unit).is_some(), "чужой юнит цел");
}

/// Уже догорающее здание (`hp <= 1999`) повторный `Del` не трогает вовсе —
/// ветка среза стои́т под `hp > gc_BuildingSlowDeathHP` (`writedeath.inc:55`).
#[test]
fn a_burning_building_is_left_alone() {
    let mut w = world();
    let hall = w
        .place_building(0, CLASS_HALL, Map::tile_center(10, 10))
        .expect("ратуша");
    w.step(&[Command::Demolish {
        owner: 0,
        units: Vec::new(),
        buildings: vec![hall],
    }]);
    let after_first = w.building(hall).unwrap().hp;
    // Второе нажатие: здание уже под порогом, срез не повторяется — а тик
    // догорания между шагами вычитается сам, поэтому hp лишь чуть падает.
    w.step(&[Command::Demolish {
        owner: 0,
        units: Vec::new(),
        buildings: vec![hall],
    }]);
    let after_second = w.building(hall).unwrap().hp;
    assert!(
        after_second < after_first,
        "hp только догорает, а не срезается заново: {after_first} -> {after_second}"
    );
    assert!(
        after_first - after_second < 20,
        "разница — один тик догорания, а не новый срез"
    );
}

/// Снос ничего не стои́т и не возвращает: ресурсы игрока не двигаются
/// (`writedeath.inc` возврата не делает).
#[test]
fn demolish_touches_no_resources() {
    let mut w = world();
    let hut = w
        .place_building(0, CLASS_HUT, Map::tile_center(10, 10))
        .expect("изба");
    let before = w.resources(0);
    w.step(&[Command::Demolish {
        owner: 0,
        units: Vec::new(),
        buildings: vec![hut],
    }]);
    assert_eq!(w.resources(0), before);
}
