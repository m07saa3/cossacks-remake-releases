//! Выход новорождённого «из ворот» (`docs/spec/unit-birth-exit.md`, баг
//! владельца 14). Реверс — `crates/sim/src/birth.rs`.
//!
//! Планка сверки — **data**: числа взяты из `data/game/var/objcustom.cfg` и
//! `progress/progress.inc/nothing.inc`, допуск ноль.

use sim::building::{BuildingClass, BuildingId, Footprint};
use sim::production::ProduceEntry;
use sim::scenario::{m1_classes, CLASS_PIKEMAN};
use sim::{Command, Fx, Map, Order, World, NUM_RESOURCES, V2};

/// Сотые мировой единицы -> `V2`, как это делает `classgen`.
fn centi(x: i64, z: i64) -> V2 {
    V2::new(
        Fx::from_num(x) / Fx::from_num(100),
        Fx::from_num(z) / Fx::from_num(100),
    )
}

/// `ExitPoints` австрийской казармы (`objcustom.cfg:5-14`): две точки,
/// (-0.04, 0.24) внутри контура и (1.98, 2.26) снаружи.
fn ausbar_points() -> Vec<V2> {
    vec![centi(-4, 24), centi(198, 226)]
}

fn barracks() -> BuildingClass {
    let mut c = BuildingClass::simple("ausbar", 2000, Footprint::rect(4, 4));
    c.farm = 150;
    c.clearance = 0;
    c.produces = vec![ProduceEntry::new(CLASS_PIKEMAN, 0, 0)];
    let pts = ausbar_points();
    c.exit_point = pts[1];
    c.exit_point_prev = Some(pts[0]);
    c.exit_points = pts;
    c
}

/// Мир с казармой в тайле (8, 8) и полными закромами.
fn world() -> (World, BuildingId) {
    let mut w =
        World::new(3, Map::open(64, 64), m1_classes()).with_building_classes(vec![barracks()]);
    w.set_resources(0, [10_000; NUM_RESOURCES]);
    let b = w
        .place_building(0, 0, Map::tile_center(8, 8))
        .expect("казарма");
    (w, b)
}

/// Прогнать тики, пока не родится первый юнит; вернуть его слот.
fn until_born(w: &mut World, b: BuildingId) -> usize {
    w.step(&[Command::Produce {
        buildings: vec![b],
        class: CLASS_PIKEMAN,
        amount: 1,
    }]);
    for _ in 0..600 {
        if let Some(i) = w.units.iter().position(|u| u.alive) {
            return i;
        }
        w.step(&[]);
    }
    panic!("юнит не родился за 600 тиков");
}

/// Точки выхода живой игры: у казармы ровно две и в том порядке, что в файле —
/// сначала ВНУТРЕННЯЯ, потом наружная. Порядок решает всё: коридор идёт по
/// нему, а рождается юнит в последней.
#[test]
fn real_exit_points_order() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/buildings.ron");
    let Ok(db) = data::BuildingDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    let spec = db
        .buildings
        .iter()
        .find(|((_, sid), _)| sid == "ausbar")
        .map(|(_, s)| s)
        .expect("ausbar есть в буклете");
    assert_eq!(
        spec.exit_points,
        vec![[-4, 24], [198, 226]],
        "`objcustom.cfg:5-14`, сотые мировой единицы"
    );
    assert_eq!(
        spec.exit_point,
        Some([198, 226]),
        "последняя — точка рождения"
    );
    assert_eq!(spec.exit_point_prev, Some([-4, 24]));

    // По всему буклету: список либо пуст, либо длиной 2-3, и его хвост всегда
    // совпадает с парой `exit_point`/`exit_point_prev`.
    let mut with_points = 0;
    for s in db.buildings.values() {
        if s.exit_points.is_empty() {
            assert_eq!(s.exit_point, None, "{}: точка без списка", s.sid);
            continue;
        }
        with_points += 1;
        assert!(
            (1..=4).contains(&s.exit_points.len()),
            "{}: {} точек выхода",
            s.sid,
            s.exit_points.len()
        );
        assert_eq!(s.exit_point.as_ref(), s.exit_points.last(), "{}", s.sid);
        if s.exit_points.len() >= 2 {
            assert_eq!(
                s.exit_point_prev.as_ref(),
                s.exit_points.get(s.exit_points.len() - 2),
                "{}",
                s.sid
            );
        }
    }
    assert!(
        with_points > 100,
        "точки выхода нашлись только у {with_points}"
    );
}

