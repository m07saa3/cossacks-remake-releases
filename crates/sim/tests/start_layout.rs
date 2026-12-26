//! Стартовая расстановка партии (`game.start-layout`).
//!
//! Спека — `docs/spec/start-layout.md`, разбор порта —
//! `docs/design/f4-start-layout.md`. Числа набора по умолчанию проверяются
//! точно (сетка без джиттера) и свойствами (с джиттером), составы наборов
//! 1..13 — против `extracted/starting.ron`, то есть против самого
//! `data/game/var/startingsettings.cfg`.

use sim::start::{self, MatchStart, StartSet};
use sim::starting::{StartingDb, DATA_VERSION};
use sim::{BuildingClass, Fx, Map, UnitClass, V2};
use std::path::{Path, PathBuf};

fn repo(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

/// Классы юнитов и зданий из `extracted/*.ron`; None — экстрактор ещё не
/// запускали (тест пропускается, как в соседних файлах).
fn tables() -> Option<(Vec<UnitClass>, Vec<BuildingClass>)> {
    let units = data::SpecDb::load(&repo("extracted/units.ron")).ok()?;
    let buildings = data::BuildingDb::load(&repo("extracted/buildings.ron")).ok()?;
    let mut classes = sim::classgen::build(&units);
    let mut buildings = sim::classgen::build_buildings(&buildings);
    sim::classgen::attach_production(&mut buildings, &mut classes);
    Some((classes, buildings))
}

fn starting_db() -> Option<StartingDb> {
    StartingDb::load(&repo("extracted/starting.ron")).ok()
}

/// Набор `startid` в версии данных живой игры.
fn set_of(db: &StartingDb, startid: i64) -> StartSet {
    StartSet::from_spec(
        db.select(startid, DATA_VERSION)
            .unwrap_or_else(|| panic!("набора {startid} нет в startingsettings.cfg")),
    )
}

/// Мир партии: реальные классы, нация игрока 0 = `cid`.
fn world(cid: u8) -> Option<sim::World> {
    let (classes, buildings) = tables()?;
    let mut w = sim::World::new(7, Map::open(128, 128), classes).with_building_classes(buildings);
    w.set_nation(0, cid);
    Some(w)
}

fn count_units(w: &sim::World, owner: u8) -> usize {
    w.units
        .iter()
        .filter(|u| u.alive && u.owner == owner)
        .count()
}

fn count_buildings(w: &sim::World, owner: u8) -> usize {
    w.buildings
        .iter()
        .filter(|b| b.alive && b.owner == owner)
        .count()
}

// ---- Набор по умолчанию: 18 крестьян --------------------------------------

/// Сетка умолчания без джиттера: 6 столбцов × 3 строки, шаг 0.75 тайла,
/// смещение по X −2.25 и по Z ноль (dogenerate.inc:1255-1263).
#[test]
fn default_grid_is_six_columns_by_three_rows() {
    let p = V2::from_int(50, 50);
    let g = start::default_grid(p);
    assert_eq!(g.len(), 18);
    let step = start::unit_step();
    // Столбцы: x меняется каждые три юнита, строки: z внутри тройки.
    for (i, cell) in g.iter().enumerate() {
        let col = (i / 3) as i64;
        let row = (i % 3) as i64;
        assert_eq!(cell.x, p.x + Fx::from_num(col) * step - step * 3, "x #{i}");
        assert_eq!(cell.y, p.y + Fx::from_num(row) * step, "z #{i}");
    }
    // Габарит из спеки §7 п.1 (без джиттера): X ∈ [-2.25, +1.5], Z ∈ [0, 1.5].
    let min_x = g.iter().map(|c| c.x).min().expect("18 клеток");
    let max_x = g.iter().map(|c| c.x).max().expect("18 клеток");
    let min_z = g.iter().map(|c| c.y).min().expect("18 клеток");
    let max_z = g.iter().map(|c| c.y).max().expect("18 клеток");
    assert_eq!(min_x, p.x - Fx::from_num(9) / 4);
    assert_eq!(max_x, p.x + Fx::from_num(3) / 2);
    assert_eq!(min_z, p.y);
    assert_eq!(max_z, p.y + Fx::from_num(3) / 2);
}

/// Ровно 18 крестьян нации, ноль зданий, каждый — в пределах джиттера
/// `(0.5-RandomExt)*0.25` от своей клетки (спека §7 п.1).
#[test]
fn default_set_places_eighteen_peasants_within_jitter() {
    let Some(mut w) = world(0) else {
        eprintln!("ПРОПУСК: нет extracted/*.ron");
        return;
    };
    let point = V2::from_int(60, 60);
    start::deploy_default(&mut w, 0, point);

    assert_eq!(count_units(&w, 0), 18, "ровно 18 крестьян");
    assert_eq!(count_buildings(&w, 0), 0, "ратуши в наборе умолчания нет");

    let peasant = start::peasant_class(&w.classes, 0).expect("у Австрии есть крестьянин");
    assert_eq!(
        w.classes[peasant as usize].usage,
        start::USAGE_PEASANT,
        "выбран объект с usage = peasant"
    );

    let grid = start::default_grid(point);
    let eps = Fx::ONE / 8; // 0.125 = половина амплитуды джиттера
    for (i, u) in w.units.iter().filter(|u| u.alive).enumerate() {
        assert_eq!(u.class, peasant, "юнит #{i} — крестьянин нации");
        let cell = grid[i];
        assert!(
            (u.pos.x - cell.x).abs() <= eps && (u.pos.y - cell.y).abs() <= eps,
            "юнит #{i} в {:?} дальше джиттера от клетки {:?}",
            u.pos,
            cell
        );
    }
}

/// Расстановка детерминирована по сиду мира и различается при другом сиде
/// (джиттер — единственный источник различий).
#[test]
fn default_layout_depends_only_on_the_seed() {
    let Some((classes, buildings)) = tables() else {
        eprintln!("ПРОПУСК: нет extracted/*.ron");
        return;
    };
    let make = |seed: u64| {
        let mut w = sim::World::new(seed, Map::open(128, 128), classes.clone())
            .with_building_classes(buildings.clone());
        w.set_nation(0, 0);
        start::deploy_default(&mut w, 0, V2::from_int(60, 60));
        w.units
            .iter()
            .filter(|u| u.alive)
            .map(|u| u.pos)
            .collect::<Vec<_>>()
    };
    assert_eq!(make(11), make(11), "один сид — одна расстановка");
    assert_ne!(make(11), make(12), "другой сид — другой джиттер");
}

// ---- Отбор записи по версии данных ----------------------------------------

/// При `gDataVersion = 92` каждому набору 1..13 отвечает РОВНО ОДНА запись, а
/// у наборов 1..4 это версия `[60..1000]` (спека §3.6).
#[test]
fn version_window_selects_exactly_one_record() {
    let Some(db) = starting_db() else {
        eprintln!("ПРОПУСК: нет extracted/starting.ron");
        return;
    };
    for startid in 1..=13 {
        let n = db.matching(startid, DATA_VERSION).count();
        assert_eq!(n, 1, "набор {startid}: совпавших записей {n}, а не одна");
    }
    for startid in 1..=4 {
        let s = db.select(startid, DATA_VERSION).expect("запись есть");
        assert_eq!(
            (s.dataversionmin, s.dataversionmax),
            (60, 1000),
            "набор {startid} при версии 92 — новая запись"
        );
        // Старый реплей (gRecordGeneratorVersion 50) берёт запись [0..59].
        let old = db.select(startid, 50).expect("старая запись есть");
        assert_eq!((old.dataversionmin, old.dataversionmax), (0, 59));
    }
    // Шаблон startid = -1 в файле есть, но опция лобби 0..13 его не выбирает.
    assert!(db.settings.iter().any(|s| s.startid == -1));
}

/// Страна не встречается в двух группах одной записи: иначе оригинал высадил
/// бы ей обе маски (внешний цикл не прерывается, dogenerate.inc:385).
#[test]
fn groups_of_a_setting_do_not_overlap() {
    let Some(db) = starting_db() else {
        eprintln!("ПРОПУСК: нет extracted/starting.ron");
        return;
    };
    for s in &db.settings {
        for csid in data::nation::COUNTRY_SIDS {
            let n = s.groups_for(csid).count();
            assert!(
                n <= 1,
                "набор {}: страна {csid} попала в {n} групп",
                s.startid
            );
        }
    }
}

// ---- Ресурсы ---------------------------------------------------------------

/// Таблица `addresources` из cfg (спека §3.8) — числа сверяются с файлом
/// один в один. Начисление ОДИНАРНОЕ: удвоение оригинала исправлено решением
/// владельца (`coverage/improvements.ron`, `start-resources-single-grant`).
#[test]
fn set_resources_match_the_cfg_table() {
    let Some(db) = starting_db() else {
        eprintln!("ПРОПУСК: нет extracted/starting.ron");
        return;
    };
    // startid: [food, wood, stone, gold, iron, coal] — startingsettings.cfg
    // 190-197, 317-324, 506-513, 723-730, 1541-1548, 1702-1709, 1827-1834,
    // 1990-1997, 2179-2186, 2351-2358, 2527-2534, 2831-2838, 2974-2981.
    let table: [(i64, [i64; 6]); 13] = [
        (1, [1000, 0, 0, 0, 0, 0]),
        (2, [20000, 0, 0, 0, 0, 0]),
        (3, [20000, 0, 0, 0, 6000, 9000]),
        (4, [20000, 0, 0, 0, 6000, 9000]),
        (5, [5000, 5000, 5000, 5000, 5000, 5000]),
        (6, [20000, 0, 0, 0, 6000, 9000]),
        (7, [20000, 0, 0, 1000, 6000, 9000]),
        (8, [20000, 0, 0, 1000, 6000, 9000]),
        (9, [65000, 2000, 2000, 15000, 6000, 9000]),
        (10, [5000, 1000, 1000, 2500, 3000, 3000]),
        (11, [1000, 1000, 1000, 1000, 2500, 2500]),
        (12, [0, 0, 0, 0, 2500, 2500]),
        (13, [1000, 0, 0, 0, 0, 0]),
    ];
    for (startid, add) in table {
        let set = set_of(&db, startid);
        assert_eq!(set.add_resources, add, "addresources набора {startid}");
        // Австрия: национального блока `addresources` у неё нигде нет,
        // значит банк = база «Тысячи» плюс прибавка набора, ОДИН раз.
        let got = start::resources(2, Some(&set), 0);
        let want: Vec<i64> = add.iter().map(|v| v + 5000).collect();
        assert_eq!(got.to_vec(), want, "банк набора {startid} у Австрии");
    }
    // Умолчание (набора нет) — чистая база по опции.
    assert_eq!(start::resources(2, None, 0), [5000; 6]);
    assert_eq!(start::resources(0, None, 0), [1000; 6]);
    assert_eq!(start::resources(1, None, 0), [4000; 6]);
    assert_eq!(start::resources(3, None, 0), [1_000_000; 6]);
}

/// По-национальные блоки `addresources`, мёртвые в оригинале, у нас живые
/// (то самое отступление). В cfg их семь; проверяем самый заметный —
/// набор 2, группа Турции: `wood = 10000` (startingsettings.cfg:1802).
#[test]
fn per_country_add_resources_are_alive() {
    let Some(db) = starting_db() else {
        eprintln!("ПРОПУСК: нет extracted/starting.ron");
        return;
    };
    // Ищем набор и группу, у которой блок непустой.
    let mut found = 0;
    for s in &db.settings {
        for g in &s.countries {
            if g.add_resources == [0; 6] {
                continue;
            }
            found += 1;
            let cid = data::nation::cid_by_sid(&g.allowed[0]).expect("страна известна");
            let set = StartSet::from_spec(s);
            let got = start::resources(2, Some(&set), cid);
            for (k, have) in got.iter().enumerate() {
                assert_eq!(
                    *have,
                    5000 + s.add_resources[k] + g.add_resources[k],
                    "набор {} страна {}: ресурс {k}",
                    s.startid,
                    g.allowed[0]
                );
            }
        }
    }
    assert!(
        found >= 5,
        "в cfg есть по-национальные блоки (нашли {found})"
    );
}

// ---- Составы наборов -------------------------------------------------------

/// Состав каждого набора против таблицы спеки §3.9 (Австрия, если не
/// сказано иное). Наборы 7 и 8 («Пушки», «Пушки и гаубицы») закрыты пакетом
/// Я3: до него артиллерия не доезжала до `World::classes`, и эти два набора
/// высаживались без орудий (долг Ф4, f4-start-layout.md §6).
#[test]
fn set_composition_matches_the_spec_table() {
    let Some(db) = starting_db() else {
        eprintln!("ПРОПУСК: нет extracted/starting.ron");
        return;
    };
    // (startid, cid, юнитов, зданий)
    let table = [
        (1, 0, 106, 2), // 30 крестьян + 72 пехоты + 2 офицера + 2 барабанщика
        (1, 5, 78, 2),  // Украина: 30 крестьян + 48 мушкетёров
        (2, 0, 132, 2), // 36 крестьян + 96 рейтар
        (3, 0, 144, 2), // 30 + 108 мушкетёров + 3 + 3
        (4, 0, 132, 2), // «Множество крестьян»: 132 и два блокгауза
        (5, 0, 144, 4), // по 12 крестьян 12 наций, 2 misblg + 2 misblg2
        (6, 0, 36, 2),  // 36 крестьян + 2 башни
        // Набор 7 «Пушки» (cfg:1883): 36 крестьян + 11 пушек (role 30) + 2 башни.
        (7, 0, 47, 2),
        // Он же у Украины (cfg:1974): 24 крестьянина + 11 пушек и НИ ОДНОЙ
        // башни — легенды Q/W объявлены с role 13, а члена с этой ролью у
        // Украины нет вовсе (country.script:2867-2868). К артиллерии это
        // отношения не имеет: пушки у Украины есть (спека §5).
        (7, 5, 35, 0),
        // Набор 8 «Пушки и гаубицы» (cfg:2052): +11 гаубиц (role 31).
        (8, 0, 58, 2),
        // Украинский набор 8 (cfg:2161): 24 + 11 + 11 и два блокгауза `mis`
        // вместо башен.
        (8, 5, 46, 2),
        (9, 0, 12, 3),  // 12 крестьян + казарма XVIII + 1 + 1
        (9, 5, 16, 9),  // Украина: 16 крестьян + 5 казарм + 2 + 2
        (9, 10, 12, 4), // Турция: 12 крестьян + 4 казармы XVII
        (10, 0, 18, 5), // 18 крестьян + 2 казармы + кузница + 1 + 1
        (11, 0, 18, 6), // «Деревня»: ратуша, казарма, кузница, конюшня, 2 дома
        (12, 0, 18, 4), // 18 крестьян + 2 misblg + 2 misblg2
        (13, 0, 16, 0), // «Союз»: 8 крестьян Австрии + 8 Венгрии
    ];
    for (startid, cid, units, buildings) in table {
        let Some(mut w) = world(cid) else {
            eprintln!("ПРОПУСК: нет extracted/*.ron");
            return;
        };
        let set = set_of(&db, startid);
        start::deploy_set(&mut w, 0, V2::from_int(64, 64), &set);
        assert_eq!(
            (count_units(&w, 0), count_buildings(&w, 0)),
            (units, buildings),
            "набор {startid}, нация {cid}"
        );
    }
}

/// Наборы 7 и 8 высаживают ИМЕННО орудия, а не «что-то одиннадцать штук»:
/// легенда `role = 30` — первый член нации с ролью `gc_ai_unit_cannon`,
/// `role = 31` — с ролью гаубицы (`_country_GetMemberIDByAIRole`,
/// country.script:360-372). Долг Ф4 закрыт пакетом Я3.
#[test]
fn artillery_sets_deploy_real_guns() {
    let (Some(db), Some(mut w)) = (starting_db(), world(0)) else {
        eprintln!("ПРОПУСК: нет extracted/*.ron");
        return;
    };
    let count = |w: &sim::World, sid: &str| {
        let c = sim::classgen::class_index(&w.classes, sid);
        match c {
            Some(c) => w.units.iter().filter(|u| u.alive && u.class == c).count(),
            None => 0,
        }
    };
    start::deploy_set(&mut w, 0, V2::from_int(64, 64), &set_of(&db, 7));
    assert_eq!(count(&w, "cannon"), 11, "набор 7 — одиннадцать пушек");
    assert_eq!(count(&w, "howitzer"), 0, "гаубиц в наборе 7 нет");
    assert_eq!(count(&w, "peaaus"), 36);

    let Some(mut w) = world(0) else { return };
    start::deploy_set(&mut w, 0, V2::from_int(64, 64), &set_of(&db, 8));
    assert_eq!(count(&w, "cannon"), 11, "набор 8 — пушки");
    assert_eq!(count(&w, "howitzer"), 11, "набор 8 — гаубицы");
    assert_eq!(count(&w, "peaaus"), 36);
}

/// Набор 4 — тот, что на эталоне `game.hud`: 132 крестьянина и ДВА разных
/// блокгауза нации `mis`, ратуши нет (спека §3.9, cfg:773-779).
#[test]
fn peasant_slot_set_is_hundred_thirty_two_peasants_and_two_blockhouses() {
    let (Some(db), Some(mut w)) = (starting_db(), world(0)) else {
        eprintln!("ПРОПУСК: нет extracted/*.ron");
        return;
    };
    let set = set_of(&db, 4);
    start::deploy_set(&mut w, 0, V2::from_int(64, 64), &set);
    let peasant = start::peasant_class(&w.classes, 0).expect("крестьянин есть");
    assert_eq!(
        w.units
            .iter()
            .filter(|u| u.alive && u.class == peasant)
            .count(),
        132
    );
    let mut sids: Vec<&str> = w
        .buildings
        .iter()
        .filter(|b| b.alive)
        .map(|b| w.building_classes[b.class as usize].sid.as_str())
        .collect();
    sids.sort_unstable();
    assert_eq!(sids, vec!["misblg", "misblg2"]);
    assert!(
        !sids.iter().any(|s| s.ends_with("cen")),
        "ратуши в наборе нет"
    );
}

/// Геометрия маски (спека §3.7): `lx = startx - maskwidth*0.75/2`,
/// `x = lx + n*0.75` при `n` С ЕДИНИЦЫ и `z = ty + m*0.75` при `m` с нуля.
///
/// Считаем по набору 4 («Множество крестьян», cfg:774-779): маска 41×6,
/// крестьяне занимают столбцы 8..33 (0-based), то есть `n = 9..34`.
#[test]
fn mask_geometry_puts_the_picture_one_cell_to_the_right() {
    let (Some(db), Some(mut w)) = (starting_db(), world(0)) else {
        eprintln!("ПРОПУСК: нет extracted/*.ron");
        return;
    };
    let set = set_of(&db, 4);
    let g = set.groups_for(0).next().expect("группа Австрии есть");
    assert_eq!(g.mask.len(), 6, "строк маски");
    assert_eq!(g.mask[0].chars().count(), 41, "ширина маски");

    let point = V2::from_int(64, 64);
    start::deploy_set(&mut w, 0, point, &set);
    let step = start::unit_step();
    let lx = point.x - Fx::from_num(41) * step / 2;
    let ty = point.y - Fx::from_num(6) * step / 2;
    // Джиттер юнита: |смещение| <= dispradius/2 = 0.165625.
    let eps = Fx::from_num(53) / 320;

    let xs: Vec<Fx> = w
        .units
        .iter()
        .filter(|u| u.alive)
        .map(|u| u.pos.x)
        .collect();
    let zs: Vec<Fx> = w
        .units
        .iter()
        .filter(|u| u.alive)
        .map(|u| u.pos.y)
        .collect();
    let (min_x, max_x) = (
        *xs.iter().min().expect("есть юниты"),
        *xs.iter().max().expect("есть юниты"),
    );
    let (min_z, max_z) = (
        *zs.iter().min().expect("есть юниты"),
        *zs.iter().max().expect("есть юниты"),
    );
    assert!(
        (min_x - (lx + step * 9)).abs() <= eps,
        "левый столбец {min_x} против ожидаемого {}",
        lx + step * 9
    );
    assert!(
        (max_x - (lx + step * 34)).abs() <= eps,
        "правый столбец {max_x} против ожидаемого {}",
        lx + step * 34
    );
    assert!((min_z - ty).abs() <= eps, "верхняя строка {min_z}");
    assert!(
        (max_z - (ty + step * 5)).abs() <= eps,
        "нижняя строка {max_z}"
    );
}

/// Здание набора встаёт в центр полуклетки (`floor(x*2)/2 + 0.25`,
/// dogenerate.inc:94-95) и НЕ зависит от ГПСЧ: два прогона с разными сидами
/// дают одни и те же позиции зданий (спека §7 п.4).
#[test]
fn buildings_snap_to_half_cell_centers_and_ignore_the_rng() {
    let Some(db) = starting_db() else {
        eprintln!("ПРОПУСК: нет extracted/starting.ron");
        return;
    };
    let set = set_of(&db, 11); // «Деревня» — шесть зданий
    let places = |seed: u64| {
        let (classes, buildings) = tables().expect("таблицы есть");
        let mut w =
            sim::World::new(seed, Map::open(128, 128), classes).with_building_classes(buildings);
        w.set_nation(0, 0);
        start::deploy_set(&mut w, 0, V2::from_int(64, 64), &set);
        w.buildings
            .iter()
            .filter(|b| b.alive)
            .map(|b| b.pos())
            .collect::<Vec<_>>()
    };
    let a = places(1);
    assert_eq!(a.len(), 6);
    for p in &a {
        // Центр полуклетки: (2*p - 0.5) целое.
        let fx = p.x * 2 - Fx::ONE / 2;
        let fz = p.y * 2 - Fx::ONE / 2;
        assert_eq!(fx.frac(), Fx::ZERO, "x={} не центр полуклетки", p.x);
        assert_eq!(fz.frac(), Fx::ZERO, "z={} не центр полуклетки", p.y);
    }
    assert_eq!(a, places(999), "позиции зданий не зависят от сида");
}

// ---- Раздача точек ---------------------------------------------------------

/// Точка достаётся не больше чем одному игроку, а выбор зависит только от
/// сида и номера слота (пересев перед каждым выбором, dogenerate.inc:1213-1215).
#[test]
fn start_points_are_unique_per_player_and_seeded() {
    let mut w = sim::World::new(3, Map::open(64, 64), Vec::new());
    let slots = [0u8, 1, 2, 3];
    let a = start::assign_points(&mut w, 42, &slots, 4);
    let b = start::assign_points(&mut w, 42, &slots, 4);
    assert_eq!(a, b, "тот же сид — та же раздача");
    let mut used: Vec<usize> = a.iter().flatten().copied().collect();
    used.sort_unstable();
    used.dedup();
    assert_eq!(used.len(), 4, "все четыре точки разные");
    // Точек меньше, чем игроков: лишние остаются без точки.
    let c = start::assign_points(&mut w, 42, &slots, 2);
    assert_eq!(c.iter().filter(|p| p.is_some()).count(), 2);
    // Раздача НЕ зависит от истории ГПСЧ (перед каждым выбором пересев), но
    // зависит от сида: другой ключ матча — другая раскладка хотя бы у кого-то.
    for _ in 0..37 {
        w.rng.next_u64();
    }
    assert_eq!(start::assign_points(&mut w, 42, &slots, 4), a, "пересев");
    let other = start::assign_points(&mut w, 43, &slots, 4);
    assert_ne!(other, a, "другой сид — другая раздача");
}

/// Пересев перед выбором прокручивает ровно `i+9` бросков
/// (`SetRandomKey(randkey1); for j:=0 to i+8 do RandomExt`,
/// dogenerate.inc:1213-1215), а сам выбор — `GetRandom(остаток)`.
///
/// Тест ПРИБИВАЕТ схему независимой транскрипцией правила: побитового
/// совпадения с оригиналом всё равно нет (движковый `RandomExt` неизвестен,
/// спека §6 п.2), а вот порядок и число обращений обязаны держаться.
#[test]
fn reseed_skips_nine_plus_slot_draws_before_each_pick() {
    let mut w = sim::World::new(1, Map::open(64, 64), Vec::new());
    let slots = [0u8, 1, 2, 3];
    let got = start::assign_points(&mut w, 42, &slots, 4);

    let mut remained: Vec<usize> = (0..4).collect();
    let mut want: Vec<Option<usize>> = Vec::new();
    for i in 0..slots.len() {
        let mut rng = sim::rng::Rng::new(42);
        for _ in 0..i + 9 {
            rng.next_u64();
        }
        let r = Fx::from_bits((rng.next_u64() >> 32) as i64);
        let k = (r * Fx::from_num(remained.len() as i64))
            .floor()
            .to_num::<i64>() as usize;
        want.push(Some(remained.remove(k.min(remained.len() - 1))));
    }
    assert_eq!(got, want, "схема пересева разъехалась");
}

// ---- «Союзники: рядом» -----------------------------------------------------

/// Восемь точек двумя далёкими четвёрками: внутри четвёрки сторона 10,
/// диагональ ≈ 14.14, между четвёрками ≈ 99.
fn two_clusters() -> Vec<V2> {
    vec![
        V2::from_int(10, 10),
        V2::from_int(20, 10),
        V2::from_int(10, 20),
        V2::from_int(20, 20),
        V2::from_int(80, 80),
        V2::from_int(90, 80),
        V2::from_int(80, 90),
        V2::from_int(90, 90),
    ]
}

/// Точка достаётся не больше чем одному игроку и в ветке «рядом» тоже, а
/// союзники встают в ОДНУ четвёрку: команда забирает кластер соседних точек
/// (`GenerateTeamStartingPoints`, dogenerate.inc:999-1088) ДО того, как
/// одиночки разберут остаток.
#[test]
fn allies_nearby_put_the_team_into_one_cluster() {
    let pts = two_clusters();
    let slots = [0u8, 1, 2, 3];
    let teams = [1u8, 1, 2, 2];
    let mut split_as_is = 0;
    for seed in 0..64u64 {
        let got = start::assign_points_from_seed_with_teams(
            seed,
            &slots,
            &teams,
            &pts,
            start::SPAWN_ALLIES_NEARBY,
        );
        let used: Vec<usize> = got.iter().flatten().copied().collect();
        assert_eq!(used.len(), 4, "сид {seed}: кому-то не досталось точки");
        let mut uniq = used.clone();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(uniq.len(), 4, "сид {seed}: точка досталась двоим");
        for pair in [(0, 1), (2, 3)] {
            let (a, b) = (used[pair.0], used[pair.1]);
            assert_eq!(
                a < 4,
                b < 4,
                "сид {seed}: союзники в разных четвёрках ({a} и {b})"
            );
        }
        // Та же раскладка «как есть» союзников не бережёт — иначе тест выше
        // ничего бы не доказывал.
        let as_is = start::assign_points_from_seed_with_teams(
            seed,
            &slots,
            &teams,
            &pts,
            start::SPAWN_ALLIES_AS_IS,
        );
        let u: Vec<usize> = as_is.iter().flatten().copied().collect();
        if (u[0] < 4) != (u[1] < 4) {
            split_as_is += 1;
        }
    }
    assert!(
        split_as_is > 0,
        "«как есть» ни разу не разлучила союзников — проверять нечего"
    );
}

/// Как это видно в игре: настоящая карта на четверых — четыре угла
/// (`4pl_mask_*.tga`, точки по краям квадрата). Союзникам достаются СОСЕДНИЕ
/// углы (сторона 160 тайлов на карте 320), а не диагональ (226.3).
#[test]
fn allies_nearby_take_adjacent_corners_of_a_four_player_map() {
    let pts = vec![
        V2::from_int(80, 80),
        V2::from_int(240, 80),
        V2::from_int(80, 240),
        V2::from_int(240, 240),
    ];
    let side = Fx::from_num(160);
    let mut diagonal_as_is = 0;
    for seed in 0..64u64 {
        for teams in [[1u8, 1, 2, 2], [1, 2, 1, 2]] {
            let (a, b) = teams
                .iter()
                .enumerate()
                .filter(|(_, t)| **t == 1)
                .map(|(i, _)| i)
                .fold((0usize, 0usize), |acc, i| (acc.1, i));
            let got = start::assign_points_from_seed_with_teams(
                seed,
                &[0, 1, 2, 3],
                &teams,
                &pts,
                start::SPAWN_ALLIES_NEARBY,
            );
            let (pa, pb) = (got[a].unwrap(), got[b].unwrap());
            assert_eq!(
                (pts[pa] - pts[pb]).len(),
                side,
                "сид {seed}, команды {teams:?}: союзники по диагонали ({pa} и {pb})"
            );
            let as_is = start::assign_points_from_seed_with_teams(
                seed,
                &[0, 1, 2, 3],
                &teams,
                &pts,
                start::SPAWN_ALLIES_AS_IS,
            );
            let (qa, qb) = (as_is[a].unwrap(), as_is[b].unwrap());
            if (pts[qa] - pts[qb]).len() > side {
                diagonal_as_is += 1;
            }
        }
    }
    assert!(
        diagonal_as_is > 0,
        "«как есть» ни разу не поставила союзников по диагонали — сравнивать не с чем"
    );
}

/// Раскладка по сиду прибита числами: тот же сид — те же точки, и раздача
/// команд идёт ПЕРЕД раздачей одиночек.
#[test]
fn allies_nearby_layout_is_pinned_by_the_seed() {
    let pts = two_clusters();
    let got = start::assign_points_from_seed_with_teams(
        7,
        &[0, 1, 2, 3],
        &[1, 1, 2, 2],
        &pts,
        start::SPAWN_ALLIES_NEARBY,
    );
    // Сид 7: команда 1 берёт кластер (6, 4), команда 2 — оставшуюся пару
    // дальней четвёрки (7, 5). Ближняя четвёрка 0..3 не занята вовсе:
    // одиночек в этой партии нет.
    assert_eq!(got, vec![Some(6), Some(4), Some(7), Some(5)]);
    // Каждая пара — соседи по стороне квадрата (10), а не по диагонали.
    assert_eq!((pts[6] - pts[4]).len(), Fx::from_num(10));
    assert_eq!((pts[7] - pts[5]).len(), Fx::from_num(10));
}

/// Команда из ОДНОГО игрока — не команда: он уезжает к одиночкам и получает
/// точку в общем порядке (dogenerate.inc:1147-1154). Одиночка при этом
/// дописывается в ХВОСТ списка, а номер в этом списке задаёт прокрутку `i+9`.
#[test]
fn single_member_team_is_served_as_a_single() {
    let pts = two_clusters();
    // Слот 0 — «сам за себя», слоты 1 и 2 — команда 1, слот 3 — команда 4 в
    // одиночестве. Значит одиночек двое: сперва слот 0, потом слот 3.
    let got = start::assign_points_from_seed_with_teams(
        11,
        &[0, 1, 2, 3],
        &[0, 1, 1, 4],
        &pts,
        start::SPAWN_ALLIES_NEARBY,
    );
    let used: Vec<usize> = got.iter().flatten().copied().collect();
    assert_eq!(used.len(), 4);
    // Пара команды 1 — соседи.
    let d = (pts[used[1]] - pts[used[2]]).len();
    assert!(d <= Fx::from_num(15), "команда 1 разъехалась: {d}");
    // Одиночки разбирают ОСТАТОК: их точки не совпадают с точками команды.
    assert!(used[0] != used[1] && used[0] != used[2]);
    assert!(used[3] != used[1] && used[3] != used[2]);
}

/// Ветка «как есть» не сдвинулась ни на бросок: та же раздача, что у
/// [`sim::start::assign_points`], которой пользовались до кластеров.
#[test]
fn as_is_branch_is_bit_for_bit_the_old_one() {
    let mut w = sim::World::new(3, Map::open(64, 64), Vec::new());
    let slots = [0u8, 1, 2, 3];
    for seed in 0..32u64 {
        let old = start::assign_points(&mut w, seed, &slots, 4);
        let new = start::assign_points_from_seed_with_teams(
            seed,
            &slots,
            // Команды есть, но опция «как есть» их не читает вовсе.
            &[1, 1, 2, 2],
            &two_clusters()[..4],
            start::SPAWN_ALLIES_AS_IS,
        );
        assert_eq!(old, new, "сид {seed}: ветка «как есть» разъехалась");
    }
}

/// На РЕАЛЬНОМ кэше масок (`asset-cache/startpoints.ron`) выбор идёт только
/// из каталога DLC5: оригинал берёт ровно одну секцию `generator.cfg`
/// (`TerrainTypes` при версии < 91, иначе `TerrainTypesDLC5`,
/// dogenerate.inc:1547-1558), слияния каталогов нет.
#[test]
fn real_mask_cache_picks_only_the_dlc5_root() {
    let Ok(db) = sim::starting::StartPointsDb::load(&repo("asset-cache/startpoints.ron")) else {
        eprintln!("ПРОПУСК: нет asset-cache/startpoints.ron (нужна Steam-копия)");
        return;
    };
    let mut seen = 0;
    for terrain in ["nowater2", "mediterranean", "lakes", "land"] {
        for index in 0..64 {
            let Some(m) = db.pick(terrain, 4, index) else {
                continue;
            };
            seen += 1;
            assert_eq!(
                m.root,
                sim::starting::MASK_ROOT_DLC5,
                "{terrain}#{index}: маска {} из чужого каталога",
                m.file
            );
            assert_eq!(m.terrain, terrain);
            assert!(!m.points.is_empty(), "{}: точек нет", m.file);
        }
    }
    assert!(seen > 0, "в кэше не нашлось ни одной маски на 4 игроков");
    // Старая запись обязана брать базовый каталог — и там маски тоже есть.
    let old = db
        .pick_in(sim::starting::mask_root(90), "mediterranean", 4, 0)
        .expect("базовый каталог в кэше есть");
    assert_eq!(old.root, sim::starting::MASK_ROOT_LEGACY);
}

/// Пиксель маски переводится в мир масштабом карты (generatemap.inc:500-501).
#[test]
fn mask_pixels_scale_into_the_map() {
    let map = Map::open(256, 256);
    assert_eq!(
        start::point_to_world(64, 128, (320, 320), &map),
        V2::new(Fx::from_num(64) * 256 / 320, Fx::from_num(128) * 256 / 320)
    );
}

// ---- Партия целиком --------------------------------------------------------

/// Партия из реплея: расстановка едет настройкой матча и переигрывается
/// один в один (иначе переигровка началась бы с пустой карты).
#[test]
fn match_replay_round_trip_keeps_the_layout() {
    let Some((classes, buildings)) = tables() else {
        eprintln!("ПРОПУСК: нет extracted/*.ron");
        return;
    };
    let setup = sim::scenario::MatchSetup {
        seed: 77,
        ticks: 5,
        map_size: 96,
        ..sim::scenario::MatchSetup::default()
    };
    let points = vec![V2::from_int(24, 24), V2::from_int(72, 72)];
    let replay = sim::scenario::match_replay(&setup, classes, buildings, Vec::new(), None, points);
    let w = replay.world();
    assert_eq!(count_units(&w, 0), 18);
    assert_eq!(count_units(&w, 1), 18);
    assert_eq!(w.resources(0), [5000; 6], "опция «Тысячи»");

    let bytes = replay.encode().expect("кодек реплея");
    let back = sim::Replay::decode(&bytes).expect("декод реплея");
    assert_eq!(back.start, replay.start);
    let w2 = back.world();
    assert_eq!(
        sim::snapshot::state_hash(&w),
        sim::snapshot::state_hash(&w2),
        "мир партии восстанавливается из реплея бит в бит"
    );
}

/// Развилку «умолчание или набор» решает ОПЦИЯ лобби
/// (`if (startingunits > default)`, dogenerate.inc:1918-1921), а не наличие
/// записи: при ненулевой опции без набора не высаживается ничего.
#[test]
fn the_lobby_option_decides_which_branch_runs() {
    let Some((classes, buildings)) = tables() else {
        eprintln!("ПРОПУСК: нет extracted/*.ron");
        return;
    };
    let deploy = |setting: u8, set: Option<StartSet>| {
        let mut w = sim::World::new(5, Map::open(96, 96), classes.clone())
            .with_building_classes(buildings.clone());
        w.set_nation(0, 0);
        start::deploy(
            &mut w,
            5,
            &MatchStart {
                points: vec![V2::from_int(48, 48)],
                slots: vec![0],
                bots: Vec::new(),
                colors: Vec::new(),
                // Раздача точек: команд нет, «Союзники: как есть».
                teams: Vec::new(),
                spawn_allies: sim::start::SPAWN_ALLIES_AS_IS,
                setting,
                set,
                century18: sim::start::Century18::Default,
                sandbox: false,
            },
        );
        count_units(&w, 0)
    };
    assert_eq!(deploy(0, None), 18, "опция 0 — набор по умолчанию");
    // Опция ненулевая, а записи нет: оригинал не нашёл бы её в цикле и не
    // высадил бы ничего — и уж точно не подставил бы 18 крестьян.
    assert_eq!(deploy(4, None), 0, "опция 4 без набора — пусто");
}

/// Опция лобби «18 век» выдаёт `<csid>cen.1` даром (player.script:2620-2639);
/// у наций без этого апгрейда (ukr/tur/alg/sco, country.script:3435) её нет.
#[test]
fn century18_option_grants_the_upgrade() {
    let mut w = sim::World::new(1, Map::open(64, 64), Vec::new());
    w.set_nation(0, 0); // aus
    w.set_nation(1, 5); // ukr
    let start = MatchStart {
        points: Vec::new(),
        slots: vec![0, 1],
        bots: Vec::new(),
        colors: Vec::new(),
        // Раздача точек: команд нет, «Союзники: как есть».
        teams: Vec::new(),
        spawn_allies: sim::start::SPAWN_ALLIES_AS_IS,
        setting: 0,
        set: None,
        century18: sim::start::Century18::With,
        sandbox: false,
    };
    start::deploy(&mut w, 1, &start);
    assert!(w.has_upgrade(0, "auscen.1"), "Австрия получила 18 век");
    assert!(
        !w.has_upgrade(1, "ukrcen.1"),
        "у Украины такого апгрейда нет"
    );
}

/// `game.match-mode`: старт партии объявляется ЯВНО. Реальный матч
/// (`sandbox = false`) переводит мир в [`sim::MatchStage::Running`] — рамка
/// матча работает; ПЕСОЧНИЦА (`sandbox = true`) применяет те же опции лобби,
/// но оставляет мир в [`sim::MatchStage::Sandbox`] — рамки матча нет, тик
/// живости не сносит расставленное. Это и есть починка «песочница объявляла
/// партию» (журнал 2026-08-09, §9.2), перенесённая из хоста в ядро.
#[test]
fn match_is_declared_explicitly_sandbox_stays_sandbox() {
    let base = |sandbox: bool| MatchStart {
        points: Vec::new(),
        slots: vec![0, 1],
        bots: Vec::new(),
        colors: Vec::new(),
        // Раздача точек: команд нет, «Союзники: как есть».
        teams: Vec::new(),
        spawn_allies: sim::start::SPAWN_ALLIES_AS_IS,
        setting: 0,
        set: None,
        century18: sim::start::Century18::With,
        sandbox,
    };
    // Реальный матч: партия объявлена.
    let mut m = sim::World::new(1, Map::open(64, 64), Vec::new());
    m.set_nation(0, 0);
    start::deploy(&mut m, 1, &base(false));
    assert_eq!(m.stage(), sim::MatchStage::Running, "матч объявлен");
    assert!(m.has_upgrade(0, "auscen.1"), "опция лобби применена");

    // Песочница: та же опция применена, но партия НЕ объявлена.
    let mut s = sim::World::new(1, Map::open(64, 64), Vec::new());
    s.set_nation(0, 0);
    start::deploy(&mut s, 1, &base(true));
    assert_eq!(
        s.stage(),
        sim::MatchStage::Sandbox,
        "песочница партию не объявляет"
    );
    assert!(
        s.has_upgrade(0, "auscen.1"),
        "опция «18 век» в песочнице всё равно применяется"
    );
}
