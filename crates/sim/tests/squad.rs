//! Тесты строёв: фигурные маски `formations.cfg`, подбор маски по числу
//! солдат, целочисленная геометрия сетки, бонусы (обычные и hold), отрядная
//! дисциплина, роспуск, кавалерия, «строй против толпы».
//!
//! Планка — data: числа со ссылками `файл:строка` оригинала, допуск ноль.
//! Разбор — `docs/design/ya5-formations.md`, спека — `docs/spec/formations.md`.

use data::formation::{index_of, CATALOG};
use sim::formation::{self, FormationKind};
use sim::scenario::{
    self, CLASS_DRUMMER, CLASS_MUSKETEER, CLASS_OFFICER, CLASS_PIKEMAN, CLASS_REITER,
};
use sim::squad::HOLD_TICKS;
use sim::{Command, Fx, Map, Order, Stance, Target, UnitId, World, V2};

fn ratio(n: i32, d: i32) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

/// Шаг сетки пехоты — 32 px, конницы — 48 px (`group.script:134`, `141`).
const PITCH_INF: i64 = 32;
const PITCH_CAV: i64 = 48;

/// Разброс цели бойца при раскладке `WriteMove` (кирпич N-K121,
/// `writemove.inc:101, 112-116`): `|dispx| ≤ 0.5·1.1·unitradius`. Для
/// пехоты (`radius = 10 px`) это 5.5 px, для конницы (15 px) — 8.25 px.
fn disp_limit(radius_px: i64) -> Fx {
    formation::px(radius_px) * 55 / 100
}

/// Точка `a` лежит в круге разброса вокруг клетки `b`.
fn near_slot(a: V2, b: V2, radius_px: i64, what: &str) {
    let d = (a - b).len();
    assert!(
        d <= disp_limit(radius_px),
        "{what}: {a:?} дальше разброса от клетки {b:?} (d = {d})"
    );
}

/// Мир с отрядом из `n` пикинёров + офицер + барабанщик; отряд сформирован
/// и достроился (все arrived). Возвращает (мир, солдаты, офицер, барабанщик).
///
/// Минимум — 15 солдат: меньшей маски у пехоты нет (`LINE15`,
/// country.script:2404), и оригинал такую кнопку просто гасит.
///
/// У конницы «офицер» и «барабанщик» — такие же всадники и идут В СОСТАВ
/// отряда, поэтому кав-отряду из сорока лошадей соответствует `n = 38`.
fn formed_squad(n: u32) -> (World, Vec<UnitId>, UnitId, UnitId) {
    formed_squad_of(n, CLASS_PIKEMAN, FormationKind::Line)
}

fn formed_squad_of(
    n: u32,
    class: u16,
    kind: FormationKind,
) -> (World, Vec<UnitId>, UnitId, UnitId) {
    let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
    let cav = class == CLASS_REITER;
    let mut soldiers = Vec::new();
    for k in 0..n {
        let (col, row) = ((k % 8) as i32, (k / 8) as i32);
        soldiers.push(w.spawn(0, class, Map::tile_center(30 + col, 30 + row)));
    }
    // У кавалерии «офицер» и «барабанщик» — такие же всадники
    // (country.script:2489-2491), у пехоты — свои классы.
    let (oc, dc) = if cav {
        (CLASS_REITER, CLASS_REITER)
    } else {
        (CLASS_OFFICER, CLASS_DRUMMER)
    };
    let officer = w.spawn(0, oc, Map::tile_center(28, 30));
    let drummer = w.spawn(0, dc, Map::tile_center(28, 32));
    w.step(&[Command::FormSquad {
        officer,
        drummer,
        soldiers: soldiers.clone(),
        kind,
    }]);
    for _ in 0..600 {
        w.step(&[]);
        if w.squads.is_empty() {
            break;
        }
        let done = w.squads[0]
            .members(&w)
            .all(|id| matches!(w.unit(id).unwrap().order, Order::Move { arrived: true, .. }));
        if done {
            break;
        }
    }
    assert!(
        w.squads.first().is_some_and(|s| s.alive),
        "отряд обязан сформироваться"
    );
    (w, soldiers, officer, drummer)
}

/// Центр масс живых членов отряда — та же арифметика, что в ядре
/// (Fx-сложение точное, порядок слагаемых не влияет).
fn squad_center(w: &World, s: usize) -> V2 {
    let (mut sum, mut n) = (V2::ZERO, 0i32);
    for id in w.squads[s].members(w) {
        sum = sum + w.unit(id).unwrap().pos;
        n += 1;
    }
    let inv = Fx::from_num(n);
    V2::new(sum.x / inv, sum.y / inv)
}

/// N-K146. Крайние бойцы на свободном пути сохраняют свои фланги.
/// Наблюдаем сам марш, пока до точки сбора ещё далеко.
#[test]
fn line36_keeps_both_flanks_on_the_march() {
    let (mut w, men, ..) = formed_squad(36);
    assert_eq!(w.squads[0].def().sid, "LINE36");
    let order = |y| Command::Move {
        units: men.clone(),
        goal: V2::from_int(48, y),
        attack: false,
        dir: V2::from_int(0, -1),
    };
    w.step(&[order(48)]);
    for _ in 0..600 {
        w.step(&[]);
    }
    for blocked in [false, true] {
        let mut run = w.clone();
        if blocked {
            for x in 46..50 {
                for y in 41..45 {
                    run.map.set_blocked(x, y, true);
                }
            }
        }
        run.step(&[order(33)]);
        let mut left = false;
        let mut right = false;
        for _ in 0..600 {
            for &id in &men {
                let p = run.unit(id).unwrap().pos;
                assert!(!run.map.blocked_at(p));
                if (Fx::from_num(42)..Fx::from_num(44)).contains(&p.y) {
                    // Крайняя колонка у LINE36 в 5,1 тайла от оси.
                    // Отступ в один тайл оставляет место разбросу и расталкиванию.
                    left |= p.x < Fx::from_num(44);
                    right |= p.x > Fx::from_num(52);
                }
            }
            run.step(&[]);
        }
        assert!(left && right, "потерян фланг при blocked={blocked}");
        assert!(men
            .iter()
            .all(|&id| run.unit(id).unwrap().pos.y < Fx::from_num(36)));
    }
}

/// N-K146. Сравниваем ширину по координатам всех рядовых без обрезки кадром.
/// Контрольные сечения привязаны к центру ряда по Y, а не ко времени.
/// Геометрия стенда и команды воспроизведения — docs/port/bricks/N-K146.md.
#[test]
#[ignore = "нужны extracted/units.ron и buildings.ron, запуск с --nocapture"]
fn line36_width_during_march() {
    use sim::classgen;

    let db = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted");
    let classes = classgen::build(&classgen::SpecDb::load(&db.join("units.ron")).unwrap());
    let buildings =
        classgen::build_buildings(&classgen::BuildingDb::load(&db.join("buildings.ron")).unwrap());
    let class = |sid| classgen::class_index(&classes, sid).unwrap();
    let (soldier, off, drum) = (class("roundshier"), class("officer"), class("drummer"));
    let house = classgen::building_index_for(&buildings, 0, "aushou").unwrap();
    let mut w = World::new(3, Map::open(96, 96), classes).with_building_classes(buildings);
    w.set_resources(0, [100_000; sim::NUM_RESOURCES]);
    // LINE36 — два ряда по 18 рядовых и два командных места (formations.cfg:837–847).
    let men: Vec<_> = (0..36)
        .map(|i| w.spawn(0, soldier, Map::tile_center(45 + i % 6, 50 + i / 6)))
        .collect();
    let officer = w.spawn(0, off, Map::tile_center(44, 51));
    let drummer = w.spawn(0, drum, Map::tile_center(44, 53));
    w.step(&[Command::FormSquad {
        officer,
        drummer,
        soldiers: men.clone(),
        kind: FormationKind::Line,
    }]);
    assert_eq!(w.squads[0].def().sid, "LINE36");
    let start = V2::from_int(48, 48);
    let obstacle = V2::from_int(48, 43);
    let finish = V2::new(start.x, start.y - ratio(144, 10));
    let order = |goal| Command::Move {
        units: w.squads[0].members(&w).collect(),
        goal,
        attack: false,
        dir: V2::from_int(0, -1),
    };
    let (line_up, march) = (order(start), order(finish));
    w.step(&[line_up]);
    for _ in 0..600 {
        w.step(&[]);
    }
    let mut occupied = w.clone();
    occupied.place_building(0, house, obstacle).unwrap();
    // Установка здания потребляет ГПСЧ. Синхронизируем разброс перед приказом.
    w.rng = occupied.rng.clone();
    let measure = |world: &World| {
        let xs = men.iter().map(|&id| world.unit(id).unwrap().pos.x);
        let y = men
            .iter()
            .map(|&id| world.unit(id).unwrap().pos.y)
            .fold(Fx::ZERO, |a, b| a + b)
            / 36;
        (y, xs.clone().max().unwrap() - xs.min().unwrap())
    };
    let (y0, width) = measure(&w);
    println!("start y={y0:.3} width={width:.3}");
    w.step(std::slice::from_ref(&march));
    occupied.step(&[march]);
    for &id in &men {
        assert_eq!(w.unit(id).unwrap().order, occupied.unit(id).unwrap().order);
    }
    // Только в контрольных копиях после первого тика назначаем каждому
    // бойцу якорь в его же слоте. Координаты, цели и ГПСЧ сохраняются.
    let split = |source: &World| {
        let mut copy = source.clone();
        for u in &mut copy.units {
            let Order::Move { field, goal, .. } = &mut u.order else {
                panic!("нет приказа движения");
            };
            *field = *goal;
        }
        copy
    };
    for (label, mut world) in [
        ("open-slot", split(&w)),
        ("house-slot", split(&occupied)),
        ("open", w),
        ("house", occupied),
    ] {
        // Сечения в полутайлах. Границы маски aushou при якоре (48, 43)
        // лежат на Y=44,5 и 41,5 (extracted/buildings.ron:372–399).
        let mut sections = [92, 89, 86, 83, 80, 76, 72].into_iter().peekable();
        for tick in 1..=600 {
            let (y, span) = measure(&world);
            if sections
                .next_if(|&limit| y * 2 <= Fx::from_num(limit))
                .is_some()
                || tick == 600
            {
                let pct = span * 100 / width;
                println!("{label} tick={tick} y={y:.3} width={span:.3} {pct:.1}%");
            }
            world.step(&[]);
        }
        assert!(
            sections.next().is_none(),
            "{label}: не все сечения пройдены"
        );
    }
}

/// Тест 1. FormSquad с валидным составом создаёт отряд; смешанные классы
/// солдат — команда игнорируется (отказ оригинала).
#[test]
fn form_squad_validates_composition() {
    let (w, ..) = formed_squad(15);
    assert_eq!(w.squads.len(), 1);
    assert!(w.units.iter().all(|u| u.squad == Some(0)));

    let mut w = World::new(3, Map::open(64, 64), scenario::m1_classes());
    let mut mixed: Vec<UnitId> = (0..14)
        .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(5 + k, 5)))
        .collect();
    mixed.push(w.spawn(0, CLASS_MUSKETEER, Map::tile_center(20, 5)));
    let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(5, 7));
    let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(6, 7));
    w.step(&[Command::FormSquad {
        officer,
        drummer,
        soldiers: mixed,
        kind: FormationKind::Line,
    }]);
    assert!(w.squads.is_empty(), "смешанные классы солдат — отказ");
}

/// Тест 1а. Пара «офицер + барабанщик» и тип рядового обязаны быть в таблице
/// `country.script:2512-2566`: барабанщик вместо офицера, чужой рядовой
/// (лучник у европейского офицера) — команда игнорируется.
#[test]
fn form_squad_requires_known_officer_pair_and_unit_type() {
    let mut w = World::new(3, Map::open(64, 64), scenario::m1_classes());
    let soldiers: Vec<UnitId> = (0..15)
        .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(5 + k, 5)))
        .collect();
    let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(5, 7));
    let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(6, 7));
    let other = w.spawn(0, CLASS_OFFICER, Map::tile_center(7, 7));
    // Офицер + офицер: такой пары в country.script нет.
    w.step(&[Command::FormSquad {
        officer,
        drummer: other,
        soldiers: soldiers.clone(),
        kind: FormationKind::Line,
    }]);
    assert!(w.squads.is_empty(), "пары officer+officer в таблице нет");

    // Лучник — рядовой турецкого офицера (country.script:2525), европейский
    // его в строй не берёт.
    let archers: Vec<UnitId> = (0..15)
        .map(|k| w.spawn(0, scenario::CLASS_ARCHER, Map::tile_center(5 + k, 10)))
        .collect();
    w.step(&[Command::FormSquad {
        officer,
        drummer,
        soldiers: archers,
        kind: FormationKind::Line,
    }]);
    assert!(w.squads.is_empty(), "чужой тип рядового — отказ");

    // Тот же офицер с пикинёрами — отряд собирается.
    w.step(&[Command::FormSquad {
        officer,
        drummer,
        soldiers,
        kind: FormationKind::Line,
    }]);
    assert_eq!(w.squads.len(), 1);
}