/// Юнит рождается в НАРУЖНОЙ точке и невидим, а на следующем тике оказывается
/// во ВНУТРЕННЕЙ — той, что накрыта контуром здания
/// (`progress/progress.inc/nothing.inc:245-254`).
#[test]
fn birth_teleports_into_the_footprint() {
    let (mut w, b) = world();
    let i = until_born(&mut w, b);
    let base = w.building(b).unwrap().pos();
    let pts = ausbar_points();

    assert_eq!(
        w.units[i].pos,
        w.map.clamp(base + pts[1]),
        "рождение — в ПОСЛЕДНЕЙ точке выхода"
    );
    assert!(w.units[i].is_hidden_at_birth(), "первый тик юнит невидим");
    assert!(matches!(w.units[i].order, Order::LeaveBuilding { index, .. } if index == u8::MAX));

    w.step(&[]);
    assert_eq!(
        w.units[i].pos,
        w.map.clamp(base + pts[0]),
        "путь пришёл — телепорт во ВНУТРЕННЮЮ точку"
    );
    assert!(!w.units[i].is_hidden_at_birth(), "и юнит показан");
    assert!(w.units[i].is_being_born(), "но всё ещё в коридоре");
    // Точка НАКРЫТА зданием: без «идти сквозь свой дом» выйти отсюда нельзя.
    assert!(
        w.map.blocked_at(w.units[i].pos),
        "внутренняя точка выхода стои́т на контуре здания"
    );
}

/// Разворот в кадре появления — БУКВАЛЬНО `ep[0] - ep[1]`
/// (`nothing.inc:257`, решение владельца 2026-08-28): юнит появляется спиной к
/// воротам и доворачивается уже на ходу.
#[test]
fn birth_faces_the_way_the_script_says() {
    let (mut w, b) = world();
    let i = until_born(&mut w, b);
    w.step(&[]);
    let pts = ausbar_points();
    assert_eq!(w.units[i].facing, (pts[0] - pts[1]).norm());
}

/// Пока юнит в коридоре, он «не играбелен»: этим одним предикатом оригинал
/// снимает его с выбора мышью, кольца, скан-сетки и приказов игрока
/// (`gc_statetag_essential_birth`, спека §3.5).
#[test]
fn birth_is_not_playable() {
    let (mut w, b) = world();
    let i = until_born(&mut w, b);
    assert!(!w.units[i].is_playable(), "невидимая фаза");
    w.step(&[]);
    assert!(!w.units[i].is_playable(), "коридор");
    // Дошёл — вернулся в игру.
    for _ in 0..400 {
        if !w.units[i].is_being_born() {
            break;
        }
        w.step(&[]);
    }
    assert!(w.units[i].is_playable(), "за воротами юнит обычный");
}

/// `birth` снимается по ИНДЕКСУ точки (`curInd >= exitCount`,
/// `miscext.script:468`), а не по расстоянию до здания: коридор кончается
/// ровно на последней точке выхода, и юнит стои́т именно в ней.
#[test]
fn birth_clears_on_the_last_exit_point() {
    let (mut w, b) = world();
    let i = until_born(&mut w, b);
    let base = w.building(b).unwrap().pos();
    let last = w.map.clamp(base + ausbar_points()[1]);
    for _ in 0..400 {
        if !w.units[i].is_being_born() {
            break;
        }
        w.step(&[]);
    }
    assert!(!w.units[i].is_being_born(), "коридор кончился");
    // Коридор кончается в последней точке выхода — но в ТОМ ЖЕ тике юнит уже
    // делает первый шаг к временной точке сбора (`rally_tmp`), потому что
    // `movement::run` стои́т после `birth::run`. Поэтому допуск — один шаг.
    let step = w.classes[w.units[i].class as usize].speed / Fx::from_num(sim::TICK_RATE);
    assert!(
        (w.units[i].pos - last).len() <= step,
        "коридор кончился у последней точки выхода: {:?} против {last:?}",
        w.units[i].pos
    );
    // Точку сбора игрок не ставил, но приказ движения ВСЁ РАВНО есть: юнит
    // идёт в `rallytmp` — сдвинутую копию точки выхода (`crate::rally`,
    // building.inc/nothing.inc:441). Без этого вся очередь найма встала бы в
    // одну точку.
    let Order::Move { goal, .. } = w.units[i].order else {
        panic!(
            "после коридора — движение в rally_tmp, а не {:?}",
            w.units[i].order
        );
    };
    assert_ne!(goal, last, "временная точка сбора сдвинута от точки выхода");
    // Сдвиг «пусто у точки сбора» — не больше ±0.5 по каждой оси
    // (`nothing.inc:283-284`).
    let half = Fx::ONE / 2;
    assert!(
        (goal.x - last.x).abs() <= half && (goal.y - last.y).abs() <= half,
        "сдвиг ±0.5 от точки выхода: {goal:?} против {last:?}"
    );
}

