//! Найм юнитов в зданиях (`docs/spec/unit-production.md`).
//!
//! Планка сверки — **data**: числа берутся из оригинала со ссылкой
//! `файл:строка` (пути от `data\` Steam-копии), допуск ноль.

use sim::building::{BuildingClass, BuildingId, Footprint};
use sim::class::{UnitClass, NUM_KINDS, USAGE_PEASANT};
use sim::economy::{RES_FOOD, RES_GOLD, RES_IRON, RES_WOOD};
use sim::production::{self, ProduceEntry, COST_PERCENT_BASE, INFINITE, MAX_ORDERS};
use sim::scenario::{m1_classes, CLASS_DRUMMER, CLASS_MUSKETEER, CLASS_OFFICER, CLASS_PIKEMAN};
use sim::{Command, Fx, Map, World, NUM_RESOURCES, V2};

/// Точка выхода австрийской казармы: ПОСЛЕДНЯЯ запись `ExitPoints`
/// (`data/game/var/objcustom.cfg:10-14` — x = 1.98, z = 2.26; первая точка
/// (-0.04, 0.24) не используется, `doprogressorders.inc:256-258`).
fn ausbar_exit() -> V2 {
    V2::new(
        Fx::from_num(198) / Fx::from_num(100),
        Fx::from_num(226) / Fx::from_num(100),
    )
}

/// ПРЕДПОСЛЕДНЯЯ точка `ExitPoints` той же казармы (objcustom.cfg:5-10):
/// (-0.04, 0.24). Именно от неё к последней считается угол выхода
/// (`unit.script:4450-4451`).
fn ausbar_exit_prev() -> V2 {
    V2::new(
        -Fx::from_num(4) / Fx::from_num(100),
        Fx::from_num(24) / Fx::from_num(100),
    )
}

/// Казарма: нанимает пикинёра, мушкетёра, офицера и барабанщика — как
/// `<csid>bar` в таблице нации (country.script:3027-3054).
fn barracks() -> BuildingClass {
    let mut c = BuildingClass::simple("ausbar", 2000, Footprint::rect(4, 4));
    // 150 жилых мест (`objprop.farm`, unit.script:2473): без них найм не
    // стартует вовсе — гейт населения `bFarmOk` (doprogressorders.inc:142)
    // строгий, а базового потолка у игрока нет (player.script:114).
    // Лимит населения проверяется отдельно, tests/population_limit.rs.
    c.farm = 150;
    c.produces = vec![
        ProduceEntry::new(CLASS_PIKEMAN, 0, 0),
        ProduceEntry::new(CLASS_MUSKETEER, 2, 0),
        ProduceEntry::new(CLASS_OFFICER, 5, 0),
        ProduceEntry::new(CLASS_DRUMMER, 4, 0),
    ];
    c.exit_point = ausbar_exit();
    c.exit_point_prev = Some(ausbar_exit_prev());
    // Весь коридор выхода (`objcustom.cfg:5-14`) — по нему новорождённый
    // выбирается наружу (`sim::birth`, tests/birth.rs).
    c.exit_points = vec![ausbar_exit_prev(), ausbar_exit()];
    c
}

/// Здание без таблицы найма (склад): производить не умеет ничего.
fn store() -> BuildingClass {
    BuildingClass::simple("eursto", 10_000, Footprint::rect(4, 4))
}

fn rich(w: &mut World) {
    w.set_resources(0, [10_000; NUM_RESOURCES]);
}

/// Мир с одной казармой игрока 0.
fn world() -> (World, BuildingId) {
    let mut w = World::new(1, Map::open(64, 64), m1_classes())
        .with_building_classes(vec![barracks(), store()]);
    rich(&mut w);
    let b = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    (w, b)
}

fn produce(b: BuildingId, class: u16, amount: i32) -> Command {
    Command::Produce {
        buildings: vec![b],
        class,
        amount,
    }
}

fn cancel(b: BuildingId, class: u16, amount: i32) -> Command {
    Command::CancelProduce {
        buildings: vec![b],
        class,
        amount,
    }
}

fn orders(w: &World, b: BuildingId) -> Vec<(u16, i32, u32)> {
    w.building(b)
        .unwrap()
        .orders
        .iter()
        .map(|o| (o.class, o.amount, o.progress))
        .collect()
}

// ---- §13.1 цена и время -----------------------------------------------

/// Время найма пикинёра: `buildtime` = 144 кадра (unit.script:636),
/// кадр = 1/32 с (`gc_frames_to_time`, dmscript.global:174) ⇒ 4.5 с ⇒ 90
/// тиков при 20 тиках/с. Множитель `gc_buildtime_modifier = 10` — только у
/// ЗДАНИЙ (`_misc_BuildtimeToTime`, misc.script:478-482).
#[test]
fn hire_time_and_price_of_m1_classes() {
    let c = m1_classes();
    assert_eq!(c[CLASS_PIKEMAN as usize].build_ticks, 90);
    assert_eq!(c[CLASS_PIKEMAN as usize].price, [25, 0, 0, 3, 20, 0]);
    // мушкетёр: 192 кадра = 6 с = 120 тиков (unit.script:782)
    assert_eq!(c[CLASS_MUSKETEER as usize].build_ticks, 120);
    assert_eq!(c[CLASS_MUSKETEER as usize].price, [45, 0, 0, 6, 5, 0]);
    // все m1-классы — не наёмники, цена постоянна
    assert!(c.iter().all(|u| u.cost_percent == COST_PERCENT_BASE));
    assert!(c.iter().all(|u| !u.mercenary));
}

/// Строки таблицы §10 спеки против реального `extracted/units.ron`.
/// Кадры → тики: `кадры × 20/32`. С задачи `tools.spec-extractor` сюда
/// доезжают и nation-ветки, и `if (bmercenary)`.
#[test]
fn real_units_ron_hire_times() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
    let Ok(db) = sim::classgen::SpecDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    let classes = sim::classgen::build(&db);
    let by = |sid: &str| {
        let i = sim::classgen::class_index(&classes, sid).expect(sid);
        classes[i as usize].clone()
    };
    // pikeman: 25/0/0/3/20/0, 144 кадра (unit.script:633,636)
    let p = by("pikeman");
    assert_eq!((p.price, p.build_ticks), ([25, 0, 0, 3, 20, 0], 90));
    // musketeer: 45/0/0/6/5/0, 192 кадра (unit.script:780,782)
    let m = by("musketeer");
    assert_eq!((m.price, m.build_ticks), ([45, 0, 0, 6, 5, 0], 120));
    // musketeer18: 50/0/0/40/40/0, 144 кадра (unit.script:952,954)
    let m18 = by("musketeer18");
    assert_eq!((m18.price, m18.build_ticks), ([50, 0, 0, 40, 40, 0], 90));
    // крестьянин: 100 еды, 400 кадров = 12.5 с = 250 тиков
    // (unit.script:1194,1196)
    let pea = by("peaaus");
    assert_eq!((pea.price, pea.build_ticks), ([100, 0, 0, 0, 0, 0], 250));
    // Ни одного класса с нулевым временем найма: иначе юнит рождался бы за
    // один тик.
    assert!(classes.iter().all(|c| c.build_ticks > 0), "buildtime = 0");

    // Наёмники приходят из ДАННЫХ: `if (bmercenary)` — список sid зашит в
    // unit.script:613-614, ветки :721,:756,:1041,:1300,:1377,:1645. Девятый —
    // ЛИНКОР (`objprop.bmercenary := True`, unit.script:2009): он не из
    // дипцентра, но флаг у него стои́т, и с кирпича N-K81 водные классы
    // фильтр `classgen` проходят.
    let mercs: Vec<&str> = classes
        .iter()
        .filter(|c| c.mercenary)
        .map(|c| c.sid.as_str())
        .collect();
    assert_eq!(
        mercs,
        [
            "archerdip",
            "archerturdip",
            "battleship",
            "cossacksichdip",
            "dragoon18dip",
            "grenadierdip",
            "lightcavalrydip",
            "lightinfantrydip",
            "roundshierdip",
        ]
    );
    // costpercent 100.5 (unit.script:1051) -> 10050 сотых процента; у
    // обычного лучника удорожания нет.
    let a = by("archerdip");
    assert_eq!(
        (a.cost_percent, a.price, a.build_ticks),
        (10_050, [0, 0, 0, 15, 0, 0], 25)
    );
    assert_eq!(by("archer").cost_percent, COST_PERCENT_BASE);
}

/// Механика удорожания наёмника (`_unit_GetCostByID`, unit.script:5656-5688)
/// на РЕАЛЬНОМ классе, а не на синтетическом: до этой задачи `costpercent` в
/// `extracted/units.ron` не доезжал и код был мёртв на живых данных.
#[test]
fn real_mercenary_price_grows_by_cost_percent() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
    let Ok(db) = sim::classgen::SpecDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    let classes = sim::classgen::build(&db);
    let ci = sim::classgen::class_index(&classes, "archerdip").expect("archerdip");
    let w = World::new(1, Map::open(32, 32), classes);
    // 15 золота × 1.005^n, floor (unit.script:5679-5688); множитель наёмника
    // упирается в 2 (`costmodifier>2`, unit.script:5674) — 200 штук дают 30,
    // а не 15×1.005^200 ≈ 40.
    for (count, gold) in [(0, 15), (1, 15), (20, 16), (100, 24), (200, 30)] {
        let cost = production::unit_cost_for_count(&w, 0, ci, count);
        assert_eq!(cost[RES_GOLD as usize], gold, "count={count}");
    }
}