/// Тест 1б. Маска не масштабируется: под число солдат берётся ГОТОВАЯ маска
/// (`showunitcontrol.inc:1563-1570`). 14 солдат — строя нет вовсе; 15..35 —
/// LINE15; 36 — LINE36. Лишние сверх вместимости в отряд не попадают
/// (`_unit_MakeSquadList` берёт ровно countunits, unit.script:6293).
#[test]
fn mask_is_picked_by_soldier_count_not_scaled() {
    let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
    let make = |w: &mut World, n: u32, y: i32| -> (Option<usize>, Vec<UnitId>) {
        let soldiers: Vec<UnitId> = (0..n)
            .map(|k| {
                w.spawn(
                    0,
                    CLASS_PIKEMAN,
                    Map::tile_center(5 + (k % 20) as i32, y + (k / 20) as i32),
                )
            })
            .collect();
        let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(3, y));
        let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(4, y));
        let before = w.squads.len();
        w.step(&[Command::FormSquad {
            officer,
            drummer,
            soldiers: soldiers.clone(),
            kind: FormationKind::Line,
        }]);
        (
            (w.squads.len() > before).then(|| w.squads.len() - 1),
            soldiers,
        )
    };
    assert!(
        make(&mut w, 14, 5).0.is_none(),
        "14 солдат — строй недоступен"
    );

    let s = make(&mut w, 15, 10).0.expect("15 солдат — LINE15");
    assert_eq!(w.squads[s].def().sid, "LINE15");
    assert_eq!(w.squads[s].base_count, 15);

    let (s, soldiers) = make(&mut w, 35, 20);
    let s = s.expect("35 солдат — всё ещё LINE15");
    assert_eq!(w.squads[s].def().sid, "LINE15");
    assert_eq!(
        w.squads[s].soldiers.len(),
        15,
        "лишние 20 в отряд не берутся"
    );
    let free = soldiers
        .iter()
        .filter(|id| w.unit(**id).unwrap().squad.is_none())
        .count();
    assert_eq!(free, 20, "оставшиеся остаются свободными юнитами");

    let s = make(&mut w, 36, 40).0.expect("36 солдат — LINE36");
    assert_eq!(w.squads[s].def().sid, "LINE36");
    assert_eq!(w.squads[s].base_count, 36);
}

/// Тест 1в. Три кнопки строя — три семейства масок: у пехоты
/// LINE/SQUARE/KARE (country.script:2404-2406), у конницы PRUS/TRI/SHER
/// (country.script:2497-2499) в тех же слотах.
#[test]
fn three_buttons_map_to_three_mask_families() {
    for (kind, inf, cav) in [
        (FormationKind::Line, "LINE36", "PRUS3"),
        (FormationKind::Square, "SQUARE36", "TRI3"),
        (FormationKind::Kare, "KARE36", "SHER3"),
    ] {
        let (w, ..) = formed_squad_of(36, CLASS_PIKEMAN, kind);
        assert_eq!(w.squads[0].def().sid, inf, "пехота, слот {kind:?}");
        let (w, ..) = formed_squad_of(38, CLASS_REITER, kind);
        assert_eq!(w.squads[0].def().sid, cav, "конница, слот {kind:?}");
    }
}

/// Тест 2. Марш строем: отряд приходит шеренгами — каждый живой солдат встаёт
/// ровно в свою клетку МАСКИ (формула слота — та же, что в ядре), офицер и
/// барабанщик — в клетки `O`. Цель — строго на восток от центра: поворот
/// ровно 90° сетку не отражает (reflect строго при angle > 90).
#[test]
fn squad_marches_in_ranks_and_arrives_in_slots() {
    let (mut w, soldiers, officer, drummer) = formed_squad(36);
    let center = squad_center(&w, 0);
    let goal = V2::new(center.x + Fx::from_num(24), center.y);
    let all: Vec<UnitId> = w.squads[0].members(&w).collect();
    w.step(&[Command::Move {
        units: all,
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    let dir = w.squads[0].dir; // фронт выбран ядром по вектору движения
    for _ in 0..1500 {
        w.step(&[]);
    }
    let layout = formation::layout(w.squads[0].formation);
    assert_eq!(layout.def().sid, "LINE36");
    // Клетку каждому назначила сетка отряда (`arGrid`): кто в какой — решает
    // пересборка по позициям, но занята обязана быть КАЖДАЯ клетка маски, и
    // каждый обязан стоять ровно в своей.
    let mut cells: Vec<(u32, u32)> = Vec::new();
    for (k, id) in soldiers.iter().enumerate() {
        let u = w.unit(*id).unwrap();
        let cell = w.squads[0].cell_of(*id).expect("солдат без клетки");
        cells.push(cell);
        let expected = formation::slot(goal, dir, PITCH_INF, layout.cols, layout.rows, cell, false);
        assert!(
            matches!(u.order, Order::Move { arrived: true, .. }),
            "солдат {k} не встал"
        );
        near_slot(
            u.pos,
            expected,
            formation::RADIUS_DEFAULT_PX,
            &format!("солдат {k}"),
        );
    }
    cells.sort();
    let mut want = layout.soldier_cells.clone();
    want.sort();
    assert_eq!(cells, want, "маска обязана быть занята целиком");
    for (who, id, cell) in [
        ("офицер", officer, layout.officer_cells[0]),
        ("барабанщик", drummer, layout.officer_cells[1]),
    ] {
        assert_eq!(w.squads[0].cell_of(id), Some(cell), "{who}: клетка `O`");
        let expected = formation::slot(goal, dir, PITCH_INF, layout.cols, layout.rows, cell, false);
        near_slot(
            w.unit(id).unwrap().pos,
            expected,
            formation::RADIUS_DEFAULT_PX,
            who,
        );
    }
}

/// Тест 2а'. Раздача клеток — по ФАКТИЧЕСКИМ позициям
/// (`_squad_FullRebuildGrid`, squad.script:229-249, ветка свежего отряда
/// `fNeedRebuild`): передняя шеренга достаётся тем, кто уже впереди, а внутри
/// шеренги порядок идёт по `hdir`, чтобы юниты не шли крест-накрест.
#[test]
fn front_rank_goes_to_the_units_already_in_front() {
    let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
    // Блок 8 в ряд: y растёт с номером. Фронт свежего отряда — туда, куда
    // смотрят сами бойцы (`_squad_GetCentralPosAndDir`, squad.script:605-643),
    // а `DefaultRollAngle = 0` даёт взгляд на север `(0, −1)`; значит
    // «впереди» те, кого заспавнили ПЕРВЫМИ.
    let soldiers: Vec<UnitId> = (0..36)
        .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(30 + k % 8, 30 + k / 8)))
        .collect();
    let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(28, 30));
    let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(28, 32));
    let start: Vec<V2> = soldiers.iter().map(|id| w.unit(*id).unwrap().pos).collect();
    w.step(&[Command::FormSquad {
        officer,
        drummer,
        soldiers: soldiers.clone(),
        kind: FormationKind::Line,
    }]);
    assert_eq!(
        w.squads[0].dir,
        V2::from_int(0, -1),
        "фронт свежего отряда — по взгляду бойцов, на север"
    );

    let cell = |id: UnitId| w.squads[0].cell_of(id).expect("клетка");
    let rank = |r: u32| -> Vec<usize> { (0..36).filter(|k| cell(soldiers[*k]).0 == r).collect() };
    let (front, rear) = (rank(0), rank(1));
    assert_eq!((front.len(), rear.len()), (18, 18));
    let front_max = front.iter().map(|k| start[*k].y).fold(Fx::MIN, Fx::max);
    let rear_min = rear.iter().map(|k| start[*k].y).fold(Fx::MAX, Fx::min);
    assert!(
        front_max <= rear_min,
        "переднюю шеренгу обязаны занять те, кто уже впереди: {front_max} против {rear_min}"
    );
    // Внутри шеренги — порядок по `hdir = RotateY(dir, −90°) = (−1, 0)`:
    // столбцы идут по УБЫВАНИЮ стартового x, юниты не идут крест-накрест.
    let mut by_col: Vec<(u32, Fx)> = front
        .iter()
        .map(|k| (cell(soldiers[*k]).1, start[*k].x))
        .collect();
    by_col.sort_by_key(|(c, _)| *c);
    assert!(
        by_col.windows(2).all(|p| p[0].1 >= p[1].1),
        "шеренга обязана идти по hdir без перекрещиваний: {by_col:?}"
    );
}

// ---- кирпич N-K109: фронт только что созданного отряда ----------------------

/// Свежий отряд встаёт фронтом ТУДА, КУДА СМОТРЯТ БОЙЦЫ, а не в постоянный
/// север/юг: сборка заканчивается вызовом
/// `_player_SetSquadFormation(plhnd, sqind, formind, bposition, True)`
/// (`writesquadnew.inc:129`) с `bposition = True`
/// (`gui/menu.inc/eventunitcontrol.inc:413`), а тот берёт фронт из
/// `_squad_GetCentralPosAndDir` (`player.script:863` → `squad.script:605-643`).
#[test]
fn fresh_squad_faces_where_its_soldiers_look() {
    let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
    let soldiers: Vec<UnitId> = (0..15)
        .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(30 + k % 8, 30 + k / 8)))
        .collect();
    let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(28, 30));
    let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(28, 32));
    let east = V2::from_int(1, 0);
    for id in soldiers.iter().copied().chain([officer, drummer]) {
        w.units[id.index as usize].facing = east;
    }
    w.step(&[Command::FormSquad {
        officer,
        drummer,
        soldiers: soldiers.clone(),
        kind: FormationKind::Line,
    }]);
    assert_eq!(
        w.squads[0].dir, east,
        "фронт свежего отряда — по разворотам бойцов, а не постоянный вектор"
    );
}

/// Тот же путь даёт и ЗАПАСНОЙ `(1, 0)` при нулевой сумме разворотов
/// (`squad.script:636-640`): бойцы развёрнуты попарно навстречу друг другу.
/// Расхождение с постановкой кирпича, где сказано «`(1,0)` только на смене
/// строя»: создание из панели идёт через ту же `_player_SetSquadFormation`.
#[test]
fn fresh_squad_with_zero_facing_sum_falls_back_to_east() {
    let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
    // 36 рядовых = полная маска `LINE36`: в отряд попадают ВСЕ, поэтому сумма
    // разворотов ровно нулевая (18 на север, 18 на юг + командиры парой).
    let soldiers: Vec<UnitId> = (0..36)
        .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(30 + k % 8, 30 + k / 8)))
        .collect();
    let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(28, 30));
    let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(28, 32));
    let members: Vec<UnitId> = soldiers.iter().copied().chain([officer, drummer]).collect();
    assert_eq!(members.len() % 2, 0, "пар должно быть поровну");
    for (k, id) in members.iter().enumerate() {
        w.units[id.index as usize].facing = if k % 2 == 0 {
            V2::from_int(0, -1)
        } else {
            V2::from_int(0, 1)
        };
    }
    w.step(&[Command::FormSquad {
        officer,
        drummer,
        soldiers: soldiers.clone(),
        kind: FormationKind::Line,
    }]);
    assert_eq!(
        w.squads[0].dir,
        V2::from_int(1, 0),
        "запасное значение при нулевой сумме — восток"
    );
}

