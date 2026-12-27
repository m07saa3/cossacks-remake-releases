//! `sim.statistics` + монгольфьер: двенадцать счётчиков `TPlayerStatistics`
//! и флаг `bballoon`.
//!
//! Планка сверки — **data**: каждое число со ссылкой `файл:строка` на
//! Steam-копию (пути от `data\scripts\`), допуск ноль. Спека —
//! `docs/spec/match-frame-victory.md` §6, разбор — `docs/design/statistics.md`.

use sim::building::{BuildingClass, Footprint};
use sim::class::{UnitClass, NUM_KINDS, NUM_RESOURCES};
use sim::economy::{RES_FOOD, RES_GOLD, RES_STONE, RES_WOOD};
use sim::snapshot::{load, save, state_hash};
use sim::stats::SAMPLE_PERIOD;
use sim::upgrade::{balloon, upg_type, UpgradeDef};
use sim::{Command, Fx, Map, World};

// ---- строительный материал тестов ----------------------------------------

/// Юнит с заданными очками; статы неважны — счётчикам важны цена и `score`.
fn unit(sid: &str, score: i64, price: [i64; NUM_RESOURCES]) -> UnitClass {
    UnitClass {
        sid: sid.into(),
        maxhp: 100,
        speed: Fx::ONE,
        radius: Fx::ONE / 4,
        protection: [0; NUM_KINDS],
        price,
        weapon: None,
        build_ticks: 0,
        cost_percent: sim::production::COST_PERCENT_BASE,
        fishing: Default::default(),
        mercenary: false,
        usage: 23,
        aiforce: 0,
        unit_lock: 0,
        artind: -1,
        turn_step: Fx::from_num(11125) / 1000,
        move_turn_step: Fx::from_num(11125) / 1000,
        move_step_interval_ms: 25,
        bcapture: false,
        bartprepare: false,
        shot_cost: [0; NUM_RESOURCES],
        bturnoff: false,
        score,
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
    }
}

fn house(sid: &str, score: i64, price: [i64; NUM_RESOURCES]) -> BuildingClass {
    let mut c = BuildingClass::simple(sid, 1000, Footprint::rect(2, 2));
    c.score = score;
    c.price = price;
    c.buildtime = 100;
    c
}

fn world(classes: Vec<UnitClass>, buildings: Vec<BuildingClass>) -> World {
    let mut w = World::new(1, Map::open(64, 64), classes).with_building_classes(buildings);
    w.set_resources(0, [1_000_000; NUM_RESOURCES]);
    w.set_resources(1, [1_000_000; NUM_RESOURCES]);
    w
}

/// Ресурсная строка «только N золота» — цены апгрейдов академии такие и есть.
fn gold(n: i64) -> [i64; NUM_RESOURCES] {
    let mut p = [0i64; NUM_RESOURCES];
    p[RES_GOLD as usize] = n;
    p
}

// ---- §6: произведено и потеряно ------------------------------------------

/// `stat.produced[cid][id] += 1` при рождении юнита (unit.script:3814, гейт
/// `not bcaptured and not bcustom` :3813); `stat.killed` — при его гибели
/// (:3900, гейт `not bcaptured` :3899).
#[test]
fn born_unit_is_produced_and_dead_unit_is_lost() {
    let mut w = world(vec![unit("pikeman", 10, [0; NUM_RESOURCES])], Vec::new());
    let a = w.spawn(0, 0, Map::tile_center(10, 10));
    let b = w.spawn(0, 0, Map::tile_center(12, 10));
    assert_eq!(w.stat(0).produced_unit(0), 2);
    assert_eq!(w.stat(0).killed_unit(0), 0);
    assert_eq!(w.stat(0).produced_total(), 2);

    w.kill(a);
    assert_eq!(w.stat(0).produced_unit(0), 2, "произведено не убывает");
    assert_eq!(w.stat(0).killed_unit(0), 1);
    w.kill(b);
    assert_eq!(w.stat(0).killed_total(), 2);
    // Чужие счётчики не тронуты.
    assert_eq!(w.stat(1).produced_total(), 0);
    assert_eq!(w.stat(1).killed_total(), 0);
}