/// Таблица найма реальных зданий: раскладка справочника наций
/// (`fixedproduce`, country.script:2911-3116) по классам ядра. Требует
/// `extracted/*.ron` (генерируются spec-extractor'ом из Steam-копии).
fn real_production_classes() -> Option<(Vec<UnitClass>, Vec<BuildingClass>)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted");
    let (Ok(units), Ok(bdb)) = (
        sim::classgen::SpecDb::load(&dir.join("units.ron")),
        sim::classgen::BuildingDb::load(&dir.join("buildings.ron")),
    ) else {
        eprintln!("skip: extracted/*.ron не сгенерированы");
        return None;
    };
    let mut classes = sim::classgen::build(&units);
    let mut buildings = sim::classgen::build_buildings(&bdb);
    sim::classgen::attach_production(&mut buildings, &mut classes);
    Some((classes, buildings))
}

#[test]
fn real_classes_get_production_table_from_nations() {
    let Some((classes, buildings)) = real_production_classes() else {
        return;
    };
    let bld = |sid: &str| {
        let i = sim::classgen::building_index(&buildings, sid).expect(sid);
        buildings[i as usize].clone()
    };
    let cls = |sid: &str| sim::classgen::class_index(&classes, sid).expect(sid);
    let cell = |b: &BuildingClass, sid: &str| {
        let c = cls(sid);
        b.produces.iter().find(|e| e.class == c).map(|e| (e.x, e.y))
    };

    // Казарма Австрии: пикинёр 0,0 (country.script:3027) и мушкетёр
    // австрийский 2,0 (country.script:3038); барабанщик 4,0 (3047),
    // офицер 5,0 (3051).
    let bar = bld("ausbar");
    assert_eq!(cell(&bar, "pikeman"), Some((0, 0)));
    assert_eq!(cell(&bar, "musketeeraus"), Some((2, 0)));
    assert_eq!(cell(&bar, "drummer"), Some((4, 0)));
    assert_eq!(cell(&bar, "officer"), Some((5, 0)));
    // Чужого мушкетёра (польского) в австрийской казарме нет: фильтр по
    // членству нации (country.script:512).
    assert_eq!(cell(&bar, "musketeerpol"), None);

    // Ратуша нанимает крестьянина своей нации 0,0 (country.script:2956-2963).
    let cen = bld("auscen");
    assert_eq!(cell(&cen, "peaaus"), Some((0, 0)));
    assert_eq!(cell(&cen, "peapol"), None);
    let polcen = bld("polcen");
    assert_eq!(cell(&polcen, "peapol"), Some((0, 0)));

    // Конюшня: кирасир 3,0 (country.script:2982); пикинёра там нет.
    let sta = bld("aussta");
    assert_eq!(cell(&sta, "cuirassier"), Some((3, 0)));
    assert_eq!(cell(&sta, "pikeman"), None);

    // Артдепо: пакет Я3 впустил артиллерию в ядро, и таблица найма депо
    // наполнилась (country.script:3094-3098). У Австрии это четыре орудия:
    // пушка, гаубица, мортира и органка; рамная только у Шотландии
    // (country.script:2819-2820), а органки нет у tur/alg/ukr/sco (:2817-2818).
    let art = bld("ausart");
    let mut art_sids: Vec<&str> = art
        .produces
        .iter()
        .map(|e| classes[e.class as usize].sid.as_str())
        .collect();
    art_sids.sort_unstable();
    assert_eq!(art_sids, ["cannon", "howitzer", "mortar", "multicannon"]);
    assert_eq!(cell(&art, "framegun"), None, "рамная пушка — только sco");
    let scoart = bld("scoart");
    assert!(
        cell(&scoart, "framegun").is_some(),
        "Шотландии рамная нужна"
    );
    assert_eq!(cell(&scoart, "multicannon"), None, "органки у sco нет");
    // Склад ничего не нанимает.
    assert!(bld("eursto").produces.is_empty());
    // Все ссылки таблицы — валидные классы с ненулевым временем найма.
    for b in &buildings {
        for e in &b.produces {
            let c = &classes[e.class as usize];
            assert!(c.build_ticks > 0, "{} → {}", b.sid, c.sid);
        }
    }
}

/// frabar, objcustom.cfg:17825–17836. Два последовательных заказа,
/// обычная и назначенная точка сбора с неподвижным соседом.
#[test]
fn french_barracks_recruits_settle_and_can_march_again() {
    let Some((classes, buildings)) = real_production_classes() else {
        return;
    };
    let barracks = sim::classgen::building_index_for(&buildings, 1, "frabar").unwrap();
    let smith = sim::classgen::building_index_for(&buildings, 1, "frabla").unwrap();
    let pike = sim::classgen::class_index(&classes, "pikeman").unwrap();
    let musket = sim::classgen::class_index(&classes, "musketeer").unwrap();
    let points = &buildings[barracks as usize].exit_points;
    let diagonal = |v: i32| {
        let offset = Fx::from_num(v) / 100;
        V2::new(offset, offset)
    };
    assert_eq!(points, &[diagonal(-36), diagonal(124)]);
    for explicit in [false, true] {
        let mut w = World::new(13, Map::open(64, 64), classes.clone())
            .with_building_classes(buildings.clone());
        w.set_nation(0, 1);
        w.set_resources(0, [1_000_000; NUM_RESOURCES]);
        // country.script:3027,3037. Оба заказа требуют кузницу.
        w.place_building(0, smith, Map::tile_center(8, 8)).unwrap();
        let b = w
            .place_building(0, barracks, Map::tile_center(16, 16))
            .unwrap();
        if explicit {
            w.step(&[Command::SetRally {
                buildings: vec![b],
                pos: Map::tile_center(24, 21),
            }]);
        }
        assert_eq!(w.building(b).unwrap().rally_set, explicit);
        let occupied = w.building(b).unwrap().rally_tmp;
        let neighbor = w.spawn(0, pike, occupied);
        w.step(&[produce(b, pike, 12), produce(b, musket, 12)]);
        let mut occupied_goal = false;
        for _ in 0..6000 {
            w.step(&[]);
            if let Some(u) = w.units.last() {
                if let sim::Order::Move { goal, .. } = u.order {
                    let touch = classes[u.class as usize].radius + classes[pike as usize].radius;
                    occupied_goal |= (goal - occupied).len_sq() < touch * touch;
                }
            }
            if w.units.len() == 25 && w.units.iter().all(|u| u.stand_time >= 60) {
                break;
            }
        }
        assert!(occupied_goal, "rally_set={explicit}");
        assert_eq!(w.units.len(), 25);
        assert_eq!(w.units.iter().filter(|u| u.class == musket).count(), 12);
        assert_eq!(w.unit(neighbor).unwrap().pos, occupied);
        for (i, u) in w.units.iter().enumerate() {
            assert!(
                u.stand_time >= 60 && !u.walking && u.queue.is_empty(),
                "rally_set={explicit}, №{i}, {:?}, {:?}",
                u.order,
                u.pos
            );
        }
        let recruit = sim::UnitId {
            index: 1,
            generation: w.units[1].generation,
        };
        let before = w.unit(recruit).unwrap().pos;
        w.step(&[Command::Move {
            units: vec![recruit],
            goal: Map::tile_center(34, 32),
            attack: false,
            dir: V2::from_int(1, 0),
        }]);
        for _ in 0..100 {
            w.step(&[]);
        }
        assert!((w.unit(recruit).unwrap().pos - before).len() > Fx::ONE);
    }
}

// ---- §13.2 конечный заказ ---------------------------------------------

/// Конечный заказ списывает ВСЮ сумму в момент заказа
/// (`_unit_OrderProduce`, unit.script:6045-6050), а отмена возвращает ровно
/// столько же (`_unit_CancelUnitProduction`, unit.script:5929-5977).
#[test]
fn finite_order_pays_up_front_and_refund_is_full() {
    let (mut w, b) = world();
    let before = w.resources(0);
    w.step(&[produce(b, CLASS_PIKEMAN, 5)]);
    let after = w.resources(0);
    // 5 × (25 еды, 3 золота, 20 железа) — unit.script:633
    assert_eq!(before[RES_FOOD as usize] - after[RES_FOOD as usize], 125);
    assert_eq!(before[RES_GOLD as usize] - after[RES_GOLD as usize], 15);
    assert_eq!(before[RES_IRON as usize] - after[RES_IRON as usize], 100);
    // Один слот очереди с amount = 5 (слияние по produceid).
    assert_eq!(orders(&w, b), vec![(CLASS_PIKEMAN, 5, 1)]);

    w.step(&[cancel(b, CLASS_PIKEMAN, 5)]);
    // Возврат — это приход: он ложится в накопитель `setres`
    // (`res.script:43`), а в тратимую казну доезжает на ближайшем
    // `WriteRes` (`writeres.inc:87-91`, `sim::treasury`). Полноту
    // возврата спрашиваем у накопителя — она от чётности тика не зависит.
    assert_eq!(w.pending_resources(0), before, "возврат обязан быть полным");
    assert!(orders(&w, b).is_empty());
}

/// Отмена после 40 % прогресса первой единицы возвращает те же ресурсы:
/// прогресс теряется (`progress := 0`, unit.script:5926-5927), а ресурсы за
/// начатую единицу возвращаются (`bPayed` при `amount > 0`).
#[test]
fn cancel_mid_progress_refunds_everything() {
    let (mut w, b) = world();
    let before = w.resources(0);
    w.step(&[produce(b, CLASS_PIKEMAN, 5)]);
    for _ in 0..35 {
        w.step(&[]);
    }
    // 36 тиков из 90 ≈ 40 %
    assert_eq!(orders(&w, b), vec![(CLASS_PIKEMAN, 5, 36)]);
    w.step(&[cancel(b, CLASS_PIKEMAN, 5)]);
    assert_eq!(w.resources(0), before);
    assert_eq!(w.alive_count(), 0, "юнит не должен родиться");
}