/// Тест 2а. Геометрия сетки на продукте: соседи по шеренге стоят ровно в
/// 32 px = 0.6 тайла, соседние шеренги — тоже; у конницы 48 px = 0.9 тайла
/// (`group.script:134`, `141`; dmscript.global:665-666).
#[test]
fn cell_pitch_is_32px_for_infantry_and_48px_for_cavalry() {
    // Расстояние меряется через sqrt, поэтому сверяем с допуском в несколько
    // младших битов Fx (1 ulp = 2.3e-10 тайла): сами координаты клеток —
    // целые пиксели, погрешность вносит только корень.
    // Плюс разброс раскладки (N-K121): у каждого из двух соседей своя
    // добавка до `0.55·radius`, значит расстояние между ними гуляет в
    // пределах ±1.1·radius от шага.
    let near = |a: Fx, b: Fx, what: &str| {
        let tol = disp_limit(formation::RADIUS_HORSE_PX) * 2 + Fx::from_bits(8);
        assert!((a - b).abs() <= tol, "{what}: {a} против {b}");
    };
    // Меряем по КЛЕТКАМ сетки отряда, а не по номерам в списке: кто в какой
    // клетке — решает пересборка по позициям (`_squad_FullRebuildGrid`).
    let at = |w: &World, row: u32, col: u32| {
        let id = w.squads[0].at(row, col).expect("клетка занята");
        w.unit(id).unwrap().pos
    };
    // Пехота: LINE36, соседи по шеренге и соседние шеренги.
    let (w, ..) = formed_squad(36);
    let step_inf = ratio(3, 5); // 32 px
    near(
        (at(&w, 0, 1) - at(&w, 0, 0)).len(),
        step_inf,
        "соседи по шеренге",
    );
    near(
        (at(&w, 1, 0) - at(&w, 0, 0)).len(),
        step_inf,
        "соседняя шеренга",
    );
    assert_eq!(formation::cell_step(ratio(3, 16)), step_inf);
    assert_eq!(formation::pitch_px(ratio(3, 16)), PITCH_INF);

    // Конница: PRUS3 (14×4), задняя шеренга маски — `***........***`, то есть
    // клетки (3,0..2) и (3,11..13): соседние заняты, а дыра посередине даёт
    // ровно девять шагов (восемь пустых клеток).
    let (w, ..) = formed_squad_of(38, CLASS_REITER, FormationKind::Line);
    let step_cav = ratio(9, 10); // 48 px
    assert_eq!(w.squads[0].def().sid, "PRUS3");
    near(
        (at(&w, 3, 1) - at(&w, 3, 0)).len(),
        step_cav,
        "конница: соседи",
    );
    near(
        (at(&w, 3, 11) - at(&w, 3, 2)).len(),
        step_cav * 9,
        "конница: дыра маски в девять шагов",
    );
    assert_eq!(formation::cell_step(ratio(9, 32)), step_cav);
    assert_eq!(formation::pitch_px(ratio(9, 32)), PITCH_CAV);
}