/// Антизависание: юнит, застрявший в коридоре дольше секунды, выпускается как
/// есть (`standtime > 1`, `unit.inc/nothing.inc:149`). Ставим ему нулевую
/// скорость — тогда он не сдвинется ни на шаг.
#[test]
fn birth_hang_timeout() {
    let (mut w, b) = world();
    let i = until_born(&mut w, b);
    w.step(&[]); // телепорт внутрь
    assert!(w.units[i].is_being_born());
    let class = w.units[i].class as usize;
    w.classes[class].speed = Fx::ZERO;
    for _ in 0..sim::birth::HANG_TICKS as u32 + 2 {
        w.step(&[]);
    }
    assert!(
        !w.units[i].is_being_born(),
        "через секунду простоя коридор снимается насильно"
    );
}

/// Здание снесли, пока юнит ещё НЕВИДИМ, — он умирает вместе с ним
/// (`miscext.script:832-842`, спека §5.3).
#[test]
fn building_death_kills_the_invisible_newborn() {
    let (mut w, b) = world();
    let i = until_born(&mut w, b);
    assert!(w.units[i].is_hidden_at_birth());
    w.step(&[Command::Demolish {
        owner: 0,
        units: Vec::new(),
        buildings: vec![b],
    }]);
    assert!(
        !w.units[i].alive,
        "невидимого новорождённого снесло со зданием"
    );
}

/// Здание снесли, когда юнит УЖЕ ВИДЕН, — он просто перестаёт рождаться.
#[test]
fn building_death_releases_the_visible_newborn() {
    let (mut w, b) = world();
    let i = until_born(&mut w, b);
    w.step(&[]); // показался
    assert!(!w.units[i].is_hidden_at_birth());
    w.step(&[Command::Demolish {
        owner: 0,
        units: Vec::new(),
        buildings: vec![b],
    }]);
    assert!(w.units[i].alive, "видимый новорождённый выживает");
    assert!(!w.units[i].is_being_born(), "и становится обычным юнитом");
}

/// Коридора нет у класса с одной точкой выхода или без них вовсе: врезать в
/// трек нечего (`nothing.inc:219-266` идёт от `exitCount`), юнит остаётся там,
/// где родился.
#[test]
fn a_single_exit_point_gives_no_corridor() {
    let mut bar = barracks();
    bar.exit_points = vec![centi(198, 226)];
    bar.exit_point_prev = None;
    let mut w = World::new(3, Map::open(64, 64), m1_classes()).with_building_classes(vec![bar]);
    w.set_resources(0, [10_000; NUM_RESOURCES]);
    let b = w
        .place_building(0, 0, Map::tile_center(8, 8))
        .expect("казарма");
    let i = until_born(&mut w, b);
    assert!(!w.units[i].is_being_born(), "коридора нет");
    assert!(w.units[i].is_playable());
}

/// Кирпич N-K101. Юнит В КОРИДОРЕ идёт, а не стои́т: тег
/// `gc_statetag_move_walk` включается ещё на постановке приказа
/// (`execute_move` → `ontagstates.inc:682-685`) и держится, пока юнит виден,
/// — диспетчер `leavebuilding` считает видимого БЕЗ этого тега застрявшим и
/// обрывает коридор (`lib/miscext.script:457-462`). У нас флаг —
/// `Unit::walking`, и расталкивание (`movement::separation_pass`) его больше
/// не обнуляет: до правки `birth` выставлял `walking`, а идущая следом фаза
/// движения гасила его тем же тиком, и новорождённый скользил по коридору в
/// стойке.
#[test]
fn the_newborn_walks_the_whole_corridor() {
    let (mut w, b) = world();
    let i = until_born(&mut w, b);
    // Невидимая фаза: приказ уже стои́т, значит стои́т и `move_walk`.
    assert!(w.units[i].is_hidden_at_birth(), "путь ещё не пришёл");
    assert!(w.units[i].walking, "невидимая фаза — уже execute_move");
    // Каждый кадр коридора — шагающий кадр, и на каждом юнит сдвинулся.
    let mut frames = 0;
    for _ in 0..400 {
        let prev = w.units[i].pos;
        w.step(&[]);
        if !w.units[i].is_being_born() {
            break;
        }
        frames += 1;
        assert!(
            w.units[i].walking,
            "кадр {frames} коридора: юнит идёт, а не стои́т"
        );
        assert_ne!(w.units[i].pos, prev, "кадр {frames}: и правда сдвинулся");
        assert_eq!(w.units[i].stand_ticks, 0, "идущий не копит standtime");
    }
    assert!(frames >= 2, "коридор длиннее одного кадра: {frames}");
    assert!(!w.units[i].is_being_born(), "коридор кончился");
}
