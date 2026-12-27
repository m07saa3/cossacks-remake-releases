//! Лимит населения (`sim.population-limit`, спека `docs/spec/population-limit.md`):
//! потолок `gPlayer[pl].farm`, счётчик `counter.farmused`, опция карты
//! «лимит» и гейт тика производства `bFarmOk` (doprogressorders.inc:142, 205).
//!
//! Планка сверки — **data**: каждое число берётся из оригинала со ссылкой
//! `файл:строка` (пути от `data\` Steam-копии), допуск ноль.

use sim::building::{BuildingClass, BuildingId, Footprint};
use sim::class::{UnitClass, NUM_KINDS};
use sim::economy::RES_GOLD;
use sim::population::{self, MAP_LIMITS, MAP_LIMIT_COUNT};
use sim::production::{ProduceEntry, COST_PERCENT_BASE};
use sim::{Command, Fx, Map, World, NUM_RESOURCES};

// ---- строительные леса --------------------------------------------------

fn unit_class(sid: &str, build_ticks: u32, price: [i64; NUM_RESOURCES]) -> UnitClass {
    UnitClass {
        sid: sid.into(),
        maxhp: 100,
        speed: Fx::ONE,
        radius: Fx::ONE / 4,
        protection: [0; NUM_KINDS],
        price,
        weapon: None,
        build_ticks,
        cost_percent: COST_PERCENT_BASE,
        fishing: Default::default(),
        mercenary: false,
        usage: 0,
        aiforce: 0,
        shield: 0,
        material: sim::class::MATERIAL_BODY,
        kmask: sim::class::mmask(sim::class::MATERIAL_BODY),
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
    }
}

/// Здание с заданным `objprop.farm`.
fn dwelling(sid: &str, farm: u32) -> BuildingClass {
    let mut c = BuildingClass::simple(sid, 5_000, Footprint::rect(2, 2));
    c.farm = farm;
    c
}

/// Реальные классы зданий из `extracted/buildings.ron`; None — экстрактор ещё
/// не гонялся (тест тогда пропускается).
fn real_buildings() -> Option<Vec<BuildingClass>> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/buildings.ron");
    match sim::classgen::BuildingDb::load(&path) {
        Ok(db) => Some(sim::classgen::build_buildings(&db)),
        Err(_) => {
            eprintln!("skip: {} не сгенерирован", path.display());
            None
        }
    }
}