/// Тест 2б. Авторазворот: приказ вбок → фронт отряда развёрнут ровно на
/// normalize(goal − центр отряда в момент приказа) — семантика оригинала
/// (ai.script:642-643).
#[test]
fn move_order_turns_front_toward_goal() {
    let (mut w, ..) = formed_squad(15);
    let center = squad_center(&w, 0);
    let goal = Map::tile_center(70, 60);
    let expected = (goal - center).norm();
    let all: Vec<UnitId> = w.squads[0].members(&w).collect();
    w.step(&[Command::Move {
        units: all,
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    assert_eq!(w.squads[0].dir, expected, "фронт не развёрнут к цели");
}

/// Тест 2в. Вырожденный приказ в собственный центр сохраняет фронт — так
/// Stop оригинала переформирует отряд текущим dir (player.script:578-582).
#[test]
fn degenerate_move_to_center_keeps_dir() {
    let (mut w, ..) = formed_squad(15);
    let dir0 = w.squads[0].dir;
    let center = w.map.clamp(squad_center(&w, 0));
    let all: Vec<UnitId> = w.squads[0].members(&w).collect();
    w.step(&[Command::Move {
        units: all,
        goal: center,
        attack: false,
        dir: V2::ZERO,
    }]);
    assert_eq!(
        w.squads[0].dir, dir0,
        "приказ в свой центр крутить не должен"
    );
}

/// Тест 2г. Разворот кругом (>90°) ЗЕРКАЛИТ сетку вместо полной пересборки:
/// столбец `j` уезжает в `cols−1−j`, занятый отрезок столбца переписывается
/// снизу вверх, офицер с барабанщиком меняются клетками
/// (`_squad_RebuildGrid` :335-337 и :509-573, `_squad_SwapOfficerDrummer`).
/// У полной маски `LINE36` это в точности «клетка k ↔ клетка N−1−k».
#[test]
fn about_face_mirrors_the_grid() {
    let (mut w, soldiers, officer, drummer) = formed_squad(36);
    let all: Vec<UnitId> = w.squads[0].members(&w).collect();
    let layout = formation::layout(w.squads[0].formation);
    let cell_of = |w: &World, id: UnitId| w.squads[0].cell_of(id).expect("клетка есть");
    // Марш строго на восток (ровно 90° от фронта (0,−1) — без отражения).
    let center = squad_center(&w, 0);
    let east = V2::new(center.x + Fx::from_num(20), center.y);
    w.step(&[Command::Move {
        units: all.clone(),
        goal: east,
        attack: false,
        dir: V2::ZERO,
    }]);
    for _ in 0..1500 {
        w.step(&[]);
    }
    assert_eq!(
        cell_of(&w, officer),
        layout.officer_cells[0],
        "на восток — отражения нет, офицер в своей клетке"
    );
    let before: Vec<(u32, u32)> = soldiers.iter().map(|id| cell_of(&w, *id)).collect();

    // Кругом: приказ строго на запад, dot(старый, новый) = −1 → reflect.
    let center = squad_center(&w, 0);
    let west = V2::new(center.x - Fx::from_num(20), center.y);
    let expected_dir = (west - center).norm();
    w.step(&[Command::Move {
        units: all,
        goal: west,
        attack: false,
        dir: V2::ZERO,
    }]);
    assert_eq!(w.squads[0].dir, expected_dir);
    assert_eq!(
        cell_of(&w, officer),
        layout.officer_cells[1],
        "кругом — командиры меняются клетками"
    );
    assert_eq!(cell_of(&w, drummer), layout.officer_cells[0]);

    let slot_of = |cell| {
        formation::slot(
            west,
            expected_dir,
            PITCH_INF,
            layout.cols,
            layout.rows,
            cell,
            false,
        )
    };
    // Зеркало полной маски: (row, col) → (1−row, cols−1−col) — солдаты
    // остаются на своей стороне мира, фронт и тыл меняются местами.
    for (k, id) in soldiers.iter().enumerate() {
        let (row, col) = before[k];
        let want = (1 - row, layout.cols - 1 - col);
        assert_eq!(cell_of(&w, *id), want, "солдат {k}: сетка не отзеркалена");
        let Order::Move { goal, .. } = w.unit(*id).unwrap().order else {
            panic!("солдат {k} без приказа после разворота");
        };
        near_slot(
            goal,
            slot_of(want),
            formation::RADIUS_DEFAULT_PX,
            &format!("солдат {k}"),
        );
    }
    // Юниты доезжают и стоят в слотах нового фронта.
    for _ in 0..1500 {
        w.step(&[]);
    }
    for (k, id) in soldiers.iter().enumerate() {
        let u = w.unit(*id).unwrap();
        assert!(
            matches!(u.order, Order::Move { arrived: true, .. }),
            "солдат {k} не встал после разворота"
        );
        near_slot(
            u.pos,
            slot_of(cell_of(&w, *id)),
            formation::RADIUS_DEFAULT_PX,
            &format!("солдат {k}"),
        );
    }
}

/// Тест 2д. Rotate — поворот на месте (остановка отряда, `bCenter = True`,
/// player.script:582): фронт меняется, строй центрируется на текущем центре,
/// standground сброшен; нулевой dir игнорируется; одиночки не реагируют.
#[test]
fn rotate_turns_in_place() {
    let (mut w, ..) = formed_squad(15);
    let all: Vec<UnitId> = w.squads[0].members(&w).collect();
    w.step(&[Command::StandGround {
        units: all.clone(),
        on: true,
    }]);
    assert!(w.squads[0].stand_ground);
    let center = w.map.clamp(squad_center(&w, 0));
    // Ненормализованный dir: сим нормализует сам (клиент шлёт произвольный).
    let dir = V2::from_int(3, 4);
    w.step(&[Command::Rotate {
        units: all.clone(),
        dir,
    }]);
    assert_eq!(w.squads[0].dir, dir.norm(), "фронт не повёрнут");
    assert!(
        !w.squads[0].stand_ground,
        "Rotate — это WriteMove: сброс SG"
    );
    // Якорь переформирования — прежний центр (по field приказов).
    for id in &all {
        let Order::Move { field, .. } = w.unit(*id).unwrap().order else {
            panic!("член отряда без приказа после Rotate");
        };
        assert_eq!(field, center, "якорь Rotate — текущий центр отряда");
    }

    // Нулевой dir — команда игнорируется целиком.
    let dir0 = w.squads[0].dir;
    w.step(&[Command::Rotate {
        units: all,
        dir: V2::ZERO,
    }]);
    assert_eq!(w.squads[0].dir, dir0, "нулевой dir не должен крутить");

    // Одиночка вне отряда: Rotate — no-op.
    let mut w = World::new(3, Map::open(32, 32), scenario::m1_classes());
    let loner = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(5, 5));
    w.step(&[Command::Rotate {
        units: vec![loner],
        dir: V2::from_int(1, 0),
    }]);
    assert_eq!(
        w.unit(loner).unwrap().order,
        Order::Idle,
        "поворот — механика строя, одиночек не трогает"
    );
}

// Контакт уже установлен, боец смотрит на цель и готов к удару в этом тике.
fn ready_to_strike(w: &mut World, attacker: UnitId, target: UnitId) {
    let facing = (w.unit(target).unwrap().pos - w.unit(attacker).unwrap().pos).norm();
    let unit = &mut w.units[attacker.index as usize];
    unit.facing = facing;
    unit.chase = Some(target.into());
    unit.attack_state = Some(0);
}

/// Тест 3. Бонусы строя в формуле урона — плоские добавки из файла
/// (formations.cfg:824-827): по члену отряда 8 − shield(2) − prot[pike](3) = 3;
/// член отряда по толпе: 8 + damage(2) − 3 = 7.
#[test]
fn squad_bonuses_change_damage_both_ways() {
    // Защита: враг-одиночка бьёт солдата отряда.
    let (mut w, soldiers, ..) = formed_squad(15);
    assert_eq!(w.squads[0].bonus, [2, 2, 7, 7], "LINE15 из formations.cfg");
    let target = soldiers[0];
    let tpos = w.unit(target).unwrap().pos;
    let enemy = w.spawn(1, CLASS_PIKEMAN, w.map.clamp(tpos + V2::from_int(1, 0)));
    let hp0 = w.unit(target).unwrap().hp;
    ready_to_strike(&mut w, enemy, target);
    w.step(&[]);
    assert_eq!(
        hp0 - w.unit(target).unwrap().hp,
        3,
        "по строю: 8 - 2 (строй) - 3 (prot) = 3"
    );

    // Атака: солдат отряда бьёт одиночку. Враг — на фланге в 1.7 тайла от
    // крайнего солдата шеренги: в досягаемости только атакующего (сосед по
    // шеренге стоит на 0.6 дальше — за пределами rmax 1.875).
    let (mut w, soldiers, ..) = formed_squad(15);
    let attacker = soldiers[0];
    let apos = w.unit(attacker).unwrap().pos;
    let enemy = w.spawn(
        1,
        CLASS_PIKEMAN,
        w.map.clamp(apos + V2::new(ratio(-17, 10), Fx::ZERO)),
    );
    w.units[attacker.index as usize].cooldown = 0;
    ready_to_strike(&mut w, attacker, enemy);
    w.step(&[]);
    assert_eq!(
        90 - w.unit(enemy).unwrap().hp,
        7,
        "из строя: 8 + 2 (строй) - 3 (prot) = 7"
    );
}

/// Тест 4. Hold-режим: 750 тиков неподвижного standground → бонусы 7/7
/// (входящий урон max(1, 8−7−3) = 1); любой Move сбрасывает hold и таймер.
#[test]
fn hold_mode_grows_and_resets_on_move() {
    let (mut w, soldiers, ..) = formed_squad(15);
    let all: Vec<UnitId> = w.squads[0].members(&w).collect();
    w.step(&[Command::StandGround {
        units: all.clone(),
        on: true,
    }]);
    assert!(w.squads[0].stand_ground);
    for _ in 0..u64::from(HOLD_TICKS) + 1 {
        w.step(&[]);
    }
    assert!(w.squads[0].hold, "37.5 с стойкости → hold");

    // Входящий урон в hold: max(1, 8 − 7 − 3) = 1.
    let target = soldiers[0];
    let tpos = w.unit(target).unwrap().pos;
    let enemy = w.spawn(1, CLASS_PIKEMAN, w.map.clamp(tpos + V2::from_int(1, 0)));
    let hp0 = w.unit(target).unwrap().hp;
    ready_to_strike(&mut w, enemy, target);
    w.step(&[]);
    assert_eq!(hp0 - w.unit(target).unwrap().hp, 1, "hold: минимум урона");

    // Move сбрасывает hold и standground.
    w.step(&[Command::Move {
        units: all,
        goal: Map::tile_center(70, 70),
        attack: false,
        dir: V2::ZERO,
    }]);
    assert!(!w.squads[0].hold && !w.squads[0].stand_ground);
    assert_eq!(w.squads[0].hold_progress, 0);
}

/// Тест 4а. Кавалерия в hold не входит НИКОГДА: у всех её масок четыре бонуса
/// равны единице, а `progress.inc:162` требует, чтобы hold-бонусы были
/// положительными И отличались от обычных.
#[test]
fn cavalry_never_enters_hold_mode() {
    let (mut w, ..) = formed_squad_of(38, CLASS_REITER, FormationKind::Line);
    assert_eq!(w.squads[0].bonus, [1, 1, 1, 1], "PRUS3 из formations.cfg");
    assert!(!w.squads[0].can_hold());
    let all: Vec<UnitId> = w.squads[0].members(&w).collect();
    w.step(&[Command::StandGround {
        units: all,
        on: true,
    }]);
    assert!(w.squads[0].stand_ground);
    for _ in 0..u64::from(HOLD_TICKS) * 2 {
        w.step(&[]);
    }
    assert!(!w.squads[0].hold, "всадники обязаны остаться без hold");
    assert_eq!(w.squads[0].hold_progress, 0, "таймер даже не должен тикать");
    // Бонус при этом работает: +1 к урону и −1 к входящему.
    assert_eq!(w.squads[0].damage_bonus(), 1);
    assert_eq!(w.squads[0].shield_bonus(), 1);
}

/// Тест 4б. Кавалерийский отряд — РОВНО 40 всадников, командиров нет вовсе
/// (решение владельца 2026-08-14, `docs/port/tz-2026-08-14.md` §1, строка 7).
///
/// Оригинал делает то же самое: пара, которую интерфейс назначил «офицером» и
/// «барабанщиком», — обычные всадники того же типа
/// (`officersid = drummersid = units[0]`, country.script:2489-2491), для них
/// `_unit_IsOfficer`/`_unit_IsDrummer` ложны, поэтому `_unit_MakeSquadList` их
/// в список не дописывает (unit.script:6303-6309), а `WriteSquadNew` обнуляет
/// обе ручки (`writesquadnew.inc:47-56`). В отряде оказывается ровно
/// `countunits = 40` всадников, и каждый стоит в клетке маски.
#[test]
fn cavalry_squad_is_exactly_forty_riders_without_commanders() {
    // 38 рядовых + двое «командиров» = ровно 40 всадников состава.
    let (mut w, riders, officer, drummer) = formed_squad_of(38, CLASS_REITER, FormationKind::Line);
    let def = w.squads[0].def();
    assert_eq!(def.sid, "PRUS3");
    assert_eq!(def.count_units(), 40, "PRUS3 — сорок клеток `*`");
    assert_eq!(def.count_officers(), 0, "клеток офицера у конницы нет");
    assert_eq!(w.squads[0].officer, None, "офицера у кав-отряда нет");
    assert_eq!(w.squads[0].drummer, None, "барабанщика тоже нет");
    assert_eq!(w.squads[0].soldiers.len(), 40, "весь отряд — сорок лошадей");
    assert_eq!(w.squads[0].base_count, 40);
    // `_squad_GetBaseUnitCount` (squad.script:98-107) вычитает только настоящих
    // командиров, поэтому здесь считаются все сорок.
    assert_eq!(w.squads[0].base_units_alive(&w), 40);

    // Пара интерфейса — обычные члены отряда и стоит первой в списке: оригинал
    // ищет состав вокруг «офицера», и он попадает в список первым (ветка
    // `dist = 0`, unit.script:6224).
    assert_eq!(w.squads[0].soldiers[0], officer);
    assert_eq!(w.squads[0].soldiers[1], drummer);

    let all: Vec<UnitId> = w.squads[0].members(&w).collect();
    assert_eq!(all.len(), 40, "никого сверх маски и никого без клетки");
    let center = squad_center(&w, 0);
    let goal = V2::new(center.x + Fx::from_num(10), center.y);
    w.step(&[Command::Move {
        units: all.clone(),
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    for id in riders.iter().chain([&officer, &drummer]) {
        assert_eq!(w.unit(*id).unwrap().squad, Some(0), "всадник вне отряда");
        assert!(
            matches!(w.unit(*id).unwrap().order, Order::Move { .. }),
            "всадник в маске обязан получить приказ"
        );
    }
}

/// Тест 4в. Пороги и переполнение конницы считаются по ВСЕМ всадникам состава,
/// включая пару интерфейса: 39 — строя нет, 40 — `PRUS3`
/// (`showunitcontrol.inc:1563-1570`). Лишние сверх сорока в отряд не берутся —
/// `_unit_MakeSquadList` набирает ровно `countunits` (unit.script:6293), — и
/// приказа отряда не получают.
#[test]
fn cavalry_threshold_and_overflow_count_the_whole_party() {
    let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
    // n рядовых + двое «командиров» той же породы.
    let make = |w: &mut World, n: u32, y: i32| -> (Option<usize>, Vec<UnitId>, UnitId, UnitId) {
        let riders: Vec<UnitId> = (0..n)
            .map(|k| {
                w.spawn(
                    0,
                    CLASS_REITER,
                    Map::tile_center(5 + (k % 20) as i32, y + (k / 20) as i32),
                )
            })
            .collect();
        let officer = w.spawn(0, CLASS_REITER, Map::tile_center(3, y));
        let drummer = w.spawn(0, CLASS_REITER, Map::tile_center(4, y));
        let before = w.squads.len();
        w.step(&[Command::FormSquad {
            officer,
            drummer,
            soldiers: riders.clone(),
            kind: FormationKind::Line,
        }]);
        (
            (w.squads.len() > before).then(|| w.squads.len() - 1),
            riders,
            officer,
            drummer,
        )
    };
    assert!(
        make(&mut w, 37, 5).0.is_none(),
        "37 + 2 = 39 всадников — строя нет"
    );
    let s = make(&mut w, 38, 12).0.expect("38 + 2 = 40 — PRUS3");
    assert_eq!(w.squads[s].def().sid, "PRUS3");
    assert_eq!(w.squads[s].soldiers.len(), 40);

    // 43 + 2 = 45: маски между 40 и 90 нет, пятеро остаются свободными.
    let (s, riders, ..) = make(&mut w, 43, 20);
    let s = s.expect("45 всадников — всё ещё PRUS3");
    assert_eq!(w.squads[s].def().sid, "PRUS3");
    assert_eq!(w.squads[s].soldiers.len(), 40, "в отряд идут ровно сорок");
    let free: Vec<UnitId> = riders
        .iter()
        .copied()
        .filter(|id| w.unit(*id).unwrap().squad.is_none())
        .collect();
    assert_eq!(free.len(), 5, "45 − 40 = пятеро свободных");
    let all: Vec<UnitId> = w.squads[s].members(&w).collect();
    let center = squad_center(&w, s);
    let goal = V2::new(center.x + Fx::from_num(6), center.y);
    w.step(&[Command::Move {
        units: all,
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    for id in &free {
        assert_eq!(
            w.unit(*id).unwrap().order,
            Order::Idle,
            "свободный всадник приказа отряда не получает"
        );
    }
}

/// Тест 5. Дисциплина на марше: attack-move отряда мимо врага в 5 тайлах от
/// пути (внутри detect 13.125, дальше оружия 1.875) — никто не выходит из
/// строя; одиночка на том же маршруте отвлекается и уходит за целью.
#[test]
fn marching_squad_holds_line_where_loose_unit_chases() {
    // Отряд.
    let (mut w, soldiers, ..) = formed_squad(15);
    let bait = w.spawn(1, CLASS_DRUMMER, Map::tile_center(45, 38)); // безоружная приманка
    let all: Vec<UnitId> = w.squads[0].members(&w).collect();
    w.step(&[Command::Move {
        units: all,
        goal: Map::tile_center(80, 31),
        attack: true,
        dir: V2::ZERO,
    }]);
    for _ in 0..900 {
        w.step(&[]);
        for id in &soldiers {
            assert_eq!(
                w.unit(*id).unwrap().chase,
                None,
                "марширующий отряд не имеет права гнаться (не aggressive)"
            );
        }
    }
    assert!(w.unit(bait).is_some(), "приманка жива: строй прошёл мимо");

    // Одиночка тем же маршрутом.
    let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
    let loner = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(30, 31));
    let bait = w.spawn(1, CLASS_DRUMMER, Map::tile_center(45, 38));
    w.step(&[Command::Move {
        units: vec![loner],
        goal: Map::tile_center(80, 31),
        attack: true,
        dir: V2::ZERO,
    }]);
    let mut chased = false;
    for _ in 0..900 {
        w.step(&[]);
        if w.unit(loner).unwrap().chase == Some(bait.into()) {
            chased = true;
            break;
        }
    }
    assert!(
        chased,
        "одиночка в attack-move обязан отвлечься на цель в detect"
    );
}

/// Тест 6. Роспуск при потерях ниже четверти ВМЕСТИМОСТИ маски
/// (`progress.inc:15`, `gc_player_SquadDismissPercent = 0.25`): LINE36
/// держится на девяти живых рядовых и распускается на восьми. Ни бой, ни
/// приказ движения отряд не распускают.
#[test]
fn squad_disbands_below_quarter_of_base_count() {
    let (mut w, soldiers, officer, drummer) = formed_squad(36);
    assert_eq!(w.squads[0].base_count, 36);
    for id in soldiers.iter().take(27) {
        w.kill(*id);
    }
    w.step(&[]); // 9·4 = 36, не меньше 36 → отряд жив
    assert!(w.squads[0].alive, "девять живых — строй держится");
    w.kill(soldiers[27]);
    w.step(&[]); // 8·4 = 32 < 36 → роспуск
    assert!(!w.squads[0].alive, "восемь живых — отряд обязан распасться");
    for id in [soldiers[35], officer, drummer] {
        assert_eq!(w.unit(id).unwrap().squad, None, "выживший свободен");
    }
}

/// Тест 6а. Порог считается от ВМЕСТИМОСТИ маски на момент создания, а не от
/// числа собранных: `fBaseCount := gFormation[formInd].countunits`
/// (player.script:929). Отряд, собранный из 35 солдат, получает LINE15 и
/// живёт, пока живы четверо.
#[test]
fn base_count_is_mask_capacity_not_headcount() {
    let (mut w, soldiers, ..) = formed_squad(35);
    assert_eq!(w.squads[0].def().sid, "LINE15");
    assert_eq!(w.squads[0].base_count, 15, "вместимость маски, а не 35");
    let in_squad: Vec<UnitId> = w.squads[0].soldiers.clone();
    assert_eq!(in_squad.len(), 15);
    assert_eq!(
        soldiers
            .iter()
            .filter(|id| w.unit(**id).unwrap().squad.is_none())
            .count(),
        20,
        "лишние двадцать остались свободными"
    );
    for id in in_squad.iter().take(11) {
        w.kill(*id);
    }
    w.step(&[]);
    assert!(w.squads[0].alive, "четверо живых: 4·4 = 16 >= 15");
    w.kill(in_squad[11]);
    w.step(&[]);
    assert!(!w.squads[0].alive, "трое живых: 3·4 = 12 < 15");
}

/// Тест 6б. Бой строй НЕ распускает и бонусов не отменяет — даже когда убит
/// офицер (`player.script:809-812`: бонусы лежат в отряде и не
/// пересчитываются; `docs/spec/formations.md` §9.4).
#[test]
fn combat_and_dead_officer_do_not_break_the_squad() {
    // Погиб офицер — его клетка `O` пустеет и остаётся пустой: уплотнение
    // (`squad.script:379-483`) ходит только по клеткам РЯДОВЫХ, а клетки `O`
    // перераздаёт лишь смена строя (`player.script:845-858`), которой у нас
    // нет. Барабанщик стоит там же, где стоял.
    let (mut w, _, officer, drummer) = formed_squad(36);
    let layout = formation::layout(w.squads[0].formation);
    w.kill(officer);
    let all: Vec<UnitId> = w.squads[0].members(&w).collect();
    let center = squad_center(&w, 0);
    let goal = V2::new(center.x + Fx::from_num(10), center.y);
    w.step(&[Command::Move {
        units: all,
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    let dir = w.squads[0].dir;
    assert_eq!(
        w.squads[0].cell_of(drummer),
        Some(layout.officer_cells[1]),
        "барабанщик остаётся в своей клетке"
    );
    assert_eq!(
        w.squads[0].at(layout.officer_cells[0].0, layout.officer_cells[0].1),
        None,
        "клетка павшего офицера пустует"
    );
    let Order::Move {
        goal: cell_goal, ..
    } = w.unit(drummer).unwrap().order
    else {
        panic!("барабанщик без приказа");
    };
    near_slot(
        cell_goal,
        formation::slot(
            goal,
            dir,
            PITCH_INF,
            layout.cols,
            layout.rows,
            layout.officer_cells[1],
            false,
        ),
        formation::RADIUS_DEFAULT_PX,
        "барабанщик",
    );

    let (mut w, soldiers, officer, drummer) = formed_squad(36);
    w.kill(officer);
    w.kill(drummer);
    w.step(&[]);
    assert!(w.squads[0].alive, "гибель командиров отряд не распускает");
    assert_eq!(w.squads[0].bonus, [2, 2, 7, 7], "бонусы на месте");

    // И боевой урон по отряду по-прежнему уменьшен на 2.
    let target = soldiers[0];
    let tpos = w.unit(target).unwrap().pos;
    let enemy = w.spawn(1, CLASS_PIKEMAN, w.map.clamp(tpos + V2::from_int(1, 0)));
    let hp0 = w.unit(target).unwrap().hp;
    ready_to_strike(&mut w, enemy, target);
    w.step(&[]);
    assert_eq!(hp0 - w.unit(target).unwrap().hp, 3);
}

/// Тест 7. «Строй против толпы»: одинаковые составы, сторона в строях
/// побеждает толпу (бонусы 2/2 решают затяжную рубку).
#[test]
fn squads_beat_equal_crowd() {
    let r = scenario::formation_battle(4000, 21);
    let w = r.run_with(|_, _| {});
    let crowd = w.alive_by_owner(0);
    let squads = w.alive_by_owner(1);
    assert!(
        crowd < scenario::FORMATION_SIDE as usize / 2,
        "бой не состоялся: у толпы слишком много живых ({crowd})"
    );
    assert!(
        squads > crowd,
        "строй обязан бить толпу: squads={squads}, crowd={crowd}"
    );
}

/// Тест 8. Детерминизм formation_battle: два прогона — один hash.
#[test]
fn formation_battle_two_runs_identical_hash() {
    let r = scenario::formation_battle(1200, 5);
    assert_eq!(r.final_hash(), r.final_hash(), "строи сломали детерминизм");
}

/// Тест 8а. Поредевший отряд УПЛОТНЯЕТСЯ: дыры в передних шеренгах затыкаются
/// юнитами из последней занятой строки (`_squad_RebuildGrid`,
/// `squad.script:419-483`), поэтому 20 живых в `LINE36` дают ПОЛНУЮ переднюю
/// шеренгу из 18 и остаток из 2 сзади. Первичная раскладка идёт наоборот, с
/// тыла (`player.script:824`), но она живёт ровно до первого приказа —
/// уплотнение вызывается тем же WriteMove (`writemove.inc:46`).
/// Проверка независимая — по фактическим позициям на карте, без обращения к
/// раскладке ядра.
#[test]
fn understrength_squad_closes_ranks_forward() {
    let (mut w, soldiers, ..) = formed_squad(36);
    for id in soldiers.iter().take(16) {
        w.kill(*id);
    }
    let all: Vec<UnitId> = w.squads[0].members(&w).collect();
    let center = squad_center(&w, 0);
    let goal = V2::new(center.x + Fx::from_num(20), center.y);
    w.step(&[Command::Move {
        units: all,
        goal,
        attack: false,
        dir: V2::ZERO,
    }]);
    assert!(w.squads[0].alive, "20 живых — отряд держится");
    for _ in 0..1500 {
        w.step(&[]);
    }
    // Фронт — на восток, значит передняя шеренга имеет БОЛЬШИЙ x.
    let dir = w.squads[0].dir;
    assert_eq!(dir, V2::from_int(1, 0));
    let mut xs: Vec<Fx> = soldiers
        .iter()
        .skip(16)
        .map(|id| w.unit(*id).unwrap().pos.x)
        .collect();
    xs.sort();
    assert_eq!(xs.len(), 20);
    let (rear, front) = (xs[0], xs[19]);
    // Разброс раскладки (N-K121) до `0.55·radius` у каждого: передняя
    // шеренга — все, кто в пределах удвоенного разброса от самого переднего.
    let tol = disp_limit(formation::RADIUS_DEFAULT_PX) * 2;
    assert_eq!(
        xs.iter().filter(|x| front - **x <= tol).count(),
        18,
        "передняя шеренга обязана быть полной"
    );
    assert_eq!(
        xs.iter().filter(|x| **x - rear <= tol).count(),
        2,
        "в задней — только остаток"
    );
    // Шеренги разнесены ровно на шаг сетки, 32 px.
    assert!(
        (front - rear - ratio(3, 5)).abs() <= tol + Fx::from_bits(8),
        "между шеренгами {front} и {rear} не 0.6 тайла"
    );
}

/// Тест 9. Отряд собран ровно из маски файла: клетки, которые занял отряд,
/// совпадают с `*` записи `LINE36`, а не с процедурным прямоугольником.
#[test]
fn squad_grid_is_the_file_mask() {
    let (w, ..) = formed_squad(36);
    let def = &CATALOG[index_of("LINE36").unwrap() as usize];
    assert_eq!(def.mask.len(), 4, "18×4 с пустой третьей строкой");
    assert_eq!(def.mask[2], "..................");
    let layout = formation::layout(w.squads[0].formation);
    assert_eq!(layout.soldier_cells.len(), 36);
    assert!(
        layout.soldier_cells.iter().all(|(r, _)| *r < 2),
        "рядовые только в двух передних строках маски"
    );
    assert_eq!(layout.officer_cells, vec![(3, 4), (3, 13)]);
}

/// N-K111. После потерь живые помещаются в одну строку, но у gfStatic
/// сохраняется заданная высота сетки (squad.script:690, group.script:154–162,
/// cossacks.exe 0x7c2238, case 4). На приказе должны остаться и пустой ряд
/// LINE36, и места командиров в последнем ряду.
#[test]
fn sparse_squad_keeps_mask_height_and_commander_slots_on_move() {
    let (mut w, soldiers, officer, drummer) = formed_squad(36);
    for &id in &soldiers[..27] {
        w.kill(id);
    }
    let units: Vec<_> = w.squads[0].members(&w).collect();
    assert_eq!(units.len(), 11);
    let target = Map::tile_center(62, 30);
    let dir = V2::from_int(1, 0);
    w.step(&[Command::Move {
        units,
        goal: target,
        attack: false,
        dir,
    }]);

    let squad = &w.squads[0];
    assert_eq!((squad.cols(), squad.rows()), (18, 4));
    assert_eq!(squad.grid.len(), 18 * 4);
    assert!((0..18).all(|col| squad.at(2, col).is_none()));
    for id in [officer, drummer] {
        let cell = squad.cell_of(id).expect("командир остался без места");
        assert!(matches!(cell, (3, 4) | (3, 13)));
        let Order::Move { goal, .. } = w.unit(id).unwrap().order else {
            panic!("командир не получил приказ движения");
        };
        let expected = formation::slot(target, dir, PITCH_INF, 18, 4, cell, false);
        near_slot(goal, expected, formation::RADIUS_DEFAULT_PX, "командир");
    }
}

// ---- задача П25: фронт из приказа --------------------------------------

/// Явный `dir` приказа (протяжка ПКМ, `_player_SetGroupPosition(..., dirX,
/// dirZ, ...)`, onmousedown.inc:858) сильнее направления марша: рота идёт на
/// восток, а фронт получает СЕВЕРНЫЙ. Ненормализованный вектор сим нормализует
/// сам (`VectorNormalize`, ai.script:651).
#[test]
fn squad_takes_the_front_from_the_order() {
    let (mut w, ..) = formed_squad(15);
    let center = squad_center(&w, 0);
    let all: Vec<UnitId> = w.squads[0].members(&w).collect();
    let dir = V2::from_int(0, -3);
    w.step(&[Command::Move {
        units: all,
        goal: V2::new(center.x + Fx::from_num(20), center.y),
        attack: false,
        dir,
    }]);
    assert_eq!(
        w.squads[0].dir,
        dir.norm(),
        "фронт обязан прийти из приказа"
    );
    let march = (V2::new(center.x + Fx::from_num(20), center.y) - center).norm();
    assert_ne!(w.squads[0].dir, march, "и это НЕ направление марша");
}

/// Разворот больше 90° считается по ЯВНОМУ фронту приказа, а не по маршу:
/// рота смотрит на север `(0, −1)`, идёт на восток, но жест задаёт фронт на юг
/// `(0, 1)` ⇒ `angle > 90` ⇒ отражение раздачи клеток и обмен командиров
/// (`_squad_RebuildGrid` :335-337, `_squad_SwapOfficerDrummer`).
#[test]
fn explicit_dir_drives_the_about_face() {
    let (mut w, ..) = formed_squad(15);
    let all: Vec<UnitId> = w.squads[0].members(&w).collect();
    assert_eq!(
        w.squads[0].dir,
        V2::from_int(0, -1),
        "рота смотрит на север"
    );
    let officer_cell = |w: &World| {
        let officer = w.squads[0].officer.unwrap();
        w.squads[0].cell_of(officer).unwrap()
    };
    let layout = formation::layout(w.squads[0].formation);
    assert_eq!(officer_cell(&w), layout.officer_cells[0]);
    let center = squad_center(&w, 0);
    // Марш строго на восток: сам по себе он даёт ровно 90° и НЕ отражает.
    w.step(&[Command::Move {
        units: all.clone(),
        goal: V2::new(center.x + Fx::from_num(20), center.y),
        attack: false,
        dir: V2::from_int(0, 1),
    }]);
    assert_eq!(w.squads[0].dir, V2::from_int(0, 1));
    assert_eq!(
        officer_cell(&w),
        layout.officer_cells[1],
        "фронт кругом ⇒ отражение и обмен клеток командиров, хотя марш вбок"
    );
}

// ---- кирпич N-K83: смена строя УЖЕ СОБРАННОГО отряда ------------------------

/// Сколько клеток сетки занято.
fn occupied(w: &World, s: usize) -> usize {
    w.squads[s].grid.iter().filter(|c| c.is_some()).count()
}

/// Собрать ВТОРОЙ отряд пикинёров в готовом мире, подальше от первого.
fn second_squad(w: &mut World, n: u32, kind: FormationKind) -> Vec<UnitId> {
    let mut soldiers = Vec::new();
    for k in 0..n {
        let (col, row) = ((k % 8) as i32, (k / 8) as i32);
        soldiers.push(w.spawn(0, CLASS_PIKEMAN, Map::tile_center(60 + col, 60 + row)));
    }
    let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(58, 60));
    let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(58, 62));
    w.step(&[Command::FormSquad {
        officer,
        drummer,
        soldiers: soldiers.clone(),
        kind,
    }]);
    soldiers
}

/// Тест N-K83.1. Смена строя готового отряда не трогает СОСТАВ: `fList` и
/// `fBaseCount` в `_player_SetSquadFormation` не пишутся вовсе
/// (data/scripts/lib/player.script:801-812), меняются маска, её бонусы и `arGrid`
/// (:801, :807-812, :819-859). Приказ движения в свой центр отряд получает
/// (`bSetPosition = True`, data/gui/menu.inc/onshortcut.inc:450 → data/scripts/lib/player.script:860-867),
/// поэтому перестроение видимо.
#[test]
fn formation_change_keeps_roster_and_base_count() {
    let (mut w, soldiers, officer, drummer) = formed_squad(36);
    assert_eq!(w.squads[0].def().sid, "LINE36");
    let roster = w.squads[0].soldiers.clone();
    w.step(&[Command::SetSquadFormation {
        units: soldiers.clone(),
        kind: FormationKind::Kare,
    }]);
    let sq = &w.squads[0];
    assert_eq!(
        sq.def().sid,
        "KARE36",
        "слот 2 — маски KARE (data/scripts/lib/country.script:2406)"
    );
    assert_eq!(sq.kind, FormationKind::Kare);
    assert_eq!(sq.base_count, 36, "fBaseCount смена строя не трогает");
    assert_eq!(sq.soldiers, roster, "состав тот же и в том же порядке");
    assert_eq!((sq.officer, sq.drummer), (Some(officer), Some(drummer)));
    let kare = index_of("KARE36").unwrap() as usize;
    assert_eq!(sq.bonus, CATALOG[kare].bonus, "бонусы — копия новой маски");
    assert_eq!(occupied(&w, 0), 38, "36 рядовых + офицер + барабанщик");
    for id in soldiers.iter().chain([&officer, &drummer]) {
        assert_eq!(w.unit(*id).unwrap().squad, Some(0), "никто не выбыл");
        assert!(
            matches!(
                w.unit(*id).unwrap().order,
                Order::Move { arrived: false, .. }
            ),
            "перестроение видимо: каждый идёт в свою новую клетку"
        );
    }
}

/// Тест N-K83.2. Маску выбирает `fBaseCount`, а НЕ число живых
/// (`TSquad(psquad).fBaseCount>=...count[k]`, data/gui/menu.inc/onshortcut.inc:69): рота,
/// собранная на 36 и потерявшая две трети, переходит в SQUARE36 и оставляет
/// клетки пустыми, а не сжимается в SQUARE15.
#[test]
fn formation_mask_is_picked_by_base_count_not_survivors() {
    let (mut w, soldiers, ..) = formed_squad(36);
    for id in soldiers.iter().take(24) {
        w.kill(*id);
    }
    w.step(&[]); // 12·4 = 48 >= 36 — до авто-роспуска далеко (data/scripts/units/global.inc/progress.inc:15)
    assert!(w.squads[0].alive);
    w.step(&[Command::SetSquadFormation {
        units: soldiers.clone(),
        kind: FormationKind::Square,
    }]);
    assert_eq!(w.squads[0].def().sid, "SQUARE36", "маска на исходный штат");
    assert_eq!(w.squads[0].base_count, 36);
    assert_eq!(
        occupied(&w, 0),
        14,
        "12 живых + двое командиров, прочее пусто"
    );
    assert_eq!(
        w.squads[0].grid.len(),
        (CATALOG[index_of("SQUARE36").unwrap() as usize].width()
            * CATALOG[index_of("SQUARE36").unwrap() as usize].height()) as usize,
        "сетка размером с НОВУЮ маску"
    );
}

/// Тест N-K83.3. Строй меняется у ВСЕХ отрядов выделения
/// (`for i := 0 to squads.GetCount-1 ... if fSelected`, data/gui/menu.inc/onshortcut.inc:443-448),
/// но маска считается ОДИН раз — по отряду из панели (`GetFormationInfo` до
/// цикла, :435, :441). Роль панели у ядра играет первый отряд списка юнитов,
/// поэтому порядок списка решает, какая маска достанется обоим.
#[test]
fn formation_change_hits_every_squad_with_a_single_mask() {
    let (mut w, big, ..) = formed_squad(36);
    let small = second_squad(&mut w, 15, FormationKind::Line);
    assert_eq!(w.squads.len(), 2);
    assert_eq!((w.squads[0].base_count, w.squads[1].base_count), (36, 15));

    // Первым идёт МАЛЫЙ отряд: маска считается по его base_count = 15.
    w.step(&[Command::SetSquadFormation {
        units: small.iter().chain(big.iter()).copied().collect(),
        kind: FormationKind::Kare,
    }]);
    assert_eq!(
        w.squads[0].def().sid,
        "KARE15",
        "рота 36 встала в маску роты 15"
    );
    assert_eq!(w.squads[1].def().sid, "KARE15");

    // Крайний случай спеки §7 «новая маска меньше состава»: лишние остаются в
    // отряде и сохраняют бонусы, но клетки не получают — а значит и приказа
    // движения (WriteMove обходит КЛЕТКИ, data/scripts/units/global.inc/
    // writemove.inc:81-83, :139-140). До команды весь отряд стоял «пришедшим»,
    // поэтому свежий приказ отличим по `arrived: false`.
    assert_eq!(occupied(&w, 0), 17, "15 клеток рядовых + двое командиров");
    let extra: Vec<UnitId> = w.squads[0]
        .soldiers
        .iter()
        .copied()
        .filter(|id| w.squads[0].cell_of(*id).is_none())
        .collect();
    assert_eq!(extra.len(), 21, "36 − 15 = 21 лишний");
    for id in &extra {
        assert_eq!(
            w.unit(*id).unwrap().squad,
            Some(0),
            "лишний остался в отряде"
        );
        assert!(
            matches!(
                w.unit(*id).unwrap().order,
                Order::Move { arrived: true, .. }
            ),
            "клетки нет — нового приказа движения тоже нет"
        );
    }

    // Теперь первым идёт БОЛЬШОЙ: обоим уходит один и тот же LINE36.
    w.step(&[Command::SetSquadFormation {
        units: big.iter().chain(small.iter()).copied().collect(),
        kind: FormationKind::Line,
    }]);
    assert_eq!(w.squads[0].def().sid, "LINE36");
    assert_eq!(
        w.squads[1].def().sid,
        "LINE36",
        "маска одна на всё выделение"
    );
    assert_eq!(
        (w.squads[0].base_count, w.squads[1].base_count),
        (36, 15),
        "вместимость сборки у обоих прежняя"
    );
    assert_eq!(
        occupied(&w, 1),
        17,
        "15 рядовых + двое, остальные клетки пусты"
    );
}

/// Тест N-K83.4. Юниты вне отрядов команду не поднимают: цикл оригинала идёт
/// по ОТРЯДАМ игрока (data/gui/menu.inc/onshortcut.inc:443), а не по выделенным юнитам.
#[test]
fn formation_change_ignores_units_outside_squads() {
    let (mut w, ..) = formed_squad(36);
    let free = w.spawn(0, CLASS_MUSKETEER, Map::tile_center(70, 70));
    w.step(&[Command::SetSquadFormation {
        units: vec![free],
        kind: FormationKind::Kare,
    }]);
    assert_eq!(w.squads[0].def().sid, "LINE36", "чужой строй не тронут");
    assert_eq!(w.unit(free).unwrap().squad, None);
}

/// Тест N-K83.5. Фронт после перестроения — из РАЗВОРОТОВ ЮНИТОВ
/// (`_squad_GetCentralPosAndDir`, data/scripts/lib/squad.script:620-634), а не
/// из `TSquad.fDirX/fDirZ`. Рота стои́т фронтом на север, но бойцы развёрнуты
/// на восток (так бывает на марше и сразу после ближнего боя) — смена строя
/// разворачивает строй на восток.
#[test]
fn formation_change_takes_the_front_from_unit_facings() {
    let (mut w, soldiers, ..) = formed_squad(36);
    assert_eq!(
        w.squads[0].dir,
        V2::from_int(0, -1),
        "фронт отряда — на север"
    );
    let east = V2::from_int(1, 0);
    for id in w.squads[0].members(&w).collect::<Vec<_>>() {
        w.units[id.index as usize].facing = east;
    }
    w.step(&[Command::SetSquadFormation {
        units: soldiers.clone(),
        kind: FormationKind::Kare,
    }]);
    assert_eq!(
        w.squads[0].dir, east,
        "строй развернулся туда, куда смотрят бойцы"
    );
}

/// Тест N-K83.5а. Нулевая сумма разворотов даёт фронт `(1, 0)`
/// (data/scripts/lib/squad.script:636-640), а НЕ прежний фронт отряда: бойцы
/// развёрнуты попарно навстречу друг другу, сумма ровно ноль.
#[test]
fn zero_facing_sum_falls_back_to_east() {
    let (mut w, soldiers, ..) = formed_squad(36);
    assert_eq!(w.squads[0].dir, V2::from_int(0, -1));
    let members: Vec<UnitId> = w.squads[0].members(&w).collect();
    assert_eq!(members.len() % 2, 0, "пар должно быть поровну");
    for (k, id) in members.iter().enumerate() {
        w.units[id.index as usize].facing = if k % 2 == 0 {
            V2::from_int(0, -1)
        } else {
            V2::from_int(0, 1)
        };
    }
    w.step(&[Command::SetSquadFormation {
        units: soldiers.clone(),
        kind: FormationKind::Kare,
    }]);
    assert_eq!(
        w.squads[0].dir,
        V2::from_int(1, 0),
        "фолбэк — восток, а не прежний фронт отряда"
    );
}
// ---- N-K82: пополнение и роспуск отряда -------------------------------------
//
// Спека — `docs/spec/squad-management.md` §4, §5, §7; оригинал —
// `_player_FillSquad` (data/scripts/lib/player.script:996-1050) и
// `_misc_DisbandSquad` (data/scripts/lib/misc.script:2893-2935).

/// Свободные пикинёры блоком, левый верхний угол — тайл (x, y).
fn free_pikemen(w: &mut World, x: i32, y: i32, n: u32) -> Vec<UnitId> {
    (0..n)
        .map(|k| {
            let (col, row) = ((k % 5) as i32, (k / 5) as i32);
            w.spawn(0, CLASS_PIKEMAN, Map::tile_center(x + col, y + row))
        })
        .collect()
}

/// Живые рядовые отряда — `TSquad.GetCount` минус командиры, то есть то самое
/// число, из которого считается `needCount`
/// (data/scripts/lib/player.script:1011-1015).
fn alive_soldiers(w: &World, s: usize) -> usize {
    w.squads[s]
        .soldiers
        .iter()
        .filter(|id| w.unit(**id).is_some())
        .count()
}

/// Тест N-K82.1. Пополнение добирает РОВНО `fBaseCount − число рядовых`
/// свободных юнитов того же класса и ничего сверх штата
/// (data/scripts/lib/player.script:1011-1022). Маска, `fBaseCount`, слот строя
/// и бонусы при этом не трогаются: `_player_SetSquadFormation` зовётся с УЖЕ
/// СТОЯЩИМ `fFormation` (`:1033`).
#[test]
fn fill_tops_up_to_base_count_and_not_a_man_over() {
    let (mut w, soldiers, ..) = formed_squad(36);
    assert_eq!(w.squads[0].base_count, 36);
    let bonus = w.squads[0].bonus;
    for id in soldiers.iter().take(12) {
        w.kill(*id);
    }
    w.step(&[]); // 24·4 = 96 >= 36 — до авто-роспуска далеко (progress.inc:15)
    assert_eq!(alive_soldiers(&w, 0), 24);
    // Двадцать свободных пикинёров в восьми тайлах от центра масс — все в
    // радиусе 24 тайла (data/scripts/dmscript.global:205).
    let free = free_pikemen(&mut w, 40, 30, 20);
    w.step(&[Command::FillSquad {
        units: vec![soldiers[35]],
    }]);
    assert_eq!(alive_soldiers(&w, 0), 36, "штат восстановлен ровно до 36");
    let taken = free
        .iter()
        .filter(|id| w.unit(**id).unwrap().squad == Some(0))
        .count();
    assert_eq!(taken, 12, "взято ровно needCount = 36 − 24");
    let sq = &w.squads[0];
    assert_eq!(
        sq.def().sid,
        "LINE36",
        "маска та же — fFormation не менялся"
    );
    assert_eq!(sq.base_count, 36, "fBaseCount пополнение не пишет");
    assert_eq!(sq.kind, FormationKind::Line);
    assert_eq!(sq.bonus, bonus, "бонусы прежней маски");
    assert_eq!(occupied(&w, 0), 38, "36 рядовых + офицер + барабанщик");
    for id in free
        .iter()
        .filter(|id| w.unit(**id).unwrap().squad.is_some())
    {
        assert!(
            matches!(
                w.unit(*id).unwrap().order,
                Order::Move { arrived: false, .. }
            ),
            "новобранец идёт в свою клетку: приказ движения после пополнения              (data/scripts/lib/player.script:1035-1037)"
        );
    }
}

/// Тест N-K82.2. Кого пополнение НЕ берёт (data/scripts/lib/unit.script:6221,
/// `:6233-6250`): чужого, другой класс, охраняющего (`_unit_IsGuard`,
/// `:3491-3508`), уже состоящего в отряде (`TObj.squad < 0`) и всякого дальше
/// 24 тайлов от центра масс. Когда набирать некого, мир не меняется ВООБЩЕ:
/// ни состава, ни приказа (`addCount = 0`, data/scripts/lib/player.script:1023).
#[test]
fn fill_skips_enemies_other_classes_guards_and_the_faraway() {
    let (mut w, soldiers, officer, drummer) = formed_squad(36);
    for id in soldiers.iter().take(12) {
        w.kill(*id);
    }
    w.step(&[]);
    // Рядом: чужой пикинёр, свой мушкетёр, свой пикинёр в охране.
    let enemy = w.spawn(1, CLASS_PIKEMAN, Map::tile_center(40, 30));
    let other_class = w.spawn(0, CLASS_MUSKETEER, Map::tile_center(40, 32));
    let guarding = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(40, 34));
    // Свои, но за радиусом: тайл (32, 62) — тридцать тайлов от центра масс.
    let faraway = free_pikemen(&mut w, 32, 62, 5);
    // И чужой отряд: его члены не свободны (`TObj.squad < 0` ложно).
    let others = second_squad(&mut w, 36, FormationKind::Line);
    w.step(&[Command::SetStance {
        units: vec![guarding],
        stance: Stance::Guard,
    }]);
    let roster = w.squads[0].soldiers.clone();
    w.step(&[Command::FillSquad {
        units: vec![soldiers[35]],
    }]);
    assert_eq!(w.squads[0].soldiers, roster, "состав не изменился");
    for id in [enemy, other_class, guarding] {
        assert_eq!(
            w.unit(id).unwrap().squad,
            None,
            "негодный кандидат свободен"
        );
    }
    for id in faraway {
        assert_eq!(w.unit(id).unwrap().squad, None, "за 24 тайлами не берут");
    }
    for id in others {
        assert_eq!(w.unit(id).unwrap().squad, Some(1), "чужих не переманивают");
    }
    for id in [soldiers[35], officer, drummer] {
        assert!(
            matches!(w.unit(id).unwrap().order, Order::Move { arrived: true, .. }),
            "пополнять некем — приказа движения нет"
        );
    }
}

/// Тест N-K82.3. Полный отряд (`needCount <= 0`,
/// data/scripts/lib/player.script:1017) пропускает всё тело процедуры: ни
/// набора, ни раскладки, ни приказа.
#[test]
fn fill_of_a_full_squad_changes_nothing() {
    let (mut w, soldiers, ..) = formed_squad(36);
    let free = free_pikemen(&mut w, 40, 30, 5);
    let roster = w.squads[0].soldiers.clone();
    w.step(&[Command::FillSquad {
        units: vec![soldiers[0]],
    }]);
    assert_eq!(w.squads[0].soldiers, roster);
    for id in free {
        assert_eq!(
            w.unit(id).unwrap().squad,
            None,
            "отряд полон — никого не берут"
        );
    }
    assert!(
        matches!(
            w.unit(soldiers[0]).unwrap().order,
            Order::Move { arrived: true, .. }
        ),
        "приказа движения нет"
    );
}

/// Тест N-K82.4. Набор идёт ОТ ЦЕНТРА МАСС наружу
/// (`bSearchNearest = True`, кольца шириной 24/25 тайла,
/// data/scripts/lib/unit.script:6207-6227). Точный порядок внутри кольца
/// зависит от движковой `gScanGrid` и нам недоступен
/// (`docs/spec/squad-management.md` §11.1), поэтому кандидаты берутся по
/// возрастанию расстояния — ближний вперёд дальнего независимо от порядка
/// появления на карте.
#[test]
fn fill_takes_the_nearest_free_unit_first() {
    let (mut w, soldiers, ..) = formed_squad(36);
    w.kill(soldiers[0]);
    w.step(&[]);
    assert_eq!(alive_soldiers(&w, 0), 35, "needCount = 1");
    // Порядок появления — от дальнего к ближнему, чтобы номер слота не мог
    // выдать правильный ответ случайно.
    let far = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(52, 32));
    let near = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(38, 32));
    w.step(&[Command::FillSquad {
        units: vec![soldiers[35]],
    }]);
    assert_eq!(w.unit(near).unwrap().squad, Some(0), "ближний взят");
    assert_eq!(w.unit(far).unwrap().squad, None, "дальний не понадобился");
}

/// Тест N-K82.5. Роспуск по команде игрока освобождает ВСЕХ членов, включая
/// офицера и барабанщика (`TSquad.Destroy` ставит `TObj.squad := -1`,
/// data/scripts/lib/classes.script:911-925), и НЕ трогает их приказы:
/// `_misc_DisbandSquad` очередь приказов не открывает вовсе. Гейтов «в бою»
/// или «на марше» у оригинала нет
/// (data/gui/menu.inc/onshortcut.inc:478-497).
#[test]
fn disband_frees_everyone_and_keeps_their_orders() {
    let (mut w, soldiers, officer, drummer) = formed_squad(36);
    // Отряд НА МАРШЕ: приказ движения в дальний угол.
    w.step(&[Command::Move {
        units: vec![soldiers[35]],
        goal: Map::tile_center(70, 70),
        attack: false,
        dir: V2::ZERO,
    }]);
    w.step(&[]);
    let goals: Vec<(UnitId, V2)> = w.squads[0]
        .members(&w)
        .map(|id| match w.unit(id).unwrap().order {
            Order::Move { goal, .. } => (id, goal),
            ref o => panic!("ожидался приказ движения, а не {o:?}"),
        })
        .collect();
    w.step(&[Command::DisbandSquad {
        units: vec![officer],
    }]);
    assert!(!w.squads[0].alive, "отряда больше нет");
    for id in soldiers.iter().chain([&officer, &drummer]) {
        assert_eq!(w.unit(*id).unwrap().squad, None, "член отряда свободен");
    }
    for (id, goal) in goals {
        assert!(
            matches!(w.unit(id).unwrap().order, Order::Move { goal: g, .. } if g == goal),
            "личный приказ пережил роспуск"
        );
    }
}

/// Тест N-K82.6. Бонусы строя гаснут вместе с отрядом: они читаются по
/// принадлежности к живому отряду, как `TObj.squad >= 0` оригинала
/// (`miscext2.script:343-355`). Тот же удар, что по строю стоил 3 hp
/// (8 − 2 − 3), после роспуска стоит 5.
#[test]
fn disband_puts_out_the_formation_bonus() {
    let (mut w, soldiers, officer, ..) = formed_squad(15);
    assert_eq!(w.squads[0].bonus, [2, 2, 7, 7], "LINE15 из formations.cfg");
    w.step(&[Command::DisbandSquad {
        units: vec![officer],
    }]);
    let target = soldiers[0];
    let tpos = w.unit(target).unwrap().pos;
    let enemy = w.spawn(1, CLASS_PIKEMAN, w.map.clamp(tpos + V2::from_int(1, 0)));
    let hp0 = w.unit(target).unwrap().hp;
    ready_to_strike(&mut w, enemy, target);
    w.step(&[]);
    assert_eq!(
        hp0 - w.unit(target).unwrap().hp,
        5,
        "без строя: 8 - 0 - 3 (prot) = 5"
    );
}

/// Тест N-K82.7. Роспуск и пополнение берут ПЕРВЫЙ отряд, а не все выделенные
/// (`_player_GetFirstSelectedSquad`, data/scripts/lib/player.script:728-738
/// против цикла по всем отрядам у смены строя,
/// data/gui/menu.inc/onshortcut.inc:443-448). «Первый» — с наименьшим
/// ИНДЕКСОМ: цикл оригинала идёт по списку отрядов игрока, а не по порядку
/// выделения, поэтому порядок юнитов в команде ответа не меняет.
#[test]
fn fill_and_disband_take_the_first_squad_by_index() {
    let (mut w, soldiers, ..) = formed_squad(36);
    let others = second_squad(&mut w, 36, FormationKind::Line);
    assert_eq!(w.squads.len(), 2);
    // Юнит ВТОРОГО отряда идёт в списке первым — ответ от этого не меняется.
    w.step(&[Command::DisbandSquad {
        units: vec![others[0], soldiers[0]],
    }]);
    assert!(!w.squads[0].alive, "распущен отряд с меньшим индексом");
    assert!(w.squads[1].alive, "второй отряд цел");
}

// ---- N-K115: отряд, в котором не осталось живых членов -----------------------
//
// Замер: достижимо ли состояние «отряд существует, живых членов ноль» и может
// ли до него добраться пополнение. Оригинал — `_player_FillSquad`
// (data/scripts/lib/player.script:996-1050) и снятие мёртвого с учёта
// (`data/scripts/lib/unit.script:3909-3924`).

/// Тест N-K115.1. Отряд, потерявший последнего живого члена, **недостижим для
/// команд**: и `FillSquad`, и `DisbandSquad` находят отряд по выделению
/// (`onshortcut.inc:467-497`), а после гибели всех членов ни один ЖИВОЙ юнит
/// на отряд не ссылается. Поэтому ранний выход `fill_squad` по пустому центру
/// сработать не может, и расхождения с оригиналом тут нет: у оригинала тело
/// `_player_FillSquad` целиком стои́т под составом —
/// `goSquadHnd := _unit_GetSquadUnit(pSquad)` и `if goSquadHnd <> 0`
/// (`data/scripts/lib/player.script:1005-1006`), а `_unit_GetSquadUnit` при
/// `TSquad.GetCount = 0` возвращает 0 (`data/scripts/lib/unit.script:9942-9945`).
/// То есть до `_squad_GetCentralPosAndDir` (`:1020`) пустой отряд и в
/// оригинале не доходит, и поиск вокруг `(0, 0)` недостижим у обоих.
#[test]
fn fill_cannot_reach_a_squad_without_live_members() {
    let (mut w, soldiers, officer, drummer) = formed_squad(36);
    // Свободные пикинёры внутри радиуса пополнения (24 тайла,
    // `gc_gameplay_officersearchradius`): если бы пополнение сработало, они бы
    // в отряд встали.
    let free = free_pikemen(&mut w, 34, 34, 5);
    for id in soldiers.iter().copied().chain([officer, drummer]) {
        w.kill(id);
    }
    assert!(w.squads[0].alive, "роспуск наступит только в конце тика");
    assert_eq!(w.squads[0].members(&w).count(), 0, "живых членов ноль");
    assert!(
        w.units.iter().all(|u| !u.alive || u.squad.is_none()),
        "ни один живой юнит на отряд больше не ссылается"
    );

    // Выделение из кого угодно — команда до отряда не доходит.
    let units: Vec<UnitId> = soldiers
        .iter()
        .copied()
        .chain(free.iter().copied())
        .collect();
    w.step(&[Command::FillSquad { units }]);
    for id in &free {
        assert_eq!(
            w.unit(*id).unwrap().squad,
            None,
            "свободный пикинёр так и остался свободным"
        );
    }
    assert!(
        !w.squads[0].alive,
        "пустой отряд распущен тем же тиком (squad::post)"
    );
}

/// Тест N-K115.2. Само состояние «отряд жив, живых членов ноль» у нас
/// ДОСТИЖИМО, но живёт не дольше одного тика и только в одном окне: добивание
/// проигравшего (`_misc_KillPlayerUnits`, `miscext.script:1299-1425`) стои́т в
/// тике ПОСЛЕ отрядной фазы, поэтому выбитый им отряд гасится не сразу, а
/// следующим `squad::post`.
///
/// У оригинала этого окна нет вовсе: снятие мёртвого с учёта убирает его из
/// отряда (`TSquad.Remove`, `data/scripts/lib/unit.script:3916`) и тут же
/// распускает опустевший отряд —
/// `if TSquad(pSquad).GetCount <= 0 then _misc_DisbandSquad(plHnd, ind, true)`
/// (`:3917-3922`). Наблюдаемо разницы нет: в это окно у отряда не остаётся ни
/// одного живого юнита, через который его можно выбрать (тест N-K115.1).
#[test]
fn empty_squad_lives_at_most_one_tick_and_only_after_annihilation() {
    let (mut w, ..) = formed_squad(36);
    w.set_teams(&[0, 1]);
    w.start_match(&[0, 1]);
    // Сдача — добивание идёт на ближайшей же проверке живости слота
    // (progress.inc:137-139), а она в этом мире уже просрочена.
    w.step(&[Command::Surrender { owner: 0 }]);
    assert_eq!(
        w.alive_by_owner(0),
        0,
        "квота боевой секции (100 + 1) выбивает весь отряд за один проход"
    );
    assert!(w.squads[0].alive, "отрядная фаза этого тика прошла раньше");
    assert_eq!(w.squads[0].members(&w).count(), 0);

    w.step(&[]);
    assert!(
        !w.squads[0].alive,
        "следующий squad::post гасит пустой отряд"
    );
    assert!(w.squads[0].soldiers.is_empty());
}

// ---------------------------------------------------------------------------
// Кирпич N-K88: сборка отряда НАБОРОМ В МИРЕ (`Command::AssembleSquad`).
// Оригинал — `_unit_MakeSquadList` (data/scripts/lib/unit.script:6280-6315) из
// `WriteSquadNew` (data/scripts/units/global.inc/writesquadnew.inc:37-77);
// спека `docs/spec/squad-assembly.md` §4.3, §4.4, §10.

/// Мир с «офицером» и барабанщиком на тайлах (40, 40) и (41, 40).
fn officer_world() -> (World, UnitId, UnitId) {
    let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
    let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(40, 40));
    let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(41, 40));
    (w, officer, drummer)
}

fn mask(sid: &str) -> u16 {
    index_of(sid).unwrap_or_else(|| panic!("маски {sid} нет в CATALOG"))
}

/// Свободные пикинёры блоком 4×4 вокруг (40, 40) без самой клетки офицера —
/// все ближе трёх тайлов, то есть в первых трёх кольцах поиска.
fn near_pikemen(w: &mut World, n: usize) -> Vec<UnitId> {
    let mut out = Vec::new();
    for dy in -2..=2 {
        for dx in -2..=2 {
            if out.len() == n {
                return out;
            }
            if (dx, dy) == (0, 0) || (dx, dy) == (1, 0) {
                continue; // клетки офицера и барабанщика
            }
            out.push(w.spawn(0, CLASS_PIKEMAN, Map::tile_center(40 + dx, 40 + dy)));
        }
    }
    assert_eq!(out.len(), n, "блок 5×5 вместил не всех");
    out
}

/// Тест N-K88.1. Состав НЕ приходит в команде: ядро набирает ровно
/// `gFormation[formInd].countunits` свободных юнитов заданного типа вокруг
/// офицера (`unit.script:6293`, `:6297`), лишних не берёт
/// (`:6258-6262`), а офицер и барабанщик идут в отряд сверх штата
/// (`:6305-6308`, `writesquadnew.inc:47-56`).
#[test]
fn assemble_takes_exactly_the_mask_capacity_around_the_officer() {
    let (mut w, officer, drummer) = officer_world();
    let near = near_pikemen(&mut w, 15);
    // Ещё пятеро — в двадцати тайлах: в радиус входят, но штат уже набран.
    let spare: Vec<UnitId> = (0..5)
        .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(60, 40 + k)))
        .collect();
    w.step(&[Command::AssembleSquad {
        officer,
        soldier: CLASS_PIKEMAN,
        formation: mask("LINE15"),
    }]);
    assert_eq!(w.squads.len(), 1, "отряд собран");
    let sq = &w.squads[0];
    assert_eq!(sq.base_count, 15, "fBaseCount = countunits маски LINE15");
    assert_eq!(sq.soldiers.len(), 15, "ровно штат, ни одного лишнего");
    assert_eq!(sq.officer, Some(officer), "настоящий офицер вне рядовых");
    assert_eq!(sq.drummer, Some(drummer), "барабанщик найден в радиусе");
    assert_eq!(sq.kind, FormationKind::Line, "слот строя — по тройке маски");
    for id in near {
        assert_eq!(w.unit(id).unwrap().squad, Some(0), "ближние взяты все");
    }
    for id in spare {
        assert_eq!(w.unit(id).unwrap().squad, None, "сверх штата не берут");
    }
}

/// Тест N-K88.2. Набор идёт КОЛЬЦАМИ от офицера наружу
/// (`bSearchNearest = True`, `trycount := floor(1+rad/precise)`,
/// `unit.script:6206-6207`, `:6227`), а не по порядку появления на карте:
/// дальние заведены РАНЬШЕ ближних и всё равно остаются свободными.
#[test]
fn assemble_prefers_the_nearer_ring_over_the_older_slot() {
    let (mut w, officer, _) = officer_world();
    let far: Vec<UnitId> = (0..15)
        .map(|k| w.spawn(0, CLASS_PIKEMAN, Map::tile_center(58 + k % 3, 40 + k / 3)))
        .collect();
    let near = near_pikemen(&mut w, 15);
    w.step(&[Command::AssembleSquad {
        officer,
        soldier: CLASS_PIKEMAN,
        formation: mask("LINE15"),
    }]);
    assert_eq!(w.squads.len(), 1);
    for id in near {
        assert_eq!(w.unit(id).unwrap().squad, Some(0), "ближнее кольцо взято");
    }
    for id in far {
        assert_eq!(
            w.unit(id).unwrap().squad,
            None,
            "дальнее кольцо не понадобилось, хоть слоты и младше"
        );
    }
}

/// Тест N-K88.3. Ничья внутри кольца решается порядком ячеек скан-сетки:
/// список собирается `i := cellx to cellxmax` (`misc.script:2656`) и читается
/// С КОНЦА (`unit.script:6217`), то есть ячейки идут по УБЫВАНИЮ `i`. Два
/// равноудалённых кандидата, из которых нужен один: побеждает тот, чья ячейка
/// правее, а не тот, чей слот младше.
#[test]
fn assemble_breaks_a_tie_by_the_scan_cell_not_by_the_slot() {
    let (mut w, officer, _) = officer_world();
    let near = near_pikemen(&mut w, 14);
    // Ровно шесть тайлов влево и вправо: одно кольцо, разные ячейки 4×4
    // (тайл 34 -> ячейка 8, тайл 46 -> ячейка 11).
    let left = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(34, 40));
    let right = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(46, 40));
    w.step(&[Command::AssembleSquad {
        officer,
        soldier: CLASS_PIKEMAN,
        formation: mask("LINE15"),
    }]);
    assert_eq!(w.squads.len(), 1);
    assert_eq!(w.squads[0].soldiers.len(), 15);
    for id in near {
        assert_eq!(w.unit(id).unwrap().squad, Some(0));
    }
    assert_eq!(
        w.unit(right).unwrap().squad,
        Some(0),
        "ячейка с бо́льшим i встречается первой"
    );
    assert_eq!(
        w.unit(left).unwrap().squad,
        None,
        "младший слот не помогает"
    );
}