/// Здание попадает в `produced` ТОЛЬКО достроенным: при закладке фундамента
/// оригинал зовёт `_unit_AddObjToPlayerCounters(myHnd, False, …)`
/// (units/building.inc/initial.inc:194), и внешний гейт `(not bbuilding) or
/// bbuilt` (unit.script:3798) его отбрасывает; засчитывается оно тегом
/// «построено» (units/building.inc/ontagstates.inc:138).
#[test]
fn building_counts_as_produced_only_when_finished() {
    let price = [0, 90, 0, 0, 0, 0]; // цена дома, роль играет только сумма
    let mut w = world(
        vec![unit("peaaus", 20, [0; NUM_RESOURCES])],
        vec![house("eurhou", 15, price)],
    );
    let builders: Vec<_> = (0..4)
        .map(|i| w.spawn(0, 0, Map::tile_center(8 + i, 14)))
        .collect();
    w.step(&[Command::Construct {
        owner: 0,
        class: 0,
        pos: Map::tile_center(10, 10),
        builders: builders.clone(),
    }]);
    // Цена ушла в «потрачено на здания» СРАЗУ (unit.script:5745-5750), а
    // произведённым здание ещё не считается.
    assert_eq!(w.stat(0).res_on_buildings, price);
    assert_eq!(w.stat(0).produced_building(0), 0, "фундамент не считается");
    let before_score = w.scores(0);

    let id = *w
        .buildings
        .iter()
        .enumerate()
        .find(|(_, b)| b.alive)
        .map(|(i, _)| i)
        .as_ref()
        .expect("фундамент заложен");
    for _ in 0..4000 {
        w.step(&[]);
        if w.buildings[id].built {
            break;
        }
    }
    assert!(w.buildings[id].built, "дом обязан достроиться");
    assert_eq!(w.stat(0).produced_building(0), 1, "достроен — засчитан");
    assert_eq!(
        w.scores(0) - before_score,
        15,
        "очки за здание приходят с достройкой (unit.script:3840)"
    );

    // Снос достроенного здания — потеря; снос НЕДОСТРОЯ в статистику не идёт.
    let bid = sim::BuildingId {
        index: id as u32,
        generation: w.buildings[id].generation,
    };
    w.demolish_building(bid);
    assert_eq!(w.stat(0).killed_building(0), 1);

    let mut w2 = world(Vec::new(), vec![house("eurhou", 15, price)]);
    let f = w2.place_foundation(0, 0, Map::tile_center(20, 20)).unwrap();
    w2.demolish_building(f);
    assert_eq!(
        w2.stat(0).killed_building(0),
        0,
        "недострой не попадает ни в produced, ни в killed (unit.script:3884)"
    );
}

// ---- §6.1: очки ----------------------------------------------------------

/// Появление даёт `+score*1`, потеря — `−score*2`, результат клипается нулём
/// снизу (unit.script:3836-3841, 3940-3950).
#[test]
fn scores_grow_on_birth_and_fall_twice_as_fast_on_loss() {
    let mut w = world(vec![unit("reiter", 50, [0; NUM_RESOURCES])], Vec::new());
    let a = w.spawn(0, 0, Map::tile_center(10, 10));
    let b = w.spawn(0, 0, Map::tile_center(12, 10));
    assert_eq!(w.scores(0), 100, "два рейтара по 50 (unit.script:1426)");
    w.kill(a);
    assert_eq!(w.scores(0), 0, "потеря стоит вдвое: 100 − 50*2");
    w.kill(b);
    assert_eq!(w.scores(0), 0, "клип нулём снизу (unit.script:3949-3950)");
}

/// Премия убийце: `counter.scores += score*2` в момент, когда hp цели ушло в
/// ноль (miscext2.script:445). У жертвы при этом растёт `killed` и падают
/// очки — два РАЗНЫХ счётчика двух РАЗНЫХ игроков.
#[test]
fn killing_credits_the_killer_and_debits_the_victim() {
    let mut classes = sim::scenario::m1_classes();
    // Пикинёру хватает одного удара — так тик смерти предсказуем.
    classes[sim::scenario::CLASS_PIKEMAN as usize]
        .weapon
        .as_mut()
        .unwrap()
        .damage = 10_000;
    let mut w = World::new(7, Map::open(48, 48), classes);
    w.set_teams(&[1, 2]);
    let killer = w.spawn(0, sim::scenario::CLASS_PIKEMAN, Map::tile_center(10, 10));
    let victim = w.spawn(1, sim::scenario::CLASS_PIKEMAN, Map::tile_center(10, 11));
    // Рождение: по 10 очков каждому (unit.script:636).
    assert_eq!((w.scores(0), w.scores(1)), (10, 10));

    // Жертве запрещено отвечать: с пакета N-K5 оба находят друг друга на
    // ПЕРВОМ своём тике (`lastsearchenemy` при рождении нулевой,
    // `nothing.inc:171`), а урон 10000 у обоих — иначе это взаимный размен и
    // «убийца» тоже погибает. Тест про УЧЁТ убийства, а не про кто быстрее.
    w.step(&[Command::SearchEnemy {
        units: vec![victim],
        on: false,
    }]);
    for _ in 0..200 {
        w.step(&[]);
        if w.unit(victim).is_none() {
            break;
        }
    }
    assert!(w.unit(victim).is_none(), "жертва обязана погибнуть");
    assert!(w.unit(killer).is_some(), "убийца жив");
    assert_eq!(
        w.stat(1).killed_unit(sim::scenario::CLASS_PIKEMAN),
        1,
        "потеря записана ЖЕРТВЕ (unit.script:3900)"
    );
    assert_eq!(
        w.stat(0).killed_unit(sim::scenario::CLASS_PIKEMAN),
        0,
        "у убийцы «потерянных» не прибавилось: killed — это свои потери"
    );
    assert_eq!(
        w.scores(1),
        0,
        "жертва: 10 − 10*2 = −10, клип нулём (unit.script:3949)"
    );
    assert_eq!(
        w.scores(0),
        10 + 10 * 2,
        "убийца: своё рождение плюс премия score*2 (miscext2.script:445)"
    );
}