/// Нулевая отмена не делает ничего: в оригинале цикл `for i:=0 to amount-1`
/// при нуле не исполняется, а второй проход гасится условием
/// `amountproceed < amount` (unit.script:10478). Найдено судьёй — до правки
/// `CancelProduce { amount: 0 }` снимал единицу и возвращал за неё ресурсы,
/// то есть испорченная команда из сети печатала деньги.
#[test]
fn zero_amount_cancels_nothing() {
    let (mut w, b) = world();
    w.step(&[produce(b, CLASS_PIKEMAN, 3)]);
    let after_order = w.resources(0);
    w.step(&[cancel(b, CLASS_PIKEMAN, 0)]);
    assert_eq!(orders(&w, b), vec![(CLASS_PIKEMAN, 3, 2)]);
    assert_eq!(w.resources(0), after_order, "нулевая отмена не платит");
    // Симметрия с produce: нулевой заказ тоже не делает ничего.
    w.step(&[produce(b, CLASS_PIKEMAN, 0)]);
    assert_eq!(orders(&w, b), vec![(CLASS_PIKEMAN, 3, 3)]);
    assert_eq!(w.resources(0), after_order);
}

/// Не хватает ресурсов — приказ не ставится и ничего не списывается
/// (unit.script:10435-10457).
#[test]
fn no_resources_no_order() {
    let (mut w, b) = world();
    w.set_resources(0, [10, 0, 0, 0, 0, 0]);
    w.step(&[produce(b, CLASS_PIKEMAN, 1)]);
    assert!(orders(&w, b).is_empty());
    assert_eq!(w.resources(0), [10, 0, 0, 0, 0, 0]);
}

/// Класса нет в таблице найма здания (`fixedproduce`) — приказ не ставится.
#[test]
fn building_produces_only_its_table() {
    let mut w = World::new(1, Map::open(64, 64), m1_classes())
        .with_building_classes(vec![barracks(), store()]);
    rich(&mut w);
    let s = w.place_building(0, 1, Map::tile_center(20, 20)).unwrap();
    let before = w.resources(0);
    w.step(&[produce(s, CLASS_PIKEMAN, 1)]);
    assert!(orders(&w, s).is_empty());
    assert_eq!(w.resources(0), before);
}

// ---- §13.3 бесконечный заказ ------------------------------------------

/// Бесконечный заказ в момент постановки не стоит ничего и снимает цену
/// ровно одной единицы в начале каждой (`doprogressorders.inc:210-211`).
#[test]
fn infinite_order_pays_per_unit() {
    let (mut w, b) = world();
    let before = w.resources(0);
    w.step(&[produce(b, CLASS_PIKEMAN, INFINITE)]);
    // Первый же тик — начало единицы: списана цена ровно одной.
    assert_eq!(orders(&w, b), vec![(CLASS_PIKEMAN, INFINITE, 1)]);
    assert_eq!(
        before[RES_FOOD as usize] - w.resources(0)[RES_FOOD as usize],
        25
    );
    let paid_once = w.resources(0);
    for _ in 0..88 {
        w.step(&[]);
    }
    assert_eq!(
        w.resources(0),
        paid_once,
        "второй раз за ту же единицу не платим"
    );
    // 90-й тик — рождение; приказ уходит в конец очереди с progress = 0
    // (doprogressorders.inc:292-313), следующая единица оплачивается на её
    // старте, то есть тиком позже.
    w.step(&[]);
    assert_eq!(w.alive_count(), 1);
    assert_eq!(w.resources(0), paid_once);
    w.step(&[]);
    assert_eq!(
        before[RES_FOOD as usize] - w.resources(0)[RES_FOOD as usize],
        50,
        "оплачена вторая единица"
    );
}

/// Резерв еды: при `res[food] < 500` и ненулевой цене в еде бесконечное
/// производство встаёт (`doprogressorders.inc:199-200`), ресурсы не
/// списываются, прогресс не идёт.
#[test]
fn infinite_order_stops_below_food_reserve() {
    let (mut w, b) = world();
    w.set_resources(0, [499, 0, 0, 100, 100, 0]);
    w.step(&[produce(b, CLASS_PIKEMAN, INFINITE)]);
    for _ in 0..10 {
        w.step(&[]);
    }
    assert_eq!(orders(&w, b), vec![(CLASS_PIKEMAN, INFINITE, 0)]);
    assert_eq!(w.resources(0), [499, 0, 0, 100, 100, 0]);
    // Порог достигнут — производство пошло.
    w.set_resources(0, [500, 0, 0, 100, 100, 0]);
    w.step(&[]);
    assert_eq!(orders(&w, b), vec![(CLASS_PIKEMAN, INFINITE, 1)]);
    assert_eq!(w.resources(0)[RES_FOOD as usize], 475);
}

/// Бесконечный заказ поверх конечного отменяет конечный с возвратом
/// (unit.script:6011-6015).
#[test]
fn infinite_over_finite_refunds_finite() {
    let (mut w, b) = world();
    let before = w.resources(0);
    w.step(&[produce(b, CLASS_PIKEMAN, 3)]);
    w.step(&[produce(b, CLASS_PIKEMAN, INFINITE)]);
    // Возвращены две единицы из трёх: третья уже в работе (progress > 0),
    // её оплата остаётся за конвертированным приказом, и он сохраняет
    // прогресс (unit.script:5914-5919).
    assert_eq!(orders(&w, b), vec![(CLASS_PIKEMAN, INFINITE, 2)]);
    // Возврат — это приход: он ложится в накопитель `setres`
    // (`res.script:43`), а в тратимую казну доезжает на ближайшем
    // `WriteRes` (`writeres.inc:87-91`, `sim::treasury`). Полноту
    // возврата спрашиваем у накопителя — она от чётности тика не зависит.
    assert_eq!(
        before[RES_FOOD as usize] - w.pending_resources(0)[RES_FOOD as usize],
        25
    );
}

/// Конечный заказ поверх бесконечного игнорируется целиком: ни слота, ни
/// списания (`bExit`, unit.script:6032-6036).
#[test]
fn finite_over_infinite_is_ignored() {
    let (mut w, b) = world();
    w.step(&[produce(b, CLASS_PIKEMAN, INFINITE)]);
    let after_infinite = w.resources(0);
    w.step(&[produce(b, CLASS_PIKEMAN, 2)]);
    assert_eq!(orders(&w, b), vec![(CLASS_PIKEMAN, INFINITE, 2)]);
    assert_eq!(w.resources(0), after_infinite);
}

// ---- §13.4 слияние приказов -------------------------------------------

/// Два клика по пикинёру дают ОДИН слот с `amount = 2`; мушкетёр занимает
/// отдельный слот (слияние — по `produceid`, unit.script:6008).
#[test]
fn same_class_merges_other_class_takes_slot() {
    let (mut w, b) = world();
    w.step(&[produce(b, CLASS_PIKEMAN, 1), produce(b, CLASS_PIKEMAN, 1)]);
    assert_eq!(orders(&w, b), vec![(CLASS_PIKEMAN, 2, 1)]);
    w.step(&[produce(b, CLASS_MUSKETEER, 1)]);
    assert_eq!(
        orders(&w, b),
        vec![(CLASS_PIKEMAN, 2, 2), (CLASS_MUSKETEER, 1, 0)]
    );
}

/// Очередь из 12 слотов (`gc_obj_MaxOrderCount`, dmscript.global:113): 13-й
/// приказ теряется, а ресурсы за него УЖЕ списаны — поведение оригинала
/// (`_unit_AddOrder` при `ind = -1` молча выходит, unit.script:4358).
#[test]
fn queue_is_capped_at_twelve_slots() {
    // 13 различных классов: базовые m1 + синтетические копии пикинёра.
    let mut classes = m1_classes();
    for i in 0..12 {
        let mut c = classes[CLASS_PIKEMAN as usize].clone();
        c.sid = format!("clone{i}");
        classes.push(c);
    }
    let mut bc = barracks();
    bc.produces = (0..classes.len())
        .map(|i| ProduceEntry::new(i as u16, 0, 0))
        .collect();
    let mut w = World::new(1, Map::open(64, 64), classes).with_building_classes(vec![bc]);
    rich(&mut w);
    let b = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    for i in 0..MAX_ORDERS {
        w.step(&[produce(b, i as u16, 1)]);
    }
    assert_eq!(w.building(b).unwrap().orders.len(), MAX_ORDERS);
    let before = w.resources(0);
    w.step(&[produce(b, MAX_ORDERS as u16, 1)]);
    assert_eq!(w.building(b).unwrap().orders.len(), MAX_ORDERS);
    assert_eq!(
        before[RES_FOOD as usize] - w.resources(0)[RES_FOOD as usize],
        25,
        "оригинал списывает ДО постановки приказа (unit.script:6045-6051)"
    );
}

// ---- §13.5 удорожание наёмника ----------------------------------------