/// Тест N-K88.4. Радиусов ДВА и они не сводятся в один: мир набирает по
/// `gc_gameplay_officersearchradius*1.25 = 30` тайлов
/// (`writesquadnew.inc:42`), а не по 24, которыми панель гейтит кнопку
/// (`showunitcontrol.inc:514`). Пикинёр в 26 тайлах — в отряде, в 31 —
/// свободен; барабанщик в 26 тайлах ищется тем же радиусом 30 (`:6290`).
#[test]
fn assemble_reaches_thirty_tiles_not_twenty_four() {
    let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
    let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(40, 40));
    let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(66, 40));
    let near = near_pikemen(&mut w, 14);
    let at26 = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(40, 66));
    let at31 = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(40, 71));
    w.step(&[Command::AssembleSquad {
        officer,
        soldier: CLASS_PIKEMAN,
        formation: mask("LINE15"),
    }]);
    assert_eq!(w.squads.len(), 1, "барабанщик в 26 тайлах найден");
    assert_eq!(w.squads[0].drummer, Some(drummer));
    assert_eq!(
        w.unit(at26).unwrap().squad,
        Some(0),
        "26 тайлов — в радиусе"
    );
    assert_eq!(w.unit(at31).unwrap().squad, None, "31 тайл — за радиусом");
    for id in near {
        assert_eq!(w.unit(id).unwrap().squad, Some(0));
    }
}

