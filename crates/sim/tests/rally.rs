//! Точка сбора: почему очередь найма не встаёт в одну точку
//! (баг владельца 9). Реверс и якоря — `crates/sim/src/rally.rs`.
//!
//! Планка сверки — **data**: константы взяты из
//! `units/building.inc/nothing.inc` и `dmscript.global`, допуск ноль.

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

/// `ExitPoints` австрийской казармы (`data/game/var/objcustom.cfg:4-16`):
/// РОВНО ДВЕ точки — (-0.04, 0.24) внутри контура и (1.98, 2.26) снаружи.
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

fn world(seed: u64) -> (World, BuildingId) {
    let mut w =
        World::new(seed, Map::open(64, 64), m1_classes()).with_building_classes(vec![barracks()]);
    w.set_resources(0, [1_000_000; NUM_RESOURCES]);
    let b = w
        .place_building(0, 0, Map::tile_center(16, 16))
        .expect("казарма");
    (w, b)
}

/// M4-post-melee: больше трёх пересекающихся стоящих тел запускают
/// спираль поиска свободного места; исходные координаты меняет движение.
#[test]
fn idle_contact_dispersion_issues_a_move() {
    let mut w = World::new(1, Map::open(24, 24), m1_classes());
    let at = Map::tile_center(12, 12);
    for i in 0..5 {
        let id = w.spawn(0, CLASS_PIKEMAN, at);
        let u = &mut w.units[id.index as usize];
        u.stand_time = 60;
        u.uniqrnd = if i == 4 { Fx::ONE / 2 } else { Fx::ZERO };
        u.best_pos_timer = 1;
    }
    w.step(&[]);
    assert!(w
        .units
        .iter()
        .any(|u| matches!(u.order, Order::Move { arrived: false, .. })));
    assert!(w.units.iter().all(|u| u.pos == at));
    assert!(w.units[..4].iter().all(|u| u.best_pos_timer == 62));
    assert_eq!(w.units[4].best_pos_timer, 72);
}

/// Нанять `n` пикинёров и прокрутить мир, пока все не родятся и не встанут.
fn hire_and_settle(w: &mut World, b: BuildingId, n: i32) -> Vec<V2> {
    w.step(&[Command::Produce {
        buildings: vec![b],
        class: CLASS_PIKEMAN,
        amount: n,
    }]);
    for _ in 0..4_000 {
        let born = w.units.iter().filter(|u| u.alive).count();
        let idle = w
            .units
            .iter()
            .filter(|u| u.alive && matches!(u.order, Order::Idle))
            .count();
        if born as i32 == n && idle == born {
            break;
        }
        w.step(&[]);
    }
    let alive: Vec<V2> = w.units.iter().filter(|u| u.alive).map(|u| u.pos).collect();
    assert_eq!(alive.len() as i32, n, "родились не все");
    alive
}

/// Числа спирали (`GetSpiralStepsByRadius`, `nothing.inc:137-140`):
/// `(r*2+1)^2 + 3 + (r-1)*4`. Оригинал берёт `maxind = шаги-1`, то есть 31 для
/// короткой спирали (`cSmallRadius = 2`) и 895 для дальней (`radius = 14`).
#[test]
fn spiral_step_counts_match_the_script() {
    assert_eq!(sim::rally::spiral_steps(sim::rally::SMALL_RADIUS), 32);
    assert_eq!(sim::rally::spiral_steps(sim::rally::BIG_RADIUS), 896);
    assert_eq!(sim::rally::SMALL_RADIUS, 2);
    assert_eq!(sim::rally::BIG_RADIUS, 14);
    // `cProgressRallyPointTick = 31` (`nothing.inc:13`).
    assert_eq!(sim::rally::RALLY_TICK, 31);
    // `maxdensityinrally = maxdensityingrid = 1` (`nothing.inc:218-219`).
    assert_eq!(sim::rally::MAX_DENSITY, 1);
    // `standtime >= 3` с при 20 тиках/с.
    assert_eq!(sim::rally::STAND_TICKS, 60);
}