/// Наёмник: `costpercent = 100.5` у `archerdip` (unit.script:1051), цена
/// золота = `floor(15 × min(1.005^N, 2))` — клип множителя двойкой
/// (unit.script:5674-5675). Значения N взяты из таблицы спеки §10.
#[test]
fn mercenary_cost_grows_with_count_and_clips_at_two() {
    let mut merc = UnitClass {
        sid: "archerdip".into(),
        maxhp: 20,
        speed: Fx::ONE,
        radius: Fx::ONE / 4,
        protection: [0; NUM_KINDS],
        // SetObjBasePrice(objbase, 0,0,0,15,0,0) — unit.script:1048
        price: [0, 0, 0, 15, 0, 0],
        weapon: None,
        // 40 кадров (unit.script:1050) = 1.25 с = 25 тиков
        build_ticks: 25,
        cost_percent: 10_050,
        fishing: Default::default(),
        mercenary: true,
        usage: 0,
        aiforce: 0,
        unit_lock: 0,
        artind: sim::access::ARTIND_NONE,
        turn_step: sim::Fx::from_num(11125) / 1000,
        move_turn_step: sim::Fx::from_num(11125) / 1000,
        move_step_interval_ms: 25,
        bcapture: false,
        bartprepare: false,
        shot_cost: [0; sim::NUM_RESOURCES],
        bturnoff: false,
        score: 0,
        weapons: Vec::new(),
        search_min: None,
        vision: 0,
        consume: [0; NUM_RESOURCES],
        nohungry: false,
        bpriest: false,
        sm_interval_ms: 100,
        media: sim::class::MEDIA_LAND,
        show_delay: false,
        transport: 0,
        exit_delay_ticks: 0,
        shot_direction: false,
        shot_sectors: 0,
        explradius: sim::fx::Fx::ZERO,
        explmedia: sim::class::EXPLMEDIA_DEFAULT,
        exit_points: Vec::new(),
        custom_aabb: None,
        shield: 0,
        material: sim::class::MATERIAL_BODY,
        kmask: sim::class::mmask(sim::class::MATERIAL_BODY),
    };
    let mut pair = merc.clone();
    pair.sid = "archerturdip".into();
    let mut w = World::new(1, Map::open(64, 64), vec![merc.clone(), pair]);
    let gold = |w: &World| production::unit_cost(w, 0, 0)[RES_GOLD as usize];

    assert_eq!(gold(&w), 15); // N = 0
    w.spawn(0, 0, Map::tile_center(1, 1));
    assert_eq!(gold(&w), 15); // N = 1 → 1.005 × 15 = 15.075
    for i in 1..10 {
        w.spawn(0, 0, Map::tile_center(1 + i, 1));
    }
    assert_eq!(gold(&w), 15); // N = 10 → 1.05114 × 15 = 15.767
    for i in 0..90 {
        w.spawn(0, 0, Map::tile_center(i % 60, 2 + i / 60));
    }
    assert_eq!(gold(&w), 24); // N = 100 → 1.647009 × 15 = 24.705
    for i in 0..400 {
        w.spawn(0, 0, Map::tile_center(i % 60, 10 + i / 60));
    }
    assert_eq!(gold(&w), 30); // N = 500 → множитель клипуется двойкой
    assert_eq!(w.alive_by_owner(0), 500);

    // Парный наёмник считается вместе (unit.script:5664-5669): 50 + 50 = 100.
    merc.cost_percent = 10_050;
    let mut w2 = World::new(1, Map::open(64, 64), vec![merc, w.classes[1].clone()]);
    for i in 0..50 {
        w2.spawn(0, 0, Map::tile_center(i % 60, 1));
        w2.spawn(0, 1, Map::tile_center(i % 60, 2));
    }
    assert_eq!(production::unit_cost(&w2, 0, 0)[RES_GOLD as usize], 24);
}

/// При «плавающей» цене слияние блокируется: счётчик изменился между
/// заказами, `unitcount <> restype` — заводится ОТДЕЛЬНЫЙ слот со своим
/// `restype` (unit.script:6017-6021).
#[test]
fn mercenary_orders_split_into_separate_slots() {
    let merc = UnitClass {
        sid: "archerdip".into(),
        maxhp: 20,
        speed: Fx::ONE,
        radius: Fx::ONE / 4,
        protection: [0; NUM_KINDS],
        price: [0, 0, 0, 15, 0, 0],
        weapon: None,
        build_ticks: 25,
        cost_percent: 10_050,
        fishing: Default::default(),
        mercenary: true,
        usage: 0,
        aiforce: 0,
        unit_lock: 0,
        artind: sim::access::ARTIND_NONE,
        turn_step: sim::Fx::from_num(11125) / 1000,
        move_turn_step: sim::Fx::from_num(11125) / 1000,
        move_step_interval_ms: 25,
        bcapture: false,
        bartprepare: false,
        shot_cost: [0; sim::NUM_RESOURCES],
        bturnoff: false,
        score: 0,
        weapons: Vec::new(),
        search_min: None,
        vision: 0,
        consume: [0; NUM_RESOURCES],
        nohungry: false,
        bpriest: false,
        sm_interval_ms: 100,
        media: sim::class::MEDIA_LAND,
        show_delay: false,
        transport: 0,
        exit_delay_ticks: 0,
        shot_direction: false,
        shot_sectors: 0,
        explradius: sim::fx::Fx::ZERO,
        explmedia: sim::class::EXPLMEDIA_DEFAULT,
        exit_points: Vec::new(),
        custom_aabb: None,
        shield: 0,
        material: sim::class::MATERIAL_BODY,
        kmask: sim::class::mmask(sim::class::MATERIAL_BODY),
    };
    let mut bc = barracks();
    bc.produces = vec![ProduceEntry::new(0, 2, 0)];
    let mut w = World::new(1, Map::open(64, 64), vec![merc]).with_building_classes(vec![bc]);
    rich(&mut w);
    let b = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    w.step(&[produce(b, 0, 1)]);
    assert_eq!(orders(&w, b), vec![(0, 1, 1)]);
    // Появился ещё один наёмник — counter.all изменился.
    w.spawn(0, 0, Map::tile_center(2, 2));
    w.step(&[produce(b, 0, 1)]);
    let os = &w.building(b).unwrap().orders;
    assert_eq!(os.len(), 2, "слияние при плавающей цене запрещено");
    assert_eq!((os[0].restype, os[1].restype), (0, 1));
    // Возврат считается по restype заказа, а не по текущему счётчику.
    let before = w.resources(0);
    w.step(&[cancel(b, 0, 2)]);
    assert_eq!(
        w.resources(0)[RES_GOLD as usize] - before[RES_GOLD as usize],
        30
    );
    assert!(orders(&w, b).is_empty());
}

// ---- §13.6 разрушение и захват ----------------------------------------

/// Разрушение здания возвращает всю очередь владельцу (`ondeath.inc:8-24`).
#[test]
fn demolish_refunds_whole_queue() {
    let (mut w, b) = world();
    let before = w.resources(0);
    w.step(&[produce(b, CLASS_PIKEMAN, 4), produce(b, CLASS_MUSKETEER, 2)]);
    assert!(w.resources(0)[RES_FOOD as usize] < before[RES_FOOD as usize]);
    w.demolish_building(b);
    // Возврат — это приход: он ложится в накопитель `setres`
    // (`res.script:43`), а в тратимую казну доезжает на ближайшем
    // `WriteRes` (`writeres.inc:87-91`, `sim::treasury`). Полноту
    // возврата спрашиваем у накопителя — она от чётности тика не зависит.
    assert_eq!(w.pending_resources(0), before);
    assert_eq!(w.buildings_alive(), 0);
}

/// Уничтожение уроном идёт тем же путём (damage → demolish).
#[test]
fn destroyed_building_refunds_queue() {
    let (mut w, b) = world();
    let before = w.resources(0);
    w.step(&[produce(b, CLASS_PIKEMAN, 2)]);
    w.damage_building(b, 100_000);
    // Возврат — это приход: он ложится в накопитель `setres`
    // (`res.script:43`), а в тратимую казну доезжает на ближайшем
    // `WriteRes` (`writeres.inc:87-91`, `sim::treasury`). Полноту
    // возврата спрашиваем у накопителя — она от чётности тика не зависит.
    assert_eq!(w.pending_resources(0), before);
}

// ---- §13.8 точка выхода и rally ---------------------------------------

/// Юнит рождается ровно через `build_ticks` тиков в точке выхода:
/// позиция здания + ПОСЛЕДНЯЯ точка `ExitPoints` (objcustom.cfg,
/// doprogressorders.inc:253-266), а не в первой и не в центре.
#[test]
fn unit_is_born_at_last_exit_point_after_build_ticks() {
    let (mut w, b) = world();
    w.step(&[produce(b, CLASS_PIKEMAN, 1)]);
    for _ in 0..88 {
        w.step(&[]);
    }
    assert_eq!(w.alive_count(), 0, "89 тиков мало");
    w.step(&[]);
    assert_eq!(w.alive_count(), 1, "90-й тик — рождение");
    let pos = w.units.iter().find(|u| u.alive).unwrap().pos;
    let expect = w.building(b).unwrap().pos() + ausbar_exit();
    assert_eq!(pos, expect);
    // Приказ пуст: rally по умолчанию = точка выхода (initial.inc:207-232).
    assert!(orders(&w, b).is_empty());
    assert_eq!(w.building(b).unwrap().rally, expect);
}