/// Тест N-K88.5. Три молчаливых отказа (`unit.script:6291`, `:6301-6302`,
/// `:6313-6314`; `ErrorLog` там закомментирован `:6311-6312`): барабанщика нет
/// в радиусе, юнитов меньше штата маски, маска не из тройки этого офицера.
/// Мир при отказе не меняется ВООБЩЕ — никого не забрали.
#[test]
fn assemble_refuses_silently_without_a_drummer_or_a_full_roster() {
    // (а) барабанщик за тридцатью тайлами.
    let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
    let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(40, 40));
    w.spawn(0, CLASS_DRUMMER, Map::tile_center(40, 71));
    let men = near_pikemen(&mut w, 15);
    w.step(&[Command::AssembleSquad {
        officer,
        soldier: CLASS_PIKEMAN,
        formation: mask("LINE15"),
    }]);
    assert!(w.squads.is_empty(), "без барабанщика отряда нет");
    for id in &men {
        assert_eq!(w.unit(*id).unwrap().squad, None, "состав не тронут");
    }

    // (б) четырнадцать пикинёров на маску LINE15 — `bClearLess = True`
    // очищает список целиком (`unit.script:6269-6272`).
    let (mut w, officer, _) = officer_world();
    let men = near_pikemen(&mut w, 14);
    w.step(&[Command::AssembleSquad {
        officer,
        soldier: CLASS_PIKEMAN,
        formation: mask("LINE15"),
    }]);
    assert!(w.squads.is_empty(), "меньше штата — отряда нет");
    for id in &men {
        assert_eq!(w.unit(*id).unwrap().squad, None, "никого не забрали");
    }

    // (в) кавалерийская маска у пехотного офицера: тройки строёв раздаются
    // записи целиком (`country.script:2404-2406` против `:2497-2499`).
    let (mut w, officer, _) = officer_world();
    near_pikemen(&mut w, 15);
    w.step(&[Command::AssembleSquad {
        officer,
        soldier: CLASS_PIKEMAN,
        formation: mask("PRUS3"),
    }]);
    assert!(w.squads.is_empty(), "чужая маска — отряда нет");
}

