//! Кирпич N-P9: башня ищет цель ЧЕРЕЗ СКАН-СЕТКУ, а фаза смертей идёт по
//! списку раненых. Обе правки обязаны быть НЕВИДИМЫ — здесь пиннится именно
//! это.
//!
//! Приём оригинала: башня ходит через `gScanGrid` тем же
//! `_unit_SearchEnemyScanCellsLongRange`, что и юнит — окно ячеек
//! (`_misc_CalcScanCellsMinMax`, `lib/misc.script:2446-2466`) и маска
//! владельцев ячейки (`_misc_ScanGridCellDataCheckNeeded`, `:6606-6625`) до
//! раскрытия содержимого; спека — `docs/spec/perception.md` §5.1-5.2.
//! Периода у башни при этом НЕТ: `_unit_DoSearchVictim` зовётся каждый тик
//! стейт-машины здания (`units/building.inc/nothing.inc:426-435`), а сам тик
//! у зданий 33 мс (`gc_statemachine_interval_buildings`,
//! `dmscript.global:1460`) — чаще нашего.

use sim::building::BuildingClass;
use sim::scenario::{m1_classes, m1_tower_class, CLASS_PIKEMAN};
use sim::snapshot::{load, save};
use sim::{BuildingId, Command, Fx, Map, Target, World, V2};

/// Башня игрока 0 в центре карты и никого больше.
fn tower_world() -> World {
    let classes = m1_classes();
    let mut bcs: Vec<BuildingClass> = vec![m1_tower_class()];
    // Цена выстрела башне не нужна: до выстрела дело не доходит, но пусть
    // казна будет не пустой — иначе гейт ресурсов путал бы картину.
    bcs[0].price = [0; sim::class::NUM_RESOURCES];
    let mut w = World::new(9, Map::open(128, 128), classes).with_building_classes(bcs);
    w.set_teams(&[0, 1]);
    for p in 0..2u8 {
        w.set_resources(p, [1_000_000; sim::class::NUM_RESOURCES]);
    }
    w.place_building_forced(0, 0, Map::tile_center(64, 64))
        .expect("башня встала");
    w
}

fn tower_target(w: &World) -> Option<Target> {
    w.buildings[0].chase
}

/// Граница КРУГА поиска: `searchradius` башни — 1400 px = 26.25 тайла
/// (`unit.script:2234`, `objprop.searchradius := _misc_PixelsToTiles(1400)`).
/// Цель по диагонали в 25.46 тайла обязана найтись, в 26.87 — нет. Про окно
/// ячеек эта пара ничего не доказывает: обе цели лежат далеко от его границы
/// (обе в ячейке 20 при окне 9..23) — за окно отвечает тест ниже.
#[test]
fn diagonal_target_on_the_edge_of_the_search_circle_is_still_found() {
    let mut w = tower_world();
    let inside = Map::tile_center(64 + 18, 64 + 18); // 25.46 тайла
    w.spawn(1, CLASS_PIKEMAN, inside);
    w.step(&[]);
    assert!(
        tower_target(&w).is_some(),
        "цель в 25.46 тайла внутри круга поиска 26.25"
    );

    let mut w = tower_world();
    w.spawn(1, CLASS_PIKEMAN, Map::tile_center(64 + 19, 64 + 19)); // 26.87
    w.step(&[]);
    assert_eq!(
        tower_target(&w),
        None,
        "цель в 26.87 тайла за кругом поиска 26.25"
    );
}