/// N-K13 (`object-direction.md` §3.5, оригинал `unit.script:4446-4451`):
/// рождённый юнит смотрит «из двери наружу» — по вектору от ПРЕДПОСЛЕДНЕЙ
/// точки выхода к ПОСЛЕДНЕЙ. У `ausbar` это (1.98, 2.26) − (−0.04, 0.24) =
/// (2.02, 2.02), то есть диагональ (√0.5, √0.5).
///
/// До N-K13 здесь стоял вектор от ЦЕНТРА здания к точке выхода: класс не
/// хранил предпоследней точки. Разница наблюдаема — норма (1.98, 2.26) не
/// равна норме (2.02, 2.02).
#[test]
fn born_unit_faces_out_the_door() {
    let (mut w, b) = world();
    w.step(&[produce(b, CLASS_PIKEMAN, 1)]);
    for _ in 0..200 {
        if w.alive_count() > 0 {
            break;
        }
        w.step(&[]);
    }
    let u = w.units.iter().find(|u| u.alive).expect("юнит родился");
    assert_eq!(
        u.facing,
        (ausbar_exit() - ausbar_exit_prev()).norm(),
        "лицом по вектору «предпоследняя точка → последняя»"
    );
    assert_ne!(
        u.facing,
        ausbar_exit().norm(),
        "и это НЕ вектор от центра здания к точке выхода"
    );
    assert_ne!(
        u.facing,
        V2::new(Fx::ZERO, Fx::ONE),
        "не дефолт рождения (0, 1)"
    );
}

/// Гейт `eCount > 1` (unit.script:4446): без предпоследней точки доворот не
/// заказывается вовсе — юнит выходит с дефолтом рождения.
///
/// Честно о живых данных: в поставляемом `objcustom.cfg` секции РОВНО С ОДНОЙ
/// точкой нет ни одной — у всех 504 зданий выгрузки `exit_point` и
/// `exit_point_prev` заполнены парой (240 `Some` / 264 `None`). Значит
/// `exit_point_prev = None` в живой партии всегда означает `exitCount = 0`,
/// то есть секции `ExitPoints` нет вовсе (так у `eurtow` — `objcustom.cfg:
/// 10999-11001`, там только `BuilderPoints`), и юнит рождается в ЦЕНТРЕ
/// здания (`doprogressorders.inc:261-264`). Ветка `eCount = 1` в оригинале
/// достижима (условие `> 1` написано именно на этот случай), но данными игры
/// не встречается — тест держит её как контракт кода, а не как наблюдение.
#[test]
fn single_exit_point_orders_no_turn() {
    let mut barr = barracks();
    barr.exit_point_prev = None; // eCount = 1
    let mut w =
        World::new(1, Map::open(64, 64), m1_classes()).with_building_classes(vec![barr, store()]);
    rich(&mut w);
    let b = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    w.step(&[produce(b, CLASS_PIKEMAN, 1)]);
    for _ in 0..200 {
        if w.alive_count() > 0 {
            break;
        }
        w.step(&[]);
    }
    let u = w.units.iter().find(|u| u.alive).expect("юнит родился");
    assert_eq!(
        u.facing,
        sim::rotate::unit_dir_from_roll(0),
        "одна точка выхода — доворот не заказан, дефолт рождения"
    );
}

/// Игрок переставил rally — свежий юнит идёт туда
/// (`_unit_SetRallyPoint`, unit.script:11750-11776).
#[test]
fn produced_unit_walks_to_rally_point() {
    let (mut w, b) = world();
    let rally = Map::tile_center(20, 20);
    w.step(&[
        Command::SetRally {
            buildings: vec![b],
            pos: rally,
        },
        produce(b, CLASS_PIKEMAN, 1),
    ]);
    assert_eq!(w.building(b).unwrap().rally, rally);
    for _ in 0..89 {
        w.step(&[]);
    }
    out_of_the_gate(&mut w);
    let u = w.units.iter().find(|u| u.alive).unwrap();
    match u.order {
        sim::Order::Move { field, .. } => near_rally(field, rally),
        other => panic!("ожидался Move в rally, получено {other:?}"),
    }
}

// ---- §13.8 `TObj.brally`: флаг и `bCheckRes` ---------------------------
//
// `brally` — СОСТОЯНИЕ здания («игрок точку сбора ставил»), а не производная
// «rally ≠ точка выхода»: рождается `false` (`_unit_InitObj`,
// unit.script:2697), взводится единственным местом — `_unit_SetRallyPoint`
// (unit.script:11757) — и читается как `bCheckRes` при рождении юнита
// (player.script:3505, building.inc/doprogressorders.inc:364).

/// Крестьянин добавляется в КОНЕЦ таблицы m1 (пикинёр, мушкетёр, офицер,
/// барабанщик, лучник, рейтар), то есть получает индекс 6.
const CLASS_PEASANT: u16 = 6;

/// Мир из [`world`], где казарма умеет нанимать ещё и КРЕСТЬЯНИНА
/// (`usage = gc_obj_usage_peasant`, dmscript.global:330).
fn peasant_world() -> (World, BuildingId) {
    peasant_world_seeded(3)
}

fn peasant_world_seeded(seed: u64) -> (World, BuildingId) {
    let mut classes = m1_classes();
    let mut peasant = classes[CLASS_PIKEMAN as usize].clone();
    peasant.sid = "peaaus".into();
    peasant.usage = USAGE_PEASANT;
    peasant.weapon = None;
    classes.push(peasant);
    assert_eq!(classes.len(), CLASS_PEASANT as usize + 1);
    let mut bar = barracks();
    bar.produces.push(ProduceEntry::new(CLASS_PEASANT, 1, 0));
    let mut w =
        World::new(seed, Map::open(64, 64), classes).with_building_classes(vec![bar, store()]);
    rich(&mut w);
    let b = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    (w, b)
}

/// Первый живой юнит мира (в этих тестах он ровно один).
fn newborn(w: &World) -> &sim::Unit {
    w.units.iter().find(|u| u.alive).expect("юнит родился")
}

/// Цель новобранца — не сама точка сбора, а её ВРЕМЕННАЯ копия `rallytmp`,
/// которую здание сдвигает раз в 31 тик (`FindBestPosition`,
/// building.inc/nothing.inc:441, [`sim::rally`]). У пустой точки сбора сдвиг —
/// `rx+(0.5-random)` по каждой оси (`nothing.inc:283-284`), поэтому сверять
/// цель с точкой сбора можно только с этим допуском.
fn near_rally(got: sim::V2, rally: sim::V2) {
    let half = sim::Fx::ONE / 2;
    assert!(
        (got.x - rally.x).abs() <= half && (got.y - rally.y).abs() <= half,
        "цель {got:?} дальше сдвига ±0.5 от точки сбора {rally:?}"
    );
}

/// Прогнать тики, пока хоть кто-то идёт КОРИДОРОМ ВЫХОДА
/// (`Order::LeaveBuilding`, [`sim::birth`]). Новорождённый первые тики занят
/// им, а не своим приказом: он невидим, потом телепортируется внутрь контура и
/// выходит наружу по точкам `ExitPoints`. Ждать надо ровно этого — приказ
/// рали-Move или добычи становится текущим уже за коридором.
fn out_of_the_gate(w: &mut World) {
    for _ in 0..400 {
        if !w
            .units
            .iter()
            .any(|u| u.alive && matches!(u.order, sim::Order::LeaveBuilding { .. }))
        {
            return;
        }
        w.step(&[]);
    }
    panic!("коридор выхода не кончился за 400 тиков");
}

/// Последний рождённый: там, где в сцене есть подсадные юниты, новорождённый
/// лежит в конце списка (свободных слотов без смертей не бывает).
fn last_born(w: &World) -> &sim::Unit {
    w.units
        .iter()
        .rev()
        .find(|u| u.alive)
        .expect("юнит родился")
}

/// Свежее здание точку сбора не получало (`obj.brally := false`,
/// unit.script:2697); `_unit_SetRallyPoint` взводит флаг ВСЕГДА — даже когда
/// игрок ткнул ровно в точку выхода и `rally` не сдвинулся (unit.script:11757).
/// Поле — часть снапшота, значит и state-hash.
#[test]
fn rally_flag_rises_only_when_the_player_sets_the_point() {
    let (mut w, b) = world();
    assert!(
        !w.building(b).unwrap().rally_set,
        "рождение здания: brally = false"
    );
    let exit = w.building(b).unwrap().rally;
    w.step(&[Command::SetRally {
        buildings: vec![b],
        pos: exit,
    }]);
    let after = w.building(b).unwrap();
    assert!(after.rally_set, "игрок точку ставил — флаг взведён");
    assert_eq!(after.rally, exit, "сама точка при этом не сдвинулась");

    let restored = sim::snapshot::load(&sim::snapshot::save(&w).unwrap()).unwrap();
    assert!(
        restored.building(b).unwrap().rally_set,
        "флаг обязан ехать в снапшоте"
    );
}

/// Гейт `checkFlag` (кирпич N-K13d, разбор `docs/design/nk13-rally.md` §2).
///
/// Оригинал зовёт `_unit_SetRallyPoint` из интерфейса с `checkFlag = True`
/// (`SelectedUnitsSetRallyPoint`, gui/menu.inc/onmousedown.inc:14), и условие
/// `(not checkFlag) or gObjProp[...].bcansetrally` (unit.script:11755) зданию
/// без таблицы найма и без вместимости не делает НИЧЕГО — ни точки, ни флага.
#[test]
fn setrally_does_nothing_to_a_building_without_bcansetrally() {
    // Класс 1 мира — склад: ни `peasantabsorber`, ни строки найма.
    assert!(!store().can_set_rally(), "у склада bcansetrally = False");
    let (mut w, _) = world();
    let s = w.place_building(0, 1, Map::tile_center(20, 20)).unwrap();
    let before = w.building(s).unwrap().rally;
    w.step(&[Command::SetRally {
        buildings: vec![s],
        pos: Map::tile_center(40, 40),
    }]);
    let bld = w.building(s).unwrap();
    assert_eq!(bld.rally, before, "точка склада остаётся на месте");
    assert!(!bld.rally_set, "и флаг не поднимается");
}