/// Тест N-K88.6. «Безофицерская» запись (`officersid = drummersid = units[0]`,
/// `country.script:2492-2494`): сам «офицер» попадает в СПИСОК РЯДОВЫХ веткой
/// `(itry=1) and (dist=0)` (`unit.script:6227`), настоящих командиров у отряда
/// нет (`writesquadnew.inc:47-56` обнуляет оба хендла), и `PRUS3` — это ровно
/// сорок всадников вместе с ним.
#[test]
fn assemble_of_cavalry_counts_the_officer_himself_and_has_no_commanders() {
    let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
    let riders: Vec<UnitId> = (0..40)
        .map(|k| w.spawn(0, CLASS_REITER, Map::tile_center(40 + k % 8, 40 + k / 8)))
        .collect();
    w.step(&[Command::AssembleSquad {
        officer: riders[0],
        soldier: CLASS_REITER,
        formation: mask("PRUS3"),
    }]);
    assert_eq!(
        w.squads.len(),
        1,
        "конница строится без офицера и барабанщика"
    );
    let sq = &w.squads[0];
    assert_eq!(
        sq.base_count, 40,
        "PRUS3 — сорок клеток (country.script:2497)"
    );
    assert_eq!(sq.soldiers.len(), 40);
    assert_eq!(sq.officer, None);
    assert_eq!(sq.drummer, None);
    assert!(
        sq.soldiers.contains(&riders[0]),
        "сам «офицер» — рядовой своего отряда (unit.script:6227)"
    );
    for id in riders {
        assert_eq!(w.unit(id).unwrap().squad, Some(0));
    }
}