/// Клетка решётки простаивающих — 0.8 мировой единицы
/// (`gc_idlegrid_size`, `dmscript.global:48`), приписка по `floor`
/// (`_misc_PosToIdleGridIndices`, `misc.script:1944-1951`).
#[test]
fn idle_grid_cell_is_zero_point_eight() {
    assert_eq!(
        Fx::from_num(sim::rally::IDLE_CELL_NUM) / Fx::from_num(sim::rally::IDLE_CELL_DEN),
        Fx::from_num(8) / Fx::from_num(10)
    );
    assert_eq!(
        sim::rally::idle_cell_of(V2::new(Fx::ZERO, Fx::ZERO)),
        (0, 0)
    );
    // 0.79 -> клетка 0, 0.81 -> клетка 1, 1.61 -> клетка 2.
    assert_eq!(
        sim::rally::idle_cell_of(V2::new(
            Fx::from_num(79) / Fx::from_num(100),
            Fx::from_num(81) / Fx::from_num(100)
        )),
        (0, 1)
    );
    assert_eq!(
        sim::rally::idle_cell_of(V2::new(
            Fx::from_num(161) / Fx::from_num(100),
            Fx::from_num(161) / Fx::from_num(100)
        )),
        (2, 2)
    );
    // Обратно берётся НИЖНИЙ УГОЛ клетки (`nothing.inc:161`), и он лежит
    // ровно в своей клетке: 0.8 в Q32.32 не представима точно, поэтому
    // сверяем не с десятичной записью, а с самим произведением.
    let cell = Fx::from_num(sim::rally::IDLE_CELL_NUM) / Fx::from_num(sim::rally::IDLE_CELL_DEN);
    assert_eq!(
        sim::rally::idle_cell_origin(3, 5),
        V2::new(Fx::from_num(3) * cell, Fx::from_num(5) * cell)
    );
    assert_eq!(
        sim::rally::idle_cell_of(sim::rally::idle_cell_origin(3, 5)),
        (3, 5)
    );
}

/// Точка ВЫХОДА одна и всегда одна и та же — ПОСЛЕДНЯЯ запись `ExitPoints`
/// (`_unit_GetAbsLastExitPoint`, `unit.script:4253-4267`). Перебора точек по
/// кругу в оригинале нет, и вводить его нельзя: разводит очередь не выход, а
/// временная точка сбора.
#[test]
fn every_recruit_is_born_in_the_same_last_exit_point() {
    let (mut w, b) = world(7);
    let base = w.building(b).unwrap().pos();
    let last = w.map.clamp(base + ausbar_points()[1]);
    let mut seen = 0;
    w.step(&[Command::Produce {
        buildings: vec![b],
        class: CLASS_PIKEMAN,
        amount: 4,
    }]);
    let mut known = 0usize;
    for _ in 0..2_000 {
        let alive = w.units.iter().filter(|u| u.alive).count();
        if alive > known {
            // Юнит только что появился: он ещё невидим и стои́т ровно в
            // последней точке выхода.
            let u = w.units.iter().rev().find(|u| u.alive).unwrap();
            assert!(u.is_hidden_at_birth(), "кадр рождения");
            assert_eq!(u.pos, last, "рождение — в ПОСЛЕДНЕЙ точке выхода");
            known = alive;
            seen += 1;
        }
        if seen == 4 {
            break;
        }
        w.step(&[]);
    }
    assert_eq!(seen, 4, "поймали не все рождения");
}