/// Обратная половина гейта: зданию С `bcansetrally` та же команда проходит
/// целиком (unit.script:11755-11761). Иначе гейт легко «починить» в ноль.
#[test]
fn setrally_still_works_for_a_building_with_bcansetrally() {
    assert!(barracks().can_set_rally(), "казарма ставит точку сбора");
    let (mut w, b) = world();
    let to = Map::tile_center(40, 40);
    w.step(&[Command::SetRally {
        buildings: vec![b],
        pos: to,
    }]);
    let bld = w.building(b).unwrap();
    assert_eq!(bld.rally, to);
    assert!(bld.rally_set);
}

/// Таблица истинности `CanSetRallyPointByObjBase` (unit.script:583-591):
/// шахта — по первой ветке, казарма — по второй, склад и мельница — нет.
/// Мельница отсекается ЯВНЫМ `usage <> gc_obj_usage_mill` (`:586`), хотя
/// таблица найма у неё есть.
#[test]
fn bcansetrally_truth_table() {
    // Шахта: `peasantabsorber = 5` (unit.script:2315) — ПЕРВАЯ ветка, найма
    // ей не нужно.
    let mut mine = BuildingClass::simple("eurgol", 2500, Footprint::rect(2, 2));
    mine.usage = sim::building::USAGE_MINE;
    mine.peasant_absorber = 5;
    // Мельница: строка найма есть (крестьянин), но `usage = mill`.
    let mut mill = BuildingClass::simple("eurmil", 2000, Footprint::rect(4, 4));
    mill.usage = sim::field::USAGE_MILL;
    mill.produces = vec![ProduceEntry::new(CLASS_PIKEMAN, 0, 0)];

    assert!(mine.can_set_rally(), "шахта: peasantabsorber > 0");
    assert!(barracks().can_set_rally(), "казарма: есть fixedproduce");
    assert!(!store().can_set_rally(), "склад: ни того, ни другого");
    assert!(!mill.can_set_rally(), "мельница: явное исключение");
}

/// `bCheckRes`: крестьянин, родившийся в здании с ПОСТАВЛЕННОЙ точкой сбора,
/// ищет у неё ресурс (радиус `gc_obj_rally_resource_searchradius = 1.5`,
/// dmscript.global:661) и уходит добывать — вместо того чтобы просто дойти до
/// точки (`_unit_GetBuildingExitData`, unit.script:4286-4291;
/// `_unit_OrderGainResource`, doprogressorders.inc:368-369).
#[test]
fn peasant_born_at_a_rally_on_a_tree_goes_gathering() {
    let (mut w, b) = peasant_world();
    let rally = Map::tile_center(20, 20);
    w.spawn_resource_node(RES_WOOD, rally, 1_000);
    w.step(&[
        Command::SetRally {
            buildings: vec![b],
            pos: rally,
        },
        produce(b, CLASS_PEASANT, 1),
    ]);
    for _ in 0..89 {
        w.step(&[]);
    }
    out_of_the_gate(&mut w);
    match newborn(&w).order {
        sim::Order::Gather { kind, point, .. } => {
            assert_eq!(kind, RES_WOOD, "вид ресурса берётся у найденного объекта");
            assert_eq!(point, rally, "точка приказа — сам объект у точки сбора");
        }
        ref other => panic!("ожидался Gather у точки сбора, получено {other:?}"),
    }
}

/// Без флага та же сцена не даёт ничего: `bCheckRes = brally = false`, и
/// дерево прямо в точке выхода новорождённого не интересует (player.script:3505).
#[test]
fn without_the_flag_a_resource_at_the_rally_is_ignored() {
    let (mut w, b) = peasant_world();
    let exit = w.building(b).unwrap().rally;
    assert!(!w.building(b).unwrap().rally_set);
    w.spawn_resource_node(RES_WOOD, exit, 1_000);
    w.step(&[produce(b, CLASS_PEASANT, 1)]);
    for _ in 0..89 {
        w.step(&[]);
    }
    out_of_the_gate(&mut w);
    // Приказ движения в `rallytmp` у новобранца есть всегда (`crate::rally`),
    // а вот приказа ДОБЫЧИ быть не должно — флага `brally` нет.
    assert!(
        !matches!(newborn(&w).order, sim::Order::Gather { .. }),
        "приказа добычи быть не должно: {:?}",
        newborn(&w).order
    );
}

/// Гейт `usage = gc_obj_usage_peasant` (unit.script:4286): пикинёр из той же
/// казармы с той же точкой сбора на дереве просто идёт в точку.
#[test]
fn only_a_peasant_reacts_to_the_resource_at_the_rally() {
    let (mut w, b) = peasant_world();
    let rally = Map::tile_center(20, 20);
    w.spawn_resource_node(RES_WOOD, rally, 1_000);
    w.step(&[
        Command::SetRally {
            buildings: vec![b],
            pos: rally,
        },
        produce(b, CLASS_PIKEMAN, 1),
    ]);
    for _ in 0..89 {
        w.step(&[]);
    }
    out_of_the_gate(&mut w);
    match newborn(&w).order {
        sim::Order::Move { field, .. } => near_rally(field, rally),
        ref other => panic!("ожидался Move в rally, получено {other:?}"),
    }
}

/// Ресурс дальше обоих радиусов (1.5, затем 1.5×1.5 = 2.25 тайла,
/// unit.script:4288-4290) не берётся: крестьянин идёт в саму точку сбора.
#[test]
fn a_resource_out_of_both_radii_is_not_taken() {
    let (mut w, b) = peasant_world();
    let rally = Map::tile_center(20, 20);
    // Ровно 3 тайла от точки сбора — за пределом второй попытки.
    w.spawn_resource_node(RES_WOOD, Map::tile_center(23, 20), 1_000);
    w.step(&[
        Command::SetRally {
            buildings: vec![b],
            pos: rally,
        },
        produce(b, CLASS_PEASANT, 1),
    ]);
    for _ in 0..89 {
        w.step(&[]);
    }
    out_of_the_gate(&mut w);
    match newborn(&w).order {
        sim::Order::Move { field, .. } => near_rally(field, rally),
        ref other => panic!("ожидался Move в rally, получено {other:?}"),
    }
}

/// Вторая ступень поиска (радиус ×1.5 = 2.25, `bBestPossible = True`,
/// unit.script:4288-4290) — не украшение: узел РОВНО В ДВУХ ТАЙЛАХ от точки
/// сбора первой попытке (1.5) не виден, второй виден. Мутация «убрать
/// `.or_else` у `economy::rally_resource`» красит именно этот тест.
#[test]
fn a_resource_beyond_the_first_radius_is_taken_by_the_second() {
    let (mut w, b) = peasant_world();
    let rally = Map::tile_center(20, 20);
    let tree = Map::tile_center(22, 20); // ровно 2 тайла: > 1.5 и < 2.25
    w.spawn_resource_node(RES_WOOD, tree, 1_000);
    w.step(&[
        Command::SetRally {
            buildings: vec![b],
            pos: rally,
        },
        produce(b, CLASS_PEASANT, 1),
    ]);
    for _ in 0..89 {
        // `rallytmp` дрожит на ±0.5 по каждой оси при КАЖДОМ пересчёте
        // (`nothing.inc:283-284`), а поиск ресурса новобранцу считается ОТ
        // НЕЁ, а не от самой точки сбора (unit.script:4280-4281). Тест — про
        // радиус второй ступени, а не про дрожание, поэтому временная точка
        // держится на постоянной, как её ставит приказ игрока
        // (`readrally.inc:31-32`): узел «ровно в двух тайлах» иначе попадает
        // то внутрь 2.25, то наружу — от того лишь, каким вышел бросок.
        for bb in &mut w.buildings {
            bb.rally_tmp = rally;
        }
        w.step(&[]);
    }
    out_of_the_gate(&mut w);
    match newborn(&w).order {
        sim::Order::Gather { kind, point, .. } => {
            assert_eq!(kind, RES_WOOD);
            assert_eq!(point, tree, "точка приказа — найденный вторым заходом узел");
        }
        ref other => panic!("ожидался Gather со второй попытки, получено {other:?}"),
    }
}