/// Захват: `produced`/`killed` НЕ двигаются (гейты `not bcaptured`,
/// unit.script:3813, 3899), а очки переезжают с коэффициентом 5 у ОБЕИХ
/// сторон (:3838, :3941) — спека §10.14.
#[test]
fn capture_moves_scores_but_not_produced_or_killed() {
    let mut gun = unit("cannon", 50, [0; NUM_RESOURCES]);
    gun.bcapture = true; // unit.script:1721
    gun.usage = 0;
    gun.artind = 0; // артиллерия: период проверки 0.475 с
    let mut soldier = unit("musketeer", 20, [0; NUM_RESOURCES]);
    soldier.usage = 21; // не крестьянин ⇒ bcancapture (unit.script:2094-2098)
    let mut w = world(vec![gun, soldier], Vec::new());
    let g = w.spawn(0, 0, Map::tile_center(20, 20));
    w.spawn(1, 1, Map::tile_center(23, 20)); // 3 тайла < 4.0125
    assert_eq!((w.scores(0), w.scores(1)), (50, 20));

    for _ in 0..60 {
        w.step(&[]);
        if w.unit(g).map(|u| u.owner) == Some(1) {
            break;
        }
    }
    assert_eq!(w.unit(g).map(|u| u.owner), Some(1), "орудие захвачено");
    assert_eq!(
        w.stat(0).killed_unit(0),
        0,
        "захват — не потеря: killed не растёт (unit.script:3899)"
    );
    assert_eq!(
        w.stat(1).produced_unit(0),
        0,
        "и не производство (unit.script:3813)"
    );
    assert_eq!(
        w.scores(0),
        0,
        "у прежнего владельца −score*5 = 50 − 250, клип нулём"
    );
    assert_eq!(
        w.scores(1),
        20 + 50 * 5,
        "новому владельцу +score*5 (unit.script:3838)"
    );
}

// ---- §6: ресурсные корзины ------------------------------------------------

/// `restotal` растёт сдачей ноши крестьянина (unit.script:9569) — ровно на ту
/// величину, что начислена игроку.
#[test]
fn delivered_load_grows_restotal() {
    let mut c = BuildingClass::simple("eursto", 10_000, Footprint::rect(2, 2));
    c.resource_base[RES_WOOD as usize] = true;
    c.clearance = 0;
    let mut w = World::new(11, Map::open(48, 48), sim::scenario::m1_classes())
        .with_building_classes(vec![c]);
    w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(14, 10), 1000);
    let p = w.spawn(0, sim::scenario::CLASS_PIKEMAN, Map::tile_center(13, 10));
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    for _ in 0..1200 {
        w.step(&[]);
        if w.resources(0)[RES_WOOD as usize] > 0 {
            break;
        }
    }
    let got = w.resources(0)[RES_WOOD as usize];
    assert!(got > 0, "ходка обязана завершиться");
    assert_eq!(
        w.stat(0).res_total[RES_WOOD as usize],
        got,
        "restotal обязан совпасть с начисленным (unit.script:9568-9569)"
    );
    // Остальные ресурсы нетронуты.
    assert_eq!(w.stat(0).res_total[RES_FOOD as usize], 0);
}