/// Главное: очередь найма БЕЗ поставленной точки сбора расходится. До правки
/// юниты не получали приказа движения вовсе (`rally == exit_point`) и
/// оставались стоять в точке рождения — четыре силуэта в одном.
#[test]
fn recruits_without_a_rally_point_do_not_stack() {
    let (mut w, b) = world(3);
    let pos = hire_and_settle(&mut w, b, 5);
    for i in 0..pos.len() {
        for j in (i + 1)..pos.len() {
            assert_ne!(pos[i], pos[j], "юниты {i} и {j} стоят в одной точке");
        }
    }
    // Мерить попарное расстояние бессмысленно: спираль выдаёт СОСЕДНИЕ клетки
    // решётки, а внутри клетки точка разыгрывается на всю её ширину
    // (`nothing.inc:255-256`), поэтому двое из соседних клеток законно стоят
    // почти вплотную. Первые двое к тому же приходят ветвью «у точки сбора
    // пусто» (`:283-284`), которая решётку не спрашивает вовсе и может
    // положить обоих в одну клетку. Спираль включается с ТРЕТЬЕГО — вот на
    // числе занятых клеток она и видна.
    let mut cells: Vec<(i32, i32)> = pos.iter().map(|p| sim::rally::idle_cell_of(*p)).collect();
    cells.sort_unstable();
    cells.dedup();
    assert!(cells.len() >= 3, "пятеро легли в {} клеток", cells.len());
    // И группа занимает не точку, а пятно шириной хотя бы в клетку решётки.
    let spread = pos
        .iter()
        .flat_map(|a| pos.iter().map(move |b| (*a - *b).len()))
        .fold(Fx::ZERO, |m, d| if d > m { d } else { m });
    let cell = Fx::from_num(sim::rally::IDLE_CELL_NUM) / Fx::from_num(sim::rally::IDLE_CELL_DEN);
    assert!(spread >= cell, "разброс всего {spread}");
}

/// Вторая ветвь `FindBestPosition`: у точки сбора УЖЕ стоят двое, и здание
/// перестаёт сдвигать точку на ±0.5, а уходит искать свободную клетку
/// решётки по спирали (`nothing.inc:236-262`). Гейт — `standcount >
/// maxdensityinrally`, то есть двое, простоявших не меньше 3 с.
#[test]
fn a_crowded_rally_sends_the_next_recruit_to_a_free_grid_cell() {
    let (mut w, b) = world(13);
    let rally = w.building(b).unwrap().rally;
    // Трое стоят вплотную к точке сбора и ничего не делают.
    for k in 0..3 {
        let off = Fx::from_num(k) / Fx::from_num(10);
        w.spawn(0, CLASS_PIKEMAN, V2::new(rally.x + off, rally.y));
    }
    let half = Fx::ONE / 2;
    let mut jumped = false;
    // Двух периодов после того, как простой перевалит 3 с, хватает с запасом.
    for _ in 0..(sim::rally::STAND_TICKS as u32 + sim::rally::RALLY_TICK * 2) {
        w.step(&[]);
        let tmp = w.building(b).unwrap().rally_tmp;
        if (tmp.x - rally.x).abs() > half || (tmp.y - rally.y).abs() > half {
            jumped = true;
            break;
        }
    }
    assert!(
        jumped,
        "у занятой точки сбора здание обязано уйти в спираль, а не сдвигаться на ±0.5"
    );
    // Пришли не куда попало: клетка спирали лежит в пределах дальнего радиуса
    // (`radius = 14` клеток по 0.8).
    let tmp = w.building(b).unwrap().rally_tmp;
    let cell = Fx::from_num(sim::rally::IDLE_CELL_NUM) / Fx::from_num(sim::rally::IDLE_CELL_DEN);
    let far = cell * Fx::from_num(sim::rally::BIG_RADIUS) + cell;
    assert!(
        (tmp - rally).len() <= far,
        "клетка спирали ушла на {} при пределе {far}",
        (tmp - rally).len()
    );
}