/// «Резерв» второй ступени: узел, ПЕРЕПОЛНЕННЫЙ работниками, отбор не проходит
/// (`att < maxatt` и `sto < maxsto`, unit.script:4148-4157; у ветки
/// `restype = none` это 4 и 7 — dmscript.global:222, unit.script:4090-4096),
/// но `bBestPossible` запоминает его отдельно и отдаёт, если лучше ничего нет
/// (unit.script:4160-4167). Сцена: к единственному дереву уже приписаны СЕМЬ
/// крестьян, значит `sto = 7` не меньше `maxsto = 7`.
///
/// Сид выбран НЕ случайно: `bskipcheck` (`random > 0.75`, unit.script:4114)
/// при 25 % бросков объявляет годным любого кандидата, и тогда переполненный
/// узел взяло бы обычное сравнение, а не резерв. Прогон сидов 1..39 с мутацией
/// «второй заход без резерва» оставил добычу ровно у одиннадцати
/// (1, 3, 12, 13, 17, 18, 28, 29, 32, 34, 37) — это и есть выпавший
/// `bskipcheck`. Сид 5 не из их числа, поэтому мутация красит именно его.
#[test]
fn an_overcrowded_resource_is_taken_by_the_reserve() {
    let (mut w, b) = peasant_world_seeded(5);
    let rally = Map::tile_center(20, 20);
    // Тайл от точки сбора: цель — резерв переполненного узла, а не граница
    // радиуса. Дальше ставить нельзя — искать будут от `rallytmp`, сдвинутой
    // на ±0.5 по каждой оси ([`sim::rally`]).
    let tree = Map::tile_center(21, 20);
    let node = w.spawn_resource_node(RES_WOOD, tree, 1_000);
    // Семь уже приписанных к дереву крестьян (`stolist`, unit.script:4090-4112).
    // Ставим их далеко: приписка считается по ПРИКАЗУ, а не по расстоянию, и
    // идущие к цели не бросают ГПСЧ (поиска у них не будет).
    for _ in 0..7 {
        let id = w.spawn(0, CLASS_PEASANT, Map::tile_center(40, 40));
        w.units[id.index as usize].order = sim::Order::Gather {
            node,
            point: tree,
            kind: RES_WOOD,
            phase: sim::economy::GatherPhase::ToNode,
            cooldown: 0,
            goal: tree,
            stop: false,
            hitting: false,
            stand: 0,
        };
    }
    w.step(&[
        Command::SetRally {
            buildings: vec![b],
            pos: rally,
        },
        produce(b, CLASS_PEASANT, 1),
    ]);
    for _ in 0..89 {
        w.step(&[]);
    }
    out_of_the_gate(&mut w);
    match last_born(&w).order {
        sim::Order::Gather { kind, point, .. } => {
            assert_eq!(kind, RES_WOOD);
            assert_eq!(point, tree, "переполненный узел взят резервом");
        }
        ref other => panic!("ожидался Gather резервом, получено {other:?}"),
    }
}

/// ТРЕТИЙ потребитель `brally` (unit.script:4446): доворот «из двери наружу»
/// заказывается только при `(not TObj(pTrgObj).bRally) and (eCount > 1)`. У
/// здания с ПОСТАВЛЕННОЙ точкой сбора `angle` остаётся нулём, а ноль значит
/// «доворот не заказан» (`docs/spec/object-direction.md` §3.5), — значит
/// новорождённый выходит дефолтом рождения и фронта в приказе не несёт.
#[test]
fn a_set_rally_cancels_the_out_the_door_turn() {
    let (mut w, b) = world();
    let rally = Map::tile_center(20, 20);
    w.step(&[
        Command::SetRally {
            buildings: vec![b],
            pos: rally,
        },
        produce(b, CLASS_PIKEMAN, 1),
    ]);
    for _ in 0..89 {
        w.step(&[]);
    }
    // Взгляд смотрится В КАДРЕ РОЖДЕНИЯ, до коридора: дальше юнита развернёт
    // сам коридор (`_unit_SetDirection(ep[0]-ep[1])`, nothing.inc:257) и
    // движение к точке сбора, и к `angle` приказа это отношения не имеет.
    let u = newborn(&w);
    assert_eq!(
        u.facing,
        sim::rotate::unit_dir_from_roll(0),
        "дефолт рождения: доворот не заказан"
    );
    assert_ne!(
        u.facing,
        ausbar_exit().norm(),
        "и это НЕ «из двери наружу», как без точки сбора"
    );
    out_of_the_gate(&mut w);
    match newborn(&w).order {
        sim::Order::Move { dir, field, .. } => {
            near_rally(field, rally);
            assert_eq!(dir, V2::ZERO, "angle = 0 уезжает и в приказ");
        }
        ref other => panic!("ожидался Move в rally, получено {other:?}"),
    }
}

// ---- раскладка по зданиям и отмена ------------------------------------

/// Каждая единица уходит в здание с минимальной очередью
/// (unit.script:10418), отмена — из здания с максимальной (unit.script:10419).
#[test]
fn order_goes_to_shortest_queue_cancel_to_longest() {
    let mut w = World::new(1, Map::open(64, 64), m1_classes())
        .with_building_classes(vec![barracks(), store()]);
    rich(&mut w);
    let b0 = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    let b1 = w.place_building(0, 0, Map::tile_center(20, 8)).unwrap();
    let both = vec![b0, b1];
    w.step(&[Command::Produce {
        buildings: both.clone(),
        class: CLASS_PIKEMAN,
        amount: 5,
    }]);
    // 5 единиц раскладываются 3/2: первая — в первое здание списка.
    assert_eq!(orders(&w, b0)[0].1, 3);
    assert_eq!(orders(&w, b1)[0].1, 2);
    w.step(&[Command::CancelProduce {
        buildings: both,
        class: CLASS_PIKEMAN,
        amount: 1,
    }]);
    assert_eq!(orders(&w, b0)[0].1, 2, "отмена бьёт по длинной очереди");
    assert_eq!(orders(&w, b1)[0].1, 2);
}

/// Здание с бесконечным приказом на этот же класс исключается из раскладки
/// целиком (`bcurinfinite`, unit.script:10400-10416).
#[test]
fn building_with_infinite_order_is_skipped() {
    let mut w = World::new(1, Map::open(64, 64), m1_classes())
        .with_building_classes(vec![barracks(), store()]);
    rich(&mut w);
    let b0 = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    let b1 = w.place_building(0, 0, Map::tile_center(20, 8)).unwrap();
    w.step(&[produce(b0, CLASS_PIKEMAN, INFINITE)]);
    w.step(&[Command::Produce {
        buildings: vec![b0, b1],
        class: CLASS_PIKEMAN,
        amount: 3,
    }]);
    assert_eq!(orders(&w, b0)[0].1, INFINITE);
    assert_eq!(orders(&w, b1)[0].1, 3);
    // Отмена: конечные кончились — второй проход снимает бесконечный
    // (unit.script:10478-10510).
    w.step(&[Command::CancelProduce {
        buildings: vec![b0, b1],
        class: CLASS_PIKEMAN,
        amount: 4,
    }]);
    assert!(orders(&w, b0).is_empty());
    assert!(orders(&w, b1).is_empty());
}

/// `amount <= -1` в команде = бесконечный приказ в `|amount|` зданий
/// (unit.script:10362-10366): Ctrl+Shift по двум казармам.
#[test]
fn negative_amount_sets_infinite_in_that_many_buildings() {
    let mut w = World::new(1, Map::open(64, 64), m1_classes())
        .with_building_classes(vec![barracks(), store()]);
    rich(&mut w);
    let b0 = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    let b1 = w.place_building(0, 0, Map::tile_center(20, 8)).unwrap();
    w.step(&[Command::Produce {
        buildings: vec![b0, b1],
        class: CLASS_PIKEMAN,
        amount: -2,
    }]);
    assert_eq!(orders(&w, b0)[0].1, INFINITE);
    assert_eq!(orders(&w, b1)[0].1, INFINITE);
}

/// Очередь из нескольких классов: тикает только слот 0
/// (doprogressorders.inc:120), готовая единица освобождает слот следующему.
#[test]
fn only_first_slot_progresses() {
    let (mut w, b) = world();
    w.step(&[produce(b, CLASS_PIKEMAN, 1), produce(b, CLASS_MUSKETEER, 1)]);
    for _ in 0..40 {
        w.step(&[]);
    }
    let os = orders(&w, b);
    assert_eq!(os[0], (CLASS_PIKEMAN, 1, 41));
    assert_eq!(os[1], (CLASS_MUSKETEER, 1, 0), "второй слот стоит");
    for _ in 0..50 {
        w.step(&[]);
    }
    assert_eq!(w.alive_count(), 1);
    assert_eq!(orders(&w, b), vec![(CLASS_MUSKETEER, 1, 1)]);
}

// ---- состояние: снапшот и хэш -----------------------------------------

/// Очередь найма — часть состояния мира: она попадает в снапшот и в
/// state-hash, а `load(save(w))` шагает бит-в-бит так же.
#[test]
fn queue_is_part_of_state_hash_and_snapshot() {
    let (mut w, b) = world();
    let empty = sim::snapshot::state_hash(&w);
    w.step(&[produce(b, CLASS_PIKEMAN, 2)]);
    assert_ne!(sim::snapshot::state_hash(&w), empty);

    let bytes = sim::snapshot::save(&w).unwrap();
    let mut restored = sim::snapshot::load(&bytes).unwrap();
    assert_eq!(
        sim::snapshot::state_hash(&restored),
        sim::snapshot::state_hash(&w)
    );
    for _ in 0..200 {
        w.step(&[]);
        restored.step(&[]);
    }
    assert_eq!(
        sim::snapshot::state_hash(&restored),
        sim::snapshot::state_hash(&w)
    );
    assert_eq!(w.alive_count(), 2);
    assert!(orders(&w, b).is_empty());
}

// ---- §13.9 разовый заказ перебивает цикл (баг владельца 8) -------------
//
// Владелец: «если в казарме идёт цикл найма пикинеров, а потом мы кликаем на
// найм барабанщика или офицера, то сначала наймётся офицер/барабанщик, а потом
// пикинеры продолжат». Приоритет тут НЕ по виду юнита (`bofficer` рядом с
// очередью в скриптах не встречается вовсе), а по ВИДУ ЗАКАЗА, и держится он
// одной ветвью оригинала — `doprogressorders.inc:292-313` с авторским
// комментарием (`:297`): «если заказано "бесконечное производство", то смотрим,
// нет ли других заказов, и переключаемся на следующий. А этот приказ кладём в
// конец списка приказов».