/// Свой же отряд из пятнадцати пикинёров в 4.5–8.5 тайлах от точки (40, 40):
/// они ЗАНЯТЫ (`TObj.squad < 0` ложно, `unit.script:6233-6234`), но стоят
/// ближе запасного свободного кандидата теста N-K88.7.
fn busy_squad_near(w: &mut World) -> Vec<UnitId> {
    let mut soldiers = Vec::new();
    for k in 0..15 {
        let (col, row) = (k % 5, k / 5);
        soldiers.push(w.spawn(0, CLASS_PIKEMAN, Map::tile_center(34 + col, 44 + row)));
    }
    let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(33, 44));
    let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(33, 46));
    w.step(&[Command::FormSquad {
        officer,
        drummer,
        soldiers: soldiers.clone(),
        kind: FormationKind::Line,
    }]);
    soldiers
}

/// Тест N-K88.7. Кого набор не видит (`unit.script:6221`, `:6233-6234`):
/// чужого, другой класс, охраняющего (`_unit_IsGuard`, `:3491-3508`) и уже
/// состоящего в отряде.
///
/// Охрана в оригинале ОДНА и это тип приказа `gc_obj_order_type_guard`
/// (`:3502`), а у нас видов два — стойка `Stance::Guard` (клавиша `G`) и
/// приказ `Order::Guard` (охранять объект, `Unit::is_guard`), — поэтому в
/// сцене стоят оба, каждый отдельным юнитом.
///
/// Все негодные кандидаты стоят БЛИЖЕ пятнадцатого свободного (он в десяти
/// тайлах), а штат `LINE15` — ровно 15: пропусти фильтр хоть одного из них, и
/// он вытеснит запасного из состава, то есть каждая проверка тут несущая.
/// Барабанщика фильтр охраны НЕ касается (`:6169-6171`) — тест держит его в
/// стойке охраны, и отряд всё равно собирается.
#[test]
fn assemble_skips_enemies_other_classes_and_guards() {
    let (mut w, officer, drummer) = officer_world();
    // Четырнадцать свободных вплотную и пятнадцатый — в десяти тайлах.
    let men = near_pikemen(&mut w, 14);
    let spare = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(50, 40));
    let enemy = w.spawn(1, CLASS_PIKEMAN, Map::tile_center(43, 40));
    let other = w.spawn(0, CLASS_MUSKETEER, Map::tile_center(43, 41));
    let standing_guard = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(43, 42));
    let object_guard = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(43, 43));
    let busy = busy_squad_near(&mut w);
    w.step(&[
        Command::SetStance {
            units: vec![standing_guard, drummer],
            stance: Stance::Guard,
        },
        Command::Guard {
            units: vec![object_guard],
            target: Target::Unit(officer),
        },
    ]);
    assert!(
        w.unit(object_guard).unwrap().is_guard(),
        "приказ охраны выдан — иначе проверка ничего не стоит"
    );
    w.step(&[Command::AssembleSquad {
        officer,
        soldier: CLASS_PIKEMAN,
        formation: mask("LINE15"),
    }]);
    assert_eq!(w.squads.len(), 2, "барабанщик в охране годится");
    assert_eq!(w.squads[1].drummer, Some(drummer));
    for id in men.iter().copied().chain([spare]) {
        assert_eq!(
            w.unit(id).unwrap().squad,
            Some(1),
            "свободный кандидат в новом отряде"
        );
    }
    for id in [enemy, other, standing_guard, object_guard] {
        assert_eq!(
            w.unit(id).unwrap().squad,
            None,
            "негодный кандидат свободен"
        );
    }
    for id in busy {
        assert_eq!(
            w.unit(id).unwrap().squad,
            Some(0),
            "из чужого отряда набор никого не переманивает"
        );
    }
}

/// Тест N-K88.8. Мёртвый к моменту исполнения офицер — no-op. У оригинала
/// `_unit_GetTObj(officerhnd)` разыменуется без проверки на `nil`
/// (`unit.script:6284-6285`), то есть это его сбой; спека
/// `docs/spec/squad-assembly.md` §8 п. 9 требует от нас тишины.
#[test]
fn assemble_with_a_dead_officer_does_nothing() {
    let (mut w, officer, _) = officer_world();
    let men = near_pikemen(&mut w, 15);
    w.kill(officer);
    w.step(&[Command::AssembleSquad {
        officer,
        soldier: CLASS_PIKEMAN,
        formation: mask("LINE15"),
    }]);
    assert!(w.squads.is_empty());
    for id in men {
        assert_eq!(w.unit(id).unwrap().squad, None);
    }
}