/// Тугой случай для ОКНА ЯЧЕЕК — по ОСИ, а не по диагонали. Башня стоит в
/// тайле 64, а тайл 64 — это начало ячейки 16 (сторона ячейки 4 тайла);
/// радиус окна — `r1 = 26.25/4 + 1 = 7` ячеек (`ScanGrid::ring_radius`,
/// `_misc_CalcScanCellsMinMax`, `lib/misc.script:2446-2466`), то есть окно —
/// ячейки 9..23. Цель в тайле 39 попадает РОВНО в крайнюю ячейку окна 9
/// (ячейка 9 — тайлы 36..39), оставаясь внутри круга поиска: сузься окно на
/// одну ячейку — цель пропала бы. Дальше по оси не отойти: якорь башни лежит
/// в 64.75/64.75, и уже тайл 38 даёт 26.2512 тайла — за кругом 26.25.
#[test]
fn an_axis_target_in_the_edge_cell_of_the_window_is_found() {
    let mut w = tower_world();
    let victim = w.spawn(1, CLASS_PIKEMAN, Map::tile_center(64 - 25, 64)); // 25.25 тайла
    assert_eq!(
        (Map::tile_of(w.units[victim.index as usize].pos).0).div_euclid(4),
        9,
        "цель обязана лежать в крайней ячейке окна"
    );
    w.step(&[]);
    assert_eq!(
        tower_target(&w),
        Some(Target::Unit(victim)),
        "цель в 25.25 тайла внутри круга поиска 26.25 и в крайней ячейке окна"
    );
}

/// Ничья по расстоянию уходит МЕНЬШЕМУ индексу — от порядка обхода ячеек
/// ответ не зависит. Две одинаковые цели ставятся симметрично, в РАЗНЫЕ
/// ячейки решётки (4 тайла), чтобы порядок обхода окна был проверен.
#[test]
fn a_tie_in_distance_goes_to_the_smaller_index() {
    let mut w = tower_world();
    // Симметрично относительно ФАКТИЧЕСКОГО центра башни: якорь футпринта не
    // обязан совпадать с центром тайла, а ничья нужна побитовая.
    let c = w.buildings[0].pos();
    let d = Fx::from_num(12);
    let a = w.spawn(1, CLASS_PIKEMAN, V2::new(c.x - d, c.y + Fx::from_num(9)));
    let b = w.spawn(1, CLASS_PIKEMAN, V2::new(c.x + d, c.y + Fx::from_num(9)));
    assert!(a.index < b.index);
    assert_eq!(
        (w.units[a.index as usize].pos - c).len_sq(),
        (w.units[b.index as usize].pos - c).len_sq(),
        "цели обязаны стоять на равном расстоянии"
    );
    w.step(&[]);
    assert_eq!(tower_target(&w), Some(Target::Unit(a)));
}

/// Мёртвая зона `detectradiusmin` = 550 px = 10.3125 тайла
/// (`unit.script:2227`): подошедший вплотную целью не становится, а стоящий
/// дальше — становится, даже если он дальше от башни.
#[test]
fn a_unit_inside_the_dead_zone_is_not_a_target() {
    let mut w = tower_world();
    w.spawn(1, CLASS_PIKEMAN, Map::tile_center(64 + 5, 64));
    let far = w.spawn(1, CLASS_PIKEMAN, Map::tile_center(64 + 15, 64));
    w.step(&[]);
    assert_eq!(tower_target(&w), Some(Target::Unit(far)));
}

/// Фаза смертей идёт по списку раненых, а список пуст у свежесобранного мира
/// и у мира из снапшота. Ответ обязан быть тот же: объект с `hp <= 0` умирает
/// ближайшим заходом фазы смертей.
#[test]
fn a_unit_killed_through_set_hp_dies_in_the_same_tick_after_a_snapshot() {
    let mut w = tower_world();
    let victim = w.spawn(1, CLASS_PIKEMAN, Map::tile_center(20, 20));
    w.step(&[]);
    let snapshot = save(&w).expect("снапшот");
    w.set_hp(Target::Unit(victim), 0);
    w.step(&[]);
    assert!(
        w.unit(victim).is_none(),
        "убитый напрямую умер в тот же тик"
    );

    // Тот же мир из снапшота: `Scratch` не сериализуется, список раненых
    // пуст — фаза смертей обязана честно посчитать полным проходом.
    let mut restored = load(&snapshot).expect("загрузка");
    restored.units[victim.index as usize].hp = 0;
    restored.step(&[]);
    assert!(
        restored.unit(victim).is_none(),
        "мир из снапшота убивает по полному проходу"
    );
}