/// Классы юнитов, родившихся за ОДИН тик, в порядке появления. Смотрим на
/// наблюдаемое рождение, а не на раскладку слотов: порядок ячеек — деталь
/// реализации, а игрок видит, кто вышел из казармы и когда.
fn step_births(w: &mut World, cmds: &[Command]) -> Vec<u16> {
    let before: Vec<bool> = w.units.iter().map(|u| u.alive).collect();
    w.step(cmds);
    w.units
        .iter()
        .enumerate()
        .filter(|(i, u)| u.alive && !before.get(*i).copied().unwrap_or(false))
        .map(|(_, u)| u.class)
        .collect()
}

/// Сценарий владельца по тикам. Пикинёр — 90 тиков (`unit.script:636`),
/// офицер — 200 (`:1067`: 320 кадров × 20/32).
///
/// Цикл заказан на тике 1, офицер кликнут на тике 10 и встал В ХВОСТ
/// (`_unit_AddOrder` с `bDoFirst = False`, `unit.script:6051`), поэтому текущего
/// пикинёра он НЕ перебивает: ждёт не дольше одного `buildtime`.
///
/// * 90 — рождается пикинёр, цикл уходит в хвост, голову получает офицер;
/// * 290 = 90 + 200 — рождается офицер;
/// * 380 = 290 + 90 — цикл продолжился и выдал второго пикинёра.
#[test]
fn a_one_shot_order_outruns_the_running_cycle() {
    let (mut w, b) = world();
    let mut born: Vec<(u32, u16)> = Vec::new();
    let mut queue_at_90 = Vec::new();
    let mut res_11 = [0i64; NUM_RESOURCES];
    let mut res_289 = res_11;
    let mut res_290 = res_11;
    let mut res_291 = res_11;
    for tick in 1..=400u32 {
        let cmds: Vec<Command> = match tick {
            1 => vec![produce(b, CLASS_PIKEMAN, INFINITE)],
            10 => vec![produce(b, CLASS_OFFICER, 1)],
            _ => Vec::new(),
        };
        for class in step_births(&mut w, &cmds) {
            born.push((tick, class));
        }
        match tick {
            11 => res_11 = w.resources(0),
            90 => queue_at_90 = orders(&w, b),
            289 => res_289 = w.resources(0),
            290 => res_290 = w.resources(0),
            291 => res_291 = w.resources(0),
            _ => {}
        }
    }
    assert_eq!(
        born,
        vec![
            (90, CLASS_PIKEMAN),
            (290, CLASS_OFFICER),
            (380, CLASS_PIKEMAN)
        ],
        "офицер выходит между единицами цикла, цикл продолжается сам"
    );
    // Цикл вернулся в ХВОСТ и начал с чистого листа: `progress := 0` ставится
    // ДО копии в конец (doprogressorders.inc:275 перед :310), поэтому ни
    // прогресс не переносится, ни место в очереди не теряется.
    assert_eq!(
        queue_at_90,
        vec![(CLASS_OFFICER, 1, 0), (CLASS_PIKEMAN, INFINITE, 0)],
        "после рождения голова у офицера, цикл — в хвосте с нулевым прогрессом"
    );
    // Пока строится офицер, казна не шевелится: конечный заказ оплачен вперёд
    // на клике (unit.script:6045-6049), а цикл в хвосте не платит вовсе — он
    // берёт цену в НАЧАЛЕ своей единицы (doprogressorders.inc:210-211).
    assert_eq!(res_289, res_11, "за ту же единицу второй раз не платим");
    assert_eq!(res_290, res_11, "рождение офицера само по себе не стоит");
    assert_eq!(
        res_290[RES_FOOD as usize] - res_291[RES_FOOD as usize],
        25,
        "цикл снова во главе — списана цена ровно одного пикинёра"
    );
}

/// То же правило с другой стороны: вперёд лезет не «офицер», а РАЗОВЫЙ заказ.
/// Цикл офицеров (200 тиков) и разовый пикинёр (90) — вклинивается пикинёр,
/// потому что в хвост уходит именно бесконечный приказ.
///
/// 200 — офицер цикла, 290 = 200 + 90 — вклинившийся пикинёр,
/// 490 = 290 + 200 — цикл офицеров продолжился.
#[test]
fn the_queue_jump_is_by_order_kind_not_by_unit_kind() {
    let (mut w, b) = world();
    let mut born: Vec<(u32, u16)> = Vec::new();
    for tick in 1..=500u32 {
        let cmds: Vec<Command> = match tick {
            1 => vec![produce(b, CLASS_OFFICER, INFINITE)],
            10 => vec![produce(b, CLASS_PIKEMAN, 1)],
            _ => Vec::new(),
        };
        for class in step_births(&mut w, &cmds) {
            born.push((tick, class));
        }
    }
    assert_eq!(
        born,
        vec![
            (200, CLASS_OFFICER),
            (290, CLASS_PIKEMAN),
            (490, CLASS_OFFICER)
        ],
        "в хвост уходит бесконечный приказ, кем бы он ни был"
    );
}

/// Мир с казармой, умеющей нанимать `m1` плюс `n` синтетических копий
/// пикинёра: копии нужны, чтобы занять слоты очереди РАЗНЫМИ классами
/// (одинаковые сливаются в один слот, unit.script:6008). Возвращает индексы
/// копий.
fn world_with_clones(n: usize) -> (World, BuildingId, Vec<u16>) {
    let mut classes = m1_classes();
    let first = classes.len() as u16;
    for i in 0..n {
        let mut c = classes[CLASS_PIKEMAN as usize].clone();
        c.sid = format!("clone{i}");
        classes.push(c);
    }
    let mut bc = barracks();
    bc.produces = (0..classes.len())
        .map(|i| ProduceEntry::new(i as u16, 0, 0))
        .collect();
    let mut w = World::new(1, Map::open(64, 64), classes).with_building_classes(vec![bc]);
    rich(&mut w);
    let b = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    (w, b, (first..first + n as u16).collect())
}

/// Гейт `lastInd > 0` (`doprogressorders.inc:308`): ротация ищет ПЕРВЫЙ
/// свободный слот, а при полной очереди из 12 (`gc_obj_MaxOrderCount`,
/// dmscript.global:113) цикл `:300-307` не находит ни одного
/// `gc_obj_order_type_none` и оставляет объявленный ноль — ротации нет.
///
/// Следствие, которое и проверяем: цикл во главе ПОЛНОЙ очереди держит здание
/// дальше, остальные одиннадцать заказов не двигаются с места.
#[test]
fn a_full_queue_freezes_the_cycle_at_the_head() {
    let (mut w, b, clones) = world_with_clones(11);
    // Слот 0 — цикл, слоты 1..11 — по заказу каждой копии: очередь полна.
    w.step(&[produce(b, CLASS_PIKEMAN, INFINITE)]);
    for c in &clones {
        w.step(&[produce(b, *c, 1)]);
    }
    assert_eq!(orders(&w, b).len(), MAX_ORDERS, "очередь занята целиком");
    let mut born: Vec<u16> = Vec::new();
    for _ in 0..400 {
        born.extend(step_births(&mut w, &[]));
    }
    assert_eq!(
        born,
        vec![CLASS_PIKEMAN; 4],
        "рождается только цикл: 400 тиков по 90 — четыре пикинёра"
    );
    let q = orders(&w, b);
    assert_eq!(q.len(), MAX_ORDERS, "ни один заказ не ушёл и не добавился");
    assert_eq!(
        (q[0].0, q[0].1),
        (CLASS_PIKEMAN, INFINITE),
        "цикл не сдвинулся с головы"
    );
    assert!(
        q[1..].iter().all(|o| o.2 == 0),
        "остальные одиннадцать не начинали строиться"
    );
}

/// Тот же мир, но занято 11 слотов из 12: свободный есть, `lastInd = 11 > 0`,
/// ротация работает — цикл уступает голову следующему заказу.
#[test]
fn one_free_slot_is_enough_for_the_cycle_to_yield() {
    let (mut w, b, clones) = world_with_clones(11);
    w.step(&[produce(b, CLASS_PIKEMAN, INFINITE)]);
    for c in &clones[..10] {
        w.step(&[produce(b, *c, 1)]);
    }
    assert_eq!(orders(&w, b).len(), MAX_ORDERS - 1, "один слот свободен");
    let mut born: Vec<u16> = Vec::new();
    for _ in 0..200 {
        born.extend(step_births(&mut w, &[]));
    }
    assert_eq!(
        born,
        vec![CLASS_PIKEMAN, clones[0]],
        "после единицы цикла голову получил следующий заказ"
    );
    assert_eq!(
        orders(&w, b).last().map(|o| (o.0, o.1)),
        Some((CLASS_PIKEMAN, INFINITE)),
        "цикл встал в хвост"
    );
}

#[test]
fn repeated_single_infinite_order_distributes_then_stops_and_cancels_one() {
    let (mut w, b0) = peasant_world();
    let bclass = w.building(b0).unwrap().class;
    let class = CLASS_PEASANT;
    let b1 = w
        .place_building(0, bclass, Map::tile_center(35, 35))
        .unwrap();
    let command = Command::Produce {
        buildings: vec![b0, b1],
        class,
        amount: -1,
    };
    w.step(std::slice::from_ref(&command));
    assert_eq!(orders(&w, b0)[0].1, INFINITE);
    assert!(orders(&w, b1).is_empty());
    w.step(std::slice::from_ref(&command));
    assert_eq!(orders(&w, b1)[0].1, INFINITE);
    w.step(&[command]);
    assert_eq!((orders(&w, b0).len(), orders(&w, b1).len()), (1, 1));
    w.step(&[Command::CancelProduce {
        buildings: vec![b0, b1],
        class,
        amount: 1,
    }]);
    assert!(orders(&w, b0).is_empty());
    assert_eq!(orders(&w, b1)[0].1, INFINITE);
}