fn produce(b: BuildingId, class: u16, amount: i32) -> Command {
    Command::Produce {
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

// ---- данные оригинала (планка data) -------------------------------------

/// Все 11 присваиваний `objprop.farm` оригинала, доехавшие до ПРОДУКТА —
/// реальных классов из `extracted/buildings.ron`.
///
/// | здание | нация | `farm` | ссылка |
/// |---|---|---:|---|
/// | `<csid>cen` | по умолчанию | 100 | unit.script:2375 |
/// | `<csid>cen` | rus | 75 | unit.script:2383 |
/// | `<csid>cen` | ukr | 200 | unit.script:2387 |
/// | `<csid>cen` | alg | 50 | unit.script:2396 |
/// | `<csid>hou` | все | 25 | unit.script:2404 |
/// | `<csid>bar` | по умолчанию | 150 | unit.script:2473 |
/// | `<csid>bar` | rus | 25 | unit.script:2477 |
/// | `<csid>bar` | ukr | 75 | unit.script:2481 |
/// | `<csid>bar` | tur, alg | 50 | unit.script:2485 |
/// | `<csid>ba2` | по умолчанию | 250 | unit.script:2494 |
/// | `<csid>ba2` | sco | 150 | unit.script:2498 |
///
/// Список исчерпывающий: во всём дереве скриптов `objprop.farm :=`
/// встречается ровно 11 раз, все — между unit.script:2375 и :2498.
///
/// Зданий с ненулевым `farm` — **89**, а не «24 нации × 4 типа = 96»:
/// * сценарная нация `mis` национальных зданий не имеет вовсе — её ростер
///   короткий (country.script:2612-2637), а блок при `incid = mis` не
///   исполняется (`if (not mis)`, unit.script:2103): минус 4;
/// * казарм XVIII века нет у Турции, Алжира и Украины
///   (`if (not tur) and (not alg) and (not ukr)`, country.script:2832-2833):
///   минус 3.
///
/// До ключа (нация, sid) справочник считал `mis*` и `ukrba2` объектами —
/// отсюда прежние 96 (пакет Я1б).
#[test]
fn real_farm_values_come_from_unit_script() {
    let Some(buildings) = real_buildings() else {
        return;
    };
    let with_farm: Vec<&BuildingClass> = buildings.iter().filter(|b| b.farm > 0).collect();
    assert_eq!(with_farm.len(), 89, "23 нации × cen/hou/bar плюс 20 × ba2");
    for sid in [
        "miscen", "mishou", "misbar", "misba2", "ukrba2", "turba2", "algba2",
    ] {
        assert!(
            sim::classgen::building_index(&buildings, sid).is_none(),
            "{sid} не объект игры, а призрак метки"
        );
    }

    let expect = |sid: &str| -> u32 {
        let csid = &sid[..3];
        match &sid[3..] {
            // ратуша: 100, кроме rus/ukr/alg (unit.script:2375, 2383, 2387, 2396)
            "cen" => match csid {
                "rus" => 75,
                "ukr" => 200,
                "alg" => 50,
                _ => 100,
            },
            // дом: 25 у всех наций (unit.script:2404; `25{15}` — старое
            // значение закомментировано, берём 25)
            "hou" => 25,
            // казармы XVII в. (unit.script:2473, 2477, 2481, 2485; у sco ветка
            // `case` есть, но farm она не трогает — :2487-2489)
            "bar" => match csid {
                "rus" => 25,
                "ukr" => 75,
                "tur" | "alg" => 50,
                _ => 150,
            },
            // казармы XVIII в. (unit.script:2494, 2498)
            "ba2" => match csid {
                "sco" => 150,
                _ => 250,
            },
            other => panic!("жильё даёт неожиданный тип здания: {csid}{other}"),
        }
    };
    for b in &with_farm {
        assert_eq!(b.farm, expect(&b.sid), "{}", b.sid);
    }

    // Ни одно другое здание жилья не даёт: ни артдепо, ни склад, ни мельница,
    // ни стена — присваиваний `objprop.farm` вне 2375-2498 нет.
    for sid in ["ausart", "eursto", "eurmil", "ausdip", "eurswa", "eurtow"] {
        let i = sim::classgen::building_index(&buildings, sid).expect(sid);
        assert_eq!(buildings[i as usize].farm, 0, "{sid}");
    }
}

/// Значения опции карты `limit` — `gc_mapsettings_limit_1..8`
/// (dmscript.global:1090-1097); опция 0 = «без лимита»
/// (gui/menu.inc/initmapsettings.inc:27), `gc_mapsettings_limit_count = 8`
/// (dmscript.global:1098).
#[test]
fn map_limit_values_match_dmscript() {
    assert_eq!(MAP_LIMITS, [500, 750, 1000, 1500, 2200, 3000, 5000, 8000]);
    assert_eq!(MAP_LIMIT_COUNT, 8);
    assert_eq!(population::map_limit(0), None);
    for (i, v) in MAP_LIMITS.iter().enumerate() {
        assert_eq!(population::map_limit(i as u8 + 1), Some(*v));
    }
    // Вне 0..8 — ветки `case` нет, значит лимита нет (doprogressorders.inc:143-151).
    assert_eq!(population::map_limit(9), None);
    assert_eq!(population::map_limit(255), None);
}

/// Проверочные комбинации спеки §8 на РЕАЛЬНЫХ классах: потолок — чистая
/// сумма `objprop.farm` по достроенным зданиям, базового слагаемого нет
/// (`player.farm := 0`, player.script:114; `+=` — unit.script:3805).
#[test]
fn real_caps_of_reference_layouts() {
    let Some(buildings) = real_buildings() else {
        return;
    };
    let idx = |sid: &str| sim::classgen::building_index(&buildings, sid).expect(sid);
    let mut w = World::new(1, Map::open(160, 160), vec![unit_class("pea", 1, [0; 6])])
        .with_building_classes(buildings.clone());

    // Пусто: потолка нет вовсе (player.script:114).
    assert_eq!(population::cap(&w, 0), 0);

    let mut x = 4;
    let put = |w: &mut World, sid: &str, owner: u8, x: &mut i32| {
        let id = w
            .place_building(
                owner,
                idx(sid),
                Map::tile_center(*x, 8 + 20 * i32::from(owner)),
            )
            .expect(sid);
        *x += 12;
        id
    };

    // aus: ратуша 100 → +4 дома 200 → +bar 350 → +ba2 600.
    put(&mut w, "auscen", 0, &mut x);
    assert_eq!(population::cap(&w, 0), 100);
    for _ in 0..4 {
        put(&mut w, "aushou", 0, &mut x);
    }
    assert_eq!(population::cap(&w, 0), 200);
    put(&mut w, "ausbar", 0, &mut x);
    assert_eq!(population::cap(&w, 0), 350);
    put(&mut w, "ausba2", 0, &mut x);
    assert_eq!(population::cap(&w, 0), 600);

    // Потолок — свойство ИГРОКА: у второго он свой.
    assert_eq!(population::cap(&w, 1), 0);
    let mut x2 = 4;
    put(&mut w, "ukrcen", 1, &mut x2);
    put(&mut w, "ukrbar", 1, &mut x2);
    assert_eq!(population::cap(&w, 1), 275, "ukr: 200 + 75");
    // `ba2` у ukr, tur, alg нет в наборе нации (country.script:2832-2833) —
    // потолок из казарм XVIII в. они не набирают.
    for csid in ["ukr", "tur", "alg"] {
        let n = sim::nation::build(sim::nation::cid_by_sid(csid).unwrap());
        assert!(!n.is_member(&format!("{csid}ba2")), "{csid}ba2");
    }

    // rus: 75 + 25 = 100; sco: 100 + 150 + 150 = 400; alg: 50 + 50 = 100.
    let mut check = |csid: &str, owner: u8, want: i64, ba2: bool| {
        let mut x = 4;
        put(&mut w, &format!("{csid}cen"), owner, &mut x);
        put(&mut w, &format!("{csid}bar"), owner, &mut x);
        if ba2 {
            put(&mut w, &format!("{csid}ba2"), owner, &mut x);
        }
        assert_eq!(population::cap(&w, owner), want, "{csid}");
    };
    check("rus", 2, 100, false);
    check("sco", 3, 400, true);
    check("alg", 4, 100, false);
}

// ---- потолок ------------------------------------------------------------

/// Фундамент потолок НЕ поднимает: `farm` складывается при достройке
/// (unit.script:3800-3805, building.inc/ontagstates.inc:134-138), а закладка
/// идёт с `bbuilt = False` (building.inc/initial.inc:194). Потеря здания
/// вычитает ровно ту же величину (unit.script:3890-3891).
#[test]
fn foundation_gives_nothing_finished_gives_farm_demolition_takes_it_back() {
    let hou = dwelling("aushou", 25); // unit.script:2404
    let mut w = World::new(1, Map::open(64, 64), vec![unit_class("pea", 1, [0; 6])])
        .with_building_classes(vec![hou]);
    let f = w.place_foundation(0, 0, Map::tile_center(8, 8)).unwrap();
    assert_eq!(population::farm(&w, 0), 0, "фундамент жилья не даёт");
    let a = w.place_building(0, 0, Map::tile_center(20, 8)).unwrap();
    assert_eq!(population::farm(&w, 0), 25);
    let b = w.place_building(0, 0, Map::tile_center(32, 8)).unwrap();
    assert_eq!(population::farm(&w, 0), 50);
    w.demolish_building(b);
    assert_eq!(population::farm(&w, 0), 25, "снос вернул потолок");
    w.demolish_building(a);
    w.demolish_building(f);
    assert_eq!(population::farm(&w, 0), 0);
}

/// Цена в населении — ровно 1 за любой объект с `bbuilding = False`
/// (`counter.farmused += 1`, unit.script:3816-3819), без весов: крестьянин,
/// офицер, барабанщик, пушка и корабль стоят одинаково. Здания не считаются
/// вовсе (ветка `else` там же, :3823-3824).
#[test]
fn every_non_building_costs_exactly_one_place() {
    let classes = vec![
        unit_class("peasant", 1, [0; 6]),
        unit_class("officer", 1, [0; 6]),
        unit_class("drummer", 1, [0; 6]),
        unit_class("cannon", 1, [0; 6]),
        unit_class("frigate", 1, [0; 6]),
    ];
    let mut w = World::new(1, Map::open(64, 64), classes)
        .with_building_classes(vec![dwelling("auscen", 100)]);
    assert_eq!(population::used(&w, 0), 0);
    for (i, c) in (0..5u16).enumerate() {
        w.spawn(0, c, Map::tile_center(4 + i as i32 * 3, 4));
        assert_eq!(population::used(&w, 0), i as i64 + 1);
    }
    // Здание места не занимает.
    w.place_building(0, 0, Map::tile_center(30, 30)).unwrap();
    assert_eq!(population::used(&w, 0), 5);
    // Счётчик — на игрока: чужие юниты не считаются.
    w.spawn(1, 0, Map::tile_center(40, 40));
    assert_eq!(population::used(&w, 0), 5);
    assert_eq!(population::used(&w, 1), 1);
    // Смерть освобождает место (unit.script:3969-3972).
    let victim = sim::UnitId {
        index: 0,
        generation: w.units[0].generation,
    };
    w.kill(victim);
    assert_eq!(population::used(&w, 0), 4);
}

// ---- гейт тика ----------------------------------------------------------

/// Мир «казарма + N домов»: класс здания 0 — казарма без жилья, класс 1 — дом
/// на 25 мест (unit.script:2404).
fn barracks_world(build_ticks: u32, price: [i64; NUM_RESOURCES]) -> (World, BuildingId) {
    let mut bar = BuildingClass::simple("ausbar", 2_000, Footprint::rect(2, 2));
    bar.farm = 0; // казарма в этих тестах жилья не даёт: потолок задаётся домами
    bar.produces = vec![ProduceEntry::new(0, 0, 0)];
    let mut w = World::new(
        1,
        Map::open(96, 96),
        vec![unit_class("pikeman", build_ticks, price)],
    )
    .with_building_classes(vec![bar, dwelling("aushou", 25)]);
    w.set_resources(0, [100_000; NUM_RESOURCES]);
    let b = w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    (w, b)
}

/// Гейт `bFarmOk` строгий (`farmused < farm`, doprogressorders.inc:142) и
/// стоит НЕ на заказе, а на тике: `_unit_ProduceUnit` население не смотрит
/// вовсе, поэтому заказ ставится, ресурсы списываются и НЕ возвращаются, а
/// прогресс не растёт ни на тик (doprogressorders.inc:205, спека §7.2).
#[test]
fn gate_stops_the_tick_not_the_order_and_never_refunds() {
    let (mut w, b) = barracks_world(2, [0, 0, 0, 10, 0, 0]);
    // Потолок 0: ни одного дома.
    assert_eq!(population::cap(&w, 0), 0);
    assert!(!population::ok(&w, 0));

    let before = w.resources(0);
    w.step(&[produce(b, 0, 3)]);
    // Заказ ПРИНЯТ и оплачен целиком (unit.script:6045-6050).
    assert_eq!(orders(&w, b), vec![(0, 3, 0)], "прогресс стоит на нуле");
    assert_eq!(
        before[RES_GOLD as usize] - w.resources(0)[RES_GOLD as usize],
        30
    );
    // Сколько ни тикай — ни прогресса, ни юнитов, ни возврата.
    for _ in 0..50 {
        w.step(&[]);
    }
    assert_eq!(orders(&w, b), vec![(0, 3, 0)]);
    assert_eq!(w.alive_by_owner(0), 0);
    assert_eq!(
        before[RES_GOLD as usize] - w.resources(0)[RES_GOLD as usize],
        30,
        "ресурсы за стоящий заказ не возвращаются"
    );

    // Достроили дом — гейт открылся со следующего тика, очередь пошла с того
    // же прогресса (то есть с нуля, на гейте он и был нулём).
    w.place_building(0, 1, Map::tile_center(30, 8)).unwrap();
    assert_eq!(population::cap(&w, 0), 25);
    for _ in 0..2 {
        w.step(&[]);
    }
    assert_eq!(w.alive_by_owner(0), 1);
    assert_eq!(orders(&w, b), vec![(0, 2, 0)]);
}

/// `farmused = farm` ровно — производство УЖЕ заблокировано (строгое `<`,
/// doprogressorders.inc:142). Один дом = 25 мест: 25-й юнит рождается, 26-й
/// не начинается.
#[test]
fn gate_blocks_at_exactly_full() {
    let (mut w, b) = barracks_world(1, [0; NUM_RESOURCES]);
    w.place_building(0, 1, Map::tile_center(30, 8)).unwrap();
    assert_eq!(population::cap(&w, 0), 25);

    w.step(&[produce(b, 0, 30)]);
    for _ in 0..60 {
        w.step(&[]);
    }
    assert_eq!(w.alive_by_owner(0), 25, "ровно потолок");
    assert_eq!(population::used(&w, 0), 25);
    assert!(!population::ok(&w, 0), "farmused = farm уже блокирует");
    assert_eq!(orders(&w, b), vec![(0, 5, 0)], "остаток заказа висит");

    // Второй дом поднимает потолок до 50 — очередь доигрывает остаток.
    w.place_building(0, 1, Map::tile_center(42, 8)).unwrap();
    for _ in 0..10 {
        w.step(&[]);
    }
    assert_eq!(w.alive_by_owner(0), 30);
    assert!(orders(&w, b).is_empty());
}

/// Потолок НИЖЕ населения — легальное состояние (спека §7.5): снос дома не
/// убивает никого, `farm` просто уменьшается (unit.script:3890-3891), а
/// производство встаёт, пока население не упадёт ниже потолка.
#[test]
fn cap_below_population_is_legal() {
    let (mut w, b) = barracks_world(1, [0; NUM_RESOURCES]);
    let h1 = w.place_building(0, 1, Map::tile_center(30, 8)).unwrap();
    w.place_building(0, 1, Map::tile_center(42, 8)).unwrap();
    assert_eq!(population::cap(&w, 0), 50);

    w.step(&[produce(b, 0, 40)]);
    for _ in 0..60 {
        w.step(&[]);
    }
    assert_eq!(w.alive_by_owner(0), 40);

    // Снесли дом: 40 живых при потолке 25.
    w.demolish_building(h1);
    assert_eq!(population::cap(&w, 0), 25);
    assert_eq!(population::used(&w, 0), 40);
    assert!(!population::ok(&w, 0));
    let alive_before = w.alive_by_owner(0);
    w.step(&[produce(b, 0, 5)]);
    for _ in 0..20 {
        w.step(&[]);
    }
    assert_eq!(
        w.alive_by_owner(0),
        alive_before,
        "никто не погиб и не родился"
    );

    // Убили 16 юнитов — 24 < 25, производство пошло снова.
    let ids: Vec<sim::UnitId> = w
        .units
        .iter()
        .enumerate()
        .filter(|(_, u)| u.alive)
        .take(16)
        .map(|(i, u)| sim::UnitId {
            index: i as u32,
            generation: u.generation,
        })
        .collect();
    for id in ids {
        w.kill(id);
    }
    assert_eq!(population::used(&w, 0), 24);
    assert!(population::ok(&w, 0));
    w.step(&[]);
    w.step(&[]);
    assert_eq!(population::used(&w, 0), 25);
}

// ---- опция карты --------------------------------------------------------

/// Опция карты режет потолок КАЖДОГО игрока: `Min(farm, gc_mapsettings_limit_N)`
/// (doprogressorders.inc:143-151). При опции 0 потолок = `farm`
/// (gui/menu.inc/initmapsettings.inc:27).
#[test]
fn map_limit_option_clips_every_player() {
    let mut w = World::new(1, Map::open(256, 256), vec![unit_class("pea", 1, [0; 6])])
        .with_building_classes(vec![dwelling("auscen", 100), dwelling("aushou", 25)]);
    assert_eq!(w.population_limit(), 0, "по умолчанию лимита нет");

    // aus: ратуша + 20 домов = 100 + 500 = 600 (спека §8).
    w.place_building(0, 0, Map::tile_center(8, 8)).unwrap();
    for i in 0..20 {
        w.place_building(0, 1, Map::tile_center(8 + 6 * (i % 10), 20 + 6 * (i / 10)))
            .unwrap();
    }
    assert_eq!(population::farm(&w, 0), 600);
    assert_eq!(population::cap(&w, 0), 600);

    // limit = 1 → Min(600, 500) = 500.
    w.set_population_limit(1);
    assert_eq!(population::cap(&w, 0), 500);
    // Остальные семь значений выше 600 — потолок остаётся 600.
    for opt in 2..=MAP_LIMIT_COUNT {
        w.set_population_limit(opt);
        assert_eq!(
            population::cap(&w, 0),
            600.min(MAP_LIMITS[opt as usize - 1]),
            "опция {opt}"
        );
    }
    w.set_population_limit(0);
    assert_eq!(population::cap(&w, 0), 600);

    // На игрока, а не на карту: у второго игрока свой (нулевой) потолок.
    w.set_population_limit(1);
    assert_eq!(population::cap(&w, 1), 0);

    // Значение вне 0..8 не принимается (лишней ветки `case` в оригинале нет).
    w.set_population_limit(9);
    assert_eq!(w.population_limit(), 1);
}

/// Опция карты — часть состояния мира, значит снапшота и state-hash:
/// она меняет решение симуляции, а не только картинку.
#[test]
fn map_limit_option_is_part_of_snapshot_and_state_hash() {
    let mut w = World::new(1, Map::open(16, 16), vec![unit_class("pea", 1, [0; 6])]);
    let zero = sim::snapshot::state_hash(&w);
    w.set_population_limit(3);
    let three = sim::snapshot::state_hash(&w);
    assert_ne!(zero, three);

    let bytes = sim::snapshot::save(&w).unwrap();
    let restored = sim::snapshot::load(&bytes).unwrap();
    assert_eq!(restored.population_limit(), 3);
    assert_eq!(sim::snapshot::state_hash(&restored), three);
}

/// Опция матча обязана ехать в РЕПЛЕЕ рядом с `seed` и `map`: иначе матч с
/// лимитом переиграется без лимита, и расхождение будет молчаливым — самый
/// дорогой сорт поломки детерминизма.
///
/// Проверка НАБЛЮДАЕМАЯ, а не «поле сериализовалось»: потолок из домов 600,
/// заказ 600 юнитов. Без опции рождаются все 600, при `limit = 1`
/// (`gc_mapsettings_limit_1 = 500`, dmscript.global:1090) гейт `bFarmOk`
/// (doprogressorders.inc:142-151) останавливает производство на 500-м. Круг
/// через байты обязан сохранить и опцию, и финальный hash.
#[test]
fn map_limit_option_survives_the_replay_round_trip() {
    // Казарма (класс здания 0) + дома (класс 1, 25 мест, unit.script:2404):
    // 24 дома = потолок 600.
    let mut bar = BuildingClass::simple("ausbar", 2_000, Footprint::rect(2, 2));
    bar.produces = vec![ProduceEntry::new(0, 0, 0)];
    let building_classes = vec![bar, dwelling("aushou", 25)];

    let mut commands: Vec<(u64, Command)> = vec![(
        0,
        Command::PlaceBuilding {
            owner: 0,
            class: 0,
            pos: Map::tile_center(6, 6),
        },
    )];
    for i in 0..24 {
        commands.push((
            0,
            Command::PlaceBuilding {
                owner: 0,
                class: 1,
                pos: Map::tile_center(6 + 6 * (i % 8), 20 + 6 * (i / 8)),
            },
        ));
    }
    // Заказ больше MAX_BATCH за раз не принимается (production::MAX_BATCH):
    // шесть команд по 100 сливаются в один слот очереди.
    for t in 1..=6u64 {
        commands.push((
            t,
            Command::Produce {
                buildings: vec![BuildingId {
                    index: 0,
                    generation: 0,
                }],
                class: 0,
                amount: 100,
            },
        ));
    }

    let mut r = sim::Replay {
        version: sim::replay::REPLAY_VERSION,
        seed: 7,
        map: Map::open(96, 96),
        classes: vec![unit_class("pikeman", 1, [0; NUM_RESOURCES])],
        building_classes,
        nodes: Vec::new(),
        decor: Vec::new(),
        upgrades: Vec::new(),
        upgrade_effects: Vec::new(),
        nations: Vec::new(),
        teams: Vec::new(),
        start_resources: vec![[1_000_000; NUM_RESOURCES]],
        start: None,
        population_limit: 0,
        balloon: 0,
        difficulty: 1,
        famine: false,
        peacetime: 0,
        cannons: 0,
        marketdip: 0,
        capture: 0,
        map_options: sim::MapOptions::default(),
        ticks: 800,
        commands,
        expected_hash: 0,
    };

    // Без опции: потолок = сумма по домам, заказ отрабатывает целиком.
    let w0 = r.run_with(|_, _| {});
    assert_eq!(w0.population_limit(), 0);
    assert_eq!(population::cap(&w0, 0), 600);
    assert_eq!(w0.alive_by_owner(0), 600);
    let hash0 = sim::snapshot::state_hash(&w0);

    // С опцией: она едет в мир из реплея и реально режет производство.
    r.population_limit = 1;
    let w1 = r.run_with(|_, _| {});
    assert_eq!(w1.population_limit(), 1);
    assert_eq!(population::cap(&w1, 0), 500, "Min(600, 500)");
    assert_eq!(w1.alive_by_owner(0), 500, "гейт остановил на потолке опции");
    assert!(!population::ok(&w1, 0));
    let hash1 = sim::snapshot::state_hash(&w1);
    assert_ne!(hash0, hash1);

    // Круг через байты: опция на месте, прогон повторяется бит в бит.
    let bytes = r.encode().unwrap();
    let back = sim::Replay::decode(&bytes).unwrap();
    assert_eq!(back.population_limit, 1);
    assert_eq!(back.final_hash(), hash1);
}

/// Гейт населения в тике — часть детерминированного состояния: одинаковый
/// поток команд у двух миров даёт одинаковый state-hash, и он ОТЛИЧАЕТСЯ от
/// мира с другим потолком (гейт реально меняет ход симуляции).
#[test]
fn gate_changes_the_simulation_deterministically() {
    let run = |houses: i32| -> (u64, usize) {
        let (mut w, b) = barracks_world(1, [0; NUM_RESOURCES]);
        for i in 0..houses {
            w.place_building(0, 1, Map::tile_center(30 + 12 * i, 8))
                .unwrap();
        }
        w.step(&[produce(b, 0, 40)]);
        for _ in 0..60 {
            w.step(&[]);
        }
        (sim::snapshot::state_hash(&w), w.alive_by_owner(0))
    };
    let (h1, n1) = run(1);
    let (h1b, n1b) = run(1);
    assert_eq!((h1, n1), (h1b, n1b), "детерминизм");
    let (h2, n2) = run(2);
    assert_eq!((n1, n2), (25, 40));
    assert_ne!(h1, h2);
}