/// Догорающее здание (`bslowdeath`) доводит себя до нуля само, мимо всякого
/// урона — и всё равно умирает: пометка стои́т и на этом пути.
#[test]
fn a_building_burning_down_to_zero_still_dies() {
    let mut w = tower_world();
    // `gc_BuildingSlowDeathHP = 1999` (dmscript.global:129) — порог догорания.
    let tower = sim::building::BuildingId {
        index: 0,
        generation: w.buildings[0].generation,
    };
    w.set_hp(Target::Building(tower), 30);
    for _ in 0..10 {
        w.step(&[]);
        if !w.buildings[0].alive {
            return;
        }
    }
    panic!("догорающая башня обязана была умереть");
}

/// Кирпич N-K112: `bsearchenemy` ЗДАНИЯ. Кнопка «Не атаковать» башни
/// (`unit|disableattack`, `showunitcontrol.inc:1726`) шлёт
/// `_unit_ListSetSearchEnemy(…, False)` (`unit.script:10545`), и самопоиск
/// башни закрыт гейтом `if (searchradius > 0) and (arg_obj.bsearchenemy)`
/// (`units/building.inc/nothing.inc:426`). Три половины: с флагом цель
/// берётся, без флага — нет, «Атаковать» возвращает поиск. Рождается башня
/// ищущей (`obj.bsearchenemy := True`, unit.script:2693).
#[test]
fn disable_attack_closes_the_tower_search_and_enable_reopens_it() {
    let mut w = tower_world();
    let tower = BuildingId {
        index: 0,
        generation: w.buildings[0].generation,
    };
    assert!(
        w.buildings[0].search_enemy,
        "рождается ищущей (unit.script:2693)"
    );
    w.step(&[Command::SearchEnemyBuildings {
        buildings: vec![tower],
        on: false,
    }]);
    assert!(!w.buildings[0].search_enemy);
    // Та же точка, что у теста круга поиска: 25.46 тайла, внутри 26.25.
    let inside = Map::tile_center(64 + 18, 64 + 18);
    w.spawn(1, CLASS_PIKEMAN, inside);
    for _ in 0..10 {
        w.step(&[]);
    }
    assert_eq!(tower_target(&w), None, "«Не атаковать» — самопоиск закрыт");
    w.step(&[Command::SearchEnemyBuildings {
        buildings: vec![tower],
        on: true,
    }]);
    assert!(w.buildings[0].search_enemy);
    for _ in 0..40 {
        w.step(&[]);
        if tower_target(&w).is_some() {
            break;
        }
    }
    assert!(
        tower_target(&w).is_some(),
        "«Атаковать» — поиск снова открыт"
    );
}

/// Оба приказа проходят через _unit_BuildingTryAttack
/// (building.inc/doprogressorders.inc:384–402). Выключаем ровно в тик,
/// когда пауза истекает и активный приказ мог бы дать выстрел.
#[test]
fn disable_attack_cancels_active_target_and_point_before_firing() {
    for by_point in [false, true] {
        let mut w = tower_world();
        let tower = BuildingId {
            index: 0,
            generation: w.buildings[0].generation,
        };
        w.buildings[0].cooldown = 2;
        let point = Map::tile_center(64 + 18, 64 + 18);
        if by_point {
            w.building_classes[0].bartprepare = true; // eurtow, unit.script:2240
            w.step(&[Command::AttackPointBuildings {
                buildings: vec![tower],
                point,
            }]);
            assert_eq!(w.buildings[0].attack_point, Some(point));
        } else {
            let enemy = w.spawn(1, CLASS_PIKEMAN, point);
            w.step(&[]);
            assert_eq!(tower_target(&w), Some(Target::Unit(enemy)));
        }
        assert_eq!(w.buildings[0].cooldown, 1);
        w.step(&[Command::SearchEnemyBuildings {
            buildings: vec![tower],
            on: false,
        }]);
        assert_eq!(tower_target(&w), None);
        assert_eq!(w.buildings[0].attack_point, None);
        assert!(w.projectiles.is_empty());
        assert_eq!(w.buildings[0].cooldown, 0);
    }
}