/// То же с ПОСТАВЛЕННОЙ точкой сбора: юниты приходят к ней, но не в неё все
/// разом — сдвиг `rallytmp` работает и здесь (гейта по `bRally` у
/// `FindBestPosition` нет, `nothing.inc:441`).
#[test]
fn recruits_with_a_rally_point_gather_around_it_not_in_it() {
    let (mut w, b) = world(11);
    let rally = Map::tile_center(28, 24);
    w.step(&[Command::SetRally {
        buildings: vec![b],
        pos: rally,
    }]);
    // Приказ игрока сбрасывает временную точку в саму точку сбора
    // (`readrally.inc:31-32`). Сверяем с допуском ±0.5, а не на равенство:
    // такт здания — 33 мс (кирпич N-K63), фаза `progresstick` у него своя
    // (`unit.script:2707`), поэтому гейт `mod 31` может открыться в ТОМ ЖЕ
    // тике мира, что и приказ, и `FindBestPosition` тут же сдвинет временную
    // точку на `rx+(0.5-random)` (`nothing.inc:283-284`). В оригинале ровно
    // так же: чтение приказа и такт объекта — соседние места одного кадра.
    let half = Fx::ONE / 2;
    let tmp0 = w.building(b).unwrap().rally_tmp;
    assert!(
        (tmp0.x - rally.x).abs() <= half && (tmp0.y - rally.y).abs() <= half,
        "временная точка {tmp0:?} дальше сдвига ±0.5 от точки сбора {rally:?}"
    );
    assert_eq!(w.building(b).unwrap().rally, rally);

    let pos = hire_and_settle(&mut w, b, 5);
    for i in 0..pos.len() {
        for j in (i + 1)..pos.len() {
            assert_ne!(pos[i], pos[j], "юниты {i} и {j} стоят в одной точке");
        }
    }
    // Все — рядом с точкой сбора: разброс осмысленный, а не «разбежались».
    for (i, p) in pos.iter().enumerate() {
        let d = (*p - rally).len();
        assert!(d <= Fx::from_num(6), "юнит {i} ушёл от точки сбора на {d}");
    }
}

/// Здание САМО двигает `rallytmp` раз в `RALLY_TICK` тиков, даже когда никого
/// не нанимают: это `FindBestPosition` в прогрессе здания
/// (`nothing.inc:441-451`), а не побочный эффект рождения.
#[test]
fn the_building_shifts_its_temp_rally_on_its_own() {
    let (mut w, b) = world(5);
    let start = w.building(b).unwrap().rally_tmp;
    let rally = w.building(b).unwrap().rally;
    assert_eq!(
        start, rally,
        "при постройке rallytmp = rally (initial.inc:230)"
    );

    let mut shifts = 0;
    let mut prev = start;
    for _ in 0..(sim::rally::RALLY_TICK * 4) {
        w.step(&[]);
        let now = w.building(b).unwrap().rally_tmp;
        if now != prev {
            shifts += 1;
            prev = now;
        }
        // Сдвиг всегда считается ОТ `rally`, а не от предыдущего `rallytmp`:
        // накопления не бывает (`nothing.inc:221-222`).
        let half = Fx::ONE / 2;
        assert!(
            (now.x - rally.x).abs() <= half && (now.y - rally.y).abs() <= half,
            "сдвиг ушёл за ±0.5: {now:?} против {rally:?}"
        );
    }
    assert!(shifts >= 3, "за 4 периода сдвигов было {shifts}");
}

/// Новое состояние обязано доезжать до снапшота и state-hash (CLAUDE.md, п. 4).
#[test]
fn temp_rally_is_part_of_state_hash_and_snapshot() {
    let (mut w, b) = world(2);
    for _ in 0..(sim::rally::RALLY_TICK + 1) {
        w.step(&[]);
    }
    let before = sim::snapshot::state_hash(&w);
    let snap = sim::snapshot::save(&w).expect("снапшот");
    let restored = sim::snapshot::load(&snap).expect("восстановление");
    assert_eq!(
        sim::snapshot::state_hash(&restored),
        before,
        "снапшот не сохранил rallytmp"
    );
    assert_eq!(
        restored.building(b).unwrap().rally_tmp,
        w.building(b).unwrap().rally_tmp
    );

    // Ручная порча поля меняет hash — значит оно в него входит.
    let mut spoiled = sim::snapshot::load(&snap).expect("восстановление");
    spoiled.buildings[b.index as usize].rally_tmp =
        spoiled.buildings[b.index as usize].rally_tmp + V2::new(Fx::ONE, Fx::ZERO);
    assert_ne!(
        sim::snapshot::state_hash(&spoiled),
        before,
        "rallytmp мимо state-hash"
    );
}