/// Доход шахты идёт в `restotal` той же строкой, что и начисление
/// (player.script:259-260).
#[test]
fn mine_income_grows_restotal() {
    let mut mine = BuildingClass::simple("eurgol", 5000, Footprint::rect(2, 2));
    mine.usage = sim::building::USAGE_MINE;
    mine.peasant_absorber = 5;
    mine.produce[RES_GOLD as usize] = 13; // unit.script:2319
    mine.clearance = 0;
    let mut w = world(vec![unit("peaaus", 20, [0; NUM_RESOURCES])], vec![mine]);
    w.set_resources(0, [0; NUM_RESOURCES]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let units: Vec<_> = (0..3)
        .map(|i| w.spawn(0, 0, Map::tile_center(10 + i, 13)))
        .collect();
    w.step(&[Command::GoInside { units, target: b }]);
    for _ in 0..600 {
        w.step(&[]);
    }
    let bank = w.resources(0)[RES_GOLD as usize];
    assert!(bank > 0, "шахта обязана была что-то принести");
    assert_eq!(
        w.stat(0).res_total[RES_GOLD as usize],
        bank,
        "restotal = сумма всех начислений дохода (player.script:260)"
    );
}

/// Найм пишет цену в `resonunits` (unit.script:5754-5759), а ОТМЕНА найма
/// пишет её ТУДА ЖЕ со знаком плюс (unit.script:5969-5977) — буквальная
/// странность оригинала: возврат ресурсов «накручивает» строку «потрачено на
/// производство воинов».
#[test]
fn hiring_fills_resonunits_and_cancel_grows_it_again() {
    let price = [25, 0, 0, 3, 20, 0]; // пикинёр, unit.script:633
    let mut barracks = BuildingClass::simple("eurbar", 2000, Footprint::rect(4, 4));
    barracks.produces = vec![sim::ProduceEntry {
        class: 0,
        x: 0,
        y: 0,
        enabled: true,
        requirements: Vec::new(),
    }];
    let mut w = world(vec![unit("pikeman", 10, price)], vec![barracks]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    w.step(&[Command::Produce {
        buildings: vec![b],
        class: 0,
        amount: 1,
    }]);
    assert_eq!(
        w.stat(0).res_on_units,
        price,
        "цена заказа уходит в resonunits при списании"
    );
    assert_eq!(w.stat(0).res_on_buildings, [0; NUM_RESOURCES]);

    w.step(&[Command::CancelProduce {
        buildings: vec![b],
        class: 0,
        amount: 1,
    }]);
    let doubled: Vec<i64> = price.iter().map(|v| v * 2).collect();
    assert_eq!(
        w.stat(0).res_on_units.to_vec(),
        doubled,
        "отмена найма ПРИБАВЛЯЕТ возврат к resonunits (unit.script:5971-5976)"
    );
    // Возврат — приход, а он ложится в накопитель `setres` (`res.script:43`);
    // тратимая казна догоняет его на ближайшем `WriteRes`
    // (`writeres.inc:87-91`, `sim::treasury`).
    assert_eq!(
        w.pending_resources(0)[RES_FOOD as usize],
        1_000_000,
        "сами ресурсы при этом вернулись целиком"
    );
}

/// Апгрейд: обычный — в `resonupgrade` (unit.script:5824-5829), шахтный — в
/// `resonmines` (:5814-5819), отмена ВЫЧИТАЕТ из той же корзины (:5869-5883).
#[test]
fn upgrade_costs_split_between_two_buckets_and_cancel_subtracts() {
    let def = |sid: &str, place: &str, itype: u8, price: [i64; NUM_RESOURCES]| UpgradeDef {
        cid: 0,
        sid: sid.into(),
        place: place.into(),
        level: 1,
        itype,
        value: 0,
        enabled: true,
        time_frames: 500,
        x: 0,
        y: 0,
        price,
        individual: false,
        requirements: Vec::new(),
        links: Vec::new(),
    };
    let aca_price = gold(250); // aca.22 «геология», country.script:3613
    let mine_price = gold(500);
    let mut mine_cls = BuildingClass::simple("eurgol", 5000, Footprint::rect(2, 2));
    mine_cls.usage = sim::building::USAGE_MINE;
    let mut w = World::new(1, Map::open(64, 64), Vec::new())
        .with_building_classes(vec![
            BuildingClass::simple("euraca", 3000, Footprint::rect(4, 4)),
            mine_cls,
        ])
        .with_upgrades(vec![
            def("euraca.22", "euraca", upg_type::GEOLOGY, aca_price),
            def(
                "eurgol.1",
                "eurgol",
                upg_type::SINGLE_INSIDE_MINE,
                mine_price,
            ),
        ]);
    w.set_resources(0, [1_000_000; NUM_RESOURCES]);
    let aca = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let mine = w.place_building(0, 1, Map::tile_center(20, 20)).unwrap();
    let ix = |sid: &str| sim::upgrade::def_index(&w.upgrade_defs, 0, sid).unwrap();
    let (i_aca, i_mine) = (ix("euraca.22"), ix("eurgol.1"));

    w.step(&[Command::Upgrade {
        buildings: vec![aca],
        upgrade: i_aca,
    }]);
    w.step(&[Command::Upgrade {
        buildings: vec![mine],
        upgrade: i_mine,
    }]);
    assert_eq!(w.stat(0).res_on_upgrade, aca_price);
    assert_eq!(w.stat(0).res_on_mines, mine_price);

    w.step(&[Command::CancelUpgrade {
        buildings: vec![mine],
    }]);
    assert_eq!(
        w.stat(0).res_on_mines,
        [0; NUM_RESOURCES],
        "отмена апгрейда вычитает цену (unit.script:5869-5874)"
    );
    assert_eq!(w.stat(0).res_on_upgrade, aca_price, "чужая корзина цела");
}

/// Сделка на рынке: `resbuy[buyres] += buyamount`, `ressell[sellres] +=
/// sellamount` (res.script:335-336).
#[test]
fn market_trade_fills_buy_and_sell() {
    let mut market = BuildingClass::simple("eurmar", 4000, Footprint::rect(4, 4));
    market.bmarket = true;
    let mut w = World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![market]);
    w.set_resources(0, [1000; NUM_RESOURCES]);
    let m = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let expect = w.market_quote(RES_WOOD, RES_STONE, 100);
    w.step(&[Command::Trade {
        market: m,
        sell: RES_WOOD,
        buy: RES_STONE,
        amount: 100,
    }]);
    assert_eq!(w.stat(0).res_sell[RES_WOOD as usize], 100);
    assert_eq!(w.stat(0).res_buy[RES_STONE as usize], expect);
    assert_eq!(
        w.stat(0).res_sell[RES_STONE as usize],
        0,
        "проданное и купленное — РАЗНЫЕ строки"
    );
    assert_eq!(
        w.stat(0).res_total,
        [0; NUM_RESOURCES],
        "покупка на рынке — не добыча: restotal не растёт (res.script:331-336)"
    );
}

/// «Потрачено на содержание» растёт ОБЕИМИ ветками
/// `_player_ProcessResourceConsume` (player.script:292, 301): списанным
/// `value`, когда ресурса хватило, и ВСЕМ остатком, когда не хватило.
///
/// До пакета Ядро-2 здесь стоял сторож долга «поле остаётся нулём»; он
/// перестал что-либо сторожить, потому что мир теста был песочницей, где фаза
/// [`sim::upkeep`] не исполняется вовсе (спека `statistics.md` §11.9).
#[test]
fn resonlife_grows_in_both_upkeep_branches() {
    // Партия (не песочница!) и рота из двадцати едоков по 30 еды базой
    // (`gc_obj_foodperunit`, dmscript.global:808): накопитель расхода
    // (знаменатель 2 000 000, player.script:282) перевалит за единицу
    // на двадцать первом тике.
    let mut w = world(vec![unit("pikeman", 10, [0; NUM_RESOURCES])], Vec::new());
    w.start_match(&[0]);
    w.set_resources(0, [1_000; NUM_RESOURCES]);
    for i in 0..20 {
        w.spawn(0, 0, Map::tile_center(10 + i, 10));
    }
    for _ in 0..400 {
        w.step(&[]);
    }
    let spent = w.stat(0).res_on_life[RES_FOOD as usize];
    assert!(spent > 0, "ветка «хватило» пишет списанное value");
    assert_eq!(
        spent,
        1_000 - w.resources(0)[RES_FOOD as usize],
        "в статистику ушло ровно то, что ушло из казны"
    );

    // Ветка «не хватило»: остаток меньше очередного списания — забирается ВЕСЬ
    // остаток, и он же попадает в статистику (:301).
    let mut w = world(vec![unit("pikeman", 10, [0; NUM_RESOURCES])], Vec::new());
    w.start_match(&[0]);
    w.set_resources(0, [0; NUM_RESOURCES]);
    for _ in 0..200 {
        w.spawn(0, 0, Map::tile_center(10, 10));
    }
    w.add_resource(0, RES_FOOD, 3);
    for _ in 0..40 {
        w.step(&[]);
    }
    assert_eq!(w.resources(0)[RES_FOOD as usize], 0, "казна выскоблена");
    assert_eq!(
        w.stat(0).res_on_life[RES_FOOD as usize],
        3,
        "в статистику ушёл весь остаток, а не запрошенное value"
    );
}

// ---- §6.2: графики -------------------------------------------------------

/// Точка графика — раз в 5 игровых секунд (nothing.inc:719), то есть раз в
/// 100 тиков; точка `n` соответствует моменту `5n` секунд.
#[test]
fn graphs_get_one_point_every_hundred_ticks() {
    let mut w = world(vec![unit("pikeman", 10, [0; NUM_RESOURCES])], Vec::new());
    w.spawn(0, 0, Map::tile_center(10, 10));
    w.step(&[]); // тик 0 — первая точка
    assert_eq!(w.stat(0).population, vec![1]);
    assert_eq!(w.stat(0).score_points, vec![10]);

    for _ in 1..SAMPLE_PERIOD {
        w.step(&[]);
    }
    assert_eq!(
        w.stat(0).population.len(),
        1,
        "внутри окна точек не прибавляется"
    );
    w.spawn(0, 0, Map::tile_center(12, 10));
    w.step(&[]); // тик 100 — вторая точка
    assert_eq!(
        w.stat(0).population,
        vec![1, 2],
        "точка берёт counter.farmused на момент семпла"
    );
    assert_eq!(w.stat(0).score_points, vec![10, 20]);
    // 300 игровых секунд = 6000 тиков ⇒ 61 точка, индексы 0..60 (спека §14.7):
    // точка `n` соответствует моменту `5n` секунд, а момент 300 с — это тик
    // 6000, который тоже обязан быть отработан.
    while w.tick <= 6000 {
        w.step(&[]);
    }
    assert_eq!(w.stat(0).population.len(), 61);
}

/// Слот наёмника (11) не семплируется: `for i:=0 to gc_MaxPlayerCount-2`
/// (nothing.inc:721).
#[test]
fn mercenary_slot_is_not_sampled() {
    let mut w = world(Vec::new(), Vec::new());
    for _ in 0..SAMPLE_PERIOD + 1 {
        w.step(&[]);
    }
    assert_eq!(w.stat(10).population.len(), 2);
    assert!(w.stat(11).population.is_empty());
}

// ---- инварианты состояния -------------------------------------------------

/// Статистика — часть состояния: она переживает снапшот и входит в state-hash
/// (CLAUDE.md, п. 4).
#[test]
fn statistics_survive_snapshot_and_enter_the_hash() {
    let mut w = world(vec![unit("pikeman", 10, [0; NUM_RESOURCES])], Vec::new());
    let u = w.spawn(0, 0, Map::tile_center(10, 10));
    w.step(&[]);
    let h0 = state_hash(&w);
    let bytes = save(&w).unwrap();
    let back: World = load(&bytes).unwrap();
    assert_eq!(state_hash(&back), h0, "снапшот обязан быть точным");
    assert_eq!(back.stat(0).produced_unit(0), 1);
    assert_eq!(back.stat(0).population, w.stat(0).population);

    // Любое движение счётчика меняет hash.
    let mut w2 = w.clone();
    w2.kill(u);
    assert_ne!(state_hash(&w2), h0);
}

/// Прямая правка счётчика ломает равенство миров — значит статистика реально
/// участвует в сравнении состояний (а не игнорируется, как `Scratch`).
#[test]
fn statistics_participate_in_world_equality() {
    let a = world(Vec::new(), Vec::new());
    let mut b = a.clone();
    assert_eq!(a, b);
    b.step(&[]); // семпл на тике 0
    assert_ne!(a, b);
}

/// Корзины не путаются между собой: редакторский спавн — «воины», постановка
/// здания — «здания».
#[test]
fn editor_commands_hit_the_right_buckets() {
    let unit_price = [25, 0, 0, 3, 20, 0];
    let bld_price = [0, 90, 0, 0, 0, 0];
    let mut w = world(
        vec![unit("pikeman", 10, unit_price)],
        vec![house("eurhou", 15, bld_price)],
    );
    w.step(&[Command::Spawn {
        owner: 0,
        class: 0,
        pos: Map::tile_center(10, 10),
    }]);
    w.step(&[Command::PlaceBuilding {
        owner: 0,
        class: 0,
        pos: Map::tile_center(20, 20),
    }]);
    assert_eq!(w.stat(0).res_on_units, unit_price);
    assert_eq!(w.stat(0).res_on_buildings, bld_price);
    assert_eq!(w.stat(0).produced_unit(0), 1);
    assert_eq!(
        w.stat(0).produced_building(0),
        1,
        "поставленное готовым здание засчитывается сразу"
    );
}

// ---- монгольфьер ----------------------------------------------------------

/// Числа записи `<csid>aca.25` (country.script:3621): тип
/// `gc_upg_type_balloon = 21` (dmscript.global:758), 500 кадров, ячейка (8,0),
/// 5750 золота; у Украины и Шотландии — 12750 (country.script:3622-3623) и БЕЗ
/// требования XVIII века (:3619-3620); у Турции и Алжира записи нет вовсе
/// (:3617).
#[test]
fn balloon_upgrade_matches_country_script() {
    let by = |csid: &str| {
        data::nation::all()
            .iter()
            .find(|n| data::nation::COUNTRY_SIDS[n.cid as usize] == csid)
            .cloned()
            .unwrap_or_else(|| panic!("нет нации {csid}"))
    };
    let aus = by("aus");
    let u = aus
        .upgrades
        .iter()
        .find(|u| u.id == "ausaca.25")
        .expect("у Австрии обязан быть шар");
    assert_eq!(u.itype, upg_type::BALLOON);
    assert_eq!(u.itype, 21, "gc_upg_type_balloon (dmscript.global:758)");
    assert_eq!(u.time_frames, 500);
    assert_eq!((u.x, u.y), (8, 0));
    // price[0] — `gc_resource_type_none`, реальные индексы 1..6.
    assert_eq!(u.price[4], 5750, "5750 золота (country.script:3621)");
    assert!(u.enabled, "cTrue в записи (country.script:3621)");
    assert_eq!(
        aus.requirements("ausaca.25"),
        vec!["auscen.1".to_string()],
        "требуется XVIII век (country.script:3620)"
    );

    for csid in ["ukr", "sco"] {
        let n = by(csid);
        let u = n
            .upgrades
            .iter()
            .find(|u| u.id == format!("{csid}aca.25"))
            .unwrap_or_else(|| panic!("{csid}: шар обязан быть"));
        assert_eq!(u.price[4], 12750, "{csid}: country.script:3622-3623");
        assert!(
            n.requirements(&format!("{csid}aca.25")).is_empty(),
            "{csid}: XVIII века у них нет, требования тоже (country.script:3619)"
        );
    }
    for csid in ["tur", "alg"] {
        let n = by(csid);
        assert!(
            !n.upgrades.iter().any(|u| u.itype == upg_type::BALLOON),
            "{csid}: шара нет вовсе (country.script:3617)"
        );
    }
}

/// Мир с академией и настоящим деревом апгрейдов нации 0 (aus).
fn balloon_world() -> (World, sim::BuildingId, u16) {
    let buildings = vec![BuildingClass::simple("ausaca", 3000, Footprint::rect(4, 4))];
    let defs: Vec<UpgradeDef> = sim::classgen::build_upgrades(&buildings, &[]);
    let mut w = World::new(1, Map::open(64, 64), Vec::new())
        .with_building_classes(buildings)
        .with_upgrades(defs);
    w.set_nation(0, 0);
    w.set_resources(0, [1_000_000; NUM_RESOURCES]);
    let b = w.place_building(0, 0, Map::tile_center(10, 10)).unwrap();
    let def = sim::upgrade::def_by_type(&w.upgrade_defs, 0, upg_type::BALLOON)
        .expect("шар обязан быть в дереве aus");
    (w, b, def)
}

/// Исследованный шар ставит `gPlayer[pl].bballoon := True`
/// (player.script:1911) — наблюдаемый флаг игрока, по которому клиент гасит
/// туман (player.script:456-457).
#[test]
fn researched_balloon_sets_the_player_flag() {
    let (mut w, b, def) = balloon_world();
    assert!(
        !w.player(0).balloon(),
        "на старте шара нет (player.script:121)"
    );
    // XVIII век — требование записи; без него апгрейд недоступен.
    assert!(
        !sim::upgrade::access(&w, 0, def).is_ok(),
        "без auscen.1 шар не заказать (country.script:3620)"
    );
    w.set_upgrade_done(0, "auscen.1");
    assert!(sim::upgrade::access(&w, 0, def).is_ok());

    let gold_before = w.resources(0)[RES_GOLD as usize];
    w.step(&[Command::Upgrade {
        buildings: vec![b],
        upgrade: def,
    }]);
    assert_eq!(
        gold_before - w.resources(0)[RES_GOLD as usize],
        5750,
        "цена списывается при заказе (unit.script:10301)"
    );
    assert_eq!(
        w.stat(0).res_on_upgrade[RES_GOLD as usize],
        5750,
        "шар — обычный апгрейд, значит корзина resonupgrade"
    );
    // 500 кадров = 313 тиков (`8*ticks >= 5*frames`); один тик прогресса уже
    // прошёл в том же шаге, где заказ был принят.
    for _ in 0..311 {
        w.step(&[]);
    }
    assert!(
        !w.player(0).balloon(),
        "313-й тик прогресса ещё не наступил"
    );
    w.step(&[]);
    assert!(w.player(0).balloon(), "апгрейд применён");
    assert!(w.has_upgrade(0, "ausaca.25"));
    assert!(!w.player(1).balloon(), "соседу шар не достаётся");
}

/// Опция карты `balloon = no` гасит `upgstate.enabled` всем игрокам
/// (player.script:2646-2650) — заказать шар нельзя.
#[test]
fn map_option_no_forbids_the_upgrade() {
    let (mut w, b, def) = balloon_world();
    w.set_upgrade_done(0, "auscen.1");
    w.set_balloon_option(balloon::NO);
    assert_eq!(w.balloon_option(), balloon::NO);
    assert!(!sim::upgrade::access(&w, 0, def).is_ok());
    let before = w.resources(0);
    w.step(&[Command::Upgrade {
        buildings: vec![b],
        upgrade: def,
    }]);
    assert_eq!(w.resources(0), before, "команда отброшена без списания");
    for _ in 0..400 {
        w.step(&[]);
    }
    assert!(!w.player(0).balloon());
    // Прочие апгрейды академии опция не трогает.
    let geology = sim::upgrade::def_index(&w.upgrade_defs, 0, "ausaca.22").unwrap();
    assert!(sim::upgrade::access(&w, 0, geology).is_ok());
}

/// Опция `balloon = with` выдаёт шар даром каждому играющему слоту
/// (`_player_ApplyUpgrade(plHnd, 0, cid, ind, False)`, player.script:2651-2656)
/// — ещё до первого тика, в `start::deploy`.
#[test]
fn map_option_with_grants_the_balloon_to_everyone() {
    let buildings = vec![BuildingClass::simple("ausaca", 3000, Footprint::rect(4, 4))];
    let defs: Vec<UpgradeDef> = sim::classgen::build_upgrades(&buildings, &[]);
    let mut w = World::new(1, Map::open(64, 64), Vec::new())
        .with_building_classes(buildings)
        .with_upgrades(defs);
    w.set_nation(0, 0);
    w.set_nation(1, 0);
    // Турция шара не знает (country.script:3617) — опция ей ничего не даёт.
    w.set_nation(2, 10);
    w.set_balloon_option(balloon::WITH);
    let start = sim::MatchStart {
        points: Vec::new(),
        slots: vec![0, 1, 2],
        bots: Vec::new(),
        colors: Vec::new(),
        // Раздача точек: команд нет, «Союзники: как есть».
        teams: Vec::new(),
        spawn_allies: sim::start::SPAWN_ALLIES_AS_IS,
        setting: 0,
        set: None,
        century18: sim::start::Century18::Default,
        sandbox: false,
    };
    sim::start::deploy(&mut w, 1, &start);
    assert!(w.player(0).balloon());
    assert!(w.player(1).balloon());
    assert!(
        !w.player(2).balloon(),
        "у Турции записи с типом balloon нет, `if (ind>0)` не срабатывает"
    );
    assert!(
        w.has_upgrade(0, "ausaca.25"),
        "апгрейд отмечен выполненным, как у `_player_ApplyUpgrade`"
    );
    assert_eq!(
        w.stat(0).res_on_upgrade,
        [0; NUM_RESOURCES],
        "выдача по опции бесплатна — статистика расхода не растёт"
    );
    assert!(!w.player(3).balloon(), "неиграющему слоту ничего не выдано");
}

/// Опция едет в реплее: без неё переигровка пошла бы по другому дереву.
#[test]
fn balloon_option_travels_in_the_replay() {
    let mut r = sim::scenario::sandbox(10, 1);
    r.balloon = balloon::NO;
    let w = r.world();
    assert_eq!(w.balloon_option(), balloon::NO);
    let bytes = r.encode().unwrap();
    let back = sim::Replay::decode(&bytes).unwrap();
    assert_eq!(back.balloon, balloon::NO);
}
